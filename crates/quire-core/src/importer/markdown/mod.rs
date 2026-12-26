mod blocks;
mod frontmatter;
mod inlines;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;

use crate::importer::budget::short_path;
use crate::importer::outline::{
    OutlineItem, OutlineMeta, StructurePolicy, build_outline_tree, emit_structure_decision_warnings,
};
use crate::importer::zip_io::{
    ZipIndex, decode_text_bytes, has_zip_magic, is_decodable_text_bytes, read_zip_into,
    sanitized_filename_stem,
};
use crate::importer::{
    ImportContext, ImportError, ImportStructureReason, Importer, report_binding_conflict,
};
use crate::model::{
    AssetId, AssetStore, Inline, PageDirection, SourceFormat, SourceWritingMode, Work,
    WorkMetadata, is_rtl_language,
};
use crate::pdf::is_pdf_bytes;
use crate::policy::{MAX_TITLE_CHARS, truncate_title};
use crate::warning_classify::{StructuredWarning, WarningDetail};

use blocks::prescan_footnotes;
use frontmatter::{MdDirection, MdStructureHint, parse_frontmatter};

const MAX_QUOTE_DEPTH: usize = 8;
const MAX_INLINE_DEPTH: usize = 16;
const MAX_HTML_TAG_NAME_BYTES: usize = 16;

/// Deterministic CommonMark book-subset importer (`.md`, `.markdown`).
///
/// Pure Rust `std` parser with linear-time scanning, explicit YAML frontmatter support, ATX &
/// Setext headings with prose-guarded two-tier `#` Parts + `##` Chapters splitting,
/// manuscript tab-indented paragraphs as prose, GFM tables, footnotes, inline HTML book subset
/// (`<sup>`, `<sub>`, `<br>`, `<em>`/`<i>`, `<strong>`/`<b>`, `<ruby><rt>`), `^sup^`/`~sub~`/
/// `~~strike~~`, and strict offline image handling (zero host filesystem reads).
pub struct MarkdownImporter;

impl Importer for MarkdownImporter {
    fn format_id(&self) -> &'static str {
        "md"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["md", "markdown"]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        let lower = filename.to_ascii_lowercase();
        (lower.ends_with(".md") || lower.ends_with(".markdown"))
            && !has_zip_magic(head)
            && !is_pdf_bytes(head)
            && is_decodable_text_bytes(head)
    }

    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        if has_zip_magic(bytes) {
            return import_markdown_bundle_zip(bytes, ctx);
        }
        import_markdown_bytes(bytes, None, ctx)
    }
}

fn import_markdown_bundle_zip(
    bytes: &[u8],
    ctx: &mut ImportContext<'_>,
) -> Result<Work, ImportError> {
    ctx.zip_budget.check_container_bytes(bytes.len() as u64)?;
    let mut archive = crate::importer::zip_io::open_zip_archive(Cursor::new(bytes))
        .map_err(|e| ImportError::InvalidArchive(format!("invalid Markdown bundle ZIP: {e}")))?;
    let zip_index = ZipIndex::build(&archive, ctx.warnings)?;

    let mut manuscript_entry: Option<String> = None;
    let mut root_md_entries: Vec<String> = Vec::new();
    for raw_name in archive.file_names().flatten() {
        let stripped = raw_name
            .trim_start_matches(['/', '\\'])
            .trim_start_matches("./")
            .trim_start_matches(".\\");
        if stripped.is_empty()
            || stripped.ends_with(['/', '\\'])
            || stripped.starts_with('.')
            || stripped
                .get(..9)
                .is_some_and(|p| p.eq_ignore_ascii_case("__macosx/"))
            || stripped.contains(['/', '\\'])
        {
            continue;
        }
        if stripped.eq_ignore_ascii_case("manuscript.md") {
            manuscript_entry = Some(raw_name.into_owned());
            break;
        }
        let lower = stripped.to_ascii_lowercase();
        if lower.ends_with(".md") || lower.ends_with(".markdown") {
            root_md_entries.push(raw_name.into_owned());
        }
    }

    let md_entry = manuscript_entry
        .or_else(|| (root_md_entries.len() == 1).then(|| root_md_entries.remove(0)))
        .ok_or_else(|| {
            ImportError::invalid_structure(
                ImportStructureReason::Other,
                "Markdown ZIP bundle does not contain manuscript.md or a single root .md file",
            )
        })?;

    let mut md_bytes = Vec::new();
    read_zip_into(
        &mut archive,
        &zip_index,
        &md_entry,
        &mut md_bytes,
        ctx.zip_budget,
    )?;

    let bundle = MdBundleZip {
        archive,
        index: zip_index,
        loaded_images: HashMap::new(),
        failed_images: HashSet::new(),
    };
    import_markdown_bytes(&md_bytes, Some(bundle), ctx)
}

fn import_markdown_bytes(
    bytes: &[u8],
    bundle_zip: Option<MdBundleZip<'_>>,
    ctx: &mut ImportContext<'_>,
) -> Result<Work, ImportError> {
    let text = decode_text_bytes(bytes)?;
    let lines: Vec<&str> = text.split('\n').collect();
    let source_label = ctx
        .filename
        .map(|f| short_path(f).into_owned())
        .unwrap_or_else(|| "manuscript.md".to_string());
    let fallback_title =
        sanitized_filename_stem(ctx.filename).unwrap_or_else(|| "Untitled".to_string());

    // 1. Optional YAML frontmatter starting on line 1 (`---`).
    let (frontmatter, body_start_line) = parse_frontmatter(&lines, ctx);
    let body_lines = &lines[body_start_line..];

    // 2. Pre-scan footnote definitions `[^id]: ...` outside fenced code blocks.
    let (footnote_defs, consumed_lines) = prescan_footnotes(body_lines);

    // 3. Parse top-level block stream.
    let mut state = MdParseState {
        source_label: &source_label,
        footnote_defs: &footnote_defs,
        active_footnotes: HashSet::new(),
        footnote_cache: HashMap::new(),
        footnote_cycle_seen: false,
        assets: AssetStore::default(),
        data_uri_seq: 0,
        bundle_zip,
        stats: MdStats::default(),
    };
    let md_blocks = state.parse_blocks(body_lines, Some(&consumed_lines), 0, ctx)?;

    if md_blocks.is_empty() {
        return Err(ImportError::NoContent(
            "Markdown file contains no readable content".into(),
        ));
    }

    // 4. Split headings into Work.tree via the shared Outline IR (`DA-12`).
    let format_policy_hint = match frontmatter.structure_hint {
        Some(MdStructureHint::Parts) => Some(StructurePolicy::H1PartsH2Chapters),
        Some(MdStructureHint::Flat) => {
            let has_h1 = md_blocks
                .iter()
                .any(|it| matches!(it, OutlineItem::Heading { level: 1, .. }));
            let has_h2 = md_blocks
                .iter()
                .any(|it| matches!(it, OutlineItem::Heading { level: 2, .. }));
            if has_h1 {
                Some(StructurePolicy::H1Chapters)
            } else if has_h2 {
                Some(StructurePolicy::H2Chapters)
            } else {
                None
            }
        }
        None => None,
    };
    let built = build_outline_tree(
        md_blocks,
        OutlineMeta {
            source_format: SourceFormat::Markdown,
            explicit_title: frontmatter.title.as_deref(),
            fallback_title: &fallback_title,
            format_policy_hint,
        },
        ctx.structure_policy,
        ctx.content_budget,
    )?;

    let mut work_title = frontmatter
        .title
        .or(built.inferred_title)
        .unwrap_or(fallback_title);

    // Truncate overly long titles safely (matching EpubImporter).
    if let Some((truncated, orig_len)) = truncate_title(&work_title) {
        work_title = truncated;
        ctx.warnings
            .push_structured_summary(StructuredWarning::from(WarningDetail::EpubTitleTruncated {
                original_len: orig_len,
                max_len: MAX_TITLE_CHARS,
            }));
    }

    // 5. Emit deduplicated summary diagnostics for stripped/flattened constructs & structure.
    if state.stats.links_stripped > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::from(
                WarningDetail::MarkdownLinksStripped {
                    count: state.stats.links_stripped,
                },
            ));
    }
    if state.stats.nested_lists_flattened > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::from(
                WarningDetail::MarkdownNestedListsFlattened {
                    count: state.stats.nested_lists_flattened,
                },
            ));
    }
    if state.stats.strikethrough_flattened > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::from(
                WarningDetail::MarkdownStrikethroughFlattened {
                    count: state.stats.strikethrough_flattened,
                },
            ));
    }
    if state.stats.unsupported_markup_count > 0 {
        let samples = state
            .stats
            .unsupported_markup_samples
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let count = state.stats.unsupported_markup_count;
        let noun = if count == 1 {
            "construct"
        } else {
            "constructs"
        };
        ctx.warnings
            .push_structured_summary(StructuredWarning::general(format!(
                "Markdown contains {count} unsupported inline HTML or Pandoc markup {noun} ({samples}) left as literal text"
            )));
    }
    emit_structure_decision_warnings(
        SourceFormat::Markdown,
        &built.decision,
        built.no_headings,
        ctx.warnings,
    );

    let (source_page_direction, source_writing_mode) = match frontmatter.dir {
        Some(MdDirection::Rtl) => (
            Some(PageDirection::Rtl),
            Some(SourceWritingMode::HorizontalRtl),
        ),
        Some(MdDirection::Ltr) => (
            Some(PageDirection::Ltr),
            Some(SourceWritingMode::HorizontalLtr),
        ),
        Some(MdDirection::VerticalRl) => (
            Some(PageDirection::Rtl),
            Some(SourceWritingMode::VerticalRl),
        ),
        None => {
            let is_rtl = frontmatter.language.as_deref().is_some_and(is_rtl_language);
            (
                is_rtl.then_some(PageDirection::Rtl),
                is_rtl.then_some(SourceWritingMode::HorizontalRtl),
            )
        }
    };
    let work = Work {
        metadata: WorkMetadata {
            title: work_title,
            authors: frontmatter.authors,
            language: frontmatter.language,
            identifier: None,
        },
        tree: built.tree,
        assets: state.assets,
        source_format: Some(SourceFormat::Markdown),
        source_page_direction: frontmatter.page_direction.or(source_page_direction),
        source_writing_mode,
        structure_decision: Some(Box::new(built.decision)),
        ..Work::default()
    };
    report_binding_conflict(&work, ctx.warnings);
    Ok(work)
}

#[derive(Default)]
struct MdStats {
    links_stripped: usize,
    nested_lists_flattened: usize,
    strikethrough_flattened: usize,
    unsupported_markup_count: usize,
    unsupported_markup_samples: BTreeSet<String>,
}

impl MdStats {
    fn record_unsupported_markup(&mut self, label: impl Into<String>) {
        self.unsupported_markup_count = self.unsupported_markup_count.saturating_add(1);
        if self.unsupported_markup_samples.len() < 16 {
            self.unsupported_markup_samples.insert(label.into());
        }
    }
}

struct CachedFootnote {
    inlines: Vec<Inline>,
    inline_count: usize,
    word_count: usize,
    text_bytes: usize,
}

struct MdBundleZip<'a> {
    archive: zip::ZipArchive<Cursor<&'a [u8]>>,
    index: ZipIndex,
    loaded_images: HashMap<String, AssetId>,
    failed_images: HashSet<String>,
}

struct MdParseState<'a> {
    source_label: &'a str,
    footnote_defs: &'a HashMap<String, String>,
    active_footnotes: HashSet<String>,
    footnote_cache: HashMap<String, CachedFootnote>,
    footnote_cycle_seen: bool,
    assets: AssetStore,
    data_uri_seq: usize,
    bundle_zip: Option<MdBundleZip<'a>>,
    stats: MdStats,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::StructurePolicy;
    use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
    use crate::importer::markdown::blocks::{detect_gfm_table, is_standalone_html_comment};
    use crate::importer::markdown::inlines::InlineScanMemo;
    use crate::importer::zip_io::ZipBudget;
    use crate::model::{Block, NodeKind};
    use crate::policy::MAX_TABLE_COLUMNS;
    use crate::warning_classify::{ImportSplitRule, WarningDetail};

    const MINIMAL_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn import_md(filename: Option<&str>, text: &str) -> Result<Work, ImportError> {
        let mut content_budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename,
            structure_policy: StructurePolicy::Auto,
            content_budget: &mut content_budget,
            zip_budget: &mut zip_budget,
            warnings: &mut warnings,
        };
        let mut work = MarkdownImporter.import_with_context(text.as_bytes(), &mut ctx)?;
        work.attach_import_warnings(warnings);
        Ok(work)
    }

    #[test]
    fn markdown_flat_chapters_with_subheadings_do_not_shatter_into_parts() {
        // Prose guard: `# Chapter` + direct prose + `## Subheading` MUST stay flat chapters!
        let md = r#"---
title: "The Flat Press"
authors:
  - Ada Lovelace
  - Charles Babbage
lang: en
---

# Chapter One

Opening paragraph with direct prose before any subheading.

## Section A

Prose under section A.

### Subsection A.1

Deeper prose.

# Chapter Two

Another opening paragraph before a subheading.

## Section B

Closing prose.
"#;
        let work = import_md(Some("flat.md"), md).unwrap();
        assert_eq!(work.source_format, Some(SourceFormat::Markdown));
        assert_eq!(work.metadata.title, "The Flat Press");
        assert_eq!(
            work.metadata.authors,
            vec!["Ada Lovelace", "Charles Babbage"]
        );
        assert_eq!(work.metadata.language.as_deref(), Some("en"));
        assert_eq!(work.tree.len(), 2, "must stay 2 flat chapters, not Parts");
        assert_eq!(work.tree[0].kind, NodeKind::Chapter);
        assert_eq!(work.tree[0].title, "Chapter One");
        assert!(work.tree[0].children.is_empty());
        assert!(matches!(
            work.tree[0].blocks[1],
            Block::Heading { level: 2, .. }
        ));
        assert!(matches!(
            work.tree[0].blocks[3],
            Block::Heading { level: 3, .. }
        ));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::Markdown,
                split_rule: ImportSplitRule::MarkdownH1Chapters,
                part_count: 0,
                chapter_count: 2,
            })
        )));
    }

    #[test]
    fn markdown_two_tier_parts_and_chapters_triggers_only_without_direct_prose() {
        let md = r#"---
title: Two-Part Chronicle
---

# Part I: Dawn

## Chapter 1

First body paragraph.

### Interlude

Subheading maps to canonical level 2 under two-tier Parts+Chapters.

## Chapter 2

Second body paragraph.

# Part II: Dusk

## Chapter 3

Third body paragraph.
"#;
        let work = import_md(Some("parts.md"), md).unwrap();
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.tree[0].kind, NodeKind::Part);
        assert_eq!(work.tree[0].title, "Part I: Dawn");
        assert_eq!(work.tree[0].children.len(), 2);
        assert_eq!(work.tree[0].children[0].title, "Chapter 1");
        assert!(matches!(
            work.tree[0].children[0].blocks[1],
            Block::Heading { level: 2, .. }
        ));
        assert_eq!(work.tree[1].kind, NodeKind::Part);
        assert_eq!(work.tree[1].children.len(), 1);
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::Markdown,
                split_rule: ImportSplitRule::MarkdownPartsAndChapters,
                part_count: 2,
                chapter_count: 3,
            })
        )));
    }

    /// A Prologue before the Parts and an Epilogue after them are matter, not chapters: they keep
    /// the book on the two-tier Parts and Chapters rule, stay at the top level beside the Parts
    /// (the Epilogue never nests into the last Part).
    #[test]
    fn prologue_and_epilogue_around_parts_stay_top_level_matter() {
        for opening in [None, Some("Prologue"), Some("Prologue: The Storm")] {
            for closing in [
                None,
                Some("Epilogue"),
                Some("Afterword"),
                Some("About the Author"),
            ] {
                let mut md = String::new();
                if let Some(title) = opening {
                    md.push_str(&format!("# {title}\n\nOpening prose.\n\n"));
                }
                md.push_str(
                    "# Part I: Dawn\n\n## Chapter 1\n\nOne.\n\n## Chapter 2\n\nTwo.\n\n\
                     # Part II: Dusk\n\n## Chapter 3\n\nThree.\n\n",
                );
                if let Some(title) = closing {
                    md.push_str(&format!("# {title}\n\nClosing prose.\n"));
                }
                let work = import_md(Some("book.md"), &md).unwrap();
                let shape: Vec<(NodeKind, &str, Vec<&str>)> = work
                    .tree
                    .iter()
                    .map(|n| {
                        let children = n.children.iter().map(|c| c.title.as_str()).collect();
                        (n.kind, n.title.as_str(), children)
                    })
                    .collect();
                let mut expected = Vec::new();
                if let Some(title) = opening {
                    expected.push((NodeKind::FrontMatter, title, vec![]));
                }
                expected.push((
                    NodeKind::Part,
                    "Part I: Dawn",
                    vec!["Chapter 1", "Chapter 2"],
                ));
                expected.push((NodeKind::Part, "Part II: Dusk", vec!["Chapter 3"]));
                if let Some(title) = closing {
                    expected.push((NodeKind::BackMatter, title, vec![]));
                }
                assert_eq!(shape, expected, "{md}");
                // The decision counts every leaf section, matter included.
                let leaves = 3 + usize::from(opening.is_some()) + usize::from(closing.is_some());
                assert!(
                    work.structured_import_warnings.iter().any(|w| matches!(
                        w.detail,
                        Some(WarningDetail::ImportStructureSummary {
                            split_rule: ImportSplitRule::MarkdownPartsAndChapters,
                            part_count: 2,
                            chapter_count,
                            ..
                        }) if chapter_count == leaves
                    )),
                    "{md}\n{:?}",
                    work.structured_import_warnings
                );
            }
        }
    }

    #[test]
    fn markdown_golden_constructs_setext_tabs_tables_footnotes_ruby_images_and_warnings() {
        use base64::Engine as _;
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG);
        let md = format!(
            concat!(
                "Setext Chapter\n",
                "==============\n\n",
                "\tTab-indented manuscript paragraph stays normal prose with snake_case_var, ",
                "*em*, **strong**, ***both***, ~~struck~~, H~2~O, E=mc^2^, ",
                "<ruby>漢字<rt>かんじ</rt></ruby>, and [link text](https://example.test)[^fn1][^missing].\n\n",
                "Line one  \nLine two\\\nLine three.\n\n",
                "---\n\n",
                "Setext Subheading\n",
                "-----------------\n\n",
                "> Outer quote\n",
                "> > Nested quote\n\n",
                "- Item one\n",
                "  - Nested item\n",
                "- Item two\n\n",
                "| Tool | Use |\n",
                "| --- | :---: |\n",
                "| Awl | Piercing |\n\n",
                "```txt\n",
                "verse line 1\n",
                "verse line 2\n",
                "```\n\n",
                "![Pixel](data:image/png;base64,{png_b64} \"Embedded pixel\")\n\n",
                "![Remote](https://example.test/art.png)\n\n",
                "![Local](./images/plate.png)\n\n",
                "[^fn1]: First footnote line\n",
                "    continued on line two.\n"
            ),
            png_b64 = png_b64
        );

        let work = import_md(Some("golden.md"), &md).unwrap();
        assert_eq!(work.tree.len(), 1);
        assert_eq!(work.tree[0].title, "Setext Chapter");
        let blocks = &work.tree[0].blocks;

        // Tab-indented paragraph is prose (NOT code block), snake_case intact, ruby + footnote present.
        let p0_text = blocks[0].plain_text();
        assert!(p0_text.contains("Tab-indented manuscript paragraph"));
        assert!(p0_text.contains("snake_case_var"));
        assert!(p0_text.contains("struck"));
        assert!(p0_text.contains("link text"));
        assert!(p0_text.contains("[First footnote line"));
        assert!(p0_text.contains("[^missing]"));
        if let Block::Paragraph { content, .. } = &blocks[0] {
            assert!(content.iter().any(|i| matches!(
                i,
                Inline::Ruby { base, annotation } if base == "漢字" && annotation == "かんじ"
            )));
            assert!(
                content
                    .iter()
                    .any(|i| matches!(i, Inline::Subscript(s) if s == "2"))
            );
            assert!(
                content
                    .iter()
                    .any(|i| matches!(i, Inline::Superscript(s) if s == "2"))
            );
            assert!(content.iter().any(|i| matches!(i, Inline::Footnote(_))));
        } else {
            panic!("first block must be a paragraph");
        }

        // Hard line breaks
        if let Block::Paragraph { content, .. } = &blocks[1] {
            let br_count = content
                .iter()
                .filter(|i| matches!(i, Inline::LineBreak))
                .count();
            assert_eq!(br_count, 2);
        } else {
            panic!("second block must be hard-break paragraph");
        }

        // Scene break + Setext H2 subheading
        assert_eq!(blocks[2], Block::SceneBreak);
        assert!(matches!(blocks[3], Block::Heading { level: 2, .. }));

        // Nested blockquote
        assert!(matches!(
            &blocks[4],
            Block::BlockQuote(inner) if inner.iter().any(|b| matches!(b, Block::BlockQuote(_)))
        ));

        // Flattened list
        assert!(
            matches!(&blocks[5], Block::List { ordered: false, items, .. } if items.len() == 3)
        );

        // GFM table
        assert!(
            matches!(&blocks[6], Block::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)
        );

        // Fenced code block -> Preformatted with the info string as its language
        assert!(matches!(
            &blocks[7],
            Block::Preformatted { content, language: Some(lang) }
                if lang == "txt" && crate::model::plain_lines(content) == ["verse line 1", "verse line 2"]
        ));

        // Embedded data: image ingested; remote and local omitted with typed warnings!
        assert_eq!(work.assets.len(), 1);
        assert!(matches!(
            &blocks[8],
            Block::Image { alt, caption: Some(cap), .. } if alt == "Pixel" && cap == "Embedded pixel"
        ));

        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownLinksStripped { count: 1 })
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownNestedListsFlattened { count: 1 })
        )));
        assert!(!work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownCodeBlocksFlattened { .. })
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownStrikethroughFlattened { count: 1 })
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::MarkdownUnresolvedFootnote { label }) if label == "missing"
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ImportRemoteImageOmitted { url, .. }) if url == "https://example.test/art.png"
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::MarkdownLocalImageOmitted { path }) if path == "./images/plate.png"
        )));
    }

    #[test]
    fn markdown_zero_headings_emits_single_chapter_notice() {
        let work = import_md(Some("essay.md"), "Just one paragraph.\n\nAnd a second.").unwrap();
        assert_eq!(work.tree.len(), 1);
        assert_eq!(work.tree[0].title, "essay");
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportNoHeadingsSingleChapter {
                format: SourceFormat::Markdown
            })
        )));
    }

    #[test]
    fn markdown_leading_h1_book_title_malformed_frontmatter_and_utf16_rtl() {
        // Leading `# Book Title` without frontmatter + `##` chapters -> sets title and splits on `##`.
        let md = "# My Novel\n\n## First\n\nAlpha.\n\n## Second\n\nBeta.\n";
        let work = import_md(Some("draft.md"), md).unwrap();
        assert_eq!(work.metadata.title, "My Novel");
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.tree[0].title, "First");
        assert_eq!(work.tree[1].title, "Second");

        // Malformed frontmatter between `---` fences warns AND returns 0 so manuscript text
        // between a leading `---` and a later `---` scene break is never silently dropped.
        let bad_fm = "---\ntitle: Broken\nnot valid yaml line\n---\n\n# Chapter 1\n\nBody.\n";
        let bad_work = import_md(Some("bad.md"), bad_fm).unwrap();
        assert!(
            bad_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::MarkdownMalformedFrontmatter)))
        );
        let ch1 = bad_work
            .tree
            .iter()
            .find(|n| n.title == "Chapter 1")
            .expect("Chapter 1 must survive malformed frontmatter");
        assert_eq!(ch1.blocks[0].plain_text(), "Body.");
        assert!(
            bad_work
                .tree
                .iter()
                .flat_map(|n| n.blocks.iter())
                .any(|b| b.plain_text().contains("not valid yaml line")),
            "malformed frontmatter region must be preserved as body prose rather than dropped"
        );

        // UTF-16 BE with BOM + RTL frontmatter `lang: ar`.
        let rtl_md = "---\ntitle: كتاب\nlang: ar\n---\n\n# الفصل الأول\n\nنص عربي.\n";
        let mut be = vec![0xFE, 0xFF];
        for u in rtl_md.encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        let mut content_budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename: Some("rtl.md"),
            structure_policy: StructurePolicy::Auto,
            content_budget: &mut content_budget,
            zip_budget: &mut zip_budget,
            warnings: &mut warnings,
        };
        let rtl_work = MarkdownImporter.import_with_context(&be, &mut ctx).unwrap();
        assert_eq!(rtl_work.metadata.title, "كتاب");
        assert_eq!(rtl_work.source_page_direction, Some(PageDirection::Rtl));
        assert_eq!(
            rtl_work.source_writing_mode,
            Some(SourceWritingMode::HorizontalRtl)
        );

        // Explicit `dir:` and `direction:` frontmatter keys (rtl, ltr, vertical-rl).
        for key in ["dir", "direction"] {
            let md = format!("---\ntitle: ספר\n{key}: rtl\n---\n\n# פרק א\n\nשלום.\n");
            let w = MarkdownImporter.import(md.as_bytes()).unwrap();
            assert_eq!(w.source_page_direction, Some(PageDirection::Rtl));
            assert_eq!(
                w.source_writing_mode,
                Some(SourceWritingMode::HorizontalRtl)
            );
        }
        let ltr_override = "---\ntitle: Book\nlang: ar\ndir: ltr\n---\n\n# One\n\nText.\n";
        let w_ltr = MarkdownImporter.import(ltr_override.as_bytes()).unwrap();
        assert_eq!(w_ltr.source_page_direction, Some(PageDirection::Ltr));
        assert_eq!(
            w_ltr.source_writing_mode,
            Some(SourceWritingMode::HorizontalLtr)
        );
        let vrl = "---\ntitle: 縦書き\nlang: ja\ndir: vertical-rl\n---\n\n# 第一章\n\n本文。\n";
        let w_vrl = MarkdownImporter.import(vrl.as_bytes()).unwrap();
        assert_eq!(w_vrl.source_page_direction, Some(PageDirection::Rtl));
        assert_eq!(
            w_vrl.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );
    }

    #[test]
    fn frontmatter_page_progression_direction_sets_the_binding_and_nothing_else() {
        use PageDirection::{Ltr, Rtl};
        use SourceWritingMode::{HorizontalLtr, HorizontalRtl, VerticalRl};

        for (keys, binding, writing_mode) in [
            ("lang: en", None, None),
            ("page-progression-direction: rtl", Some(Rtl), None),
            ("page-progression-direction: \"RTL\"", Some(Rtl), None),
            ("page-progression-direction: ltr", Some(Ltr), None),
            ("page-progression-direction: default", None, None),
            ("page-progression-direction: vertical-rl", None, None),
            (
                "dir: ltr\npage-progression-direction: rtl",
                Some(Rtl),
                Some(HorizontalLtr),
            ),
            (
                "page-progression-direction: ltr\ndir: rtl",
                Some(Ltr),
                Some(HorizontalRtl),
            ),
            (
                "dir: vertical-rl\npage-progression-direction: ltr",
                Some(Ltr),
                Some(VerticalRl),
            ),
            (
                "lang: ar\npage-progression-direction: default",
                Some(Rtl),
                Some(HorizontalRtl),
            ),
        ] {
            let md = format!("---\n{keys}\n---\n\n# One\n\nText.\n");
            let work = MarkdownImporter.import(md.as_bytes()).expect("import");
            assert_eq!(work.tree.len(), 1, "{keys}");
            assert_eq!(work.source_page_direction, binding, "{keys}");
            assert_eq!(work.source_writing_mode, writing_mode, "{keys}");
            let reported = work
                .structured_import_warnings
                .iter()
                .filter(|w| w.detail == Some(WarningDetail::EpubRtlDirectionConflict))
                .count();
            let conflict = writing_mode == Some(HorizontalRtl) && binding == Some(Ltr);
            assert_eq!(reported, usize::from(conflict), "{keys}");
        }
    }

    #[test]
    fn markdown_pathological_inline_patterns_run_in_strictly_linear_steps() {
        let patterns: Vec<(&str, String)> = vec![
            ("repeated `[` (256 KiB)", "[".repeat(256 * 1024)),
            (
                "repeated `[` with trailing link (256 KiB)",
                format!("{}a](https://example.test)", "[".repeat(256 * 1024)),
            ),
            (
                "repeated `<` + `>` (1 MiB)",
                format!("{}>", "<".repeat(1024 * 1024)),
            ),
            (
                "repeated `<em ` + `>` (256 KiB)",
                format!("{}>", "<em ".repeat(64 * 1024)),
            ),
            ("repeated `![` (256 KiB)", "![".repeat(128 * 1024)),
            (
                "repeated `![` + trailing `]` (256 KiB)",
                format!("{}]", "![".repeat(128 * 1024)),
            ),
            ("repeated `_a ` (300 KiB)", "_a ".repeat(100_000)),
            ("repeated `*a ` (300 KiB)", "*a ".repeat(100_000)),
            (
                "footnote refs to no-output body (256 KiB + 45 KiB empty body)",
                format!(
                    "Text {}\n\n[^a]: {}\n",
                    "[^a]".repeat(65_536),
                    "<em></em>".repeat(5_000)
                ),
            ),
            (
                "empty billion-laughs footnotes",
                concat!(
                    "Intro [^f1].\n\n",
                    "[^f1]: [^f2][^f2]\n",
                    "[^f2]: [^f3][^f3]\n",
                    "[^f3]: [^f4][^f4]\n",
                    "[^f4]: [^f5][^f5]\n",
                    "[^f5]: [^f6][^f6]\n",
                    "[^f6]: [^f7][^f7]\n",
                    "[^f7]: [^f8][^f8]\n",
                    "[^f8]: [^f9][^f9]\n",
                    "[^f9]: [^f10][^f10]\n",
                    "[^f10]: <em></em>\n",
                )
                .to_string(),
            ),
        ];

        for (label, md) in patterns {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename: Some("stress.md"),
                structure_policy: StructurePolicy::Auto,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let work = MarkdownImporter
                .import_with_context(md.as_bytes(), &mut ctx)
                .unwrap_or_else(|e| panic!("{label} must succeed cleanly: {e}"));
            assert!(!work.tree.is_empty(), "{label} produced empty tree");
            let max_linear_steps = md.len().saturating_mul(16).max(4096);
            assert!(
                content_budget.inline_steps() <= max_linear_steps,
                "{label} exceeded linear step bound: steps={} > max={max_linear_steps}",
                content_budget.inline_steps()
            );
        }

        // Verify the step counter fails loud when exceeded.
        let mut budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename: Some("guard.md"),
            structure_policy: StructurePolicy::Auto,
            content_budget: &mut budget,
            zip_budget: &mut zip_budget,
            warnings: &mut warnings,
        };
        let mut memo = InlineScanMemo::new(16);
        let err = memo
            .charge_steps(memo.line_step_limit + 1, &mut ctx)
            .expect_err("exceeding per-line inline step limit must fail loud");
        assert!(err.to_string().contains("exceeds import content limit"));
    }

    /// A tab in a code fence expands to as many as eight spaces, so a source under the text
    /// limit can store many times its size. The expansion is charged line by line before the
    /// block is built: a fence whose expansion passes the limit fails with the content limit,
    /// at a line's start and inside a line, at top level and in a quotation, and a small fence
    /// with tabs still imports.
    #[test]
    fn fenced_code_tab_expansion_is_charged_before_it_is_stored() {
        use crate::importer::budget::MAX_IMPORT_TEXT_BYTES;
        let tabs = "\t".repeat(MAX_IMPORT_TEXT_BYTES / 8 + 1);
        for prefix in ["", "> "] {
            for (lead, tail) in [("", "x"), ("x", "y")] {
                let md =
                    format!("# Code\n\n{prefix}```\n{prefix}{lead}{tabs}{tail}\n{prefix}```\n");
                let err = import_md(Some("bomb.md"), &md).expect_err("expansion passes the limit");
                assert!(
                    matches!(err, ImportError::ContentLimit(_)),
                    "{prefix:?} {err:?}"
                );
            }
            let md = format!("# Code\n\n{prefix}```\n{prefix}\tx\n{prefix}```\n");
            let work = import_md(Some("small.md"), &md).expect("a small fence imports");
            assert!(format!("{:?}", work.tree[0].blocks).contains("        x"));
        }
    }

    #[test]
    fn markdown_gfm_table_caps_columns_bills_rows_and_preserves_cell_images() {
        use base64::Engine as _;

        // 1,000-column header + 10,000 `|` rows: must stay bounded in memory, cap at 64
        // columns with typed warning, and NOT pad short `|` rows with empty Vecs.
        let header = format!("|{}|", vec!["h"; 1000].join("|"));
        let delim = format!("|{}|", vec!["-"; 1000].join("|"));
        let mut wide_md = String::with_capacity(header.len() + delim.len() + 20_000 + 8);
        wide_md.push_str(&header);
        wide_md.push('\n');
        wide_md.push_str(&delim);
        wide_md.push('\n');
        for _ in 0..10_000 {
            wide_md.push_str("|\n");
        }
        let wide_work = import_md(Some("wide.md"), &wide_md).unwrap();
        assert!(
            wide_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::MarkdownComplexTableTruncated {
                        original_columns: 1000,
                        max_columns: MAX_TABLE_COLUMNS,
                    })
                ))
        );
        match &wide_work.tree[0].blocks[0] {
            Block::Table { headers, rows } => {
                assert_eq!(headers.len(), MAX_TABLE_COLUMNS);
                assert_eq!(rows.len(), 10_000);
                assert!(
                    rows.iter().all(|r| r.len() <= 1),
                    "short `|` rows must not be padded to MAX_TABLE_COLUMNS empty cells"
                );
            }
            other => panic!("expected Table block, got {other:?}"),
        }

        // 64-column header + 35,000 `|` rows (> MAX_IMPORT_INLINES / 64) must fail fast via budget.
        let h64 = format!("|{}|", vec!["c"; MAX_TABLE_COLUMNS].join("|"));
        let d64 = format!("|{}|", vec!["-"; MAX_TABLE_COLUMNS].join("|"));
        let mut bomb = String::with_capacity(h64.len() + d64.len() + 70_000 + 8);
        bomb.push_str(&h64);
        bomb.push('\n');
        bomb.push_str(&d64);
        bomb.push('\n');
        for _ in 0..35_000 {
            bomb.push_str("|\n");
        }
        let err = import_md(Some("bomb.md"), &bomb)
            .expect_err("table exceeding inline cell budget must be rejected");
        assert!(err.to_string().contains("exceeds import content limit"));

        // Embedded `data:` image inside a table cell must be preserved rather than discarded.
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG);
        let img_table = format!(
            "| Col | Plate |\n| --- | --- |\n| One | ![Cell Fig](data:image/png;base64,{png_b64}) |\n"
        );
        let img_work = import_md(Some("cell-img.md"), &img_table).unwrap();
        assert_eq!(img_work.assets.len(), 1);
        assert!(
            img_work.tree[0]
                .blocks
                .iter()
                .any(|b| matches!(b, Block::Image { alt, .. } if alt == "Cell Fig")),
            "table cell data: image must be emitted as Block::Image instead of silently dropped"
        );
    }

    #[test]
    fn markdown_mixed_flat_chapters_stay_flat_and_yaml_block_scalars_preserve_frontmatter() {
        // Four `#` chapters (2 with direct prose + `##` subheading, 2 pure containers) MUST
        // stay a flat 4-chapter book rather than shattering into Parts.
        let mixed_md = r#"---
title: Mixed Flat Book
abstract: |
  First indented line of abstract.
  Second indented line with no colon.
description: >-
  Folded scalar description
  across multiple lines.
author: Jane Binder
---

# Chapter 1

Opening prose before the subheading.

## Section 1.1

Details for chapter 1.

# Chapter 2

## Section 2.1

Chapter 2 starts straight with a subheading.

# Chapter 3

Opening prose for chapter 3.

## Section 3.1

Details for chapter 3.

# Chapter 4

## Section 4.1

Chapter 4 also starts straight with a subheading.
"#;
        let work = import_md(Some("mixed.md"), mixed_md).unwrap();
        // YAML block scalars must preserve frontmatter cleanly with zero malformed warnings.
        assert_eq!(work.metadata.title, "Mixed Flat Book");
        assert_eq!(work.metadata.authors, vec!["Jane Binder"]);
        assert!(
            !work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::MarkdownMalformedFrontmatter))),
            "YAML block scalars must not emit malformed frontmatter warning: {:?}",
            work.import_warnings
        );
        // Flat 4-chapter book with zero Parts.
        assert_eq!(work.tree.len(), 4);
        assert!(work.tree.iter().all(|n| n.kind == NodeKind::Chapter));
        assert!(work.tree.iter().all(|n| n.children.is_empty()));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::Markdown,
                split_rule: ImportSplitRule::MarkdownH1Chapters,
                part_count: 0,
                chapter_count: 4,
            })
        )));

        // Truncated Markdown title must use format-neutral wording (never "EPUB").
        let long_title = "T".repeat(MAX_TITLE_CHARS + 25);
        let long_md = format!("---\ntitle: {long_title}\n---\n\n# Chapter 1\n\nText.\n");
        let long_work = import_md(Some("long.md"), &long_md).unwrap();
        assert!(
            !long_work.import_warnings.iter().any(|w| w.contains("EPUB")),
            "Markdown warnings must not mention EPUB: {:?}",
            long_work.import_warnings
        );
    }

    #[test]
    fn markdown_linear_delimiter_runs_ruby_scans_and_pipe_lines() {
        use std::time::{Duration, Instant};

        let run_budgeted = |label: &str, md: &str, expect_steps: bool| -> (Work, usize, Duration) {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename: Some("stress.md"),
                structure_policy: StructurePolicy::Auto,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let t0 = Instant::now();
            let work = MarkdownImporter
                .import_with_context(md.as_bytes(), &mut ctx)
                .unwrap_or_else(|e| panic!("{label} must succeed cleanly: {e}"));
            let elapsed = t0.elapsed();
            let steps = content_budget.inline_steps();
            let max_linear_steps = md.len().saturating_mul(16).max(4096);
            assert!(
                steps <= max_linear_steps,
                "{label} exceeded linear step bound: steps={steps} > max={max_linear_steps}"
            );
            if expect_steps {
                assert!(
                    steps >= md.len() / 2,
                    "{label} must charge inline budget steps proportionally: steps={steps}, len={}",
                    md.len()
                );
            }
            (work, steps, elapsed)
        };

        // 200,000 repeated `*` and `_` runs must scan in linear charged steps and < 200 ms.
        let star_run = format!("a{}", "*".repeat(200_000));
        let under_run = format!("a{}", "_".repeat(200_000));
        let bare_under = "_".repeat(200_000);
        let bare_star = "*".repeat(200_000);
        let limit = if cfg!(debug_assertions) {
            Duration::from_millis(200)
        } else {
            Duration::from_millis(50)
        };

        for (label, md, expect_steps) in [
            ("a + 200k *", &star_run, true),
            ("a + 200k _", &under_run, true),
            ("bare 200k _", &bare_under, false),
            ("bare 200k *", &bare_star, false),
        ] {
            let (work, _, elapsed) = run_budgeted(label, md, expect_steps);
            assert!(!work.tree.is_empty(), "{label} produced empty tree");
            assert!(
                elapsed < limit,
                "{label} took {elapsed:?}, expected < {limit:?}"
            );
        }

        // `<ruby>` / `<rt>` / `<rp>` stress patterns (both open and closed) must stay linear.
        let ruby_rt_open = format!("<ruby>{}", "a<rt>b</rt>".repeat(30_000));
        let ruby_rt_closed = format!("<ruby>{}</ruby>", "a<rt>b</rt>".repeat(30_000));
        let ruby_rp_open = format!("<ruby>{}", "a<rp>(".repeat(30_000));
        let ruby_rp_closed = format!("<ruby>{}</ruby>", "a<rp>(".repeat(30_000));
        let ruby_rt_rp_closed = format!("<ruby>{}</ruby>", "a<rt>b</rt><rp>(".repeat(30_000));
        let ruby_limit = if cfg!(debug_assertions) {
            Duration::from_millis(500)
        } else {
            Duration::from_millis(100)
        };
        for (label, md) in [
            ("unclosed ruby + 30k rt", &ruby_rt_open),
            ("closed ruby + 30k rt", &ruby_rt_closed),
            ("unclosed ruby + 30k rp", &ruby_rp_open),
            ("closed ruby + 30k rp", &ruby_rp_closed),
            ("closed ruby + 30k rt + unclosed rp", &ruby_rt_rp_closed),
        ] {
            let (work, _, elapsed) = run_budgeted(label, md, true);
            assert!(!work.tree.is_empty(), "{label} produced empty tree");
            assert!(
                elapsed < ruby_limit,
                "{label} took {elapsed:?}, expected < {ruby_limit:?}"
            );
        }

        // Two lines of 200,000 `|` must reject GFM table detection immediately without
        // allocating millions of cells.
        let pipe_line = "|".repeat(200_000);
        let t0 = Instant::now();
        assert_eq!(detect_gfm_table(&pipe_line, &pipe_line), None);
        assert!(
            t0.elapsed() < Duration::from_millis(20),
            "detect_gfm_table on 200k pipes took {:?}",
            t0.elapsed()
        );
        let pipes_md = format!("{pipe_line}\n{pipe_line}\n");
        let (pipes_work, _, pipes_elapsed) = run_budgeted("2x200k pipes", &pipes_md, true);
        assert!(
            pipes_elapsed < ruby_limit,
            "2x200k pipe lines took {pipes_elapsed:?}"
        );
        assert!(matches!(
            &pipes_work.tree[0].blocks[0],
            Block::Paragraph { .. }
        ));
    }

    #[test]
    fn markdown_frontmatter_thematic_break_guard_and_block_scalars() {
        // Leading `---` followed by blank line, `# Chapter 1`, prose, and another `---`
        // MUST be treated as thematic breaks (never frontmatter) and preserve every block.
        let thematic_md = "---\n\n# Chapter 1\n\nBody text.\n\n---\n\nAfter break.\n";
        let work = import_md(Some("thematic.md"), thematic_md).unwrap();
        assert!(
            !work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::MarkdownMalformedFrontmatter))),
            "leading thematic break must not warn malformed frontmatter: {:?}",
            work.import_warnings
        );
        let chapter = work
            .tree
            .iter()
            .find(|n| n.title == "Chapter 1")
            .expect("Chapter 1 must be preserved");
        assert_eq!(chapter.blocks.len(), 3);
        assert_eq!(chapter.blocks[0].plain_text(), "Body text.");
        assert_eq!(chapter.blocks[1], Block::SceneBreak);
        assert_eq!(chapter.blocks[2].plain_text(), "After break.");

        // Leading `---` immediately followed by `# Heading` or prose is also never frontmatter.
        let direct_heading = "---\n# Chapter 1\n\nBody text.\n\n---\n";
        let dh_work = import_md(Some("dh.md"), direct_heading).unwrap();
        assert!(
            !dh_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::MarkdownMalformedFrontmatter)))
        );
        let dh_ch = dh_work
            .tree
            .iter()
            .find(|n| n.title == "Chapter 1")
            .expect("Chapter 1 after direct --- must be preserved");
        assert_eq!(dh_ch.blocks[0].plain_text(), "Body text.");
        assert_eq!(dh_ch.blocks[1], Block::SceneBreak);

        // YAML block scalars (`title: >-`, `author: |`, `lang: >-`) collect & fold values.
        let scalar_md = concat!(
            "---\n",
            "title: >-\n",
            "  My Multi-Line\n",
            "  Book Title\n",
            "author: |\n",
            "  Jane\n",
            "  Austen\n",
            "lang: >-\n",
            "  fr\n",
            "---\n\n",
            "# Chapter 1\n\n",
            "Body.\n",
        );
        let scalar_work = import_md(Some("scalar.md"), scalar_md).unwrap();
        assert_eq!(scalar_work.metadata.title, "My Multi-Line Book Title");
        assert_eq!(scalar_work.metadata.authors, vec!["Jane Austen"]);
        assert_eq!(scalar_work.metadata.language.as_deref(), Some("fr"));
        assert!(
            !scalar_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::MarkdownMalformedFrontmatter)))
        );

        // Block scalar as the last key right before the closing `---` fence.
        let trailing_scalar_md = "---\ntitle: |-\n  Trailing\n  Scalar Title\n---\n\nBody.\n";
        let trailing_work = import_md(Some("trailing.md"), trailing_scalar_md).unwrap();
        assert_eq!(trailing_work.metadata.title, "Trailing Scalar Title");
    }

    #[test]
    fn markdown_nested_emphasis_wrapped_inlines_link_apostrophe_and_year_lines() {
        let first_para_inlines = |md: &str| -> Vec<Inline> {
            let work = import_md(Some("inline.md"), md).unwrap();
            match &work.tree[0].blocks[0] {
                Block::Paragraph { content, .. } => content.clone(),
                other => panic!("expected Paragraph, got {other:?}"),
            }
        };

        // Emphasis containing strong with the same delimiter (`*` and `_`).
        let expected_em_strong = vec![Inline::Emphasis(vec![
            Inline::Text("italic with ".into()),
            Inline::Strong(vec![Inline::Text("bold".into())]),
            Inline::Text(" inside".into()),
        ])];
        assert_eq!(
            first_para_inlines("*italic with **bold** inside*"),
            expected_em_strong
        );
        assert_eq!(
            first_para_inlines("_italic with __bold__ inside_"),
            expected_em_strong
        );
        assert_eq!(
            first_para_inlines("*italic with **bold***"),
            vec![Inline::Emphasis(vec![
                Inline::Text("italic with ".into()),
                Inline::Strong(vec![Inline::Text("bold".into())]),
            ])]
        );
        assert_eq!(
            first_para_inlines("**bold with *italic* inside**"),
            vec![Inline::Strong(vec![
                Inline::Text("bold with ".into()),
                Inline::Emphasis(vec![Inline::Text("italic".into())]),
                Inline::Text(" inside".into()),
            ])]
        );

        // Inlines crossing soft newlines in hard-wrapped paragraphs + explicit hard breaks.
        assert_eq!(
            first_para_inlines("Before *italic\nacross lines* after."),
            vec![
                Inline::Text("Before ".into()),
                Inline::Emphasis(vec![Inline::Text("italic across lines".into())]),
                Inline::Text(" after.".into()),
            ]
        );
        assert_eq!(
            first_para_inlines("Before **bold\nacross lines** after."),
            vec![
                Inline::Text("Before ".into()),
                Inline::Strong(vec![Inline::Text("bold across lines".into())]),
                Inline::Text(" after.".into()),
            ]
        );
        let wrapped_link = import_md(
            Some("link.md"),
            "See [wrapped\nlink label](https://example.test) here.",
        )
        .unwrap();
        assert_eq!(
            wrapped_link.tree[0].blocks[0].plain_text(),
            "See wrapped link label here."
        );
        assert!(
            wrapped_link
                .structured_import_warnings
                .iter()
                .any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::MarkdownLinksStripped { count: 1 })
                ))
        );
        assert_eq!(
            first_para_inlines("Use `*not em\nhere*` verbatim."),
            vec![Inline::Text("Use *not em here* verbatim.".into())]
        );
        assert_eq!(
            first_para_inlines("First line  \nSecond line\\\nThird line\\\\\nFourth line."),
            vec![
                Inline::Text("First line".into()),
                Inline::LineBreak,
                Inline::Text("Second line".into()),
                Inline::LineBreak,
                Inline::Text("Third line\\ Fourth line.".into()),
            ]
        );
        assert_eq!(
            first_para_inlines("*verse one  \nverse two*"),
            vec![Inline::Emphasis(vec![
                Inline::Text("verse one".into()),
                Inline::LineBreak,
                Inline::Text("verse two".into()),
            ])]
        );

        // Apostrophe inside a link URL must not open a title quote or poison later links.
        let fable_md = "See [A](https://x.test/Don't_Stop) which isn't good, right) end and [B](https://y.test)";
        let fable_work = import_md(Some("fable.md"), fable_md).unwrap();
        assert_eq!(
            fable_work.tree[0].blocks[0].plain_text(),
            "See A which isn't good, right) end and B"
        );
        assert!(
            fable_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::MarkdownLinksStripped { count: 2 })
                ))
        );
        // Unclosed quote in an earlier link title must not poison closing-paren memo for `[B]`.
        let unclosed_title = "See [A](https://x.test \"unclosed) and [B](https://y.test)";
        let ut_work = import_md(Some("ut.md"), unclosed_title).unwrap();
        assert!(ut_work.tree[0].blocks[0].plain_text().ends_with("and B"));
        assert!(ut_work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownLinksStripped { count: 1 })
        )));
        // Valid quoted title containing `)` still parses cleanly.
        let quoted_paren = "See [A](https://x.test \"Title ) ok\") and [B](https://y.test)";
        let qp_work = import_md(Some("qp.md"), quoted_paren).unwrap();
        assert_eq!(qp_work.tree[0].blocks[0].plain_text(), "See A and B");

        // Arbitrary `N.` line (`1987.`) must not interrupt a paragraph; `1.` still does.
        let year_work = import_md(Some("year.md"), "We moved in\n1987. A great year").unwrap();
        assert_eq!(year_work.tree[0].blocks.len(), 1);
        assert_eq!(
            year_work.tree[0].blocks[0].plain_text(),
            "We moved in 1987. A great year"
        );
        let one_list =
            import_md(Some("list.md"), "Intro line\n1. First item\n2. Second item").unwrap();
        assert_eq!(one_list.tree[0].blocks.len(), 2);
        assert_eq!(one_list.tree[0].blocks[0].plain_text(), "Intro line");
        assert!(matches!(
            &one_list.tree[0].blocks[1],
            Block::List {
                ordered: true,
                items,
                ..
            } if items.len() == 2
        ));
    }

    #[test]
    fn markdown_frontmatter_trap_entities_and_bundle_roundtrips() {
        // Leading `---` + `Key: value` prose + blank line + body prose + scene break `---`
        // must preserve ALL manuscript text without dropping anything.
        let trap_md = "---\nWarning: contains themes.\n\nThe opening paragraph of the story PROSE_D.\n\n---\n\nThe second scene PROSE_E.\n";
        let trap_work = import_md(Some("trap.md"), trap_md).unwrap();
        let all_text: String = trap_work
            .tree
            .iter()
            .flat_map(|n| n.blocks.iter())
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(all_text.contains("Warning: contains themes."), "{all_text}");
        assert!(all_text.contains("PROSE_D"), "{all_text}");
        assert!(all_text.contains("PROSE_E"), "{all_text}");

        // HTML5 named and numeric entities decode cleanly in prose, <sup>/<sub>, and <ruby>,
        // while backslash-escaped `\&amp;` and inline code stay literal.
        let ent_md = "## Entities\n\nFish &amp; Chips &mdash; &#8220;quoted&#8221; &nbsp;end &#x1F600; &#0; &#xD800; \\&amp; `&amp;` <sup>a&amp;b</sup> <ruby>X&amp;Y<rt>p&lt;q</rt></ruby>.\n";
        let ent_work = import_md(Some("entities.md"), ent_md).unwrap();
        let Block::Paragraph { ref content, .. } = ent_work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        let plain = ent_work.tree[0].blocks[0].plain_text();
        assert!(
            plain.contains("Fish & Chips \u{2014} \u{201C}quoted\u{201D} \u{00A0}end \u{1F600} \u{FFFD} \u{FFFD} &amp; &amp; a&b X&Y."),
            "unexpected decoded plain text: {plain:?}"
        );
        assert!(content.contains(&Inline::Superscript("a&b".into())));
        assert!(content.contains(&Inline::Ruby {
            base: "X&Y".into(),
            annotation: "p<q".into(),
        }));
    }

    #[test]
    fn inline_html_comments_flanking_prose_are_never_dropped() {
        assert!(is_standalone_html_comment("<!-- editorial note -->"));
        assert!(is_standalone_html_comment("  <!---->  "));
        assert!(!is_standalone_html_comment("<!-->"));
        assert!(!is_standalone_html_comment(
            "<!-- a --> Real sentence. <!-- b -->"
        ));

        let md =
            "# Chapter 1\n\n<!-- standalone comment -->\n\n<!-- a --> Real sentence. <!-- b -->\n";
        let work = import_md(Some("comments.md"), md).expect("import markdown with comments");
        let all_text: String = work
            .tree
            .iter()
            .flat_map(|n| n.blocks.iter())
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all_text.contains("Real sentence."),
            "prose between two HTML comments on one line must never be dropped: {all_text:?}"
        );
        assert!(
            !all_text.contains("standalone comment"),
            "standalone HTML comment line should still be omitted: {all_text:?}"
        );
    }

    #[test]
    fn markdown_empty_headings_ordered_list_start_and_html_comments() {
        use crate::export::docx::export_docx;
        use crate::export::epub::export_epub;
        use crate::export::markdown::export_markdown;
        use crate::export::{ExportManuscriptArgs, ExportManuscriptFormat};
        use crate::model::{OrderedListStyle, Project};
        use crate::typeset::markup::generate_typst_source;
        use std::collections::{BTreeMap, HashMap};

        // Pure local rules (`DA-12`): empty chapter-level `#` headings stay untitled (`title: ""`)
        // in the canonical AST while deriving display/typeset labels on demand, and Pandoc heading
        // attributes `{#colophon .unnumbered}` strip at parse time.
        let untitled_md = "# \n\nEmma Woodhouse.\n\n# \n\nMr Knightley.\n\n# \n\nHarriet Smith.\n\n# Colophon {#colophon .unnumbered}\n\nSet in a free typeface.\n";
        let untitled = import_md(Some("untitled.md"), untitled_md).expect("import untitled md");
        let titles: Vec<&str> = untitled.tree.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, vec!["", "", "", "Colophon"]);
        let resolved = untitled.resolved_titles();
        let display_titles: Vec<&str> = untitled
            .tree
            .iter()
            .map(|n| resolved[&n.id].as_str())
            .collect();
        assert_eq!(
            display_titles,
            vec!["Chapter 1", "Chapter 2", "Chapter 3", "Colophon"]
        );
        assert_eq!(
            untitled
                .structure_decision
                .as_ref()
                .map(|d| d.untitled_chapters),
            Some(3)
        );
        assert!(
            untitled.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(WarningDetail::ImportUntitledHeadings {
                    untitled_chapters: 3,
                    untitled_parts: 0,
                })
            )),
            "expected structured untitled headings warning: {:?}",
            untitled.structured_import_warnings
        );

        // Pure local empty-subheading drop: empty `##` inside `# Chapter` is dropped and counted
        // instead of creating phantom nested chapters.
        let empty_sub_md = "# Chapter One\n\n## \n\nBody of chapter one.\n\n# Chapter Two\n\n## \n\nBody of chapter two.\n";
        let empty_sub_work = import_md(Some("sub.md"), empty_sub_md).expect("import empty sub");
        assert_eq!(
            empty_sub_work
                .tree
                .iter()
                .map(|n| n.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Chapter One", "Chapter Two"]
        );
        assert_eq!(empty_sub_work.tree[0].blocks.len(), 1);
        assert_eq!(
            empty_sub_work
                .structure_decision
                .as_ref()
                .map(|d| d.dropped_empty_subheadings),
            Some(2)
        );

        // Mixed titled + untitled chapter-level headings (`# Prologue` + `# `) never collapse.
        let mixed_untitled_md = "# Prologue\n\nP.\n\n# \n\nA.\n\n# \n\nB.\n";
        let mixed_work = import_md(Some("mixed.md"), mixed_untitled_md).expect("import mixed");
        assert_eq!(
            mixed_work
                .tree
                .iter()
                .map(|n| n.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Prologue", "", ""]
        );
        assert_eq!(
            mixed_work
                .structure_decision
                .as_ref()
                .map(|d| d.untitled_chapters),
            Some(2)
        );
        // The Prologue is front matter, so the untitled chapters after it number from 1.
        assert_eq!(
            mixed_work.tree.iter().map(|n| n.kind).collect::<Vec<_>>(),
            [NodeKind::FrontMatter, NodeKind::Chapter, NodeKind::Chapter]
        );
        let labels = mixed_work.resolved_titles();
        assert_eq!(
            mixed_work
                .tree
                .iter()
                .map(|n| labels[&n.id].as_str())
                .collect::<Vec<_>>(),
            ["Prologue", "Chapter 1", "Chapter 2"]
        );

        // A stray empty `#` before intro in an H2-chaptered book must preserve front matter
        // plus all 3 H2 chapters instead of collapsing into one `"Chapter 1"`.
        let stray_before_h2 = concat!(
            "#\n\n",
            "Brief front matter intro.\n\n",
            "## Chapter One\n\nBody one.\n\n",
            "## Chapter Two\n\nBody two.\n\n",
            "## Chapter Three\n\nBody three.\n",
        );
        let h2_work = import_md(Some("h2book.md"), stray_before_h2).expect("import stray h2");
        assert_eq!(h2_work.tree.len(), 4, "{:?}", h2_work.tree);
        assert_eq!(h2_work.tree[0].kind, NodeKind::FrontMatter);
        assert_eq!(
            h2_work
                .tree
                .iter()
                .skip(1)
                .map(|n| n.title.as_str())
                .collect::<Vec<_>>(),
            vec!["Chapter One", "Chapter Two", "Chapter Three"]
        );

        // Ordered list starting at 3 preserves start: Some(3) across Typst, Markdown,
        // EPUB, and DOCX exports.
        let list_md = "# Steps\n\n3. Step three\n4. Step four\n";
        let list_work = import_md(Some("steps.md"), list_md).expect("import ordered list");
        assert!(matches!(
            list_work.tree[0].blocks[0],
            Block::List {
                ordered: true,
                start: Some(3),
                list_style: None,
                ..
            }
        ));
        assert_eq!(
            list_work.tree[0].blocks[0].plain_text(),
            "3. Step three\n4. Step four"
        );
        let mut proj = Project::from_work(list_work);
        let render_typst = |p: &Project| {
            let w = p.work().unwrap();
            let nodes: Vec<&_> = w.reading_order_nodes();
            generate_typst_source(w, &p.volumes[0], &nodes, &HashMap::new(), &BTreeMap::new())
        };
        let typst_src = render_typst(&proj);
        assert!(
            typst_src.contains("#enum(start: 3,"),
            "Typst markup must emit #enum(start: 3, ...): {typst_src}"
        );
        let md_out = export_markdown(
            &proj,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export md");
        let md_str = String::from_utf8(md_out.bytes).unwrap();
        assert!(md_str.contains("3. Step three"), "{md_str}");
        assert!(md_str.contains("4. Step four"), "{md_str}");

        // Also test LowerAlpha list_style through Typst, EPUB, and DOCX exports.
        if let Some(work) = proj.work_mut() {
            work.tree[0].blocks.push(Block::ordered_list(
                vec![
                    vec![Inline::Text("Option alpha".into())],
                    vec![Inline::Text("Option beta".into())],
                ],
                Some(1),
                Some(OrderedListStyle::LowerAlpha),
            ));
        }
        let typst_alpha = render_typst(&proj);
        assert!(
            typst_alpha.contains("#enum(numbering: \"a.\","),
            "Typst markup must emit #enum(numbering: \"a.\", ...): {typst_alpha}"
        );
        let epub_out = export_epub(
            &proj,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export epub");
        let mut epub_zip = zip::ZipArchive::new(std::io::Cursor::new(&epub_out.bytes)).unwrap();
        let mut epub_xhtml = String::new();
        for idx in 0..epub_zip.len() {
            let mut f = epub_zip.by_index(idx).unwrap();
            let name = f.name().unwrap().into_owned();
            if name.ends_with(".xhtml") && !name.contains("nav") {
                std::io::Read::read_to_string(&mut f, &mut epub_xhtml).unwrap();
            }
        }
        assert!(epub_xhtml.contains("<ol start=\"3\">"), "{epub_xhtml}");
        assert!(epub_xhtml.contains("<ol type=\"a\">"), "{epub_xhtml}");

        let docx_out = export_docx(
            &proj,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export docx");
        let mut docx_zip = zip::ZipArchive::new(std::io::Cursor::new(&docx_out.bytes)).unwrap();
        let mut num_xml = String::new();
        std::io::Read::read_to_string(
            &mut docx_zip.by_name("word/numbering.xml").unwrap(),
            &mut num_xml,
        )
        .unwrap();
        assert!(
            num_xml.contains("<w:startOverride w:val=\"3\"/>"),
            "{num_xml}"
        );
        assert!(
            num_xml.contains("<w:numFmt w:val=\"lowerLetter\"/>"),
            "{num_xml}"
        );

        // Inline and multi-line HTML comments are stripped while preserving quire:kind,
        // fenced code, inline code spans, and backslash escapes.
        let comments_md = concat!(
            "# Appendix\n",
            "<!-- quire:kind=back_matter -->\n\n",
            "She opened <!-- INLINE_HIDDEN --> the door. The room was empty.\n\n",
            "<!--\nMULTILINE_HIDDEN_1\nMULTILINE_HIDDEN_2\n-->\n\n",
            "<!-- LEFT_HIDDEN --> Kept middle. <!-- RIGHT_HIDDEN -->\n\n",
            "Literal code `<!-- IN_CODE -->` and escaped \\<!-- ESCAPED_OK -->.\n\n",
            "```\n<!-- IN_FENCE -->\n```\n",
        );
        let cw = import_md(Some("c.md"), comments_md).expect("import comments");
        assert_eq!(cw.tree[0].kind, NodeKind::BackMatter);
        let joined: String = cw.tree[0]
            .blocks
            .iter()
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!joined.contains("INLINE_HIDDEN"), "{joined}");
        assert!(!joined.contains("MULTILINE_HIDDEN"), "{joined}");
        assert!(!joined.contains("LEFT_HIDDEN"), "{joined}");
        assert!(!joined.contains("RIGHT_HIDDEN"), "{joined}");
        assert!(
            joined.contains("She opened the door. The room was empty."),
            "{joined}"
        );
        assert!(joined.contains("Kept middle."), "{joined}");
        assert!(joined.contains("<!-- IN_CODE -->"), "{joined}");
        assert!(joined.contains("<!-- ESCAPED_OK -->"), "{joined}");
        assert!(joined.contains("<!-- IN_FENCE -->"), "{joined}");
    }

    #[test]
    fn frontmatter_flat_hint_splits_h2_only_file_and_pandoc_attr_edges() {
        let h2_flat = concat!(
            "---\n",
            "title: Flat H2 Book\n",
            "quire_structure: flat\n",
            "---\n\n",
            "## First Chapter {-}\n\nAlpha body.\n\n",
            "## Value {.5}\n\nBeta body.\n\n",
            "## Notes {#sec-notes .unnumbered data-kind=\"end\"}\n\nGamma body.\n",
        );
        let work = import_md(Some("flat.md"), h2_flat).expect("import flat h2 markdown");
        assert_eq!(work.tree.len(), 3);
        assert_eq!(work.tree[0].title, "First Chapter");
        assert_eq!(work.tree[1].title, "Value {.5}");
        assert_eq!(work.tree[2].title, "Notes");
        assert!(
            !work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(crate::warning_classify::WarningDetail::ImportNoHeadingsSingleChapter { .. })
            )),
            "quire_structure: flat on H2-only file must not emit no-headings warning: {:?}",
            work.structured_import_warnings
        );
    }

    #[test]
    fn markdown_warns_on_unsupported_inline_html_and_pandoc_markup_outside_allowlist() {
        let md = concat!(
            "# Chapter One\n\n",
            "Allowed <em>italic</em>, <strong>bold</strong>, and <sup>2</sup> stay silent.\n\n",
            "Unsupported <span class=\"sc\">text</span>, <div>block</div>, <small>note</small>, ",
            "and <figure>caption</figure> warn.\n\n",
            "Pandoc [Small Caps]{.smallcaps} also warns.\n\n",
            "::: {.callout}\n",
            "Inside fenced div.\n",
            ":::\n\n",
            "Code `<span>ignored</span>` and `{.smallcaps}` stay silent.\n\n",
            "```\n<div>also ignored</div>\n:::\n```\n",
        );
        let work = import_md(Some("markup.md"), md).expect("import markdown");
        let warning = work
            .import_warnings
            .iter()
            .find(|w| w.contains("unsupported inline HTML or Pandoc markup"))
            .expect("expected warning for unsupported inline HTML / Pandoc markup");
        for expected in [
            "<span>",
            "<div>",
            "<small>",
            "<figure>",
            "{.smallcaps}",
            ":::",
        ] {
            assert!(
                warning.contains(expected),
                "warning should mention {expected}: {warning}"
            );
        }

        // Clean Markdown with only allowlisted inline HTML, math `<`, and code spans must NOT warn.
        let clean = concat!(
            "# Clean Chapter\n\n",
            "Where a < b and <em>emphasis</em> or <sub>2</sub> and `<span>code</span>` appear.\n\n",
            "## Heading With Stripped Attr {#sec-1 .unnumbered}\n\n",
            "Plain prose with {ordinary braces}.\n",
        );
        let clean_work = import_md(Some("clean.md"), clean).expect("import clean markdown");
        assert!(
            !clean_work
                .import_warnings
                .iter()
                .any(|w| w.contains("unsupported inline HTML or Pandoc markup")),
            "clean markdown must not emit unsupported markup warning: {:?}",
            clean_work.import_warnings
        );
    }
}

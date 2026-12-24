use crate::importer::outline::{
    OutlineItem, OutlineMeta, build_outline_tree, emit_structure_decision_warnings,
};
use crate::importer::postprocess::{collapse_inline_ws, collapse_ws, is_text_scene_break};
use crate::importer::zip_io::{
    decode_text_bytes, has_zip_magic, is_decodable_text_bytes, sanitized_filename_stem,
};
use crate::importer::{ImportContext, ImportError, Importer};
use crate::model::{Block, Inline, SourceFormat, Work, WorkMetadata};
use crate::pdf::is_pdf_bytes;
use crate::policy::{MAX_TITLE_CHARS, truncate_title};
use crate::warning_classify::{StructuredWarning, WarningDetail};

/// Deterministic, language-agnostic plain text importer (`.txt`).
///
/// Follows the Zero Invisible Magic invariant: unwraps hard-wrapped paragraphs separated by blank
/// lines, recognizes typographic scene breaks, and splits chapters ONLY on explicit standalone
/// `# Title` lines (never silent English word regexes). When no `# ` headings exist, imports
/// cleanly as a single chapter with an actionable `ImportNoHeadingsSingleChapter` notice.
pub struct PlainTextImporter;

impl Importer for PlainTextImporter {
    fn format_id(&self) -> &'static str {
        "txt"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["txt"]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        filename.to_ascii_lowercase().ends_with(".txt")
            && !has_zip_magic(head)
            && !is_pdf_bytes(head)
            && is_decodable_text_bytes(head)
    }

    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        let text = decode_text_bytes(bytes)?;
        let fallback_title =
            sanitized_filename_stem(ctx.filename).unwrap_or_else(|| "Untitled".to_string());

        let mut items: Vec<OutlineItem> = Vec::new();
        let mut para_lines: Vec<&str> = Vec::new();

        let flush_para = |para_lines: &mut Vec<&str>,
                          items: &mut Vec<OutlineItem>,
                          ctx: &mut ImportContext<'_>|
         -> Result<(), ImportError> {
            if para_lines.is_empty() {
                return Ok(());
            }

            let joined = para_lines
                .iter()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            para_lines.clear();
            let cleaned = collapse_inline_ws(&joined);
            let trimmed = cleaned.trim();
            if trimmed.is_empty() {
                return Ok(());
            }

            ctx.content_budget.add_blocks(1)?;
            let block = if is_text_scene_break(trimmed) {
                Block::SceneBreak
            } else {
                ctx.content_budget.add_inlines(1)?;
                ctx.content_budget.add_text_words(trimmed)?;
                Block::paragraph(vec![Inline::Text(trimmed.to_string())])
            };
            items.push(OutlineItem::Block {
                block,
                align_explicit: false,
            });
            Ok(())
        };

        for line in text.split('\n') {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed == "#" {
                flush_para(&mut para_lines, &mut items, ctx)?;
            } else if let Some(raw_title) = parse_plaintext_hash_heading(trimmed) {
                // Flush any pending paragraph immediately so `# Title\nFirst paragraph...`
                // splits cleanly without requiring blank lines around explicit `# ` markers.
                flush_para(&mut para_lines, &mut items, ctx)?;
                let title = if let Some((truncated, orig_len)) = truncate_title(&raw_title) {
                    ctx.warnings
                        .push_structured_summary(StructuredWarning::from(
                            WarningDetail::EpubTitleTruncated {
                                original_len: orig_len,
                                max_len: MAX_TITLE_CHARS,
                            },
                        ));
                    truncated
                } else {
                    raw_title
                };
                ctx.content_budget.add_text_words(&title)?;
                items.push(OutlineItem::Heading {
                    level: 1,
                    inlines: vec![Inline::Text(title.clone())],
                    title,
                    align: None,
                    explicit_kind: None,
                    footnotes: Vec::new(),
                });
            } else {
                para_lines.push(line);
            }
        }
        flush_para(&mut para_lines, &mut items, ctx)?;

        if items.is_empty() {
            return Err(ImportError::NoContent(
                "plain text file contains no readable text".into(),
            ));
        }

        let built = build_outline_tree(
            items,
            OutlineMeta {
                source_format: SourceFormat::PlainText,
                explicit_title: None,
                fallback_title: &fallback_title,
                format_policy_hint: None,
            },
            ctx.structure_policy,
            ctx.content_budget,
        )?;
        emit_structure_decision_warnings(
            SourceFormat::PlainText,
            &built.decision,
            built.no_headings,
            ctx.warnings,
        );

        let work = Work {
            metadata: WorkMetadata {
                title: fallback_title,
                authors: Vec::new(),
                language: None,
                identifier: None,
            },
            tree: built.tree,
            assets: Default::default(),
            source_format: Some(SourceFormat::PlainText),
            structure_decision: Some(Box::new(built.decision)),
            ..Work::default()
        };
        Ok(work)
    }
}

/// Parses an explicit standalone `# Title` line (never a typographic scene break like `# # #`).
/// Uses zero heuristic regexes; callers bound overly long titles with [`truncate_title`].
fn parse_plaintext_hash_heading(raw_line: &str) -> Option<String> {
    if is_text_scene_break(raw_line) {
        return None;
    }
    let after_hash = raw_line
        .strip_prefix("# ")
        .or_else(|| raw_line.strip_prefix("#\t"))?;
    let title = collapse_ws(after_hash);
    if title.is_empty() {
        return None;
    }
    Some(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::StructurePolicy;
    use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
    use crate::importer::zip_io::ZipBudget;
    use crate::model::NodeKind;
    use crate::warning_classify::{ImportSplitRule, WarningDetail};

    fn import_txt(filename: Option<&str>, bytes: &[u8]) -> Result<Work, ImportError> {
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
        let mut work = PlainTextImporter.import_with_context(bytes, &mut ctx)?;
        work.attach_import_warnings(warnings);
        Ok(work)
    }

    #[test]
    fn plaintext_unwraps_hard_wrapped_paragraphs_and_scene_breaks_without_false_splits() {
        let input = concat!(
            "Part of me wanted to leave early,\n",
            "before the rain arrived in earnest.\n\n",
            "Chapter notes.\n\n",
            "* * *\n\n",
            "Book lovers gathered around the press.\n"
        );
        let work = import_txt(Some("Letters from the Press.txt"), input.as_bytes()).unwrap();
        assert_eq!(work.source_format, Some(SourceFormat::PlainText));
        assert_eq!(work.metadata.title, "Letters from the Press");
        assert_eq!(
            work.tree.len(),
            1,
            "zero `# ` headings must NOT guess chapters from 'Part of me' or 'Chapter notes.'"
        );
        assert_eq!(work.tree[0].kind, NodeKind::Chapter);
        assert_eq!(work.tree[0].blocks.len(), 4);
        assert_eq!(
            work.tree[0].blocks[0].plain_text(),
            "Part of me wanted to leave early, before the rain arrived in earnest."
        );
        assert_eq!(work.tree[0].blocks[1].plain_text(), "Chapter notes.");
        assert_eq!(work.tree[0].blocks[2], Block::SceneBreak);
        assert_eq!(
            work.tree[0].blocks[3].plain_text(),
            "Book lovers gathered around the press."
        );
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportNoHeadingsSingleChapter {
                format: SourceFormat::PlainText
            })
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::PlainText,
                split_rule: ImportSplitRule::SingleChapter,
                part_count: 0,
                chapter_count: 1,
            })
        )));
    }

    #[test]
    fn plaintext_splits_explicit_hash_headings_and_handles_utf16_bom() {
        let content = "A short note.\r\n\r\n# Chapter One\r\n\r\nFirst line\r\nsecond line.\r\n\r\n# # #\r\n\r\nAfter break.\r\n\r\n# Chapter Two\r\n\r\nClosing paragraph.";
        let mut utf16_le = vec![0xFF, 0xFE];
        for u in content.encode_utf16() {
            utf16_le.extend_from_slice(&u.to_le_bytes());
        }
        let work = import_txt(Some("chronicle.txt"), &utf16_le).unwrap();
        assert_eq!(work.tree.len(), 3);
        assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
        assert_eq!(work.tree[1].title, "Chapter One");
        assert_eq!(work.tree[1].blocks.len(), 3);
        assert_eq!(
            work.tree[1].blocks[0].plain_text(),
            "First line second line."
        );
        assert_eq!(work.tree[1].blocks[1], Block::SceneBreak);
        assert_eq!(work.tree[1].blocks[2].plain_text(), "After break.");
        assert_eq!(work.tree[2].title, "Chapter Two");
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::PlainText,
                split_rule: ImportSplitRule::PlainTextHashHeadings,
                part_count: 0,
                chapter_count: 3,
            })
        )));
        assert!(!work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportNoHeadingsSingleChapter { .. })
        )));
    }

    #[test]
    fn plaintext_splits_adjacent_hash_headings_without_surrounding_blank_lines() {
        let input = concat!(
            "Opening epigraph.\n",
            "# Chapter One\n",
            "First paragraph immediately after heading.\n",
            "Wrapped continuation line.\n",
            "# Chapter Two\n",
            "Second chapter body.\n",
            "## Not a heading\n",
        );
        let work = import_txt(Some("tight.txt"), input.as_bytes()).unwrap();
        assert_eq!(work.tree.len(), 3);
        assert_eq!(work.tree[0].kind, NodeKind::FrontMatter);
        assert_eq!(work.tree[0].blocks[0].plain_text(), "Opening epigraph.");
        assert_eq!(work.tree[1].title, "Chapter One");
        assert_eq!(work.tree[1].blocks.len(), 1);
        assert_eq!(
            work.tree[1].blocks[0].plain_text(),
            "First paragraph immediately after heading. Wrapped continuation line."
        );
        assert_eq!(work.tree[2].title, "Chapter Two");
        assert_eq!(work.tree[2].blocks.len(), 1);
        assert_eq!(
            work.tree[2].blocks[0].plain_text(),
            "Second chapter body. ## Not a heading"
        );
    }

    #[test]
    fn plaintext_long_hash_headings_split_and_truncate_at_policy_limit() {
        let mid_title = "Chapter ".to_string() + &"a".repeat(160);
        let over_title = "Long ".to_string() + &"b".repeat(MAX_TITLE_CHARS + 30);
        let input = format!("# {mid_title}\n\nFirst body.\n\n# {over_title}\n\nSecond body.\n");
        let work = import_txt(Some("long-headings.txt"), input.as_bytes()).unwrap();
        assert_eq!(work.tree.len(), 2);
        assert_eq!(work.tree[0].title, mid_title);
        assert_eq!(work.tree[0].blocks[0].plain_text(), "First body.");
        assert_eq!(work.tree[1].title.chars().count(), MAX_TITLE_CHARS);
        assert!(work.tree[1].title.ends_with('…'));
        assert_eq!(work.tree[1].blocks[0].plain_text(), "Second body.");
        assert!(
            work.structured_import_warnings.iter().any(|w| matches!(
                w.detail,
                Some(WarningDetail::EpubTitleTruncated {
                    max_len,
                    ..
                }) if max_len == MAX_TITLE_CHARS
            )),
            "headings exceeding MAX_TITLE_CHARS must emit title-truncated notice: {:?}",
            work.structured_import_warnings
        );
    }

    #[test]
    fn plaintext_lone_hash_lines_never_render_as_literal_prose() {
        let input = "Opening paragraph.\n#\nSecond paragraph.\n\n  #   \n\nThird paragraph.\n";
        let work = import_txt(Some("lone-hash.txt"), input.as_bytes()).unwrap();
        assert_eq!(work.tree.len(), 1);
        let texts: Vec<String> = work.tree[0].blocks.iter().map(Block::plain_text).collect();
        assert_eq!(
            texts,
            vec![
                "Opening paragraph.",
                "Second paragraph.",
                "Third paragraph."
            ]
        );

        let only_hash = import_txt(Some("only-hash.txt"), b"#\n  #  \n");
        assert!(matches!(only_hash, Err(ImportError::NoContent(_))));
    }
}

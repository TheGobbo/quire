use crate::importer::postprocess::{
    classify_node, collapse_inline_ws, collapse_ws, is_text_scene_break,
};
use crate::importer::zip_io::{
    decode_text_bytes, has_zip_magic, is_decodable_text_bytes, sanitized_filename_stem,
};
use crate::importer::{ImportContext, ImportError, Importer};
use crate::model::{
    Block, Inline, LiteraryNode, NodeId, NodeKind, SourceFormat, Work, WorkMetadata,
};
use crate::pdf::is_pdf_bytes;
use crate::warning_classify::{ImportSplitRule, StructuredWarning};

const MAX_HEADING_CHARS: usize = 120;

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

        enum RawItem {
            Heading(String),
            Block(Block),
        }

        let mut items: Vec<RawItem> = Vec::new();
        let mut para_lines: Vec<&str> = Vec::new();
        let mut heading_count = 0usize;

        let flush_para = |para_lines: &mut Vec<&str>,
                          items: &mut Vec<RawItem>,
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
            if is_text_scene_break(trimmed) {
                items.push(RawItem::Block(Block::SceneBreak));
            } else {
                ctx.content_budget.add_inlines(1)?;
                ctx.content_budget.add_text_words(trimmed)?;
                items.push(RawItem::Block(Block::paragraph(vec![Inline::Text(
                    trimmed.to_string(),
                )])));
            }
            Ok(())
        };

        for line in text.split('\n') {
            if line.trim().is_empty() {
                flush_para(&mut para_lines, &mut items, ctx)?;
            } else if let Some(title) = parse_plaintext_hash_heading(line) {
                // Flush any pending paragraph immediately so `# Title\nFirst paragraph...`
                // splits cleanly without requiring blank lines around explicit `# ` markers.
                flush_para(&mut para_lines, &mut items, ctx)?;
                ctx.content_budget.add_text_words(&title)?;
                heading_count += 1;
                items.push(RawItem::Heading(title));
            } else {
                para_lines.push(line);
            }
        }
        flush_para(&mut para_lines, &mut items, ctx)?;

        if items.is_empty() {
            return Err(ImportError::InvalidStructure(
                "plain text file contains no readable text".into(),
            ));
        }

        let mut tree: Vec<LiteraryNode> = Vec::new();
        let mut next_id = 1u32;

        if heading_count == 0 {
            let blocks: Vec<Block> = items
                .into_iter()
                .filter_map(|it| match it {
                    RawItem::Block(b) => Some(b),
                    RawItem::Heading(_) => None,
                })
                .collect();
            ctx.content_budget.add_nodes(1)?;
            tree.push(LiteraryNode {
                id: NodeId(next_id),
                kind: NodeKind::Chapter,
                title: fallback_title.clone(),
                blocks,
                children: Vec::new(),
            });
            ctx.warnings
                .push_structured_summary(StructuredWarning::import_structure_summary(
                    SourceFormat::PlainText,
                    ImportSplitRule::SingleChapter,
                    0,
                    1,
                ));
            ctx.warnings.push_structured_summary(
                StructuredWarning::import_no_headings_single_chapter(SourceFormat::PlainText),
            );
        } else {
            let mut cur_title: Option<String> = None;
            let mut cur_blocks: Vec<Block> = Vec::new();

            for item in items {
                match item {
                    RawItem::Heading(title) => {
                        if let Some(prev_title) = cur_title.take() {
                            ctx.content_budget.add_nodes(1)?;
                            let kind = classify_node("", &prev_title, tree.is_empty());
                            tree.push(LiteraryNode {
                                id: NodeId(next_id),
                                kind,
                                title: prev_title,
                                blocks: std::mem::take(&mut cur_blocks),
                                children: Vec::new(),
                            });
                            next_id += 1;
                        } else if !cur_blocks.is_empty() {
                            // Preamble before the first `# ` heading.
                            let preamble_words: usize =
                                cur_blocks.iter().map(Block::word_count).sum();
                            let preamble_kind = if cur_blocks.len() <= 4 && preamble_words <= 120 {
                                NodeKind::FrontMatter
                            } else {
                                classify_node("", &fallback_title, true)
                            };
                            ctx.content_budget.add_nodes(1)?;
                            tree.push(LiteraryNode {
                                id: NodeId(next_id),
                                kind: preamble_kind,
                                title: fallback_title.clone(),
                                blocks: std::mem::take(&mut cur_blocks),
                                children: Vec::new(),
                            });
                            next_id += 1;
                        }
                        cur_title = Some(title);
                    }
                    RawItem::Block(block) => {
                        cur_blocks.push(block);
                    }
                }
            }
            if let Some(last_title) = cur_title {
                ctx.content_budget.add_nodes(1)?;
                let kind = classify_node("", &last_title, tree.is_empty());
                tree.push(LiteraryNode {
                    id: NodeId(next_id),
                    kind,
                    title: last_title,
                    blocks: cur_blocks,
                    children: Vec::new(),
                });
            }

            let section_count = tree.len();
            ctx.warnings
                .push_structured_summary(StructuredWarning::import_structure_summary(
                    SourceFormat::PlainText,
                    ImportSplitRule::PlainTextHashHeadings,
                    0,
                    section_count,
                ));
        }

        let work = Work {
            metadata: WorkMetadata {
                title: fallback_title,
                authors: Vec::new(),
                language: None,
                identifier: None,
            },
            tree,
            assets: Default::default(),
            source_format: Some(SourceFormat::PlainText),
            ..Work::default()
        };
        Ok(work)
    }
}

/// Parses an explicit standalone `# Title` line (never a typographic scene break like `# # #`,
/// and bounded to `MAX_HEADING_CHARS`). Uses zero heuristic regexes.
fn parse_plaintext_hash_heading(line: &str) -> Option<String> {
    let raw_line = line.trim();
    if is_text_scene_break(raw_line) {
        return None;
    }
    let after_hash = raw_line.strip_prefix("# ")?;
    let title = collapse_ws(after_hash);
    if title.is_empty() || title.chars().count() > MAX_HEADING_CHARS {
        return None;
    }
    Some(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
    use crate::importer::zip_io::ZipBudget;
    use crate::warning_classify::WarningDetail;

    fn import_txt(filename: Option<&str>, bytes: &[u8]) -> Result<Work, ImportError> {
        let mut content_budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename,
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
}

pub mod replace;
pub mod smarten;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::model::is_auto_excluded_boilerplate;
use crate::model::{
    AssetId, Block, Caption, ImageSpec, Inline, NodeId, NodeKind, Work, image_source_caption,
    is_cover_title,
};

pub use replace::{
    DiffSegment, MAX_SAMPLE_LIMIT, NodeMatchCount, ReplaceOptions, ReplaceReport, SampleWindow,
    TypographyDiffSample, replace_text,
};
pub use smarten::{
    NodeTypographyCount, SmartRule, SmartTypographyOptions, TypographyCleanReport,
    apply_smart_typography, smarten_text, smarten_text_for_lang,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EditBlockResult {
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ReadableBlock {
    pub index: usize,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub asset_id: Option<AssetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub alt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterView {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub title: String,
    pub word_count: usize,
    pub total_blocks: usize,
    pub blocks: Vec<ReadableBlock>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct BoilerplateCandidate {
    pub node_id: NodeId,
    pub title: String,
    pub kind: NodeKind,
    pub word_count: usize,
    pub reason: String,
}

/// Returns a numbered slice of blocks in a node, with `image_overrides` applied to image captions.
pub fn read_chapter(
    work: &Work,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    node_id: NodeId,
    offset: usize,
    limit: usize,
) -> Option<ChapterView> {
    let node = work.find_node(node_id)?;
    let end = offset.saturating_add(limit).min(node.blocks.len());
    let slice = if offset >= node.blocks.len() {
        &[][..]
    } else {
        &node.blocks[offset..end]
    };

    let blocks = slice
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let index = offset + i;
            let (asset_id, caption, alt) = match b {
                Block::Image { asset_id, alt, .. } => {
                    let spec = image_overrides.get(asset_id).cloned().unwrap_or_default();
                    let caption = spec
                        .resolve_caption(image_source_caption(&node.blocks, index))
                        .and_then(|c| match c {
                            Caption::Text(text) => Some(text.trim().to_string()),
                            Caption::Paired(_) => None,
                        });
                    (
                        Some(asset_id.clone()),
                        caption,
                        (!alt.is_empty()).then(|| alt.clone()),
                    )
                }
                _ => (None, None, None),
            };
            ReadableBlock {
                index,
                kind: match b {
                    Block::Paragraph(_) => "paragraph",
                    Block::Heading { .. } => "heading",
                    Block::SceneBreak => "scene_break",
                    Block::BlockQuote(_) => "blockquote",
                    Block::List { ordered: true, .. } => "ordered_list",
                    Block::List { ordered: false, .. } => "unordered_list",
                    Block::Table { .. } => "table",
                    Block::Image { .. } => "image",
                }
                .to_string(),
                text: b.plain_text(),
                asset_id,
                caption,
                alt,
            }
        })
        .collect();

    Some(ChapterView {
        node_id: node.id,
        kind: node.kind,
        title: node.title.clone(),
        word_count: node.word_count(),
        total_blocks: node.blocks.len(),
        blocks,
    })
}

/// Updates the text of a single block (paragraph, heading, or image caption) cleanly.
/// Returns `changed: false` on a no-op edit without destroying inline ruby/styling, and
/// splices only the changed character span so untouched `Inline::Ruby`, `Emphasis`, `Strong`,
/// `Superscript`, `Subscript`, and `Footnote` nodes survive targeted typo fixes.
pub fn edit_block_text(
    work: &mut Work,
    node_id: NodeId,
    block_index: usize,
    new_text: String,
) -> Result<EditBlockResult, String> {
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if node.blocks.is_empty() && !node.children.is_empty() {
        return Err(format!(
            "node {} is a container with no direct text blocks; target a child chapter node instead",
            node_id.0
        ));
    }
    let block = node
        .blocks
        .get_mut(block_index)
        .ok_or_else(|| format!("block index {block_index} out of bounds"))?;

    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            content: inlines, ..
        } => {
            let old_plain = plain_text_of_inlines(inlines);
            if new_text == old_plain {
                return Ok(EditBlockResult {
                    changed: false,
                    warnings: Vec::new(),
                });
            }
            let warnings = splice_inlines_preserving_structure(inlines, &old_plain, &new_text);
            Ok(EditBlockResult {
                changed: true,
                warnings,
            })
        }
        Block::Image { caption, .. } => {
            let next = if new_text.trim().is_empty() {
                None
            } else {
                Some(new_text)
            };
            if *caption == next {
                return Ok(EditBlockResult {
                    changed: false,
                    warnings: Vec::new(),
                });
            }
            *caption = next;
            Ok(EditBlockResult {
                changed: true,
                warnings: Vec::new(),
            })
        }
        _ => Err(
            "cannot set plain text on a scene_break, list, table, or nested blockquote directly"
                .into(),
        ),
    }
}

fn plain_text_of_inlines(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for i in inlines {
        i.plain_text(&mut s);
    }
    s
}

fn inline_plain_char_len(inline: &Inline) -> usize {
    let mut s = String::new();
    inline.plain_text(&mut s);
    s.chars().count()
}

/// Applies the minimal single-span character diff between `old_plain` and `new_text` directly
/// inside `inlines`, keeping every untouched `Inline::Ruby`, `Emphasis`, `Strong`, `Footnote`,
/// `Superscript`, `Subscript`, and `LineBreak` node completely intact.
fn splice_inlines_preserving_structure(
    inlines: &mut Vec<Inline>,
    old_plain: &str,
    new_text: &str,
) -> Vec<String> {
    let old_chars: Vec<char> = old_plain.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();

    let mut prefix = 0usize;
    while prefix < old_chars.len()
        && prefix < new_chars.len()
        && old_chars[prefix] == new_chars[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix + prefix < old_chars.len()
        && suffix + prefix < new_chars.len()
        && old_chars[old_chars.len() - 1 - suffix] == new_chars[new_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_start = prefix;
    let old_end = old_chars.len() - suffix;
    let replacement: String = new_chars[prefix..new_chars.len() - suffix].iter().collect();

    struct SpliceCtx<'a> {
        old_start: usize,
        old_end: usize,
        replacement: &'a str,
        inserted: bool,
        lost_ruby: usize,
        lost_footnotes: usize,
    }

    fn splice_str(s: &str, node_start: usize, ctx: &mut SpliceCtx<'_>) -> String {
        let chars: Vec<char> = s.chars().collect();
        let node_end = node_start + chars.len();
        let cut_start = ctx.old_start.clamp(node_start, node_end) - node_start;
        let cut_end = ctx.old_end.clamp(node_start, node_end) - node_start;
        let mut out = String::with_capacity(s.len() + ctx.replacement.len());
        out.extend(&chars[..cut_start]);
        if !ctx.inserted {
            out.push_str(ctx.replacement);
            ctx.inserted = true;
        }
        out.extend(&chars[cut_end..]);
        out
    }

    fn walk(nodes: Vec<Inline>, pos: &mut usize, ctx: &mut SpliceCtx<'_>) -> Vec<Inline> {
        let mut out = Vec::with_capacity(nodes.len() + 1);
        for node in nodes {
            // Handle pure insertion landing cleanly at a node boundary before a non-Text node
            // (so inserting adjacent to an Inline::Ruby or Inline::Footnote leaves it untouched).
            if ctx.old_start == ctx.old_end
                && !ctx.inserted
                && *pos == ctx.old_start
                && !matches!(node, Inline::Text(_))
            {
                if !ctx.replacement.is_empty() {
                    out.push(Inline::Text(ctx.replacement.to_string()));
                }
                ctx.inserted = true;
            }

            let len = inline_plain_char_len(&node);
            let node_start = *pos;
            let node_end = node_start + len;

            // Entirely before or entirely after the edited range (and not a pure insertion inside it).
            let untouched = if ctx.old_start == ctx.old_end {
                ctx.inserted || ctx.old_start < node_start || ctx.old_start > node_end
            } else {
                node_end <= ctx.old_start || node_start >= ctx.old_end
            };

            if untouched {
                out.push(node);
                *pos = node_end;
                continue;
            }

            // Pure insertion at the exact end of a non-Text node: keep the node untouched and
            // let the next boundary (or trailing flush) emit the inserted text.
            if ctx.old_start == ctx.old_end
                && ctx.old_start == node_end
                && !matches!(node, Inline::Text(_))
            {
                out.push(node);
                *pos = node_end;
                continue;
            }

            match node {
                Inline::Text(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Superscript(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Superscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Subscript(s) => {
                    let next = splice_str(&s, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Subscript(next));
                    }
                    *pos = node_end;
                }
                Inline::Emphasis(children) => {
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Emphasis(next));
                    }
                }
                Inline::Strong(children) => {
                    let next = walk(children, pos, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Strong(next));
                    }
                }
                Inline::Ruby { base, .. } => {
                    ctx.lost_ruby += 1;
                    let next = splice_str(&base, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::Footnote(children) => {
                    ctx.lost_footnotes += 1;
                    let mut fn_plain = String::new();
                    Inline::Footnote(children).plain_text(&mut fn_plain);
                    let next = splice_str(&fn_plain, node_start, ctx);
                    if !next.is_empty() {
                        out.push(Inline::Text(next));
                    }
                    *pos = node_end;
                }
                Inline::LineBreak => {
                    if !ctx.inserted {
                        if !ctx.replacement.is_empty() {
                            out.push(Inline::Text(ctx.replacement.to_string()));
                        }
                        ctx.inserted = true;
                    }
                    *pos = node_end;
                }
            }
        }
        out
    }

    let mut ctx = SpliceCtx {
        old_start,
        old_end,
        replacement: &replacement,
        inserted: false,
        lost_ruby: 0,
        lost_footnotes: 0,
    };
    let mut pos = 0usize;
    let orig = std::mem::take(inlines);
    let mut next = walk(orig, &mut pos, &mut ctx);
    let (inserted, lost_ruby, lost_footnotes) = (ctx.inserted, ctx.lost_ruby, ctx.lost_footnotes);
    if !inserted && !replacement.is_empty() {
        next.push(Inline::Text(replacement));
    }

    let mut warnings = Vec::new();
    if plain_text_of_inlines(&next) != new_text {
        *inlines = vec![Inline::Text(new_text.to_string())];
        warnings.push(
            "block structure could not be partially spliced; replaced block with plain text".into(),
        );
    } else {
        *inlines = next;
        if lost_ruby > 0 {
            warnings.push(format!(
                "edited span overlapped {} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved",
                lost_ruby
            ));
        }
        if lost_footnotes > 0 {
            warnings.push(format!(
                "edited span overlapped {} inline footnote(s) which were flattened to plain text",
                lost_footnotes
            ));
        }
    }
    warnings
}

/// Deletes a specific block (e.g. an inline scraper ad or Gutenberg header line).
pub fn delete_block(work: &mut Work, node_id: NodeId, block_index: usize) -> Result<(), String> {
    delete_blocks(work, node_id, &[block_index])?;
    Ok(())
}

/// Deletes multiple blocks in a node atomically (validates every index before mutating).
pub fn delete_blocks(
    work: &mut Work,
    node_id: NodeId,
    block_indices: &[usize],
) -> Result<usize, String> {
    if block_indices.is_empty() {
        return Err("block_indices must not be empty".into());
    }
    let node = work
        .find_node_mut(node_id)
        .ok_or_else(|| format!("node {} not found", node_id.0))?;
    if node.blocks.is_empty() && !node.children.is_empty() {
        return Err(format!(
            "node {} is a container with no direct text blocks; target a child chapter node instead",
            node_id.0
        ));
    }
    let len = node.blocks.len();
    let mut unique: Vec<usize> = Vec::with_capacity(block_indices.len());
    for &idx in block_indices {
        if idx >= len {
            return Err(format!(
                "block index {idx} out of bounds (total blocks: {len})"
            ));
        }
        if unique.contains(&idx) {
            return Err(format!("duplicate block index {idx} in block_indices"));
        }
        unique.push(idx);
    }
    unique.sort_unstable_by(|a, b| b.cmp(a));
    for idx in &unique {
        node.blocks.remove(*idx);
    }
    Ok(unique.len())
}

/// Inspects nodes and surfaces suspected boilerplate (Project Gutenberg legal text,
/// webnovel scraper colophons, generated HTML TOCs) without falsely flagging real story
/// chapters, Glossaries, Indexes, or illustrated plate pages.
pub fn detect_boilerplate(work: &Work) -> Vec<BoilerplateCandidate> {
    let mut out = Vec::new();
    for node in work.reading_order_nodes() {
        let title_low = node.title.trim().to_ascii_lowercase();
        let has_images = node.blocks.iter().any(|b| matches!(b, Block::Image { .. }));
        let sample: String = node
            .blocks
            .iter()
            .take(5)
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();

        let reason = if !has_images
            && (title_low.contains("gutenberg")
                || sample.contains("full project gutenberg")
                || sample.contains("project gutenberg license")
                || sample.contains("this ebook is for the use of anyone"))
        {
            Some("Project Gutenberg boilerplate / license")
        } else if node.kind == NodeKind::BackMatter
            && node.word_count() <= 3
            && (title_low.starts_with("image wrapper:") || title_low.contains("gutenberg"))
        {
            Some("Auxiliary lightbox image wrapper page (excluded from default volume)")
        } else if (title_low == "information" || title_low == "notes" || node.word_count() < 200)
            && (sample.contains("9kafe.com")
                || sample.contains("ebook from ")
                || sample.contains("previous index next"))
        {
            Some("E-book scraper colophon / notes")
        } else if matches!(
            title_low.as_str(),
            "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
        ) {
            Some(
                "Source HTML Table of Contents (Quire can generate a print TOC with exact page numbers)",
            )
        } else if node.kind == NodeKind::FrontMatter
            && node.word_count() < 15
            && !matches!(title_low.as_str(), "half title" | "title page")
            && (!has_images || is_cover_title(&title_low))
        {
            Some("Sparse front-matter wrapper (e.g. cover image wrapper)")
        } else if title_low.contains("transcriber")
            || (title_low == "notes"
                && node.word_count() < 120
                && (sample.contains("transcrib")
                    || sample.contains("gutenberg")
                    || sample.contains("ebook")
                    || sample.contains("http")))
        {
            Some("Transcriber or scraper notes")
        } else {
            None
        };

        if let Some(r) = reason {
            out.push(BoilerplateCandidate {
                node_id: node.id,
                title: node.title.clone(),
                kind: node.kind,
                word_count: node.word_count(),
                reason: r.to_string(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::replace::{
        find_match_char_ranges, replace_in_block, replace_in_string, sample_from_segments,
    };
    use super::smarten::{RuleMask, SmartPass};
    use super::*;
    use crate::model::LiteraryNode;

    fn exact() -> ReplaceOptions {
        ReplaceOptions {
            case_sensitive: true,
            include_titles: false,
            whole_word: false,
            samples: SampleWindow::default(),
        }
    }

    fn folded() -> ReplaceOptions {
        ReplaceOptions {
            case_sensitive: false,
            ..exact()
        }
    }

    #[test]
    fn smarten_fixes_quotes_measurements_elisions_and_is_idempotent() {
        assert_eq!(
            smarten_text("An Ordinary Person“s Daily Life -- \"hello\"..."),
            "An Ordinary Person’s Daily Life — “hello”…"
        );
        assert_eq!(
            smarten_text(r#"Cut 12" x 5' 6" board"#),
            "Cut 12″ x 5′ 6″ board"
        );
        assert_eq!(
            smarten_text("'90s rock 'n' roll, 'tis 'em"),
            "’90s rock ’n’ roll, ’tis ’em"
        );
        assert_eq!(smarten_text("''But wait''"), "“But wait”");
        assert_eq!(smarten_text("\"1999\""), "“1999”");
        assert_eq!(
            smarten_text("In \"1999\" we cut 12\" boards"),
            "In “1999” we cut 12″ boards"
        );
        assert_eq!(
            smarten_text("He is 5'11\" and ran 1'30\"."),
            "He is 5′11″ and ran 1′30″."
        );
        assert_eq!(
            smarten_text("key=\"val\" and ★\"star\""),
            "key=“val” and ★“star”"
        );
        assert_eq!(
            smarten_text("See https://example.com/a--b/it's...ok -- \"nice\"."),
            "See https://example.com/a--b/it's...ok — “nice”."
        );

        // Strict idempotency on tricky / already-malformed inputs
        for sample in [
            "The Mysterious\"Philosopher\"",
            "29:\"Jobs\"",
            "\"1999\"",
            "He is 5'11\" and ran 1'30\"",
            "key=\"val\" and ★\"star\"",
            "See https://example.com/a--b/it's...ok -- \"nice\".",
            "Cut 12\" x 5' 6\" board -- '90s 'tis ''hello''...",
            "An Ordinary Person“s Daily Life",
        ] {
            let once = smarten_text(sample);
            let twice = smarten_text(&once);
            assert_eq!(once, twice, "smarten_text not idempotent on: {sample}");
        }
    }

    #[test]
    fn replace_matches_across_emphasis_and_linebreak_boundaries() {
        let mut blk = Block::Paragraph(vec![
            Inline::Text("White Pigskin.—".into()),
            Inline::Emphasis(vec![Inline::Text("Basle".into())]),
            Inline::Text(", 1512.".into()),
        ]);
        assert_eq!(blk.plain_text(), "White Pigskin.—Basle, 1512.");
        let n = replace_in_block(&mut blk, "—Basle, 1512", "—BASLE, 1512", &exact());
        assert_eq!(n, 1);
        assert_eq!(blk.plain_text(), "White Pigskin.—BASLE, 1512.");

        // Double-space spanning Text(" ") + LineBreak must match just like read_chapter shows.
        let mut lb_blk = Block::Paragraph(vec![
            Inline::Text("SERIES ".into()),
            Inline::LineBreak,
            Inline::Text("OF BOOKS".into()),
        ]);
        assert_eq!(lb_blk.plain_text(), "SERIES  OF BOOKS");
        assert_eq!(replace_in_block(&mut lb_blk, "  ", " ", &exact()), 1);
        assert_eq!(lb_blk.plain_text(), "SERIES OF BOOKS");
    }

    #[test]
    fn case_insensitive_replace_never_panics_on_length_changing_unicode() {
        let mut tricky = "İİK hello HELLO".to_string();
        let _ = replace_in_string(&mut tricky, "i", "X", &folded());
        let replaced = replace_in_string(&mut tricky, "hello", "world", &folded());
        assert_eq!(replaced, 2);
        assert!(tricky.ends_with("world world"));
    }

    #[test]
    fn edit_block_preserves_ruby_on_noop_and_targeted_edits_and_warns_on_overlap() {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "一".into(),
                blocks: vec![Block::Paragraph(vec![
                    Inline::Ruby {
                        base: "吾輩".into(),
                        annotation: "わがはい".into(),
                    },
                    Inline::Text("は".into()),
                    Inline::Ruby {
                        base: "猫".into(),
                        annotation: "ねこ".into(),
                    },
                    Inline::Text("である。誤字あり。".into()),
                ])],
                children: Vec::new(),
            }],
            ..Default::default()
        };

        // 1. No-op edit returns changed = false and keeps every Inline::Ruby intact.
        let noop =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。誤字あり。".into()).unwrap();
        assert!(!noop.changed);
        assert!(noop.warnings.is_empty());
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines
                .iter()
                .filter(|i| matches!(i, Inline::Ruby { .. }))
                .count(),
            2
        );

        // 2. Fixing a typo outside the ruby spans preserves BOTH Inline::Ruby nodes!
        let typo =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は猫である。修正済み。".into()).unwrap();
        assert!(typo.changed);
        assert!(typo.warnings.is_empty());
        assert_eq!(
            work.tree[0].blocks[0].plain_text(),
            "吾輩は猫である。修正済み。"
        );
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines
                .iter()
                .filter(|i| matches!(i, Inline::Ruby { .. }))
                .count(),
            2,
            "untouched ruby annotations must survive typo edit: {inlines:?}"
        );

        // 3. Overwriting directly across ONE ruby span keeps the OTHER ruby and emits a clear warning.
        let overwrite =
            edit_block_text(&mut work, NodeId(1), 0, "吾輩は犬である。修正済み。".into()).unwrap();
        assert!(overwrite.changed);
        assert_eq!(overwrite.warnings.len(), 1);
        assert!(overwrite.warnings[0].contains("1 ruby/furigana"));
        assert_eq!(
            work.tree[0].blocks[0].plain_text(),
            "吾輩は犬である。修正済み。"
        );
        let Block::Paragraph(ref inlines) = work.tree[0].blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(inlines.iter().any(|i| matches!(
            i,
            Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
        )));
    }

    #[test]
    fn smarten_text_for_lang_handles_greek_polish_hebrew_japanese_twixt_and_dot_leaders() {
        // Greek / Arabic / French / Russian use guillemets.
        assert_eq!(
            smarten_text_for_lang("Είπε \"καλημέρα\" σήμερα.", Some("el")),
            "Είπε «καλημέρα» σήμερα."
        );
        assert_eq!(
            smarten_text_for_lang("قال \"مرحبا\" اليوم.", Some("ar")),
            "قال «مرحبا» اليوم."
        );
        // Polish uses „…”; German uses „…“.
        assert_eq!(
            smarten_text_for_lang("Powiedział \"cześć\".", Some("pl")),
            "Powiedział „cześć”."
        );
        assert_eq!(
            smarten_text_for_lang("Er sagte \"Hallo\".", Some("de")),
            "Er sagte „Hallo“."
        );
        // Hebrew acronyms get gershayim (U+05F4) and abbreviations get geresh (U+05F3).
        assert_eq!(
            smarten_text_for_lang("צה\"ל ור' יוסף אמרו \"שלום\".", Some("he")),
            "צה\u{05F4}ל ור\u{05F3} יוסף אמרו “שלום”."
        );
        // Japanese CJK opening boundaries curl opening single quotes properly.
        assert_eq!(
            smarten_text_for_lang("「'き'」、'x' ... --", Some("ja")),
            "「‘き’」、‘x’ … —"
        );
        // Leading elision `'twixt` gets right apostrophe.
        assert_eq!(
            smarten_text("many a slip 'twixt the cup and the lip"),
            "many a slip ’twixt the cup and the lip"
        );
        // 8-dot Arabic poem separator is NOT turned into mixed `……..`, while exact `...` -> `…`.
        assert_eq!(
            smarten_text_for_lang("رسا ........ وناد ...", Some("ar")),
            "رسا ........ وناد …"
        );

        // Strict idempotency across all language variants.
        for (lang, sample) in [
            (Some("el"), "Είπε \"καλημέρα\"..."),
            (Some("ar"), "قال \"مرحبا\" ........ وناد ..."),
            (Some("pl"), "Powiedział \"cześć\" -- 'twixt"),
            (Some("de"), "Er sagte \"Hallo\"..."),
            (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\""),
            (Some("ja"), "「'き'」、'x' ... --"),
        ] {
            let once = smarten_text_for_lang(sample, lang);
            let twice = smarten_text_for_lang(&once, lang);
            assert_eq!(once, twice, "not idempotent for lang={lang:?}: {sample}");
        }
    }

    fn smarten_with(input: &str, lang: Option<&str>, rules: &[SmartRule]) -> String {
        let mut out = String::new();
        SmartPass::new(lang, RuleMask::from_rules(Some(rules))).smarten(input, &mut out);
        out
    }

    /// Prose covering every rule interaction, including touching quotes (`"'`, `'"`, `'''`, `""`),
    /// nested quotes (`"'hello'"`, `'"hello"'`, `'''hello'''`), and quotes touching URLs across
    /// languages: every way of splitting the rules into passes must land on the all-rules result.
    const PROSE: &[(Option<&str>, &str)] = &[
        (None, "An Ordinary Person“s Daily Life -- \"hello\"..."),
        (None, "An Ordinary Person\"s Daily Life -- Person''s"),
        (
            None,
            "Cut 12\" x 5' 6\" board -- '90s rock 'n' roll, 'tis 'em",
        ),
        (None, "''But wait,'' he said..."),
        (
            None,
            "In \"1999\" we cut 12\" boards; he is 5'11\" and ran 1'30\".",
        ),
        (None, "\"He is 5'11\"\" and 5''' and 12\"' and 5'\"hello\""),
        (None, "She said -- \"it's 'fine' ...\"  really,   truly."),
        (None, "See https://example.com/a--b/it's...ok -- \"nice\"."),
        (None, "She got all \"A\"s and Person\"s book arrived."),
        (Some("de"), "Sie bekam nur \"A\"s und Person\"s Buch."),
        (None, "\"'hello'\""),
        (None, "'\"hello\"'"),
        (None, "'''hello'''"),
        (None, "\"hello'\""),
        (None, "'hello\"'"),
        (None, "'''"),
        (None, "\"\""),
        (None, "\"'"),
        (None, "'\""),
        (None, "'''''"),
        (None, "\"'90s\" and '\"hello --\"' and '\"...\"'"),
        (None, "\"https://example.com\""),
        (None, "'https://example.com'"),
        (None, "\"'https://example.com'\""),
        (None, "'\"https://example.com\"'"),
        (None, "'''https://example.com'''"),
        (None, "See \"https://example.com/a--b/it's...ok\"."),
        (None, "See 'https://example.com/a--b/it's...ok'."),
        (None, "https://example.com\" said"),
        (
            None,
            "https://example.com/2024\" and \"https://example.com/\"",
        ),
        (None, "See https://example.com...\"hello\"."),
        (
            Some("en"),
            "\"'hello'\" '\"hello\"' '''hello''' \"https://example.com\"",
        ),
        (Some("de"), "Er sagte \"Hallo\" -- und 'ja' ... 5' 6\""),
        (
            Some("de"),
            "\"'Hallo'\" '\"Hallo\"' '''Hallo''' \"https://example.com\"",
        ),
        (Some("fr"), "Il a dit \"bonjour\"... -- c'est 'bien'"),
        (
            Some("fr"),
            "\"'bonjour'\" '\"bonjour\"' '''bonjour''' \"https://example.com\"",
        ),
        (Some("pl"), "Powiedział \"cześć\" -- 'twixt..."),
        (
            Some("pl"),
            "\"'cześć'\" '\"cześć\"' '''cześć''' \"https://example.com\"",
        ),
        (Some("he"), "צה\"ל ור' יוסף אמרו \"שלום\" -- 12\""),
        (
            Some("he"),
            "\"'שלום'\" '\"שלום\"' ר'\" ר\"' \"'ר'\" \"https://example.com\"",
        ),
        (Some("ja"), "「'き'」、'x' ... --"),
        (
            Some("ja"),
            "\"'き'\" '\"き\"' '''き''' \"https://example.com\"",
        ),
    ];

    #[test]
    fn smarten_handles_touching_quotes_and_quotes_touching_urls() {
        assert_eq!(smarten_text("\"'hello'\""), "“‘hello’”");
        assert_eq!(smarten_text("'\"hello\"'"), "‘“hello”’");
        assert_eq!(smarten_text("'''hello'''"), "“‘hello”’");
        assert_eq!(smarten_text("\"hello'\""), "“hello’”");
        assert_eq!(smarten_text("'hello\"'"), "‘hello”’");
        assert_eq!(smarten_text("'''"), "“‘");
        assert_eq!(smarten_text("\"\""), "“”");
        assert_eq!(smarten_text("\"'"), "“‘");
        assert_eq!(smarten_text("'\""), "‘”");
        assert_eq!(smarten_text("\"'90s\""), "“’90s”");
        assert_eq!(smarten_text("'\"hello --\"'"), "‘“hello —”’");
        assert_eq!(
            smarten_text("\"https://example.com\""),
            "“https://example.com”"
        );
        assert_eq!(
            smarten_text("'https://example.com'"),
            "‘https://example.com’"
        );
        assert_eq!(
            smarten_text("See \"https://example.com/a--b/it's...ok\"."),
            "See “https://example.com/a--b/it's...ok”."
        );
        assert_eq!(
            smarten_text("https://example.com\" said"),
            "https://example.com” said"
        );
        assert_eq!(
            smarten_text("\"https://example.com/\""),
            "“https://example.com/”"
        );
        assert_eq!(
            smarten_text_for_lang("'\"Hallo\"'", Some("de")),
            "‘„Hallo“’"
        );
        assert_eq!(
            smarten_text_for_lang("\"'bonjour'\" \"https://example.com\"", Some("fr")),
            "«‘bonjour’» «https://example.com»"
        );
        assert_eq!(smarten_text("She got all \"A\"s"), "She got all “A”s");
        assert_eq!(
            smarten_text("Person\"s hat and Person“s coat"),
            "Person’s hat and Person’s coat"
        );
        assert_eq!(
            smarten_text_for_lang("Sie bekam nur \"A\"s", Some("de")),
            "Sie bekam nur „A“s"
        );
        assert_eq!(
            smarten_text_for_lang("\"'cześć'\"", Some("pl")),
            "„‘cześć’”"
        );
    }

    #[test]
    fn smart_rule_subsets_commute_on_combinatorial_touching_patterns() {
        let all = SmartRule::ALL;
        let tokens = [
            "\"",
            "'",
            "''",
            "'''",
            "“",
            "”",
            "‘",
            "’",
            "«",
            "»",
            "„",
            "--",
            "...",
            " ",
            "  ",
            "a",
            "s",
            "n'",
            "5",
            "5'",
            "11\"",
            "90s",
            "ר",
            "ה",
            "https://x.co",
            "https://x.co/",
            "https://x.co/1",
            "www.x.co",
            ".",
            ")",
        ];
        // Deterministic PRNG over 3- to 5-token concatenations to catch cross-rule edge cases.
        let mut seed: u64 = 0x5EED_CAFE_1234_5678;
        let mut next_u64 = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            seed
        };
        let langs = [None, Some("de"), Some("fr"), Some("pl"), Some("he")];
        let mut samples = Vec::with_capacity(600);
        for _ in 0..400 {
            let count = 3 + (next_u64() as usize % 3);
            let mut s = String::new();
            for _ in 0..count {
                s.push_str(tokens[next_u64() as usize % tokens.len()]);
            }
            samples.push(s);
        }
        // Plus all 2-token pairs of the most quote-dense tokens.
        let dense = [
            "\"",
            "'",
            "''",
            "'''",
            "“",
            "”",
            "5",
            "a",
            "s",
            "ר",
            "https://x.co",
            "--",
            "...",
        ];
        for &a in &dense {
            for &b in &dense {
                samples.push(format!("{a}{b}"));
            }
        }
        for lang in langs {
            for sample in &samples {
                let full = smarten_text_for_lang(sample, lang);
                assert_eq!(
                    smarten_text_for_lang(&full, lang),
                    full,
                    "not idempotent for lang={lang:?} sample={sample:?} -> {full:?}"
                );
                // Check single-rule chains (forward & reverse) and complement 2-pass splits.
                for order in [all.to_vec(), all.iter().rev().copied().collect()] {
                    let mut text = sample.clone();
                    for rule in order {
                        let once = smarten_with(&text, lang, &[rule]);
                        assert_eq!(
                            smarten_with(&once, lang, &[rule]),
                            once,
                            "{rule:?} not idempotent on {sample:?} ({lang:?}) -> {once:?}"
                        );
                        text = once;
                    }
                    assert_eq!(text, full, "rule-by-rule != full on {sample:?} ({lang:?})");
                }
                for mask in [
                    SmartRule::DoubleQuotes.bit(),
                    SmartRule::SingleQuotes.bit(),
                    SmartRule::Primes.bit(),
                    SmartRule::Hebrew.bit(),
                    SmartRule::DoubleQuotes.bit() | SmartRule::SingleQuotes.bit(),
                ] {
                    let a: Vec<SmartRule> =
                        all.into_iter().filter(|r| mask & r.bit() != 0).collect();
                    let b: Vec<SmartRule> =
                        all.into_iter().filter(|r| mask & r.bit() == 0).collect();
                    let ab = smarten_with(&smarten_with(sample, lang, &a), lang, &b);
                    let ba = smarten_with(&smarten_with(sample, lang, &b), lang, &a);
                    assert_eq!(
                        ab, full,
                        "{a:?} then {b:?} != full on {sample:?} ({lang:?})"
                    );
                    assert_eq!(
                        ba, full,
                        "{b:?} then {a:?} != full on {sample:?} ({lang:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn smart_rule_subsets_are_idempotent_and_compose_to_the_all_rules_result() {
        let all = SmartRule::ALL;
        for &(lang, sample) in PROSE {
            let full = smarten_text_for_lang(sample, lang);
            assert_eq!(
                smarten_with(sample, lang, &all),
                full,
                "explicit all != default"
            );

            // One rule at a time, forwards and backwards.
            for order in [all.to_vec(), all.iter().rev().copied().collect()] {
                let mut text = sample.to_string();
                for rule in order {
                    let once = smarten_with(&text, lang, &[rule]);
                    assert_eq!(
                        smarten_with(&once, lang, &[rule]),
                        once,
                        "{rule:?} not idempotent on {sample:?} ({lang:?})"
                    );
                    text = once;
                }
                assert_eq!(
                    text, full,
                    "rule-by-rule != all rules on {sample:?} ({lang:?})"
                );
            }

            // Every two-pass split of the rules, in both orders.
            for mask in 1u8..0x7f {
                let a: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() != 0).collect();
                let b: Vec<SmartRule> = all.into_iter().filter(|r| mask & r.bit() == 0).collect();
                for (first, second) in [(&a, &b), (&b, &a)] {
                    let once = smarten_with(sample, lang, first);
                    assert_eq!(
                        smarten_with(&once, lang, first),
                        once,
                        "{first:?} not idempotent"
                    );
                    assert_eq!(
                        smarten_with(&once, lang, second),
                        full,
                        "{first:?} then {second:?} != all rules on {sample:?} ({lang:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn a_disabled_rule_keeps_its_source_text_but_not_its_decisions() {
        // Quotes off: the mark after 1999 is still read as the closing quote, so it stays `"`.
        assert_eq!(
            smarten_with("In \"1999\" we cut 12\" boards", None, &[SmartRule::Primes]),
            "In \"1999\" we cut 12″ boards"
        );
        // Dashes off: the quote after `--` still opens, as it does after `—`.
        assert_eq!(
            smarten_with("--'hello'", None, &[SmartRule::SingleQuotes]),
            "--‘hello’"
        );
        // `''` with double quotes off but primes on: `5''` still becomes a prime.
        assert_eq!(smarten_with("5''", None, &[SmartRule::Primes]), "5″");
        assert_eq!(smarten_with("a  b -- c", None, &[]), "a  b -- c");
    }

    #[test]
    fn whole_word_matching_respects_word_edges_and_unicode() {
        let ranges = |s: &str, f: &str, cs: bool| find_match_char_ranges(s, f, cs, true);
        assert_eq!(
            ranges("cat catalog bobcat cat.", "cat", true),
            vec![(0, 3), (19, 22)]
        );
        assert_eq!(
            ranges("Café café cafés", "CAFÉ", false),
            vec![(0, 4), (5, 9)]
        );
        // A needle edge that is not a word character needs no boundary on that side.
        assert_eq!(ranges("a--b", "--", true), vec![(1, 3)]);
        assert_eq!(ranges("xcat cat", "cat", true), vec![(5, 8)]);
        let mut s = "the theme of the day".to_string();
        let opts = ReplaceOptions {
            whole_word: true,
            ..exact()
        };
        assert_eq!(replace_in_string(&mut s, "the", "a", &opts), 2);
        assert_eq!(s, "a theme of a day");
    }

    #[test]
    fn samples_show_every_change_in_word_aligned_context() {
        let long = "word ".repeat(40);
        let text = format!("{long}\"first\" {long}-- last {long}");
        let mut pass = SmartPass::new(None, RuleMask::ALL);
        pass.write = false;
        pass.begin(true);
        let mut leaf = text.clone();
        let n = pass.leaf(&mut leaf);
        assert_eq!(leaf, text, "a dry pass must not write");
        assert_eq!(n, 3);
        let (rules, segs) = pass.finish();
        assert_eq!(rules, vec![SmartRule::Dashes, SmartRule::DoubleQuotes]);
        let sample = sample_from_segments(NodeId(1), Some(0), n, rules, segs.unwrap());
        assert!(sample.before.starts_with("… word"), "{}", sample.before);
        assert!(sample.before.ends_with("word …"), "{}", sample.before);
        assert!(sample.after.contains("“first”") && sample.after.contains("— last"));
        assert_eq!(
            sample.segments.iter().filter(|s| s.after.is_some()).count(),
            3
        );
        assert!(sample.before.chars().count() < text.chars().count() / 2);
    }
}

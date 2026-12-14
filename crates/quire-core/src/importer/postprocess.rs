use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

pub fn normalize_inlines(mut inlines: Vec<Inline>) -> Vec<Inline> {
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        *first = first.trim_start().to_string();
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        *last = last.trim_end().to_string();
    }
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
    inlines
}

/// Removes a redundant literal bullet (`• ` or `· `) at the start of an HTML `<li>` item
/// so Quire's list renderer never prints a doubled bullet (`• • item`).
pub fn strip_leading_list_bullet(inlines: &mut Vec<Inline>) {
    let has_more = inlines.len() > 1;
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        let trimmed = first.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix('•')
            .or_else(|| trimmed.strip_prefix('·'))
            .or_else(|| trimmed.strip_prefix('▪'))
        {
            let after = rest.trim_start();
            if !after.is_empty() || has_more {
                *first = after.to_string();
            }
        }
    }
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
}

pub fn block_heading_plain_text(block: &Block, max_paragraph_chars: usize) -> Option<String> {
    match block {
        Block::Heading { content, .. } => {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            Some(h)
        }
        Block::Paragraph { content, .. } => {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            (h.chars().count() <= max_paragraph_chars).then_some(h)
        }
        _ => None,
    }
}

pub fn looks_like_section_heading(title: &str) -> bool {
    let low = title.trim().to_ascii_lowercase();
    let prefixes = [
        "chapter ",
        "chap.",
        "book ",
        "part ",
        "volume ",
        "prologue",
        "preface",
        "introduction",
        "foreword",
        "contents",
        "epilogue",
        "appendix",
    ];
    prefixes.iter().any(|p| low.starts_with(p))
}

/// Returns the exact contiguous block range of duplicate leading heading block(s) to remove for
/// `title` so callers keeping parallel per-block metadata (such as CSS alignment origins) can
/// drain the exact matching indices without shifting opener epigraphs or illustrations.
pub fn duplicate_leading_heading_range(
    blocks: &[Block],
    title: &str,
) -> Option<std::ops::Range<usize>> {
    let norm_title = normalize_heading_compare(title);
    if norm_title.is_empty() {
        return None;
    }

    // 1. Handle split 2-line chapter headings (e.g. `<h1>Chapter I.</h1><h2>Down the Rabbit-Hole</h2>`
    //    when the TOC title is `"Chapter I: Down the Rabbit-Hole"`, or `<p>Chapter 1</p><h1>Topic</h1>`
    //    when the TOC title is `"1. Topic"`).
    if blocks.len() >= 2
        && let Some(first) = block_heading_plain_text(&blocks[0], 120)
        && let Some(second) = block_heading_plain_text(&blocks[1], 140)
    {
        let combined = normalize_heading_compare(&format!("{first} {second}"));
        let has_heading = matches!(
            (&blocks[0], &blocks[1]),
            (Block::Heading { .. }, _) | (_, Block::Heading { .. })
        );
        if !combined.is_empty()
            && (combined == norm_title
                || headings_differ_only_by_chapter_label(&combined, &norm_title, has_heading))
        {
            return Some(0..2);
        }
    }

    // 2. Strip a matching leading Heading or short Paragraph, plus a consecutive duplicate Heading
    //    (e.g. `<h1>Chapter 1</h1><h2>Chapter 1</h2>`). Also strip a leading Heading whose text
    //    duplicates the subtitle suffix or chapter-prefix variant of a numbered TOC label (e.g.
    //    TOC `"1. What Are Microservices?"` vs `<h1>Chapter 1. What Are Microservices?</h1>`,
    //    its inverse, or TOC `"Chapter 1: Loomings"` vs `<h1>Loomings</h1>`).
    if let Some(first_block) = blocks.first()
        && let Some(first) = block_heading_plain_text(first_block, 200)
    {
        let norm_first = normalize_heading_compare(&first);
        let is_heading = matches!(first_block, Block::Heading { .. });
        let is_exact = !norm_first.is_empty() && norm_first == norm_title;
        let is_label_variant = !is_exact
            && !norm_first.is_empty()
            && headings_differ_only_by_chapter_label(&norm_first, &norm_title, is_heading);
        let is_heading_suffix = !is_exact
            && !is_label_variant
            && is_heading
            && (heading_matches_numbered_title_suffix(&norm_first, title)
                || heading_matches_numbered_title_suffix(&norm_title, &first));
        if is_exact || is_label_variant || is_heading_suffix {
            if let Some(Block::Heading { content, .. }) = blocks.get(1) {
                let mut h = String::new();
                for i in content {
                    i.plain_text(&mut h);
                }
                let norm_next = normalize_heading_compare(&h);
                if !norm_next.is_empty()
                    && (norm_next == norm_title
                        || headings_differ_only_by_chapter_label(&norm_next, &norm_title, true)
                        || heading_matches_numbered_title_suffix(&norm_next, title)
                        || heading_matches_numbered_title_suffix(&norm_title, &h))
                {
                    return Some(0..2);
                }
            }
            return Some(0..1);
        }
    }

    // 3. Also strip a duplicate `Block::Heading` appearing immediately after chapter-opening
    //    epigraphs or illustrations (e.g. `<blockquote class="epigraph">...</blockquote><h1 id="h1">Chapter 1</h1>`).
    let first_non_opener = blocks
        .iter()
        .position(|b| !matches!(b, Block::BlockQuote(_) | Block::Image { .. }));
    if let Some(idx) = first_non_opener
        && idx > 0
        && let Block::Heading { content, .. } = &blocks[idx]
    {
        let mut h = String::new();
        for i in content {
            i.plain_text(&mut h);
        }
        let norm_h = normalize_heading_compare(&h);
        if !norm_h.is_empty()
            && (norm_h == norm_title
                || headings_differ_only_by_chapter_label(&norm_h, &norm_title, true)
                || heading_matches_numbered_title_suffix(&norm_h, title)
                || heading_matches_numbered_title_suffix(&norm_title, &h))
        {
            return Some(idx..(idx + 1));
        }
    }
    None
}

pub fn strip_duplicate_leading_heading(mut blocks: Vec<Block>, title: &str) -> Vec<Block> {
    if let Some(range) = duplicate_leading_heading_range(&blocks, title) {
        blocks.drain(range);
    }
    blocks
}

pub fn heading_matches_numbered_title_suffix(norm_heading: &str, toc_title: &str) -> bool {
    if norm_heading.chars().count() < 3 {
        return false;
    }
    for sep in [":", "—", "–", " - ", ". "] {
        if let Some((prefix, suffix)) = toc_title.split_once(sep) {
            let norm_suffix = normalize_heading_compare(suffix);
            if norm_suffix == norm_heading && looks_like_chapter_number_prefix(prefix) {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when two already-normalized headings differ only by a leading section label
/// keyword (such as `"chapter"`, `"part"`, `"book"`, `"section"`, `"capítulo"`, `"chapitre"`,
/// `"kapitel"`) before the same chapter number (e.g. `"1 what are microservices"` vs
/// `"chapter 1 what are microservices"`). Different numbers never match.
fn headings_differ_only_by_chapter_label(
    norm_a: &str,
    norm_b: &str,
    allow_bare_number: bool,
) -> bool {
    const LABELS: &[&str] = &[
        "chapter ",
        "chap ",
        "ch ",
        "part ",
        "book ",
        "volume ",
        "vol ",
        "section ",
        "sec ",
        "capítulo ",
        "capitulo ",
        "chapitre ",
        "kapitel ",
    ];
    fn strip_labeled_number(s: &str, allow_bare_number: bool) -> Option<&str> {
        let rest = LABELS.iter().find_map(|prefix| s.strip_prefix(prefix))?;
        let first_tok = rest.split_whitespace().next()?;
        if !looks_like_chapter_number_token(first_tok) {
            return None;
        }
        let has_subtitle = rest.contains(' ');
        if has_subtitle || allow_bare_number {
            Some(rest)
        } else {
            None
        }
    }
    strip_labeled_number(norm_a, allow_bare_number) == Some(norm_b)
        || strip_labeled_number(norm_b, allow_bare_number) == Some(norm_a)
}

fn looks_like_chapter_number_token(tok: &str) -> bool {
    !tok.is_empty()
        && (tok.bytes().all(|b| b.is_ascii_digit())
            || (tok.len() <= 8
                && tok.bytes().all(|b| {
                    matches!(
                        b.to_ascii_uppercase(),
                        b'I' | b'V' | b'X' | b'L' | b'C' | b'D' | b'M'
                    )
                })))
}

pub fn looks_like_chapter_number_prefix(prefix: &str) -> bool {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if looks_like_section_heading(&low) {
        return true;
    }
    // Pure digits ("1", "12") or Roman numerals ("I", "IV", "XII")
    trimmed.chars().all(|c| c.is_ascii_digit())
        || (trimmed.len() <= 8
            && trimmed.chars().all(|c| {
                matches!(
                    c.to_ascii_uppercase(),
                    'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'
                )
            }))
}

pub fn normalize_heading_compare(s: &str) -> String {
    let unified: String = s
        .chars()
        .map(|ch| match ch {
            '’' | '‘' => '\'',
            '“' | '”' => '"',
            ':' | '.' | ';' | '-' | '–' | '—' | '·' | '|' | '/' | ',' | '!' | '?' => ' ',
            _ => ch,
        })
        .collect();
    collapse_ws(&unified).to_lowercase()
}

/// Splits a single-file EPUB whose entire prose landed in one `NodeKind::Chapter` node
/// (because the TOC had no fragment anchors) on `<h2>` headings (or `<h1>` if <2 `<h2>`s).
/// Multi-chapter EPUBs (`chapter_count != 1`) are left completely untouched so subheadings
/// inside normal chapters are never falsely split.
///
/// `heading_lead_images[i]` lists the blocks of `work.tree[i]` that are images sitting inside
/// the heading right after them (`<h2><img/>Title</h2>`). A split takes them into the chapter
/// of that heading. Any other image before a heading stays at the end of the previous chapter.
pub fn split_single_file_heading_chapters(work: &mut Work, heading_lead_images: &[Vec<usize>]) {
    let chapter_positions: Vec<usize> = work
        .tree
        .iter()
        .enumerate()
        .filter_map(|(idx, n)| {
            (n.kind == NodeKind::Chapter && n.children.is_empty()).then_some(idx)
        })
        .collect();
    if chapter_positions.len() != 1 {
        return;
    }

    let target_idx = chapter_positions[0];
    let find_split_indices = |blocks: &[Block], target_level: u8| -> Vec<usize> {
        blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match b {
                Block::Heading { level, content, .. } if *level == target_level => {
                    let mut h = String::new();
                    for inl in content {
                        inl.plain_text(&mut h);
                    }
                    (!collapse_ws(&h).is_empty()).then_some(i)
                }
                _ => None,
            })
            .collect()
    };

    let split_indices = {
        let blocks = &work.tree[target_idx].blocks;
        let h2 = find_split_indices(blocks, 2);
        if h2.len() >= 2 {
            h2
        } else {
            let h1 = find_split_indices(blocks, 1);
            if h1.len() >= 2 { h1 } else { return }
        }
    };

    // A chapter slice starts at its heading, or at the first image that opens that heading.
    let blocks_len = work.tree[target_idx].blocks.len();
    let mut is_lead_image = vec![false; blocks_len];
    if let Some(indices) = heading_lead_images.get(target_idx) {
        for &idx in indices {
            if let Some(slot) = is_lead_image.get_mut(idx) {
                *slot = true;
            }
        }
    }
    let slice_start = |heading_idx: usize| {
        let mut start = heading_idx;
        while start > 0 && is_lead_image[start - 1] {
            start -= 1;
        }
        start
    };

    // Require at least 2 heading slices to contain actual non-heading body blocks so a
    // bare list of headings / TOC outline is never shattered into empty chapters.
    let blocks_ref = &work.tree[target_idx].blocks;
    let substantive_slices = split_indices
        .iter()
        .enumerate()
        .filter(|(k, start)| {
            let end = split_indices
                .get(k + 1)
                .map_or(blocks_ref.len(), |next| slice_start(*next));
            blocks_ref[*start + 1..end]
                .iter()
                .any(|b| !matches!(b, Block::Heading { .. }))
        })
        .count();
    if substantive_slices < 2 {
        return;
    }

    let original = work.tree.remove(target_idx);
    let mut blocks = original.blocks;
    let mut replacement: Vec<LiteraryNode> = Vec::with_capacity(split_indices.len() + 1);

    // Slice from back to front using `split_off` so zero blocks are cloned.
    let mut tail_slices: Vec<(String, Vec<Block>)> = Vec::with_capacity(split_indices.len());
    for &heading_idx in split_indices.iter().rev() {
        let start = slice_start(heading_idx);
        let lead_count = heading_idx - start;
        let mut chunk = blocks.split_off(start);
        let heading_block = chunk.remove(lead_count);
        let heading_title = collapse_ws(&heading_block.plain_text());
        let body = chunk.split_off(lead_count);
        chunk.extend(strip_duplicate_leading_heading(body, &heading_title));
        tail_slices.push((heading_title, chunk));
    }
    tail_slices.reverse();

    // Handle preamble blocks appearing before the first split heading.
    if !blocks.is_empty() {
        let preamble_title = match blocks.first() {
            Some(Block::Heading { .. }) => {
                let t = collapse_ws(&blocks[0].plain_text());
                if !t.is_empty() { t } else { original.title }
            }
            _ => original.title,
        };
        let (preamble_kind, _) =
            crate::importer::outline::classify_preamble_kind(&blocks, &preamble_title);
        let cleaned_pre = strip_duplicate_leading_heading(blocks, &preamble_title);
        if !cleaned_pre.is_empty() {
            replacement.push(LiteraryNode {
                id: NodeId(0),
                kind: preamble_kind,
                title: preamble_title,
                blocks: cleaned_pre,
                children: Vec::new(),
            });
        }
    }

    for (title, sec_blocks) in tail_slices {
        let kind = classify_node("", &title, false);
        replacement.push(LiteraryNode {
            id: NodeId(0),
            kind,
            title,
            blocks: sec_blocks,
            children: Vec::new(),
        });
    }

    work.tree.splice(target_idx..target_idx, replacement);

    // Re-number node IDs sequentially in tree order.
    fn assign_ids(nodes: &mut [LiteraryNode], next: &mut u32) {
        for n in nodes {
            n.id = NodeId(*next);
            *next += 1;
            assign_ids(&mut n.children, next);
        }
    }
    let mut seq = 1u32;
    assign_ids(&mut work.tree, &mut seq);
}

/// Recognizes standalone typographic scene-break paragraphs such as `* * *`, `***`,
/// `— — —`, `~~~`, `• • •`, `---`, or a lone asterism/ornament (`⁂`, `*`, `❦`, `✦`).
pub fn is_text_scene_break(plain: &str) -> bool {
    let trimmed = plain.trim();
    if trimmed.is_empty() || trimmed.len() > 40 {
        return false;
    }
    let mut glyph_count = 0usize;
    let mut first_glyph: Option<char> = None;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(
            ch,
            '*' | '•'
                | '·'
                | '~'
                | '-'
                | '–'
                | '—'
                | '§'
                | '◊'
                | '✦'
                | '✧'
                | '❦'
                | '⁂'
                | '⁑'
                | '⁎'
                | '#'
                | '+'
        ) {
            if first_glyph.is_none() {
                first_glyph = Some(ch);
            }
            glyph_count += 1;
        } else {
            return false;
        }
    }
    glyph_count >= 3
        || (glyph_count == 1
            && matches!(
                first_glyph,
                Some('⁂' | '⁑' | '⁎' | '*' | '❦' | '✦' | '✧' | '◊' | '§')
            ))
}

pub fn is_toc_title(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
    )
}

/// Iterates lowercase path tokens split on directory and punctuation boundaries, stripping
/// trailing file extensions from the basename and leading/trailing digits from each token
/// (e.g. `OEBPS/01_cover-page.xhtml` -> `oebps`, `cover`, `page`; `discovery.xhtml` -> `discovery`).
fn path_tokens(path: &str) -> Vec<String> {
    let lower = path.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let last_idx = segments.len().saturating_sub(1);
    let mut tokens = Vec::new();
    for (idx, seg) in segments.into_iter().enumerate() {
        let base = if idx == last_idx {
            seg.rsplit_once('.')
                .filter(|(_, ext)| matches!(*ext, "xhtml" | "html" | "htm" | "xml"))
                .map(|(stem, _)| stem)
                .unwrap_or(seg)
        } else {
            seg
        };
        for raw in base.split(|c: char| !c.is_ascii_alphanumeric()) {
            let trimmed = raw.trim_matches(|c: char| c.is_ascii_digit());
            if !trimmed.is_empty() {
                tokens.push(trimmed.to_string());
            }
        }
    }
    tokens
}

const COVER_PATH_TOKENS: &[&str] = &[
    "cover",
    "coverpage",
    "coverpg",
    "coverimage",
    "coverimg",
    "frontcover",
    "bookcover",
    "backcover",
];

const TITLE_PATH_TOKENS: &[&str] = &[
    "title",
    "titlepage",
    "titlepg",
    "halftitle",
    "halftitlepage",
    "fronttitle",
];

const TOC_PATH_TOKENS: &[&str] = &["toc", "tocpage"];

/// Returns `true` when `path` carries a standalone cover token (such as `cover.xhtml`,
/// `front-cover.xhtml`, `coverimage.xhtml`, or `00_cover01.xhtml`), without false-matching words
/// like `discovery.xhtml`.
pub fn path_has_cover_token(path: &str) -> bool {
    path_tokens(path)
        .iter()
        .any(|tok| COVER_PATH_TOKENS.contains(&tok.as_str()))
}

/// Titles that name a front-matter section of running prose, matched by [`title_names`].
const PROSE_FRONT_MATTER_TITLES: &[&str] = &["prologue"];
/// Titles that name any other front-matter section, matched by [`title_names`].
const FRONT_MATTER_TITLES: &[&str] = &["copyright"];
/// Titles that name a back-matter section of running prose, matched by [`title_names`].
const PROSE_BACK_MATTER_TITLES: &[&str] = &["epilogue", "afterword", "about the author"];

/// Titles of matter that is still part of the story: classified front or back matter for
/// numbering and placement, but body text when an importer asks whether a lone chapter is the
/// whole book.
const STORY_MATTER_TITLES: &[&str] = &["prologue", "epilogue"];

/// Whether `title` names matter that is part of the story (a Prologue, an Epilogue), matched as
/// [`classify_node`] matches it.
pub fn names_story_matter(title: &str) -> bool {
    let t = title.trim().to_ascii_lowercase();
    STORY_MATTER_TITLES.iter().any(|name| title_names(&t, name))
}

/// Whether `title` names front or back matter of running prose (a Prologue, an Epilogue, an
/// Afterword, About the Author), matched as [`classify_node`] matches it. Such matter reads on
/// like a chapter, so text that runs on from it into the next file still belongs to it.
pub fn names_prose_matter(title: &str) -> bool {
    let t = title.trim().to_ascii_lowercase();
    PROSE_FRONT_MATTER_TITLES
        .iter()
        .chain(PROSE_BACK_MATTER_TITLES)
        .any(|name| title_names(&t, name))
}

/// Whether lowercase title `t` is `name` itself, or `name` followed by `:` or `.` and a subtitle
/// ("prologue: the storm"). A title that only contains `name` ("the prologue problem") is not.
fn title_names(t: &str, name: &str) -> bool {
    t.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '.']))
}

pub fn classify_node(path: &str, title: &str, is_first: bool) -> NodeKind {
    let p = path.to_ascii_lowercase();
    let t = title.trim().to_ascii_lowercase();
    let tokens = path_tokens(path);
    let has_token = |wanted: &[&str]| tokens.iter().any(|tok| wanted.contains(&tok.as_str()));
    let has_table_of_contents_path = p.contains("table-of-contents")
        || p.contains("table_of_contents")
        || tokens
            .windows(3)
            .any(|w| w[0] == "table" && w[1] == "of" && w[2] == "contents");
    let file_name = p.rsplit(['/', '\\']).next().unwrap_or("");

    if has_token(COVER_PATH_TOKENS)
        || has_token(TITLE_PATH_TOKENS)
        || has_token(TOC_PATH_TOKENS)
        || has_table_of_contents_path
        || t == "cover"
        || t == "\"cover\""
        || t == "half title"
        || t == "title page"
        || t == "information"
        || is_toc_title(&t)
        || (t.contains("gutenberg") && t.contains("header"))
        || t.contains("preface")
        || t == "about this book"
        || t.contains("author’s note")
        || t.contains("author's note")
        || FRONT_MATTER_TITLES
            .iter()
            .chain(PROSE_FRONT_MATTER_TITLES)
            .any(|name| title_names(&t, name))
        || (is_first && has_token(&["wrap"]))
    {
        return NodeKind::FrontMatter;
    }

    if matches!(
        file_name,
        "notes.html"
            | "notes.xhtml"
            | "endnotes.html"
            | "endnotes.xhtml"
            | "footnotes.html"
            | "footnotes.xhtml"
    ) || t == "notes"
        || t.contains("gutenberg")
        || t.contains("license")
        || t == "index"
        || t == "colophon"
        || t == "glossary"
        || t == "appendix"
        || t.starts_with("appendix ")
        || t.starts_with("appendix:")
        || t.contains("transcriber")
        || PROSE_BACK_MATTER_TITLES
            .iter()
            .any(|name| title_names(&t, name))
    {
        return NodeKind::BackMatter;
    }

    NodeKind::Chapter
}

pub fn is_invisible_junk(ch: char) -> bool {
    ch == '\u{FEFF}' || (ch.is_control() && !ch.is_whitespace())
}

pub fn collapse_ws(s: &str) -> String {
    let cleaned: String = s.chars().filter(|&c| !is_invisible_junk(c)).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Collapsible prose whitespace (ASCII space/tab/newlines/VT/FF and Unicode line/paragraph
/// separators). Intentional typographic spaces such as NBSP (`\u{00A0}`), NNBSP (`\u{202F}`),
/// em/en/thin/hair/figure spaces, and CJK ideographic space (`\u{3000}`) are preserved verbatim.
pub(crate) fn is_collapsible_ws(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

pub fn collapse_inline_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if is_invisible_junk(ch) {
            continue;
        }
        if is_collapsible_ws(ch) {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{collapse_inline_ws, is_collapsible_ws};

    #[test]
    fn collapse_inline_ws_preserves_typographic_spaces_and_collapses_prose_whitespace() {
        let typographic = "«\u{202F}Bonjour\u{2009}!\u{200A}1\u{2007}000\u{2002}en\u{2003}em\u{00A0}nbsp\u{3000}漢字»";
        assert_eq!(collapse_inline_ws(typographic), typographic);

        for sp in [
            '\u{00A0}', '\u{2002}', '\u{2003}', '\u{2007}', '\u{2009}', '\u{200A}', '\u{202F}',
            '\u{3000}',
        ] {
            assert!(
                !is_collapsible_ws(sp),
                "typographic space U+{:04X} must not be collapsible",
                sp as u32
            );
        }

        let input = "\u{FEFF}Alpha   \t\n\r  Beta\x0B\x0C\u{0085}\u{2028}\u{2029}Gamma\u{202F}!\t\tDelta\0End";
        assert_eq!(
            collapse_inline_ws(input),
            "Alpha Beta Gamma\u{202F}! DeltaEnd"
        );
    }

    #[test]
    fn classify_node_anchors_front_and_back_matter_path_tokens() {
        use super::{classify_node, path_has_cover_token};
        use crate::model::NodeKind;

        for chapter_path in [
            "OEBPS/discovery.xhtml",
            "OEBPS/recovery.xhtml",
            "OEBPS/untitled.xhtml",
            "OEBPS/entitled.xhtml",
            "OEBPS/protocol.xhtml",
            "OEBPS/aristocracy.xhtml",
            "OEBPS/unwrapped.xhtml",
            "OEBPS/keynotes.html",
        ] {
            assert_eq!(
                classify_node(chapter_path, "Chapter", true),
                NodeKind::Chapter,
                "{chapter_path} must remain Chapter"
            );
            assert!(
                !path_has_cover_token(chapter_path),
                "{chapter_path} must not match cover token"
            );
        }

        for front_path in [
            "OEBPS/cover.xhtml",
            "OEBPS/00_cover01.xhtml",
            "OEBPS/front-cover.xhtml",
            "OEBPS/coverimage.xhtml",
            "OEBPS/bookcover.xhtml",
            "OEBPS/backcover.xhtml",
            "OEBPS/titlepage.xhtml",
            "OEBPS/titlepg.xhtml",
            "OEBPS/half-title.xhtml",
            "OEBPS/halftitlepage.xhtml",
            "OEBPS/nav-toc.xhtml",
            "OEBPS/tocpage.xhtml",
            "OEBPS/table-of-contents.xhtml",
        ] {
            assert_eq!(
                classify_node(front_path, "Section", false),
                NodeKind::FrontMatter,
                "{front_path} must classify as FrontMatter"
            );
        }
        assert!(path_has_cover_token("OEBPS/00_cover01.xhtml"));
        assert!(path_has_cover_token("OEBPS/coverimage.xhtml"));
        assert_eq!(
            classify_node("OEBPS/wrap0000.xhtml", "Image", true),
            NodeKind::FrontMatter
        );
        for back_path in [
            "OEBPS/notes.html",
            "OEBPS/endnotes.html",
            "OEBPS/footnotes.xhtml",
        ] {
            assert_eq!(
                classify_node(back_path, "Endnotes", false),
                NodeKind::BackMatter,
                "{back_path} must classify as BackMatter"
            );
        }
    }

    #[test]
    fn single_file_heading_split_assigns_lead_images_across_large_chapter_count() {
        use super::split_single_file_heading_chapters;
        use crate::model::{AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

        const CHAPTERS: usize = 2_500;
        let mut blocks = Vec::with_capacity(CHAPTERS * 3);
        let mut lead_images = Vec::with_capacity(CHAPTERS);
        for i in 0..CHAPTERS {
            lead_images.push(blocks.len());
            blocks.push(Block::Image {
                asset_id: AssetId(format!("img-{i}.png")),
                alt: format!("Ornament {i}"),
                caption: None,
            });
            blocks.push(Block::Heading {
                level: 2,
                content: vec![Inline::Text(format!("Chapter {}", i + 1))],
                align: None,
            });
            blocks.push(Block::paragraph(vec![Inline::Text(format!(
                "Body of chapter {}.",
                i + 1
            ))]));
        }
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Whole Book".into(),
                blocks,
                children: Vec::new(),
            }],
            ..Work::default()
        };

        split_single_file_heading_chapters(&mut work, &[lead_images]);

        assert_eq!(work.tree.len(), CHAPTERS);
        assert_eq!(work.tree[0].title, "Chapter 1");
        assert!(matches!(
            &work.tree[0].blocks[0],
            Block::Image { asset_id, .. } if asset_id.0 == "img-0.png"
        ));
        assert_eq!(work.tree[0].blocks[1].plain_text(), "Body of chapter 1.");
        assert_eq!(work.tree[CHAPTERS - 1].title, format!("Chapter {CHAPTERS}"));
        assert!(matches!(
            &work.tree[CHAPTERS - 1].blocks[0],
            Block::Image { asset_id, .. } if asset_id.0 == format!("img-{}.png", CHAPTERS - 1)
        ));
    }

    #[test]
    fn duplicate_leading_heading_strips_chapter_prefix_variants_symmetrically() {
        use super::duplicate_leading_heading_range;
        use crate::model::{Block, Inline};

        let h1 = |s: &str| Block::heading(1, vec![Inline::Text(s.into())]);
        let p = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);

        // TOC `"1. What Are Microservices?"` vs heading `"Chapter 1. What Are Microservices?"`
        let blocks = vec![h1("Chapter 1. What Are Microservices?"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&blocks, "1. What Are Microservices?"),
            Some(0..1)
        );

        // Inverse: TOC `"Chapter 1. What Are Microservices?"` vs heading `"1. What Are Microservices?"`
        let blocks_inv = vec![h1("1. What Are Microservices?"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&blocks_inv, "Chapter 1. What Are Microservices?"),
            Some(0..1)
        );

        // Split 2-line opener (`<p>Chapter 1</p><h1>What Are Microservices?</h1>`) vs TOC `"1. What Are Microservices?"`
        let split_blocks = vec![p("Chapter 1"), h1("What Are Microservices?"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&split_blocks, "1. What Are Microservices?"),
            Some(0..2)
        );

        // Roman numeral + different punctuation separator
        let roman = vec![h1("Chapter IV: The Deep"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&roman, "IV. The Deep"),
            Some(0..1)
        );

        // Unnumbered TOC vs numbered heading
        let unnumbered_toc = vec![h1("Chapter 1. What Are Microservices?"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&unnumbered_toc, "What Are Microservices?"),
            Some(0..1)
        );

        // Different numbers MUST NOT strip!
        let mismatch = vec![h1("Chapter 2. What Are Microservices?"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&mismatch, "1. What Are Microservices?"),
            None
        );

        // Subtitle in heading MUST NOT be stripped when TOC has only `"Chapter 1"`.
        let subtitle = vec![h1("Chapter 1: Loomings"), p("Body.")];
        assert_eq!(
            duplicate_leading_heading_range(&subtitle, "Chapter 1"),
            None
        );
    }
}

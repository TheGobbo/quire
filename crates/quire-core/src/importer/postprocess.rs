use crate::importer::outline::{extract_footnotes, split_heading_title_and_footnotes};
use crate::model::{Block, Inline, NodeKind};

pub fn normalize_inlines(mut inlines: Vec<Inline>) -> Vec<Inline> {
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        let trimmed_len = first.trim_start().len();
        if trimmed_len != first.len() {
            let cut = first.len() - trimmed_len;
            first.drain(..cut);
        }
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        let trimmed_len = last.trim_end().len();
        if trimmed_len != last.len() {
            last.truncate(trimmed_len);
        }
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

/// The text a heading or short paragraph shows as a title: its words without its notes, the
/// rule [`split_heading_title_and_footnotes`] gives every heading that becomes a title.
pub fn block_heading_plain_text(block: &Block, max_paragraph_chars: usize) -> Option<String> {
    match block {
        Block::Heading { content, .. } => Some(split_heading_title_and_footnotes(content).0),
        Block::Paragraph { content, .. } => {
            let title = split_heading_title_and_footnotes(content).0;
            (title.chars().count() <= max_paragraph_chars).then_some(title)
        }
        _ => None,
    }
}

/// The title text of heading `content`, without its notes.
fn heading_title_text(content: &[Inline]) -> String {
    split_heading_title_and_footnotes(content).0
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
///
/// A heading matches the title after folding case and punctuation, or by a chapter label. A
/// paragraph with no heading beside it matches only when its text equals the title once spaces
/// are collapsed: the first line of a poem or of prose may share the title's words, and folding
/// would delete it. Callers report a removed paragraph ([`title_repeat_has_paragraph`]). A heading
/// with a ruby always stays, since the title is plain text and would lose its reading.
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
        && is_title_line(&blocks[0], &first, title)
        && is_title_line(&blocks[1], &second, title)
    {
        let has_heading = matches!(
            (&blocks[0], &blocks[1]),
            (Block::Heading { .. }, _) | (_, Block::Heading { .. })
        );
        let repeats_title = if has_heading {
            let combined = normalize_heading_compare(&format!("{first} {second}"));
            combined == norm_title
                || headings_differ_only_by_chapter_label(&combined, &norm_title, true)
        } else {
            paragraph_repeats_title(&format!("{first} {second}"), title)
        };
        if repeats_title {
            return Some(0..2);
        }
    }

    // 2. Strip a matching leading Heading or short Paragraph, plus a consecutive duplicate Heading
    //    (e.g. `<h1>Chapter 1</h1><h2>Chapter 1</h2>`). Also strip a leading Heading whose text
    //    duplicates the subtitle suffix or chapter-prefix variant of a numbered TOC label (e.g.
    //    TOC `"1. What Are Microservices?"` vs `<h1>Chapter 1. What Are Microservices?</h1>`,
    //    its inverse, or TOC `"Chapter 1: Loomings"` vs `<h1>Loomings</h1>`).
    if let Some(first_block) = blocks.first()
        && !is_heading_with_ruby(first_block)
        && let Some(first) = block_heading_plain_text(first_block, 200)
    {
        let norm_first = normalize_heading_compare(&first);
        let is_heading = matches!(first_block, Block::Heading { .. });
        let is_exact = if is_heading {
            !norm_first.is_empty() && norm_first == norm_title
        } else {
            paragraph_repeats_title(&first, title)
        };
        let is_label_variant = !is_exact
            && is_heading
            && !norm_first.is_empty()
            && headings_differ_only_by_chapter_label(&norm_first, &norm_title, true);
        let is_heading_suffix = !is_exact
            && !is_label_variant
            && is_heading
            && (heading_matches_numbered_title_suffix(&norm_first, title)
                || heading_matches_numbered_title_suffix(&norm_title, &first));
        if is_exact || is_label_variant || is_heading_suffix {
            if let Some(next @ Block::Heading { content, .. }) = blocks.get(1)
                && !is_heading_with_ruby(next)
            {
                let h = heading_title_text(content);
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
    //    epigraphs, illustrations, or lines of ornaments
    //    (e.g. `<blockquote class="epigraph">...</blockquote><h1 id="h1">Chapter 1</h1>`). An
    //    ornament that is the title itself is the heading to strip.
    let first_non_opener = blocks.iter().position(|b| {
        !matches!(
            b,
            Block::BlockQuote(_) | Block::Image { .. } | Block::SceneBreak
        ) && block_heading_plain_text(b, 200).is_none_or(|text| {
            let norm = normalize_heading_compare(&text);
            !norm.is_empty() && (norm == norm_title || !is_text_scene_break(&text))
        })
    });
    if let Some(idx) = first_non_opener
        && idx > 0
        && !is_heading_with_ruby(&blocks[idx])
        && let Block::Heading { content, .. } = &blocks[idx]
    {
        let h = heading_title_text(content);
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

/// Whether `block`, which reads `text`, can be one of the two lines that `title` is split over.
/// A line that folds to nothing, such as one of ornaments, gives the title no word, so it is text
/// of its own. No title keeps the reading of a ruby, so a heading with one is never such a line,
/// and a paragraph with one also has to stand in the title word for word.
fn is_title_line(block: &Block, text: &str, title: &str) -> bool {
    let has_reading = matches!(block, Block::Paragraph { content, .. } if has_ruby(content));
    !is_heading_with_ruby(block)
        && !normalize_heading_compare(text).is_empty()
        && (!has_reading || collapse_ws(title).contains(&collapse_ws(text)))
}

fn is_heading_with_ruby(block: &Block) -> bool {
    matches!(block, Block::Heading { content, .. } if has_ruby(content))
}

/// Whether paragraph text repeats `title` exactly, spaces collapsed.
fn paragraph_repeats_title(text: &str, title: &str) -> bool {
    let text = collapse_ws(text);
    !text.is_empty() && text == collapse_ws(title)
}

/// Whether the title repeat in `range` removes a paragraph, which import reports so a line of
/// the text never disappears silently.
pub fn title_repeat_has_paragraph(blocks: &[Block], range: &std::ops::Range<usize>) -> bool {
    blocks[range.clone()]
        .iter()
        .any(|b| matches!(b, Block::Paragraph { .. }))
}

/// Removes the blocks in `range` that repeat a node's title, keeping their notes in a paragraph
/// in their place, as the Outline builder keeps the notes of a heading that becomes a title.
/// Returns whether that paragraph was inserted.
pub fn remove_title_repeat(blocks: &mut Vec<Block>, range: std::ops::Range<usize>) -> bool {
    let notes: Vec<Inline> = blocks[range.clone()]
        .iter()
        .flat_map(|b| match b {
            Block::Heading { content, .. } | Block::Paragraph { content, .. } => {
                extract_footnotes(content)
            }
            _ => Vec::new(),
        })
        .collect();
    let keeps_notes = !notes.is_empty();
    blocks.splice(
        range,
        keeps_notes.then_some(Block::Paragraph {
            content: notes,
            align: None,
        }),
    );
    keeps_notes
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

/// Recognizes standalone typographic scene-break paragraphs such as `* * *`, `***`,
/// `— — —`, `~~~`, `• • •`, `---`, or a lone asterism/ornament (`⁂`, `*`, `❦`, `✦`).
///
/// The length limit applies to the text as [`collapse_ws`] leaves it. Importers and exporters
/// collapse different spaces before they ask, and they have to get the same answer: an exporter
/// marks as text each line that an importer would take for a break.
pub fn is_text_scene_break(plain: &str) -> bool {
    let mut len = 0usize;
    let mut after_space = false;
    let mut glyph_count = 0usize;
    let mut first_glyph: Option<char> = None;
    for ch in plain.chars() {
        if is_invisible_junk(ch) {
            continue;
        }
        if ch.is_whitespace() {
            after_space = len > 0;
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
            len += usize::from(after_space) + ch.len_utf8();
            after_space = false;
            if len > 40 {
                return false;
            }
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

/// Whether `inlines` hold a ruby or a footnote at any depth. A line of ornaments that does is never
/// a scene break, which could keep neither.
pub fn has_ruby_or_footnote(inlines: &[Inline]) -> bool {
    any_inline(inlines, |i| {
        matches!(i, Inline::Ruby { .. } | Inline::Footnote(_))
    })
}

/// Whether `inlines` hold a ruby at any depth.
fn has_ruby(inlines: &[Inline]) -> bool {
    any_inline(inlines, |i| matches!(i, Inline::Ruby { .. }))
}

/// Whether `test` holds for one of `inlines`, at any depth of styles.
fn any_inline(inlines: &[Inline], test: fn(&Inline) -> bool) -> bool {
    inlines.iter().any(|inline| {
        test(inline)
            || matches!(inline, Inline::Emphasis(children) | Inline::Strong(children)
                if any_inline(children, test))
    })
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

/// Cleans text that Quire keeps as a title: drops invisible junk, turns each run of prose
/// whitespace into one space and trims both ends. Typographic spaces inside the text stay, since
/// the writer chose them (`tome\u{a0}2` must not break across lines). Compare titles with
/// [`normalize_heading_compare`], which still treats every space alike.
pub fn collapse_title_ws(s: &str) -> String {
    collapse_inline_ws(s).trim().to_string()
}

/// Collapsible prose whitespace (ASCII space/tab/newlines/VT/FF and Unicode line/paragraph
/// separators). Intentional typographic spaces such as NBSP (`\u{00A0}`), NNBSP (`\u{202F}`),
/// em/en/thin/hair/figure spaces, and CJK ideographic space (`\u{3000}`) are preserved verbatim.
pub fn is_collapsible_ws(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}'
    )
}

pub fn collapse_inline_ws(s: &str) -> String {
    let bytes = s.as_bytes();
    // Fast scan: if every byte is printable ASCII (0x20..=0x7E) with no consecutive spaces,
    // return a single memcpy without per-char UTF-8 decoding.
    let mut prev_space = false;
    let mut all_clean_ascii = true;
    for &b in bytes {
        if b == b' ' {
            if prev_space {
                all_clean_ascii = false;
                break;
            }
            prev_space = true;
        } else if (0x21..=0x7E).contains(&b) {
            prev_space = false;
        } else {
            all_clean_ascii = false;
            break;
        }
    }
    if all_clean_ascii {
        return s.to_string();
    }

    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    let mut run_start = 0usize;
    for (idx, ch) in s.char_indices() {
        if is_invisible_junk(ch) {
            if run_start < idx {
                out.push_str(&s[run_start..idx]);
            }
            run_start = idx + ch.len_utf8();
        } else if is_collapsible_ws(ch) {
            if ch == ' ' && !prev_ws {
                prev_ws = true;
            } else {
                if run_start < idx {
                    out.push_str(&s[run_start..idx]);
                }
                if !prev_ws {
                    out.push(' ');
                    prev_ws = true;
                }
                run_start = idx + ch.len_utf8();
            }
        } else {
            prev_ws = false;
        }
    }
    if run_start < s.len() {
        out.push_str(&s[run_start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{collapse_inline_ws, collapse_title_ws, is_collapsible_ws};

    #[test]
    fn titles_keep_typographic_spaces_and_lose_prose_whitespace() {
        assert_eq!(
            collapse_title_ws("  Tome\u{a0}2,\n\t chapitre\u{202f}III \u{FEFF} "),
            "Tome\u{a0}2, chapitre\u{202f}III"
        );
        assert_eq!(collapse_title_ws("\u{a0}Edge\u{a0}"), "Edge");
    }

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

    /// A heading repeats a title once case and punctuation are folded; a paragraph only when its
    /// text is the title with spaces collapsed, so a poem's first line is never taken for it.
    #[test]
    fn a_paragraph_repeats_a_title_only_exactly_while_a_heading_folds() {
        use super::{duplicate_leading_heading_range, title_repeat_has_paragraph};
        use crate::model::{Block, Inline};

        let h1 = |s: &str| Block::heading(1, vec![Inline::Text(s.into())]);
        let p = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
        let title = "Because I could not stop for Death";
        for folded in [
            "Because I could not stop for Death,",
            "BECAUSE I COULD NOT STOP FOR DEATH",
            "because i could not stop for death!",
            "Because I could not stop - for Death",
        ] {
            let heading = [h1(folded), p("He kindly stopped for me.")];
            assert_eq!(duplicate_leading_heading_range(&heading, title), Some(0..1));
            let verse = [p(folded), p("He kindly stopped for me.")];
            assert_eq!(
                duplicate_leading_heading_range(&verse, title),
                None,
                "{folded}"
            );
        }
        let exact = [
            p("  Because I  could not stop\tfor Death "),
            p("He kindly."),
        ];
        let range = duplicate_leading_heading_range(&exact, title).unwrap();
        assert_eq!(range, 0..1);
        assert!(title_repeat_has_paragraph(&exact, &range));

        // Two paragraphs that only together fold to the title stay as well.
        let split = [p("Chapter 1"), p("Loomings."), p("Call me Ishmael.")];
        assert_eq!(
            duplicate_leading_heading_range(&split, "Chapter 1: Loomings"),
            None
        );
        let split_exact = [p("Chapter 1:"), p("Loomings"), p("Call me Ishmael.")];
        assert_eq!(
            duplicate_leading_heading_range(&split_exact, "Chapter 1: Loomings"),
            Some(0..2)
        );
    }

    /// Ornaments beside a heading that repeats the title stay, whichever they are and on either
    /// side, and only the heading goes. A title that is an ornament itself still counts as one.
    #[test]
    fn ornaments_never_hide_or_join_the_heading_that_repeats_the_title() {
        use super::duplicate_leading_heading_range;
        use crate::model::{AssetId, Block, Inline};

        let h1 = |s: &str| Block::heading(1, vec![Inline::Text(s.into())]);
        let p = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
        let image = Block::Image {
            asset_id: AssetId("map.png".into()),
            alt: String::new(),
            caption: None,
        };
        for glyphs in ["· · ·", "❦", "* * *", "⁂", "— — —", "§", "~~~"] {
            let ruby = Block::paragraph(vec![Inline::Ruby {
                base: glyphs.into(),
                annotation: "pause".into(),
            }]);
            for ornament in [ruby, p(glyphs), h1(glyphs), Block::SceneBreak] {
                for (blocks, removed) in [
                    (vec![h1("First"), ornament.clone()], Some(0..1)),
                    (vec![ornament.clone(), h1("First")], Some(1..2)),
                    (
                        vec![
                            image.clone(),
                            ornament.clone(),
                            ornament.clone(),
                            h1("FIRST."),
                        ],
                        Some(3..4),
                    ),
                    (vec![ornament.clone(), h1("Second")], None),
                    (vec![ornament.clone(), p("Body."), h1("First")], None),
                ] {
                    let blocks = [blocks, vec![p("Body.")]].concat();
                    assert_eq!(
                        duplicate_leading_heading_range(&blocks, "First"),
                        removed,
                        "{blocks:?}"
                    );
                }
            }
        }
        for title in ["❦", "* * *", "⁂"] {
            let blocks = [image.clone(), h1(title), p("Body.")];
            assert_eq!(
                duplicate_leading_heading_range(&blocks, title),
                Some(1..2),
                "{title}"
            );
        }
    }

    /// A title is plain text, so a heading with a ruby has a reading that the title cannot keep.
    /// It stays wherever a repeat of the title would go, and a plain repeat beside it still goes.
    #[test]
    fn a_heading_with_a_reading_is_never_a_repeat_of_the_title() {
        use super::duplicate_leading_heading_range;
        use crate::model::{Block, Inline};

        let h1 = |s: &str| Block::heading(1, vec![Inline::Text(s.into())]);
        let p = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
        let ruby = |s: &str| Inline::Ruby {
            base: s.into(),
            annotation: "reading".into(),
        };
        let styles: [fn(Inline) -> Inline; 2] = [
            |inline| inline,
            |inline| Inline::Strong(vec![Inline::Emphasis(vec![inline])]),
        ];
        let split = "Chapter 1: The Arrival";
        for styled in styles {
            let read = |s: &str| Block::heading(1, vec![styled(ruby(s))]);
            for (blocks, title, removed) in [
                (vec![read("東京")], "東京", None),
                (vec![p("❦"), read("東京")], "東京", None),
                (vec![Block::SceneBreak, read("東京")], "東京", None),
                (vec![read("The Arrival")], split, None),
                (vec![h1("Chapter 1"), read("The Arrival")], split, None),
                (vec![read("Chapter 1"), h1("The Arrival")], split, None),
                (vec![h1("東京"), read("東京")], "東京", Some(0..1)),
                (vec![read("❦"), h1("東京")], "東京", Some(1..2)),
            ] {
                let blocks = [blocks, vec![p("Body.")]].concat();
                assert_eq!(
                    duplicate_leading_heading_range(&blocks, title),
                    removed,
                    "{blocks:?}"
                );
            }
        }
    }

    /// Two lines are removed as one title only when both give it words. A line of ornaments beside
    /// a heading stays, and so does a reading over words that the title spells another way.
    #[test]
    fn a_split_title_takes_only_the_lines_that_it_spells_out() {
        use super::duplicate_leading_heading_range;
        use crate::model::{Block, Inline};

        let h1 = |s: &str| Block::heading(1, vec![Inline::Text(s.into())]);
        let p = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
        let ruby = |s: &str| {
            Block::paragraph(vec![Inline::Strong(vec![Inline::Ruby {
                base: s.into(),
                annotation: "pause".into(),
            }])])
        };
        let split = "Chapter 1: The Arrival";
        for (lines, title, removed) in [
            ([h1("First"), ruby("· · ·")], "First", Some(0..1)),
            ([ruby("· · ·"), h1("First")], "First", Some(1..2)),
            ([h1("First"), p("— — —")], "First", Some(0..1)),
            ([p("— — —"), h1("First")], "First", Some(1..2)),
            ([h1("First"), h1("...")], "First", Some(0..1)),
            ([h1("..."), h1("First")], "First", Some(1..2)),
            ([h1("Chapter 1"), h1("The Arrival")], split, Some(0..2)),
            ([h1("Chapter 1."), p("The arrival")], split, Some(0..2)),
            ([p("Chapter 1"), h1("THE ARRIVAL")], split, Some(0..2)),
            ([h1("Chapter 1"), ruby("The Arrival")], split, Some(0..2)),
            ([h1("Chapter 1"), ruby("The arrival!")], split, None),
            ([ruby("CHAPTER 1"), h1("The Arrival")], split, None),
        ] {
            let mut blocks = lines.to_vec();
            blocks.push(p("Body."));
            assert_eq!(
                duplicate_leading_heading_range(&blocks, title),
                removed,
                "{lines:?}"
            );
        }
    }
}

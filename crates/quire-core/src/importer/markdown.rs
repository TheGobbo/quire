use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use crate::images::{MAX_IMAGE_ASSET_BYTES, canonical_image_mime, validate_image_intrinsic_dims};
use crate::importer::budget::{
    count_inline_bytes, count_inline_nodes, count_inline_words, short_path,
};
use crate::importer::postprocess::{
    classify_node, collapse_inline_ws, collapse_ws, is_text_scene_break, normalize_inlines,
    strip_leading_list_bullet,
};
use crate::importer::zip_io::{
    ZipIndex, decode_data_image_uri, decode_text_bytes, guess_mime, has_zip_magic,
    is_decodable_text_bytes, mime_to_ext, percent_decode, read_zip_into, sanitized_filename_stem,
};
use crate::importer::{ImportContext, ImportError, Importer};
use crate::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, PageDirection,
    SourceFormat, SourceWritingMode, Work, WorkMetadata, is_rtl_language,
};
use crate::pdf::is_pdf_bytes;
use crate::warning_classify::{ImportSplitRule, StructuredWarning, WarningCode};

const MAX_QUOTE_DEPTH: usize = 8;
const MAX_INLINE_DEPTH: usize = 16;
const MAX_FOOTNOTE_DEFS: usize = 10_000;
const MAX_TITLE_CHARS: usize = 500;
const MAX_TABLE_COLUMNS: usize = 64;
const MAX_HTML_TAG_NAME_BYTES: usize = 16;

/// Deterministic CommonMark book-subset importer (`.md`, `.markdown`).
///
/// Pure Rust `std` parser with linear-time scanning, explicit YAML frontmatter support, ATX &
/// Setext headings with prose-guarded two-tier `#` Parts + `##` Chapters splitting (`F-2`),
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
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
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
            ImportError::InvalidStructure(
                "Markdown ZIP bundle does not contain manuscript.md or a single root .md file"
                    .into(),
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
        return Err(ImportError::InvalidStructure(
            "Markdown file contains no readable content".into(),
        ));
    }

    // 4. Split headings into Work.tree with canonical `Block::Heading.level` (`2..=6`).
    let has_fm_title = frontmatter.title.is_some();
    let mut work_title = frontmatter.title.unwrap_or_else(|| fallback_title.clone());
    let BuiltMdTree {
        tree,
        split_rule,
        part_count,
        section_count,
        no_headings,
        untitled_chapters,
    } = build_tree_from_md_blocks(
        md_blocks,
        has_fm_title,
        frontmatter.structure_hint,
        &mut work_title,
        ctx,
    )?;

    // Truncate overly long titles safely (matching EpubImporter).
    if work_title.chars().count() > MAX_TITLE_CHARS {
        let orig_len = work_title.chars().count();
        let mut truncated: String = work_title.chars().take(MAX_TITLE_CHARS - 1).collect();
        truncated.push('…');
        work_title = truncated;
        ctx.warnings
            .push_structured_summary(StructuredWarning::import_title_truncated(
                orig_len,
                MAX_TITLE_CHARS,
            ));
    }

    // 5. Emit deduplicated summary diagnostics for stripped/flattened constructs & structure.
    if state.stats.links_stripped > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::markdown_links_stripped(
                state.stats.links_stripped,
            ));
    }
    if state.stats.nested_lists_flattened > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::markdown_nested_lists_flattened(
                state.stats.nested_lists_flattened,
            ));
    }
    if state.stats.code_blocks_flattened > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::markdown_code_blocks_flattened(
                state.stats.code_blocks_flattened,
            ));
    }
    if state.stats.strikethrough_flattened > 0 {
        ctx.warnings
            .push_structured_summary(StructuredWarning::markdown_strikethrough_flattened(
                state.stats.strikethrough_flattened,
            ));
    }
    if untitled_chapters > 0 {
        let msg = if untitled_chapters == 1 {
            "1 chapter had an empty heading and was titled 'Chapter 1'.".to_string()
        } else {
            format!(
                "{untitled_chapters} chapters had empty headings and were assigned numbered Chapter titles."
            )
        };
        ctx.warnings.push_structured_summary(StructuredWarning::new(
            WarningCode::General,
            msg,
            None,
        ));
    }
    ctx.warnings
        .push_structured_summary(StructuredWarning::import_structure_summary(
            SourceFormat::Markdown,
            split_rule,
            part_count,
            section_count,
        ));
    if no_headings {
        ctx.warnings
            .push_structured_summary(StructuredWarning::import_no_headings_single_chapter(
                SourceFormat::Markdown,
            ));
    }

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
        tree,
        assets: state.assets,
        source_format: Some(SourceFormat::Markdown),
        source_page_direction,
        source_writing_mode,
        ..Work::default()
    };
    Ok(work)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MdStructureHint {
    Parts,
    Flat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MdDirection {
    Ltr,
    Rtl,
    VerticalRl,
}

#[derive(Default)]
struct Frontmatter {
    title: Option<String>,
    authors: Vec<String>,
    language: Option<String>,
    structure_hint: Option<MdStructureHint>,
    dir: Option<MdDirection>,
}

fn parse_md_direction(raw: &str) -> Option<MdDirection> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "rtl" => Some(MdDirection::Rtl),
        "ltr" => Some(MdDirection::Ltr),
        "vertical-rl" | "vertical_rl" | "ttb-rl" => Some(MdDirection::VerticalRl),
        _ => None,
    }
}

struct ActiveBlockScalar {
    key: String,
    parent_indent: usize,
    lines: Vec<String>,
}

fn finish_yaml_block_scalar(fm: &mut Frontmatter, scalar: ActiveBlockScalar) {
    let joined = collapse_ws(&scalar.lines.join(" "));
    if joined.is_empty() {
        return;
    }
    match scalar.key.as_str() {
        "title" => {
            fm.title = Some(joined);
        }
        "author" | "authors" => {
            fm.authors.push(joined);
        }
        "lang" | "language" => {
            fm.language = Some(joined);
        }
        "dir" | "direction" => {
            if let Some(d) = parse_md_direction(&joined) {
                fm.dir = Some(d);
            }
        }
        "writing-mode" | "writing_mode"
            if parse_md_direction(&joined) == Some(MdDirection::VerticalRl) =>
        {
            fm.dir = Some(MdDirection::VerticalRl);
        }
        _ => {}
    }
}

fn looks_like_yaml_mapping_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    let mut i = 1usize;
    while i < bytes.len()
        && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
    {
        i += 1;
    }
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    bytes.get(i) == Some(&b':') && !line[i..].starts_with("://")
}

fn parse_frontmatter(lines: &[&str], ctx: &mut ImportContext<'_>) -> (Frontmatter, usize) {
    let Some(&first) = lines.first() else {
        return (Frontmatter::default(), 0);
    };
    if first.trim_end() != "---" {
        return (Frontmatter::default(), 0);
    }
    // Only enter YAML frontmatter when line 2 is a non-empty YAML mapping key (`key:`),
    // or a YAML comment (`# ...`) directly followed (without blank lines) by a mapping key.
    // A leading `---` followed by a blank line, `# Heading`, or prose is a thematic break,
    // never frontmatter that could silently drop manuscript text.
    let mut first_key_idx = 1usize;
    while let Some(&candidate) = lines.get(first_key_idx) {
        if candidate.trim_start().starts_with('#') {
            first_key_idx += 1;
        } else {
            break;
        }
    }
    let Some(&first_mapping) = lines.get(first_key_idx) else {
        return (Frontmatter::default(), 0);
    };
    if !looks_like_yaml_mapping_line(first_mapping) {
        return (Frontmatter::default(), 0);
    }
    let Some(close_rel) = lines[1..]
        .iter()
        .position(|l| matches!(l.trim_end(), "---" | "..."))
    else {
        ctx.warnings
            .push_structured_summary(StructuredWarning::markdown_malformed_frontmatter());
        return (Frontmatter::default(), 0);
    };
    let fm_lines = &lines[1..1 + close_rel];
    let after_fence = close_rel + 2;
    let mut fm = Frontmatter::default();
    let mut active_list_key: Option<String> = None;
    let mut active_block_scalar: Option<ActiveBlockScalar> = None;
    let mut saw_blank_outside_scalar = false;
    let mut saw_known_meta_key = false;

    for &raw in fm_lines {
        let trimmed = raw.trim();
        let line_indent = yaml_leading_indent(raw);

        if let Some(ref mut scalar) = active_block_scalar {
            if trimmed.is_empty() || line_indent > scalar.parent_indent {
                if !trimmed.is_empty()
                    && matches!(
                        scalar.key.as_str(),
                        "title" | "author" | "authors" | "lang" | "language"
                    )
                {
                    scalar.lines.push(trimmed.to_string());
                }
                continue;
            }
            if let Some(done) = active_block_scalar.take() {
                finish_yaml_block_scalar(&mut fm, done);
            }
        }

        if trimmed.is_empty() {
            saw_blank_outside_scalar = true;
            continue;
        }
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(item_raw) = trimmed.strip_prefix("- ") {
            let Some(ref key) = active_list_key else {
                if !saw_blank_outside_scalar || saw_known_meta_key {
                    ctx.warnings.push_structured_summary(
                        StructuredWarning::markdown_malformed_frontmatter(),
                    );
                }
                return (Frontmatter::default(), 0);
            };
            if matches!(key.as_str(), "author" | "authors") {
                let val = unquote_yaml_scalar(item_raw);
                if !val.is_empty() {
                    fm.authors.push(val);
                }
            }
            continue;
        }
        // Reject non-list lines without a valid `key: value` pair, returning 0 so manuscript
        // prose between leading `---` and a later `---` scene break is never silently lost (P5-02).
        let Some((key_raw, val_raw)) = trimmed.split_once(':') else {
            if !saw_blank_outside_scalar || saw_known_meta_key {
                ctx.warnings
                    .push_structured_summary(StructuredWarning::markdown_malformed_frontmatter());
            }
            return (Frontmatter::default(), 0);
        };
        let key = key_raw.trim().to_ascii_lowercase();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            if !saw_blank_outside_scalar || saw_known_meta_key {
                ctx.warnings
                    .push_structured_summary(StructuredWarning::markdown_malformed_frontmatter());
            }
            return (Frontmatter::default(), 0);
        }
        if matches!(
            key.as_str(),
            "title"
                | "author"
                | "authors"
                | "lang"
                | "language"
                | "quire_structure"
                | "subtitle"
                | "date"
                | "publisher"
                | "isbn"
                | "description"
                | "abstract"
                | "tags"
                | "keywords"
                | "dir"
                | "direction"
                | "writing-mode"
                | "writing_mode"
        ) {
            saw_known_meta_key = true;
        }
        let val_trim = val_raw.trim();
        if val_trim.is_empty() {
            active_list_key = Some(key);
            continue;
        }
        active_list_key = None;
        if is_yaml_block_scalar(val_trim) {
            active_block_scalar = Some(ActiveBlockScalar {
                key,
                parent_indent: line_indent,
                lines: Vec::new(),
            });
            continue;
        }
        match key.as_str() {
            "title" => {
                let s = unquote_yaml_scalar(val_trim);
                if !s.is_empty() {
                    fm.title = Some(s);
                }
            }
            "author" | "authors" => {
                if val_trim.starts_with('[') && val_trim.ends_with(']') {
                    let inner = &val_trim[1..val_trim.len() - 1];
                    for part in split_yaml_inline_list(inner) {
                        let s = unquote_yaml_scalar(&part);
                        if !s.is_empty() {
                            fm.authors.push(s);
                        }
                    }
                } else {
                    let s = unquote_yaml_scalar(val_trim);
                    if !s.is_empty() {
                        fm.authors.push(s);
                    }
                }
            }
            "lang" | "language" => {
                let s = unquote_yaml_scalar(val_trim);
                if !s.is_empty() {
                    fm.language = Some(s);
                }
            }
            "quire_structure" => {
                let s = unquote_yaml_scalar(val_trim).to_ascii_lowercase();
                fm.structure_hint = match s.as_str() {
                    "parts" => Some(MdStructureHint::Parts),
                    "flat" => Some(MdStructureHint::Flat),
                    _ => None,
                };
            }
            "dir" | "direction" => {
                let s = unquote_yaml_scalar(val_trim);
                if let Some(d) = parse_md_direction(&s) {
                    fm.dir = Some(d);
                }
            }
            "writing-mode" | "writing_mode" => {
                let s = unquote_yaml_scalar(val_trim);
                if parse_md_direction(&s) == Some(MdDirection::VerticalRl) {
                    fm.dir = Some(MdDirection::VerticalRl);
                }
            }
            _ => {}
        }
    }

    if let Some(done) = active_block_scalar.take() {
        finish_yaml_block_scalar(&mut fm, done);
    }

    if saw_blank_outside_scalar && !saw_known_meta_key {
        return (Frontmatter::default(), 0);
    }

    (fm, after_fence)
}

fn yaml_leading_indent(line: &str) -> usize {
    line.bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .map(|b| if b == b'\t' { 2 } else { 1 })
        .sum()
}

fn is_yaml_block_scalar(val: &str) -> bool {
    let header = val.split('#').next().unwrap_or(val).trim();
    let Some(rest) = header
        .strip_prefix('|')
        .or_else(|| header.strip_prefix('>'))
    else {
        return false;
    };
    rest.len() <= 2 && rest.bytes().all(|b| matches!(b, b'-' | b'+' | b'1'..=b'9'))
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push(' '),
                    Some('t') => out.push(' '),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return collapse_ws(&out);
    }
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        let inner = &s[1..s.len() - 1];
        return collapse_ws(&inner.replace("''", "'"));
    }
    collapse_ws(s)
}

fn split_yaml_inline_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote == Some('"') {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            cur.push(ch);
        } else if ch == ',' {
            items.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        items.push(cur);
    }
    items
}

fn prescan_footnotes(lines: &[&str]) -> (HashMap<String, String>, Vec<bool>) {
    let mut defs: HashMap<String, String> = HashMap::new();
    let mut consumed = vec![false; lines.len()];
    let mut i = 0usize;
    let mut active_fence: Option<(char, usize)> = None;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fch, flen)) = active_fence {
            if is_closing_fence(line, fch, flen) {
                active_fence = None;
            }
            i += 1;
            continue;
        }
        if let Some((fch, flen)) = parse_opening_fence(line) {
            active_fence = Some((fch, flen));
            i += 1;
            continue;
        }

        if let Some((id, first_rest)) = parse_footnote_def_start(line) {
            consumed[i] = true;
            let mut body_parts: Vec<String> = Vec::new();
            let trimmed_first = first_rest.trim();
            if !trimmed_first.is_empty() {
                body_parts.push(trimmed_first.to_string());
            }
            i += 1;
            // Collect indented continuation lines (4 spaces or leading tab), including blank
            // lines that are followed by further indented continuation lines.
            while i < lines.len() {
                if let Some(cont) = strip_footnote_continuation(lines[i]) {
                    consumed[i] = true;
                    let t = cont.trim();
                    if !t.is_empty() {
                        body_parts.push(t.to_string());
                    }
                    i += 1;
                } else if lines[i].trim().is_empty() {
                    let mut look = i + 1;
                    while look < lines.len() && lines[look].trim().is_empty() {
                        look += 1;
                    }
                    if look < lines.len() && strip_footnote_continuation(lines[look]).is_some() {
                        for slot in &mut consumed[i..look] {
                            *slot = true;
                        }
                        i = look;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            if defs.len() < MAX_FOOTNOTE_DEFS {
                let body = body_parts.join("\n");
                defs.entry(id).or_insert(body);
            }
            continue;
        }
        i += 1;
    }

    (defs, consumed)
}

fn parse_footnote_def_start(line: &str) -> Option<(String, &str)> {
    let trimmed = strip_up_to_3_spaces(line)?;
    let after = trimmed.strip_prefix("[^")?;
    let search_bytes = &after.as_bytes()[..after.len().min(130)];
    let close = search_bytes.windows(2).position(|w| w == b"]:")?;
    let label = &after[..close];
    if label.is_empty()
        || label.len() > 128
        || label
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return None;
    }
    Some((label.to_string(), &after[close + 2..]))
}

fn strip_footnote_continuation(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix('\t') {
        Some(rest)
    } else {
        line.strip_prefix("    ")
    }
}

#[derive(Default)]
struct MdStats {
    links_stripped: usize,
    nested_lists_flattened: usize,
    code_blocks_flattened: usize,
    strikethrough_flattened: usize,
}

enum MdBlock {
    Heading {
        source_level: u8,
        inlines: Vec<Inline>,
        plain: String,
        explicit_kind: Option<NodeKind>,
    },
    Block(Block),
}

fn is_standalone_html_comment(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("<!--") else {
        return false;
    };
    let Some(close_pos) = rest.find("-->") else {
        return false;
    };
    close_pos + 3 == rest.len()
}

/// Returns `true` when `line` starts a multi-line HTML comment block (`<!--` without a closing
/// `-->` on the same line, `R4-15`).
fn starts_multiline_html_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix("<!--") else {
        return false;
    };
    !rest.contains("-->")
}

fn parse_quire_kind_comment(line: &str) -> Option<NodeKind> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let val = inner.strip_prefix("quire:kind=")?.trim();
    match val {
        "front_matter" => Some(NodeKind::FrontMatter),
        "back_matter" => Some(NodeKind::BackMatter),
        "chapter" => Some(NodeKind::Chapter),
        _ => None,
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

impl<'a> MdParseState<'a> {
    fn parse_blocks(
        &mut self,
        lines: &[&str],
        consumed: Option<&[bool]>,
        depth: usize,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<MdBlock>, ImportError> {
        let mut out: Vec<MdBlock> = Vec::new();
        let mut i = 0usize;

        while i < lines.len() {
            if consumed.is_some_and(|c| c[i]) {
                i += 1;
                continue;
            }
            let line = lines[i];
            if line.trim().is_empty() {
                i += 1;
                continue;
            }

            // 1. Fenced code block (``` or ~~~) -> BlockQuote of plain paragraphs with LineBreaks.
            if let Some((fch, flen)) = parse_opening_fence(line) {
                i += 1;
                let mut code_lines: Vec<&str> = Vec::new();
                while i < lines.len() {
                    if is_closing_fence(lines[i], fch, flen) {
                        i += 1;
                        break;
                    }
                    code_lines.push(lines[i]);
                    i += 1;
                }
                self.stats.code_blocks_flattened += 1;
                let quote_blocks = build_code_quote_blocks(&code_lines, ctx)?;
                if !quote_blocks.is_empty() {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(Block::BlockQuote(quote_blocks)));
                }
                continue;
            }

            // 1b. Standalone HTML comment (`<!-- quire:kind=... -->` or editorial note, `R3-11`).
            if depth == 0 && is_standalone_html_comment(line) {
                if let Some(kind) = parse_quire_kind_comment(line)
                    && let Some(MdBlock::Heading { explicit_kind, .. }) = out.last_mut()
                    && explicit_kind.is_none()
                {
                    *explicit_kind = Some(kind);
                }
                i += 1;
                continue;
            }

            // 1c. Multi-line HTML comment block (`<!--\n...\n-->`, `R4-15`).
            if starts_multiline_html_comment(line) {
                i += 1;
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let cur = lines[i];
                    i += 1;
                    if cur.contains("-->") {
                        break;
                    }
                }
                continue;
            }

            // 2. ATX Heading (#..######).
            if let Some((level, raw_text)) = parse_atx_heading(line) {
                let mut pending_imgs = Vec::new();
                let inlines = self.parse_inlines(raw_text, 0, &mut pending_imgs, ctx)?;
                let mut plain = String::new();
                for inl in &inlines {
                    inl.plain_text(&mut plain);
                }
                let plain = collapse_ws(&plain);
                let had_imgs = !pending_imgs.is_empty();
                for img in pending_imgs {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(img));
                }
                if !plain.is_empty() || (depth == 0 && level <= 2 && !had_imgs) {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Heading {
                        source_level: level,
                        inlines,
                        plain,
                        explicit_kind: None,
                    });
                }
                i += 1;
                continue;
            }

            // 3. Thematic break (---, ***, ___).
            if is_thematic_break(line) {
                ctx.content_budget.add_blocks(1)?;
                out.push(MdBlock::Block(Block::SceneBreak));
                i += 1;
                continue;
            }

            // 4. Blockquote (`> `).
            if parse_blockquote_line(line).is_some() {
                let mut q_lines: Vec<&str> = Vec::new();
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    if let Some(inner) = parse_blockquote_line(lines[i]) {
                        q_lines.push(inner);
                        i += 1;
                    } else {
                        break;
                    }
                }
                if depth < MAX_QUOTE_DEPTH {
                    let inner_md = self.parse_blocks(&q_lines, None, depth + 1, ctx)?;
                    let inner_blocks: Vec<Block> = inner_md
                        .into_iter()
                        .map(|mb| match mb {
                            MdBlock::Heading {
                                source_level,
                                inlines,
                                ..
                            } => Block::heading(source_level.clamp(2, 6), inlines),
                            MdBlock::Block(b) => b,
                        })
                        .collect();
                    if !inner_blocks.is_empty() {
                        ctx.content_budget.add_blocks(1)?;
                        out.push(MdBlock::Block(Block::BlockQuote(inner_blocks)));
                    }
                } else {
                    // Beyond max nesting depth, strip remaining `>` prefixes and emit plain paragraph.
                    let flat: Vec<&str> = q_lines
                        .into_iter()
                        .map(|l| l.trim_start_matches(['>', ' ']))
                        .filter(|l| !l.trim().is_empty())
                        .collect();
                    if !flat.is_empty() {
                        let mut pending_imgs = Vec::new();
                        let inlines = self.parse_paragraph_lines(&flat, &mut pending_imgs, ctx)?;
                        if !inlines.is_empty() {
                            ctx.content_budget.add_blocks(1)?;
                            out.push(MdBlock::Block(Block::paragraph(inlines)));
                        }
                        for img in pending_imgs {
                            ctx.content_budget.add_blocks(1)?;
                            out.push(MdBlock::Block(img));
                        }
                    }
                }
                continue;
            }

            // 5. GFM Pipe Table (header row with `|` + delimiter row).
            if i + 1 < lines.len()
                && consumed.is_none_or(|c| !c[i + 1])
                && let Some(col_count) = detect_gfm_table(lines[i], lines[i + 1])
            {
                let effective_cols = col_count.min(MAX_TABLE_COLUMNS);
                if col_count > MAX_TABLE_COLUMNS {
                    ctx.warnings.push_structured_summary(
                        StructuredWarning::markdown_complex_table_truncated(
                            col_count,
                            MAX_TABLE_COLUMNS,
                        ),
                    );
                }
                let mut table_imgs: Vec<Block> = Vec::new();
                ctx.content_budget.add_blocks(1)?;
                ctx.content_budget.add_inlines(effective_cols.max(1))?;
                let raw_headers = split_table_row_capped(lines[i], effective_cols);
                let mut headers: Vec<Vec<Inline>> = Vec::with_capacity(effective_cols);
                for c in 0..effective_cols {
                    let cell = raw_headers.get(c).map(String::as_str).unwrap_or("");
                    headers.push(self.parse_inlines(cell.trim(), 0, &mut table_imgs, ctx)?);
                }
                i += 2;
                let mut rows: Vec<Vec<Vec<Inline>>> = Vec::new();
                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let row_line = lines[i];
                    if row_line.trim().is_empty()
                        || !row_line.contains('|')
                        || parse_atx_heading(row_line).is_some()
                        || parse_opening_fence(row_line).is_some()
                        || parse_blockquote_line(row_line).is_some()
                    {
                        break;
                    }
                    // Bill every parsed row and its full rendered column footprint against
                    // `ImportContentBudget` without padding short/blank `|` rows in memory
                    // (Typst `emit_table` handles jagged rows cleanly).
                    ctx.content_budget.add_blocks(1)?;
                    ctx.content_budget.add_inlines(effective_cols.max(1))?;
                    let raw_cells = split_table_row_capped(row_line, effective_cols);
                    let row_len = raw_cells.len().min(effective_cols);
                    let mut row: Vec<Vec<Inline>> = Vec::with_capacity(row_len);
                    for cell in raw_cells.iter().take(row_len) {
                        row.push(self.parse_inlines(cell.trim(), 0, &mut table_imgs, ctx)?);
                    }
                    rows.push(row);
                    i += 1;
                }
                out.push(MdBlock::Block(Block::Table { headers, rows }));
                for img in table_imgs {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(img));
                }
                continue;
            }

            // 6. Lists (unordered `- `, `* `, `+ ` or ordered `1. `, `1) `).
            if let Some(first_item) = parse_list_marker(line)
                && first_item.indent <= 3
            {
                let ordered = first_item.ordered;
                let start_number = first_item.start_number;
                let base_indent = first_item.indent;
                let mut raw_items: Vec<Vec<String>> = vec![vec![first_item.rest.to_string()]];
                i += 1;

                while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                    let cur = lines[i];
                    if cur.trim().is_empty() {
                        // A blank line ends the list unless immediately followed by another item
                        // of the same list (loose list) or an indented nested list item.
                        let mut look = i + 1;
                        while look < lines.len()
                            && consumed.is_none_or(|c| !c[look])
                            && lines[look].trim().is_empty()
                        {
                            look += 1;
                        }
                        if look < lines.len()
                            && consumed.is_none_or(|c| !c[look])
                            && !is_thematic_break(lines[look])
                            && let Some(next_item) = parse_list_marker(lines[look])
                            && (next_item.indent >= base_indent + 2
                                || (next_item.indent <= base_indent + 1
                                    && next_item.ordered == ordered))
                        {
                            i = look;
                            continue;
                        }
                        break;
                    }
                    if is_thematic_break(cur)
                        || parse_atx_heading(cur).is_some()
                        || parse_opening_fence(cur).is_some()
                        || parse_blockquote_line(cur).is_some()
                    {
                        break;
                    }
                    if let Some(next_item) = parse_list_marker(cur) {
                        if next_item.indent >= base_indent + 2 {
                            self.stats.nested_lists_flattened += 1;
                            raw_items.push(vec![next_item.rest.to_string()]);
                            i += 1;
                            continue;
                        }
                        if next_item.ordered == ordered && next_item.indent <= 3 {
                            raw_items.push(vec![next_item.rest.to_string()]);
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    // Space- or tab-indented continuation line joins the current list item.
                    if cur.starts_with(' ') || cur.starts_with('\t') {
                        if let Some(last) = raw_items.last_mut() {
                            last.push(cur.trim().to_string());
                        }
                        i += 1;
                        continue;
                    }
                    break;
                }

                let mut parsed_items: Vec<Vec<Inline>> = Vec::with_capacity(raw_items.len());
                let mut list_images: Vec<Block> = Vec::new();
                for item_lines in raw_items {
                    let refs: Vec<&str> = item_lines.iter().map(String::as_str).collect();
                    let mut inlines = self.parse_paragraph_lines(&refs, &mut list_images, ctx)?;
                    strip_leading_list_bullet(&mut inlines);
                    if !inlines.is_empty() {
                        parsed_items.push(inlines);
                    }
                }
                if !parsed_items.is_empty() {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(if ordered {
                        Block::ordered_list(parsed_items, start_number, None)
                    } else {
                        Block::list(false, parsed_items)
                    }));
                }
                for img in list_images {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(img));
                }
                continue;
            }

            // 7. Paragraph or Setext heading (`===` / `---`).
            //    Note: leading tabs / 4-space indents stay normal manuscript prose!
            let mut para_lines: Vec<&str> = vec![line];
            i += 1;
            let mut setext_level: Option<u8> = None;

            while i < lines.len() && consumed.is_none_or(|c| !c[i]) {
                let cur = lines[i];
                if cur.trim().is_empty() {
                    break;
                }
                if let Some(lvl) = parse_setext_underline(cur) {
                    setext_level = Some(lvl);
                    i += 1;
                    break;
                }
                if parse_opening_fence(cur).is_some()
                    || (depth == 0 && is_standalone_html_comment(cur))
                    || starts_multiline_html_comment(cur)
                    || parse_atx_heading(cur).is_some()
                    || is_thematic_break(cur)
                    || parse_blockquote_line(cur).is_some()
                    || parse_list_marker(cur).is_some_and(|m| m.can_interrupt_paragraph())
                {
                    break;
                }
                if i + 1 < lines.len()
                    && consumed.is_none_or(|c| !c[i + 1])
                    && detect_gfm_table(cur, lines[i + 1]).is_some()
                {
                    break;
                }
                para_lines.push(cur);
                i += 1;
            }

            if let Some(lvl) = setext_level {
                let joined = para_lines
                    .iter()
                    .map(|l| l.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut pending_imgs = Vec::new();
                let inlines = self.parse_inlines(&joined, 0, &mut pending_imgs, ctx)?;
                let mut plain = String::new();
                for inl in &inlines {
                    inl.plain_text(&mut plain);
                }
                let plain = collapse_ws(&plain);
                for img in pending_imgs {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(img));
                }
                if !plain.is_empty() {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Heading {
                        source_level: lvl,
                        inlines,
                        plain,
                        explicit_kind: None,
                    });
                }
                continue;
            }

            // Check standalone single-image paragraph (`![alt](src "caption")`).
            if para_lines.len() == 1
                && let Some((alt, src, caption)) = parse_standalone_md_image(para_lines[0].trim())
            {
                if let Some(img_block) = self.ingest_md_image(&alt, &src, caption, ctx)? {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(img_block));
                }
                continue;
            }

            let mut pending_imgs = Vec::new();
            let inlines = self.parse_paragraph_lines(&para_lines, &mut pending_imgs, ctx)?;
            if !inlines.is_empty() {
                let mut plain = String::new();
                for inl in &inlines {
                    inl.plain_text(&mut plain);
                }
                if inlines.len() == 1
                    && matches!(&inlines[0], Inline::Text(_))
                    && is_text_scene_break(&plain)
                {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(Block::SceneBreak));
                } else {
                    ctx.content_budget.add_blocks(1)?;
                    out.push(MdBlock::Block(Block::paragraph(inlines)));
                }
            }
            for img in pending_imgs {
                ctx.content_budget.add_blocks(1)?;
                out.push(MdBlock::Block(img));
            }
        }

        Ok(out)
    }

    fn parse_paragraph_lines(
        &mut self,
        lines: &[&str],
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<Inline>, ImportError> {
        // Join consecutive physical lines into one paragraph string before inline parsing so
        // spans (`*em*`, `**strong**`, `[link](url)`, `` `code` ``) work across soft wraps.
        // Because top-level input was split on `\n`, `\n` inside `joined` uniquely marks an
        // explicit CommonMark hard line break (two trailing spaces or unescaped trailing `\`).
        let mut joined = String::with_capacity(lines.iter().map(|l| l.len() + 1).sum());
        let mut pending_sep: Option<char> = None;
        for (idx, &raw_line) in lines.iter().enumerate() {
            let is_last = idx + 1 == lines.len();
            let (content, hard_break) = if !is_last {
                if let Some(stripped) = raw_line.strip_suffix('\\') {
                    // Only a hard break if not an escaped backslash (`\\`).
                    let trailing_slashes =
                        stripped.bytes().rev().take_while(|&b| b == b'\\').count();
                    if trailing_slashes.is_multiple_of(2) {
                        (stripped.trim(), true)
                    } else {
                        (raw_line.trim(), false)
                    }
                } else if raw_line.ends_with("  ") {
                    (raw_line.trim(), true)
                } else {
                    (raw_line.trim(), false)
                }
            } else {
                (raw_line.trim(), false)
            };

            if !content.is_empty() {
                if let Some(sep) = pending_sep.take() {
                    joined.push(sep);
                }
                joined.push_str(content);
            }
            if !is_last && !joined.is_empty() && pending_sep != Some('\n') {
                pending_sep = Some(if hard_break { '\n' } else { ' ' });
            }
        }
        if joined.is_empty() {
            return Ok(Vec::new());
        }
        let all_inlines = self.parse_inlines(&joined, 0, pending_imgs, ctx)?;
        Ok(normalize_inlines(all_inlines))
    }

    fn parse_inlines(
        &mut self,
        input: &str,
        depth: usize,
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Vec<Inline>, ImportError> {
        if depth >= MAX_INLINE_DEPTH {
            let cleaned = collapse_inline_ws(input);
            if cleaned.is_empty() {
                return Ok(Vec::new());
            }
            ctx.content_budget.add_inlines(1)?;
            ctx.content_budget.add_text_words(&cleaned)?;
            return Ok(vec![Inline::Text(cleaned)]);
        }

        let mut out: Vec<Inline> = Vec::new();
        let bytes = input.as_bytes();
        let mut memo = InlineScanMemo::new(bytes.len());
        let mut i = 0usize;
        let mut text_start = 0usize;

        let flush_plain = |out: &mut Vec<Inline>,
                           src: &str,
                           start: usize,
                           end: usize,
                           ctx: &mut ImportContext<'_>|
         -> Result<(), ImportError> {
            if start < end {
                let slice = &src[start..end];
                let cleaned = collapse_inline_ws(slice);
                if !cleaned.is_empty() {
                    push_text(out, &cleaned, ctx)?;
                }
            }
            Ok(())
        };

        while i < bytes.len() {
            memo.charge_steps(1, ctx)?;
            let b = bytes[i];
            match b {
                // Explicit hard line break injected by `parse_paragraph_lines`.
                b'\n' => {
                    flush_plain(&mut out, input, text_start, i, ctx)?;
                    ctx.content_budget.add_inlines(1)?;
                    out.push(Inline::LineBreak);
                    i += 1;
                    text_start = i;
                }
                // Backslash escape for ASCII punctuation.
                b'\\' if i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() => {
                    flush_plain(&mut out, input, text_start, i, ctx)?;
                    let escaped_char = &input[i + 1..i + 2];
                    push_text(&mut out, escaped_char, ctx)?;
                    i += 2;
                    text_start = i;
                }
                // HTML5 named and numeric character references (O(1) bounded lookahead, P5-03).
                b'&' => {
                    if let Some((decoded, consumed_len)) = decode_html_entity_at(&input[i..]) {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        let mut buf = [0u8; 4];
                        let s = decoded.encode_utf8(&mut buf);
                        // Filter decoded entities through the same control-char / BOM / whitespace
                        // policy as plain text (`W5-04`) so XML-illegal chars never enter the AST.
                        let cleaned = collapse_inline_ws(s);
                        if !cleaned.is_empty() {
                            push_text(&mut out, &cleaned, ctx)?;
                        }
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Inline code span `` `...` ``.
                b'`' => {
                    let tick_count = bytes[i..].iter().take_while(|&&c| c == b'`').count();
                    memo.charge_steps(tick_count, ctx)?;
                    if let Some(close_abs) =
                        find_closing_ticks_memo(input, i + tick_count, tick_count, &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        let mut code = &input[i + tick_count..close_abs];
                        if code.len() >= 2
                            && code.starts_with(' ')
                            && code.ends_with(' ')
                            && code.bytes().any(|c| c != b' ')
                        {
                            code = &code[1..code.len() - 1];
                        }
                        let cleaned = collapse_inline_ws(code);
                        if !cleaned.is_empty() {
                            push_text(&mut out, &cleaned, ctx)?;
                        }
                        i = close_abs + tick_count;
                        text_start = i;
                    } else {
                        i += tick_count;
                    }
                }
                // Inline image `![alt](src "title")`.
                b'!' if i + 1 < bytes.len() && bytes[i + 1] == b'[' => {
                    if let Some(img) = parse_inline_md_image_memo(input, i, &mut memo, ctx)? {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if let Some(img_block) =
                            self.ingest_md_image(&img.alt, &img.url, img.caption, ctx)?
                        {
                            pending_imgs.push(img_block);
                        }
                        i += img.consumed;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Footnote `[^id]` or link `[label](url)`.
                b'[' => {
                    if let Some((label, consumed_len)) = parse_footnote_ref(&input[i..]) {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if let Some(cached) = self.footnote_cache.get(label) {
                            ctx.content_budget.add_inlines(1)?;
                            if !cached.inlines.is_empty() {
                                ctx.content_budget.add_inlines(cached.inline_count)?;
                                ctx.content_budget.add_words(cached.word_count)?;
                                ctx.content_budget.add_text_bytes(cached.text_bytes)?;
                                out.push(Inline::Footnote(cached.inlines.clone()));
                            }
                        } else if let Some(def_body) = self.footnote_defs.get(label) {
                            if self.active_footnotes.contains(label) {
                                self.footnote_cycle_seen = true;
                            } else {
                                ctx.content_budget.add_inlines(1)?;
                                self.active_footnotes.insert(label.to_string());
                                let prev_cycle =
                                    std::mem::replace(&mut self.footnote_cycle_seen, false);
                                let imgs_before = pending_imgs.len();
                                let fn_lines: Vec<&str> = def_body.split('\n').collect();
                                let mut fn_inlines = Vec::new();
                                for (idx, fl) in fn_lines.iter().enumerate() {
                                    let part = self.parse_inlines(
                                        fl.trim(),
                                        depth + 1,
                                        pending_imgs,
                                        ctx,
                                    )?;
                                    append_merged_inlines(&mut fn_inlines, part);
                                    if idx + 1 < fn_lines.len() && !fn_inlines.is_empty() {
                                        ctx.content_budget.add_inlines(1)?;
                                        fn_inlines.push(Inline::LineBreak);
                                    }
                                }
                                self.active_footnotes.remove(label);
                                let hit_cycle = self.footnote_cycle_seen;
                                self.footnote_cycle_seen = prev_cycle || hit_cycle;
                                let fn_inlines = normalize_inlines(fn_inlines);
                                if !hit_cycle && pending_imgs.len() == imgs_before {
                                    let cached = CachedFootnote {
                                        inline_count: count_inline_nodes(&fn_inlines),
                                        word_count: count_inline_words(&fn_inlines),
                                        text_bytes: count_inline_bytes(&fn_inlines),
                                        inlines: fn_inlines.clone(),
                                    };
                                    self.footnote_cache.insert(label.to_string(), cached);
                                }
                                if !fn_inlines.is_empty() {
                                    out.push(Inline::Footnote(fn_inlines));
                                }
                            }
                        } else {
                            ctx.warnings.push_structured_with(|| {
                                StructuredWarning::markdown_unresolved_footnote(label.to_string())
                            });
                            push_text(&mut out, &input[i..i + consumed_len], ctx)?;
                        }
                        i += consumed_len;
                        text_start = i;
                    } else if let Some((label_str, url, consumed_len)) =
                        parse_inline_md_link_memo(input, i, &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        if !url.trim().is_empty() {
                            self.stats.links_stripped += 1;
                        }
                        let label_inlines =
                            self.parse_inlines(label_str, depth + 1, pending_imgs, ctx)?;
                        append_merged_inlines(&mut out, label_inlines);
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Inline HTML comment (`<!-- ... -->`, `R4-15`) or inline HTML book subset
                // (`<br>`, `<sup>`, `<sub>`, `<em>`/`<i>`, `<strong>`/`<b>`, `<ruby><rt>`, `<s>`/`<del>`).
                b'<' => {
                    if let Some(after_open) = input[i..].strip_prefix("<!--")
                        && let Some(close_rel) = after_open.find("-->")
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        i += 4 + close_rel + 3;
                        text_start = i;
                    } else if let Some((html_inlines, consumed_len)) =
                        self.try_parse_inline_html(input, i, depth, &mut memo, pending_imgs, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        append_merged_inlines(&mut out, html_inlines);
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Strikethrough `~~...~~` (OD-1 Option A) or subscript `~token~`.
                b'~' => {
                    if bytes.get(i + 1) == Some(&b'~') {
                        if let Some(close_abs) =
                            find_delim_close_memo(input, i + 2, "~~", &mut memo, ctx)?
                            && close_abs > i + 2
                        {
                            flush_plain(&mut out, input, text_start, i, ctx)?;
                            self.stats.strikethrough_flattened += 1;
                            let inner = self.parse_inlines(
                                &input[i + 2..close_abs],
                                depth + 1,
                                pending_imgs,
                                ctx,
                            )?;
                            append_merged_inlines(&mut out, inner);
                            i = close_abs + 2;
                            text_start = i;
                        } else {
                            i += 2;
                        }
                    } else if let Some((span, consumed_len)) =
                        parse_single_token_delim_memo(input, i, b'~', &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        ctx.content_budget.add_inlines(1)?;
                        ctx.content_budget.add_text_words(span)?;
                        out.push(Inline::Subscript(span.to_string()));
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Superscript `^token^`.
                b'^' => {
                    if let Some((span, consumed_len)) =
                        parse_single_token_delim_memo(input, i, b'^', &mut memo, ctx)?
                    {
                        flush_plain(&mut out, input, text_start, i, ctx)?;
                        ctx.content_budget.add_inlines(1)?;
                        ctx.content_budget.add_text_words(span)?;
                        out.push(Inline::Superscript(span.to_string()));
                        i += consumed_len;
                        text_start = i;
                    } else {
                        i += 1;
                    }
                }
                // Emphasis / Strong (`***`, `**`, `*`, `___`, `__`, `_`).
                b'*' | b'_' => {
                    let delim_byte = b;
                    let run_len = bytes[i..]
                        .iter()
                        .take(3)
                        .take_while(|&&c| c == delim_byte)
                        .count();
                    memo.charge_steps(run_len, ctx)?;
                    let no_close_after = if delim_byte == b'*' {
                        memo.no_close_star_after[run_len - 1]
                    } else {
                        memo.no_close_underscore_after[run_len - 1]
                    };
                    if i >= no_close_after {
                        i += run_len;
                        continue;
                    }
                    match find_emphasis_span_memo(input, i, delim_byte, run_len, &mut memo, ctx)? {
                        EmSpanOutcome::Matched(inner_slice, consumed_len, kind) => {
                            flush_plain(&mut out, input, text_start, i, ctx)?;
                            let children =
                                self.parse_inlines(inner_slice, depth + 1, pending_imgs, ctx)?;
                            if !children.is_empty() {
                                match kind {
                                    EmKind::Em => {
                                        ctx.content_budget.add_inlines(1)?;
                                        out.push(Inline::Emphasis(children));
                                    }
                                    EmKind::Strong => {
                                        ctx.content_budget.add_inlines(1)?;
                                        out.push(Inline::Strong(children));
                                    }
                                    EmKind::StrongEm => {
                                        ctx.content_budget.add_inlines(2)?;
                                        out.push(Inline::Strong(vec![Inline::Emphasis(children)]));
                                    }
                                }
                            }
                            i += consumed_len;
                            text_start = i;
                        }
                        EmSpanOutcome::NoCloser => {
                            if delim_byte == b'*' {
                                memo.no_close_star_after[run_len - 1] =
                                    memo.no_close_star_after[run_len - 1].min(i);
                            } else {
                                memo.no_close_underscore_after[run_len - 1] =
                                    memo.no_close_underscore_after[run_len - 1].min(i);
                            }
                            i += run_len;
                        }
                        EmSpanOutcome::CannotOpen => {
                            i += run_len;
                        }
                    }
                }
                _ => {
                    i += 1;
                }
            }
        }

        flush_plain(&mut out, input, text_start, bytes.len(), ctx)?;
        Ok(out)
    }

    fn try_parse_inline_html(
        &mut self,
        input: &str,
        start: usize,
        depth: usize,
        memo: &mut InlineScanMemo,
        pending_imgs: &mut Vec<Block>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Option<(Vec<Inline>, usize)>, ImportError> {
        let bytes = input.as_bytes();
        if start + 1 >= memo.no_gt_after {
            return Ok(None);
        }
        // Scan tag name directly (bounded to `MAX_HTML_TAG_NAME_BYTES` with zero heap allocation)
        // before scanning for `>` so repeated `<` bytes reject in O(1).
        let name_start = start + 1;
        let mut name_end = name_start;
        let name_limit = bytes.len().min(name_start + MAX_HTML_TAG_NAME_BYTES + 1);
        while name_end < name_limit && bytes[name_end].is_ascii_alphabetic() {
            name_end += 1;
        }
        let name_len = name_end - name_start;
        if name_len == 0 || name_len > MAX_HTML_TAG_NAME_BYTES {
            return Ok(None);
        }
        if let Some(&delim) = bytes.get(name_end) {
            if !matches!(delim, b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
                return Ok(None);
            }
        } else {
            return Ok(None);
        }
        let Some(tag) = InlineHtmlTag::parse(&input[name_start..name_end]) else {
            return Ok(None);
        };

        // Scan forward for closing `>`, aborting immediately if another `<` opens first so
        // repeated `<em ` prefixes before a single trailing `>` reject in O(1) each.
        let mut gt_abs = None;
        let mut j = name_end;
        let mut scanned = 0usize;
        while j < bytes.len() {
            scanned += 1;
            if bytes[j] == b'>' {
                gt_abs = Some(j);
                break;
            }
            if bytes[j] == b'<' {
                memo.charge_steps(scanned, ctx)?;
                return Ok(None);
            }
            j += 1;
        }
        memo.charge_steps(scanned, ctx)?;
        let Some(gt_abs) = gt_abs else {
            memo.no_gt_after = memo.no_gt_after.min(start + 1);
            return Ok(None);
        };

        if matches!(tag, InlineHtmlTag::Br) {
            ctx.content_budget.add_inlines(1)?;
            return Ok(Some((vec![Inline::LineBreak], gt_abs - start + 1)));
        }

        let after_open_abs = gt_abs + 1;
        let pair_idx = tag.pair_index();
        if after_open_abs >= memo.no_close_html_after[pair_idx] {
            return Ok(None);
        }
        let after_open = &input[after_open_abs..];
        let close_needle = tag.close_needle();
        let close_pos = find_ascii_ci(after_open, close_needle);
        memo.charge_steps(close_pos.unwrap_or(after_open.len()), ctx)?;
        let Some(close_pos) = close_pos else {
            memo.no_close_html_after[pair_idx] =
                memo.no_close_html_after[pair_idx].min(after_open_abs);
            return Ok(None);
        };
        let inner = &after_open[..close_pos];
        let total_consumed = (after_open_abs - start) + close_pos + close_needle.len();

        let inlines = match tag {
            InlineHtmlTag::Sup => {
                let text = collapse_inline_ws(&decode_html_entities(&strip_simple_tags(inner)));
                if text.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    ctx.content_budget.add_text_words(&text)?;
                    vec![Inline::Superscript(text)]
                }
            }
            InlineHtmlTag::Sub => {
                let text = collapse_inline_ws(&decode_html_entities(&strip_simple_tags(inner)));
                if text.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    ctx.content_budget.add_text_words(&text)?;
                    vec![Inline::Subscript(text)]
                }
            }
            InlineHtmlTag::Em | InlineHtmlTag::I => {
                let children = self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?;
                if children.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    vec![Inline::Emphasis(children)]
                }
            }
            InlineHtmlTag::Strong | InlineHtmlTag::B => {
                let children = self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?;
                if children.is_empty() {
                    Vec::new()
                } else {
                    ctx.content_budget.add_inlines(1)?;
                    vec![Inline::Strong(children)]
                }
            }
            InlineHtmlTag::S | InlineHtmlTag::Del => {
                self.stats.strikethrough_flattened += 1;
                self.parse_inlines(inner, depth + 1, pending_imgs, ctx)?
            }
            InlineHtmlTag::Ruby => parse_inline_ruby(inner, memo, ctx)?,
            InlineHtmlTag::Br => Vec::new(),
        };

        Ok(Some((inlines, total_consumed)))
    }

    fn ingest_md_image(
        &mut self,
        alt: &str,
        raw_src: &str,
        caption: Option<String>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Option<Block>, ImportError> {
        let src = raw_src.trim();
        if src.is_empty() {
            return Ok(None);
        }
        if src
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
        {
            match decode_data_image_uri(src) {
                Some((mime, img_bytes, dims)) => {
                    self.data_uri_seq += 1;
                    let ext = mime_to_ext(&mime);
                    let id_str = format!("embedded/data-image-{:04}.{ext}", self.data_uri_seq);
                    ctx.content_budget
                        .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
                    let asset_id = self
                        .assets
                        .insert_with_dims(id_str, mime, img_bytes, Ok(dims));
                    return Ok(Some(Block::Image {
                        asset_id,
                        alt: alt.to_string(),
                        caption,
                    }));
                }
                None => {
                    let source = self.source_label.to_string();
                    ctx.warnings.push_structured_with(|| {
                        StructuredWarning::import_malformed_data_image(source)
                    });
                    return Ok(None);
                }
            }
        }

        if src
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
            || src
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        {
            let source = self.source_label.to_string();
            let url = short_path(src).into_owned();
            ctx.warnings.push_structured_with(|| {
                StructuredWarning::import_remote_image_omitted(source, url)
            });
            return Ok(None);
        }

        if let Some(bundle) = self.bundle_zip.as_mut() {
            let source = self.source_label.to_string();
            let Some(rel_path) = sanitize_bundle_image_path(src) else {
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            };
            if let Some(existing_id) = bundle.loaded_images.get(&rel_path) {
                ctx.content_budget
                    .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
                return Ok(Some(Block::Image {
                    asset_id: existing_id.clone(),
                    alt: alt.to_string(),
                    caption,
                }));
            }
            if bundle.failed_images.contains(&rel_path) {
                return Ok(None);
            }
            if bundle.index.resolve(&rel_path).is_none() {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            }
            let mut img_bytes = Vec::new();
            read_zip_into(
                &mut bundle.archive,
                &bundle.index,
                &rel_path,
                &mut img_bytes,
                ctx.zip_budget,
            )?;
            if img_bytes.is_empty() || img_bytes.len() > MAX_IMAGE_ASSET_BYTES {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            }
            let mime_hint = guess_mime(&rel_path);
            let Ok(mime) = canonical_image_mime(mime_hint, &img_bytes) else {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            };
            let Ok(dims) = validate_image_intrinsic_dims(mime, &img_bytes) else {
                bundle.failed_images.insert(rel_path);
                let img_path = short_path(src).into_owned();
                ctx.warnings.push_structured_with(|| {
                    StructuredWarning::import_missing_image(source, img_path, false)
                });
                return Ok(None);
            };
            ctx.content_budget
                .add_text_bytes(alt.len() + caption.as_deref().map_or(0, str::len))?;
            let asset_id = self.assets.insert_with_dims(
                rel_path.clone(),
                mime.to_string(),
                img_bytes,
                Ok(dims),
            );
            bundle.loaded_images.insert(rel_path, asset_id.clone());
            return Ok(Some(Block::Image {
                asset_id,
                alt: alt.to_string(),
                caption,
            }));
        }

        // Strict L4/L5 parity: NEVER read relative paths from host disk!
        let local_path = short_path(src).into_owned();
        ctx.warnings
            .push_structured_with(|| StructuredWarning::markdown_local_image_omitted(local_path));
        Ok(None)
    }
}

/// Validates and normalizes an image path inside a Markdown ZIP bundle (`P5-24`), strictly
/// rejecting absolute paths, Windows drive letters, NUL/control characters, and `..` traversal.
fn sanitize_bundle_image_path(raw: &str) -> Option<String> {
    let stripped = raw.split(['?', '#']).next().unwrap_or(raw).trim();
    if stripped.is_empty() || stripped.chars().any(char::is_control) {
        return None;
    }
    let decoded = percent_decode(stripped);
    if decoded.is_empty()
        || decoded.chars().any(char::is_control)
        || decoded.starts_with(['/', '\\'])
    {
        return None;
    }
    // Reject Windows drive prefixes (e.g. `C:\...` or `c:/...`) and URL schemes.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in decoded.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("/"))
}

struct BuiltMdTree {
    tree: Vec<LiteraryNode>,
    split_rule: ImportSplitRule,
    part_count: usize,
    section_count: usize,
    no_headings: bool,
    untitled_chapters: usize,
}

fn strip_pandoc_heading_attrs(s: &str) -> &str {
    let trimmed = s.trim();
    if let Some(open) = trimmed.rfind('{')
        && trimmed.ends_with('}')
    {
        let inner = trimmed[open + 1..trimmed.len() - 1].trim();
        if !inner.is_empty()
            && inner
                .split_whitespace()
                .all(|tok| tok.starts_with('#') || tok.starts_with('.') || tok.contains('='))
        {
            return trimmed[..open].trim_end();
        }
    }
    trimmed
}

/// Retains empty ATX `#` / `##` headings as generated `"Chapter N"` boundaries ONLY when that
/// heading level has >= 2 substantive empty sections and no titled Chapter headings (`F2`,
/// preserving `T5-02` Emma/Dracula including `# Colophon` while preventing stray empty `#` lines
/// from creating phantom chapters or collapsing H2-chaptered books).
fn prune_stray_empty_md_headings(items: &mut Vec<MdBlock>) {
    for level in [1u8, 2u8] {
        let mut titled_chapters = 0usize;
        let mut empty_with_body = 0usize;
        let mut in_empty_section = false;
        let mut empty_section_has_body = false;

        for item in items.iter() {
            match item {
                MdBlock::Heading {
                    source_level,
                    inlines,
                    plain,
                    explicit_kind,
                } if *source_level <= level => {
                    if in_empty_section && empty_section_has_body {
                        empty_with_body += 1;
                    }
                    in_empty_section = false;
                    empty_section_has_body = false;
                    if *source_level == level {
                        if plain.is_empty() && inlines.is_empty() && explicit_kind.is_none() {
                            in_empty_section = true;
                        } else {
                            let kind = explicit_kind.unwrap_or_else(|| {
                                classify_node("", strip_pandoc_heading_attrs(plain), false)
                            });
                            if kind == NodeKind::Chapter {
                                titled_chapters += 1;
                            }
                        }
                    }
                }
                MdBlock::Heading { .. } => {}
                MdBlock::Block(_) => {
                    if in_empty_section {
                        empty_section_has_body = true;
                    }
                }
            }
        }
        if in_empty_section && empty_section_has_body {
            empty_with_body += 1;
        }

        let keep_empty = empty_with_body >= 2 && titled_chapters == 0;
        if !keep_empty {
            items.retain(|item| {
                !matches!(
                    item,
                    MdBlock::Heading {
                        source_level,
                        inlines,
                        plain,
                        explicit_kind,
                    } if *source_level == level
                        && plain.is_empty()
                        && inlines.is_empty()
                        && explicit_kind.is_none()
                )
            });
        }
    }
}

fn build_tree_from_md_blocks(
    mut items: Vec<MdBlock>,
    has_frontmatter_title: bool,
    structure_hint: Option<MdStructureHint>,
    work_title: &mut String,
    ctx: &mut ImportContext<'_>,
) -> Result<BuiltMdTree, ImportError> {
    prune_stray_empty_md_headings(&mut items);
    let mut untitled_chapters = 0usize;
    let mut untitled_parts = 0usize;
    let h1_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| {
            matches!(
                b,
                MdBlock::Heading {
                    source_level: 1,
                    ..
                }
            )
            .then_some(idx)
        })
        .collect();
    let h2_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| {
            matches!(
                b,
                MdBlock::Heading {
                    source_level: 2,
                    ..
                }
            )
            .then_some(idx)
        })
        .collect();

    // F-2 prose guard: classify each `#` section before deciding between two-tier `#` Parts +
    // `##` Chapters vs flat `#` Chapters. Any `#` section with `##` children that carries direct
    // prose before its first `##` (or mixed books with as many prose-only `#` chapters as pure
    // containers) stays a flat `#` chapter book instead of shattering into Parts.
    let mut pure_container_h1_count = 0usize;
    let mut h1_with_h2_and_prose = 0usize;
    let mut prose_only_chapter_h1_count = 0usize;
    for (k, &start) in h1_indices.iter().enumerate() {
        let end = h1_indices.get(k + 1).copied().unwrap_or(items.len());
        let first_h2 = items[start + 1..end]
            .iter()
            .position(|b| {
                matches!(
                    b,
                    MdBlock::Heading {
                        source_level: 2,
                        ..
                    }
                )
            })
            .map(|rel| start + 1 + rel);
        if let Some(h2_pos) = first_h2 {
            let has_direct_prose = items[start + 1..h2_pos]
                .iter()
                .any(|b| matches!(b, MdBlock::Block(_)));
            if has_direct_prose {
                h1_with_h2_and_prose += 1;
            } else {
                pure_container_h1_count += 1;
            }
        } else {
            let has_body_prose = items[start + 1..end]
                .iter()
                .any(|b| matches!(b, MdBlock::Block(_)));
            if has_body_prose
                && let MdBlock::Heading { plain, .. } = &items[start]
                && classify_node("", plain, k == 0) == NodeKind::Chapter
            {
                prose_only_chapter_h1_count += 1;
            }
        }
    }

    let is_two_tier_parts = match structure_hint {
        Some(MdStructureHint::Parts) => !h1_indices.is_empty(),
        Some(MdStructureHint::Flat) => false,
        None => {
            h1_with_h2_and_prose == 0
                && ((pure_container_h1_count >= 2
                    && pure_container_h1_count > prose_only_chapter_h1_count)
                    || (has_frontmatter_title
                        && h1_indices.len() == 1
                        && pure_container_h1_count == 1
                        && h2_indices.len() >= 2))
        }
    };

    let is_leading_book_title = !is_two_tier_parts
        && !has_frontmatter_title
        && h1_indices.len() == 1
        && h2_indices.len() >= 2
        && {
            let h1_pos = h1_indices[0];
            let first_h2 = h2_indices[0];
            matches!(&items[h1_pos], MdBlock::Heading { plain, .. } if !plain.is_empty())
                && h1_pos < first_h2
                && !items[..h1_pos]
                    .iter()
                    .any(|b| matches!(b, MdBlock::Block(_)))
                && !items[h1_pos + 1..first_h2]
                    .iter()
                    .any(|b| matches!(b, MdBlock::Block(_)))
        };

    let mut tree: Vec<LiteraryNode> = Vec::new();
    let mut next_id = 1u32;

    if is_two_tier_parts {
        // Two-tier: `#` -> NodeKind::Part container, `##` -> Chapters, `###..######` -> level 2..=5.
        let mut iter = items.into_iter().peekable();
        let mut preamble: Vec<Block> = Vec::new();
        while let Some(item) = iter.peek() {
            if matches!(
                item,
                MdBlock::Heading {
                    source_level: 1,
                    ..
                }
            ) {
                break;
            }
            if let Some(mb) = iter.next()
                && let Some(blk) = md_block_into_block(mb, 2)
            {
                preamble.push(blk);
            }
        }
        if !preamble.is_empty() {
            let words: usize = preamble.iter().map(Block::word_count).sum();
            let kind = if preamble.len() <= 4 && words <= 120 {
                NodeKind::FrontMatter
            } else {
                classify_node("", work_title, true)
            };
            ctx.content_budget.add_nodes(1)?;
            tree.push(LiteraryNode {
                id: NodeId(next_id),
                kind,
                title: work_title.clone(),
                blocks: preamble,
                children: Vec::new(),
            });
            next_id += 1;
        }

        let mut part_count = 0usize;
        let mut chapter_count = 0usize;
        let remaining: Vec<MdBlock> = iter.collect();
        let mut pos = 0usize;
        while pos < remaining.len() {
            let (part_title, part_explicit_kind) = match &remaining[pos] {
                MdBlock::Heading {
                    source_level: 1,
                    plain,
                    explicit_kind,
                    ..
                } => (plain.clone(), *explicit_kind),
                _ => {
                    pos += 1;
                    continue;
                }
            };
            pos += 1;
            let section_start = pos;
            while pos < remaining.len()
                && !matches!(
                    &remaining[pos],
                    MdBlock::Heading {
                        source_level: 1,
                        ..
                    }
                )
            {
                pos += 1;
            }
            let section_slice = &remaining[section_start..pos];
            let has_h2 = section_slice.iter().any(|b| {
                matches!(
                    b,
                    MdBlock::Heading {
                        source_level: 2,
                        ..
                    }
                )
            });

            if !has_h2 {
                // Standalone top-level `#` section (e.g. `# Epilogue`) stays a root leaf node.
                let blocks: Vec<Block> = section_slice
                    .iter()
                    .filter_map(|b| md_block_ref_to_block(b, 2))
                    .collect();
                if part_title.is_empty() && blocks.is_empty() {
                    continue;
                }
                let final_title = if part_title.is_empty() {
                    untitled_chapters += 1;
                    format!("Chapter {untitled_chapters}")
                } else {
                    part_title
                };
                ctx.content_budget.add_nodes(1)?;
                let kind = part_explicit_kind
                    .unwrap_or_else(|| classify_node("", &final_title, tree.is_empty()));
                tree.push(LiteraryNode {
                    id: NodeId(next_id),
                    kind,
                    title: final_title,
                    blocks,
                    children: Vec::new(),
                });
                next_id += 1;
                chapter_count += 1;
                continue;
            }

            let part_title = if part_title.is_empty() {
                untitled_parts += 1;
                format!("Part {untitled_parts}")
            } else {
                part_title
            };
            ctx.content_budget.add_nodes(1)?;
            let part_id = NodeId(next_id);
            next_id += 1;
            part_count += 1;

            let mut part_blocks: Vec<Block> = Vec::new();
            let mut children: Vec<LiteraryNode> = Vec::new();
            let mut cur_ch_title: Option<String> = None;
            let mut cur_ch_explicit_kind: Option<NodeKind> = None;
            let mut cur_ch_blocks: Vec<Block> = Vec::new();
            for mb in section_slice {
                match mb {
                    MdBlock::Heading {
                        source_level: 2,
                        plain,
                        explicit_kind,
                        ..
                    } => {
                        if let Some(prev_title) = cur_ch_title.take() {
                            let blocks = std::mem::take(&mut cur_ch_blocks);
                            if !prev_title.is_empty() || !blocks.is_empty() {
                                let final_title = if prev_title.is_empty() {
                                    untitled_chapters += 1;
                                    format!("Chapter {untitled_chapters}")
                                } else {
                                    prev_title
                                };
                                ctx.content_budget.add_nodes(1)?;
                                let kind = cur_ch_explicit_kind
                                    .take()
                                    .unwrap_or_else(|| classify_node("", &final_title, false));
                                children.push(LiteraryNode {
                                    id: NodeId(next_id),
                                    kind,
                                    title: final_title,
                                    blocks,
                                    children: Vec::new(),
                                });
                                next_id += 1;
                                chapter_count += 1;
                            }
                        } else if !cur_ch_blocks.is_empty() {
                            // Direct prose between `# Part` and its first `## Chapter` belongs on
                            // the Part node itself so Quire exports round-trip losslessly (P5-18).
                            part_blocks.append(&mut cur_ch_blocks);
                        }
                        cur_ch_title = Some(plain.clone());
                        cur_ch_explicit_kind = *explicit_kind;
                    }
                    other => {
                        if let Some(blk) = md_block_ref_to_block(other, 2) {
                            cur_ch_blocks.push(blk);
                        }
                    }
                }
            }
            if let Some(last_title) = cur_ch_title
                && (!last_title.is_empty() || !cur_ch_blocks.is_empty())
            {
                let final_title = if last_title.is_empty() {
                    untitled_chapters += 1;
                    format!("Chapter {untitled_chapters}")
                } else {
                    last_title
                };
                ctx.content_budget.add_nodes(1)?;
                let kind =
                    cur_ch_explicit_kind.unwrap_or_else(|| classify_node("", &final_title, false));
                children.push(LiteraryNode {
                    id: NodeId(next_id),
                    kind,
                    title: final_title,
                    blocks: cur_ch_blocks,
                    children: Vec::new(),
                });
                next_id += 1;
                chapter_count += 1;
            }

            tree.push(LiteraryNode {
                id: part_id,
                kind: NodeKind::Part,
                title: part_title,
                blocks: part_blocks,
                children,
            });
        }
        return Ok(BuiltMdTree {
            tree,
            split_rule: ImportSplitRule::MarkdownPartsAndChapters,
            part_count,
            section_count: chapter_count,
            no_headings: false,
            untitled_chapters,
        });
    }

    if is_leading_book_title {
        let mut iter = items.into_iter();
        let mut rest_items: Vec<MdBlock> = Vec::new();
        for mb in iter.by_ref() {
            if let MdBlock::Heading {
                source_level: 1,
                plain,
                ..
            } = mb
            {
                *work_title = plain;
                break;
            }
        }
        rest_items.extend(iter);
        let section_count = split_flat_by_level(
            rest_items,
            2,
            work_title,
            &mut tree,
            &mut next_id,
            &mut untitled_chapters,
            ctx,
        )?;
        return Ok(BuiltMdTree {
            tree,
            split_rule: ImportSplitRule::MarkdownH2Chapters,
            part_count: 0,
            section_count,
            no_headings: false,
            untitled_chapters,
        });
    }

    if !h1_indices.is_empty() {
        let section_count = split_flat_by_level(
            items,
            1,
            work_title,
            &mut tree,
            &mut next_id,
            &mut untitled_chapters,
            ctx,
        )?;
        if !tree.is_empty() {
            return Ok(BuiltMdTree {
                tree,
                split_rule: ImportSplitRule::MarkdownH1Chapters,
                part_count: 0,
                section_count,
                no_headings: false,
                untitled_chapters,
            });
        }
        ctx.content_budget.add_nodes(1)?;
        tree.push(LiteraryNode {
            id: NodeId(next_id),
            kind: NodeKind::Chapter,
            title: work_title.clone(),
            blocks: Vec::new(),
            children: Vec::new(),
        });
        return Ok(BuiltMdTree {
            tree,
            split_rule: ImportSplitRule::SingleChapter,
            part_count: 0,
            section_count: 1,
            no_headings: true,
            untitled_chapters: 0,
        });
    }

    if !h2_indices.is_empty() {
        let section_count = split_flat_by_level(
            items,
            2,
            work_title,
            &mut tree,
            &mut next_id,
            &mut untitled_chapters,
            ctx,
        )?;
        if !tree.is_empty() {
            return Ok(BuiltMdTree {
                tree,
                split_rule: ImportSplitRule::MarkdownH2Chapters,
                part_count: 0,
                section_count,
                no_headings: false,
                untitled_chapters,
            });
        }
        ctx.content_budget.add_nodes(1)?;
        tree.push(LiteraryNode {
            id: NodeId(next_id),
            kind: NodeKind::Chapter,
            title: work_title.clone(),
            blocks: Vec::new(),
            children: Vec::new(),
        });
        return Ok(BuiltMdTree {
            tree,
            split_rule: ImportSplitRule::SingleChapter,
            part_count: 0,
            section_count: 1,
            no_headings: true,
            untitled_chapters: 0,
        });
    }

    // No `#` or `##` headings -> single chapter with actionable notice.
    let blocks: Vec<Block> = items
        .into_iter()
        .filter_map(|mb| md_block_into_block(mb, 1))
        .collect();
    ctx.content_budget.add_nodes(1)?;
    tree.push(LiteraryNode {
        id: NodeId(next_id),
        kind: NodeKind::Chapter,
        title: work_title.clone(),
        blocks,
        children: Vec::new(),
    });
    Ok(BuiltMdTree {
        tree,
        split_rule: ImportSplitRule::SingleChapter,
        part_count: 0,
        section_count: 1,
        no_headings: true,
        untitled_chapters: 0,
    })
}

fn split_flat_by_level(
    items: Vec<MdBlock>,
    chapter_level: u8,
    fallback_title: &str,
    tree: &mut Vec<LiteraryNode>,
    next_id: &mut u32,
    untitled_chapters: &mut usize,
    ctx: &mut ImportContext<'_>,
) -> Result<usize, ImportError> {
    let mut cur_title: Option<String> = None;
    let mut cur_explicit_kind: Option<NodeKind> = None;
    let mut cur_blocks: Vec<Block> = Vec::new();
    let mut count = 0usize;

    for mb in items {
        match mb {
            MdBlock::Heading {
                source_level,
                plain,
                explicit_kind,
                ..
            } if source_level == chapter_level => {
                if let Some(prev_title) = cur_title.take() {
                    let blocks = std::mem::take(&mut cur_blocks);
                    if !prev_title.is_empty() || !blocks.is_empty() {
                        let final_title = if prev_title.is_empty() {
                            *untitled_chapters += 1;
                            format!("Chapter {}", *untitled_chapters)
                        } else {
                            prev_title
                        };
                        ctx.content_budget.add_nodes(1)?;
                        let kind = cur_explicit_kind
                            .take()
                            .unwrap_or_else(|| classify_node("", &final_title, tree.is_empty()));
                        tree.push(LiteraryNode {
                            id: NodeId(*next_id),
                            kind,
                            title: final_title,
                            blocks,
                            children: Vec::new(),
                        });
                        *next_id += 1;
                        count += 1;
                    }
                } else if !cur_blocks.is_empty() {
                    let words: usize = cur_blocks.iter().map(Block::word_count).sum();
                    let kind = if cur_blocks.len() <= 4 && words <= 120 {
                        NodeKind::FrontMatter
                    } else {
                        classify_node("", fallback_title, true)
                    };
                    ctx.content_budget.add_nodes(1)?;
                    tree.push(LiteraryNode {
                        id: NodeId(*next_id),
                        kind,
                        title: fallback_title.to_string(),
                        blocks: std::mem::take(&mut cur_blocks),
                        children: Vec::new(),
                    });
                    *next_id += 1;
                    count += 1;
                }
                cur_title = Some(plain);
                cur_explicit_kind = explicit_kind;
            }
            other => {
                if let Some(blk) = md_block_into_block(other, chapter_level) {
                    cur_blocks.push(blk);
                }
            }
        }
    }
    if let Some(last_title) = cur_title
        && (!last_title.is_empty() || !cur_blocks.is_empty())
    {
        let final_title = if last_title.is_empty() {
            *untitled_chapters += 1;
            format!("Chapter {}", *untitled_chapters)
        } else {
            last_title
        };
        ctx.content_budget.add_nodes(1)?;
        let kind =
            cur_explicit_kind.unwrap_or_else(|| classify_node("", &final_title, tree.is_empty()));
        tree.push(LiteraryNode {
            id: NodeId(*next_id),
            kind,
            title: final_title,
            blocks: cur_blocks,
            children: Vec::new(),
        });
        *next_id += 1;
        count += 1;
    }
    Ok(count)
}

fn md_block_into_block(mb: MdBlock, chapter_level: u8) -> Option<Block> {
    match mb {
        MdBlock::Heading {
            source_level,
            inlines,
            ..
        } => {
            if inlines.is_empty() {
                return None;
            }
            let level = (source_level.saturating_sub(chapter_level) + 1).clamp(2, 6);
            Some(Block::heading(level, inlines))
        }
        MdBlock::Block(b) => Some(b),
    }
}

fn md_block_ref_to_block(mb: &MdBlock, chapter_level: u8) -> Option<Block> {
    match mb {
        MdBlock::Heading {
            source_level,
            inlines,
            ..
        } => {
            if inlines.is_empty() {
                return None;
            }
            let level = (source_level.saturating_sub(chapter_level) + 1).clamp(2, 6);
            Some(Block::heading(level, inlines.clone()))
        }
        MdBlock::Block(b) => Some(b.clone()),
    }
}

fn build_code_quote_blocks(
    code_lines: &[&str],
    ctx: &mut ImportContext<'_>,
) -> Result<Vec<Block>, ImportError> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut cur: Vec<Inline> = Vec::new();

    for &line in code_lines {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            if !cur.is_empty() {
                ctx.content_budget.add_blocks(1)?;
                blocks.push(Block::paragraph(std::mem::take(&mut cur)));
            }
            continue;
        }
        if !cur.is_empty() {
            ctx.content_budget.add_inlines(1)?;
            cur.push(Inline::LineBreak);
        }
        ctx.content_budget.add_inlines(1)?;
        ctx.content_budget.add_text_words(trimmed)?;
        cur.push(Inline::Text(trimmed.to_string()));
    }
    if !cur.is_empty() {
        ctx.content_budget.add_blocks(1)?;
        blocks.push(Block::paragraph(cur));
    }
    Ok(blocks)
}

fn strip_up_to_3_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take(4).take_while(|&b| b == b' ').count();
    if spaces > 3 || line.starts_with('\t') {
        return None;
    }
    Some(&line[spaces..])
}

fn parse_opening_fence(line: &str) -> Option<(char, usize)> {
    let s = strip_up_to_3_spaces(line)?;
    let first = s.as_bytes().first().copied()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = s.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    let rest = &s[count..];
    // Backtick info strings cannot contain backticks (CommonMark).
    if first == b'`' && rest.contains('`') {
        return None;
    }
    Some((first as char, count))
}

fn is_closing_fence(line: &str, fch: char, min_len: usize) -> bool {
    let Some(s) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let count = s.bytes().take_while(|&b| b == fch as u8).count();
    count >= min_len && s[count..].trim().is_empty()
}

fn parse_atx_heading(line: &str) -> Option<(u8, &str)> {
    let s = strip_up_to_3_spaces(line)?;
    let hashes = s.bytes().take(7).take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let after = &s[hashes..];
    if !after.is_empty() && !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let mut content = after.trim();
    // Strip optional closing sequence of `#`s preceded by whitespace (CommonMark).
    let without_trailing = content.trim_end_matches('#');
    if without_trailing.len() < content.len()
        && (without_trailing.is_empty()
            || without_trailing.ends_with(' ')
            || without_trailing.ends_with('\t'))
    {
        content = without_trailing.trim_end();
    }
    Some((hashes as u8, content))
}

fn parse_setext_underline(line: &str) -> Option<u8> {
    let s = strip_up_to_3_spaces(line)?.trim_end();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b == b'=') {
        Some(1)
    } else if s.bytes().all(|b| b == b'-') {
        Some(2)
    } else {
        None
    }
}

fn is_thematic_break(line: &str) -> bool {
    let Some(s) = strip_up_to_3_spaces(line) else {
        return false;
    };
    let mut marker: Option<u8> = None;
    let mut count = 0usize;
    for b in s.bytes() {
        if b == b' ' || b == b'\t' {
            continue;
        }
        if matches!(b, b'-' | b'*' | b'_') {
            if let Some(m) = marker {
                if m != b {
                    return false;
                }
            } else {
                marker = Some(b);
            }
            count += 1;
        } else {
            return false;
        }
    }
    count >= 3
}

fn parse_blockquote_line(line: &str) -> Option<&str> {
    let s = strip_up_to_3_spaces(line)?;
    let rest = s.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

struct ListMarker<'a> {
    indent: usize,
    ordered: bool,
    start_number: Option<u32>,
    rest: &'a str,
}

impl ListMarker<'_> {
    /// CommonMark §5.2: a non-empty unordered list item or an ordered list item starting at `1`
    /// with at most 3 spaces of indentation can interrupt a paragraph.
    fn can_interrupt_paragraph(&self) -> bool {
        self.indent <= 3 && !self.rest.is_empty() && (!self.ordered || self.start_number == Some(1))
    }
}

fn parse_list_marker(line: &str) -> Option<ListMarker<'_>> {
    let mut indent = 0usize;
    let mut idx = 0usize;
    for b in line.bytes() {
        if b == b' ' {
            indent += 1;
            idx += 1;
        } else if b == b'\t' {
            indent += 4;
            idx += 1;
        } else {
            break;
        }
    }
    let s = &line[idx..];
    if let Some(first) = s.as_bytes().first().copied()
        && matches!(first, b'-' | b'*' | b'+')
        && s.as_bytes()
            .get(1)
            .is_some_and(|&c| c == b' ' || c == b'\t')
    {
        return Some(ListMarker {
            indent,
            ordered: false,
            start_number: None,
            rest: s[2..].trim_start(),
        });
    }
    let digits = s
        .bytes()
        .take(10)
        .take_while(|b| b.is_ascii_digit())
        .count();
    if (1..=9).contains(&digits)
        && s.as_bytes()
            .get(digits)
            .is_some_and(|&c| c == b'.' || c == b')')
        && s.as_bytes()
            .get(digits + 1)
            .is_some_and(|&c| c == b' ' || c == b'\t')
    {
        return Some(ListMarker {
            indent,
            ordered: true,
            start_number: s[..digits].parse::<u32>().ok(),
            rest: s[digits + 2..].trim_start(),
        });
    }
    None
}

fn strip_table_outer_pipes(line: &str) -> &str {
    let mut s = line.trim();
    if let Some(rest) = s.strip_prefix('|') {
        s = rest;
    }
    if let Some(rest) = s.strip_suffix('|') {
        let trailing_slashes = rest.bytes().rev().take_while(|&b| b == b'\\').count();
        if trailing_slashes.is_multiple_of(2) {
            s = rest;
        }
    }
    s
}

struct TableCellIter<'a> {
    s: &'a str,
    pos: usize,
    done: bool,
}

impl<'a> TableCellIter<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            s: strip_table_outer_pipes(line),
            pos: 0,
            done: false,
        }
    }
}

impl<'a> Iterator for TableCellIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.done {
            return None;
        }
        let bytes = self.s.as_bytes();
        let start = self.pos;
        let mut i = start;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'|' {
                i += 2;
                continue;
            }
            if bytes[i] == b'|' {
                self.pos = i + 1;
                return Some(&self.s[start..i]);
            }
            i += 1;
        }
        self.done = true;
        Some(&self.s[start..])
    }
}

struct DelimCellIter<'a> {
    bytes: &'a [u8],
    pos: usize,
    done: bool,
}

impl<'a> DelimCellIter<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            bytes: strip_table_outer_pipes(line).as_bytes(),
            pos: 0,
            done: false,
        }
    }

    /// Scans the next delimiter cell without allocation, failing immediately on the first invalid
    /// byte (`Some(false)`) or returning `Some(true)` for a valid `:?-+:?` cell, or `None` at EOF.
    fn next_valid(&mut self) -> Option<bool> {
        if self.done {
            return None;
        }
        // State: 0 = leading ws, 1 = leading `:`, 2 = `-` run, 3 = trailing `:`, 4 = trailing ws.
        let mut state = 0u8;
        let mut i = self.pos;
        while i < self.bytes.len() {
            let b = self.bytes[i];
            if b == b'|' {
                self.pos = i + 1;
                return Some(state >= 2);
            }
            match state {
                0 => match b {
                    b' ' | b'\t' => {}
                    b':' => state = 1,
                    b'-' => state = 2,
                    _ => return Some(false),
                },
                1 => {
                    if b == b'-' {
                        state = 2;
                    } else {
                        return Some(false);
                    }
                }
                2 => match b {
                    b'-' => {}
                    b':' => state = 3,
                    b' ' | b'\t' => state = 4,
                    _ => return Some(false),
                },
                3 | 4 => match b {
                    b' ' | b'\t' => state = 4,
                    _ => return Some(false),
                },
                _ => return Some(false),
            }
            i += 1;
        }
        self.done = true;
        Some(state >= 2)
    }
}

fn detect_gfm_table(header_line: &str, delim_line: &str) -> Option<usize> {
    let delim_trimmed = delim_line.trim();
    if !matches!(delim_trimmed.as_bytes().first(), Some(b'|' | b'-' | b':')) {
        return None;
    }
    let mut delim_iter = DelimCellIter::new(delim_line);
    if delim_iter.next_valid() != Some(true) {
        return None;
    }
    if !header_line.contains('|') {
        return None;
    }
    let mut header_iter = TableCellIter::new(header_line);
    header_iter.next()?;
    let mut cols = 1usize;
    loop {
        match (delim_iter.next_valid(), header_iter.next()) {
            (Some(true), Some(_)) => {
                cols += 1;
            }
            (None, None) => break,
            _ => return None,
        }
    }
    // Require explicit `|` on delimiter row when single-column so `a | b\n---` is not misread.
    if cols == 1 && !delim_line.contains('|') {
        return None;
    }
    Some(cols)
}

fn split_table_row_capped(line: &str, max_cells: usize) -> Vec<String> {
    let s = strip_table_outer_pipes(line);
    let mut cells = Vec::with_capacity(max_cells.min(MAX_TABLE_COLUMNS));
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            chars.next();
            cur.push('|');
        } else if c == '|' {
            cells.push(std::mem::take(&mut cur));
            if cells.len() >= max_cells {
                return cells;
            }
        } else {
            cur.push(c);
        }
    }
    if cells.len() < max_cells {
        cells.push(cur);
    }
    cells
}

#[derive(Clone, Copy)]
enum InlineHtmlTag {
    Br,
    Sup,
    Sub,
    Em,
    I,
    Strong,
    B,
    Ruby,
    S,
    Del,
}

impl InlineHtmlTag {
    fn parse(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("br") {
            Some(Self::Br)
        } else if raw.eq_ignore_ascii_case("sup") {
            Some(Self::Sup)
        } else if raw.eq_ignore_ascii_case("sub") {
            Some(Self::Sub)
        } else if raw.eq_ignore_ascii_case("em") {
            Some(Self::Em)
        } else if raw.eq_ignore_ascii_case("i") {
            Some(Self::I)
        } else if raw.eq_ignore_ascii_case("strong") {
            Some(Self::Strong)
        } else if raw.eq_ignore_ascii_case("b") {
            Some(Self::B)
        } else if raw.eq_ignore_ascii_case("ruby") {
            Some(Self::Ruby)
        } else if raw.eq_ignore_ascii_case("s") {
            Some(Self::S)
        } else if raw.eq_ignore_ascii_case("del") {
            Some(Self::Del)
        } else {
            None
        }
    }

    fn pair_index(self) -> usize {
        match self {
            Self::Sup => 0,
            Self::Sub => 1,
            Self::Em => 2,
            Self::I => 3,
            Self::Strong => 4,
            Self::B => 5,
            Self::Ruby => 6,
            Self::S => 7,
            Self::Del => 8,
            Self::Br => 0,
        }
    }

    fn close_needle(self) -> &'static str {
        match self {
            Self::Sup => "</sup>",
            Self::Sub => "</sub>",
            Self::Em => "</em>",
            Self::I => "</i>",
            Self::Strong => "</strong>",
            Self::B => "</b>",
            Self::Ruby => "</ruby>",
            Self::S => "</s>",
            Self::Del => "</del>",
            Self::Br => "",
        }
    }
}

/// Per-line memoization table and step guard guaranteeing strictly linear `O(n)` inline parsing
/// across all delimiter classes (`[`, `![`, `[^`, `<`, `` ` ``, `*`, `_`, `~~`, `~`, `^`, `(`).
struct InlineScanMemo {
    line_steps: usize,
    line_step_limit: usize,
    no_close_bracket_after: usize,
    no_close_paren_after: usize,
    no_gt_after: usize,
    no_close_tilde2_after: usize,
    no_close_tilde_after: usize,
    no_close_caret_after: usize,
    no_close_star_after: [usize; 3],
    no_close_underscore_after: [usize; 3],
    no_close_html_after: [usize; 9],
    img_failed_bracket_pos: Option<usize>,
    last_tick_run_pos: Option<HashMap<usize, usize>>,
    bracket_match: Option<HashMap<usize, usize>>,
    paren_match: Option<HashMap<usize, usize>>,
}

impl InlineScanMemo {
    fn new(line_len: usize) -> Self {
        Self {
            line_steps: 0,
            line_step_limit: line_len.saturating_mul(64).max(131_072),
            no_close_bracket_after: usize::MAX,
            no_close_paren_after: usize::MAX,
            no_gt_after: usize::MAX,
            no_close_tilde2_after: usize::MAX,
            no_close_tilde_after: usize::MAX,
            no_close_caret_after: usize::MAX,
            no_close_star_after: [usize::MAX; 3],
            no_close_underscore_after: [usize::MAX; 3],
            no_close_html_after: [usize::MAX; 9],
            img_failed_bracket_pos: None,
            last_tick_run_pos: None,
            bracket_match: None,
            paren_match: None,
        }
    }

    fn charge_steps(
        &mut self,
        steps: usize,
        ctx: &mut ImportContext<'_>,
    ) -> Result<(), ImportError> {
        let next = self.line_steps.saturating_add(steps);
        if next > self.line_step_limit {
            return Err(ImportError::InvalidStructure(format!(
                "source exceeds import content limit (maximum {} inline parser steps on a single line); simplify or split the source first",
                self.line_step_limit
            )));
        }
        self.line_steps = next;
        ctx.content_budget.add_inline_steps(steps)
    }
}

fn parse_standalone_md_image(s: &str) -> Option<(String, String, Option<String>)> {
    let after_bang = s.strip_prefix("![")?;
    let close_bracket = find_unescaped_byte(after_bang.as_bytes(), b']').0?;
    let alt = &after_bang[..close_bracket];
    let after_bracket = &after_bang[close_bracket + 1..];
    let after_paren = after_bracket.strip_prefix('(')?;
    let close_paren = find_matching_paren_simple(after_paren)?;
    let consumed = 2 + close_bracket + 1 + 1 + close_paren + 1;
    if consumed != s.len() {
        return None;
    }
    let dest_raw = after_paren[..close_paren].trim();
    let (url, title) = split_dest_and_title(dest_raw);
    Some((alt.to_string(), url, title))
}

struct ParsedInlineMdImage {
    alt: String,
    url: String,
    caption: Option<String>,
    consumed: usize,
}

fn parse_inline_md_image_memo(
    input: &str,
    start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<ParsedInlineMdImage>, ImportError> {
    let bytes = input.as_bytes();
    let alt_start = start + 2;
    if alt_start >= memo.no_close_bracket_after {
        return Ok(None);
    }
    if let Some(failed_rb) = memo.img_failed_bracket_pos {
        if alt_start <= failed_rb {
            return Ok(None);
        }
        memo.img_failed_bracket_pos = None;
    }
    let (found, scanned) = find_unescaped_byte(&bytes[alt_start..], b']');
    memo.charge_steps(scanned, ctx)?;
    let Some(close_rel) = found else {
        memo.no_close_bracket_after = memo.no_close_bracket_after.min(alt_start);
        return Ok(None);
    };
    let close_bracket = alt_start + close_rel;
    if bytes.get(close_bracket + 1) != Some(&b'(') {
        memo.img_failed_bracket_pos = Some(close_bracket);
        return Ok(None);
    }
    let paren_start = close_bracket + 2;
    let Some(close_paren) = find_matching_paren_memo(input, paren_start, memo, ctx)? else {
        memo.img_failed_bracket_pos = Some(close_bracket);
        return Ok(None);
    };
    let alt = &input[alt_start..close_bracket];
    let dest_raw = input[paren_start..close_paren].trim();
    let (url, caption) = split_dest_and_title(dest_raw);
    let consumed = close_paren + 1 - start;
    Ok(Some(ParsedInlineMdImage {
        alt: alt.to_string(),
        url,
        caption,
        consumed,
    }))
}

fn build_bracket_match_map(
    input: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<HashMap<usize, usize>, ImportError> {
    let bytes = input.as_bytes();
    memo.charge_steps(bytes.len(), ctx)?;
    let mut stack: Vec<usize> = Vec::new();
    let mut map = HashMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            stack.push(i);
        } else if bytes[i] == b']'
            && let Some(open) = stack.pop()
        {
            map.insert(open, i);
        }
        i += 1;
    }
    Ok(map)
}

fn build_paren_match_map(
    input: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<HashMap<usize, usize>, ImportError> {
    let bytes = input.as_bytes();
    memo.charge_steps(bytes.len(), ctx)?;
    let mut stack: Vec<usize> = Vec::new();
    let mut map = HashMap::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'(' {
            stack.push(i);
        } else if bytes[i] == b')'
            && let Some(open) = stack.pop()
        {
            map.insert(open, i);
        }
        i += 1;
    }
    Ok(map)
}

fn parse_inline_md_link_memo<'s>(
    input: &'s str,
    start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<(&'s str, String, usize)>, ImportError> {
    let bytes = input.as_bytes();
    let label_start = start + 1;
    if label_start >= memo.no_close_bracket_after {
        return Ok(None);
    }

    let close_bracket = if let Some(ref map) = memo.bracket_match {
        let Some(&rb) = map.get(&start) else {
            return Ok(None);
        };
        rb
    } else {
        let mut depth = 1usize;
        let mut saw_close_bracket = false;
        let mut found = None;
        let mut i = label_start;
        let mut scanned = 0usize;
        while i < bytes.len() {
            scanned += 1;
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == b'[' {
                depth += 1;
            } else if bytes[i] == b']' {
                saw_close_bracket = true;
                depth -= 1;
                if depth == 0 {
                    found = Some(i);
                    break;
                }
            }
            i += 1;
        }
        memo.charge_steps(scanned, ctx)?;
        let Some(rb) = found else {
            if !saw_close_bracket {
                memo.no_close_bracket_after = memo.no_close_bracket_after.min(label_start);
            } else if scanned > 64 {
                memo.bracket_match = Some(build_bracket_match_map(input, memo, ctx)?);
            }
            return Ok(None);
        };
        if bytes.get(rb + 1) != Some(&b'(') && scanned > 64 && memo.bracket_match.is_none() {
            memo.bracket_match = Some(build_bracket_match_map(input, memo, ctx)?);
        }
        rb
    };

    if bytes.get(close_bracket + 1) != Some(&b'(') {
        return Ok(None);
    }
    let paren_start = close_bracket + 2;
    let Some(close_paren) = find_matching_paren_memo(input, paren_start, memo, ctx)? else {
        return Ok(None);
    };
    let label = &input[label_start..close_bracket];
    let dest_raw = input[paren_start..close_paren].trim();
    let (url, _) = split_dest_and_title(dest_raw);
    let consumed = close_paren + 1 - start;
    Ok(Some((label, url, consumed)))
}

fn parse_footnote_ref(s: &str) -> Option<(&str, usize)> {
    let after = s.strip_prefix("[^")?;
    let search_bytes = &after.as_bytes()[..after.len().min(129)];
    let close = search_bytes.iter().position(|&b| b == b']')?;
    let label = &after[..close];
    if label.is_empty()
        || label.len() > 128
        || label
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '[' | ']'))
    {
        return None;
    }
    // Do not confuse a footnote definition `[^id]:` or a link `[^id](url)`.
    if after.as_bytes().get(close + 1).is_some_and(|&b| b == b':') {
        return None;
    }
    Some((label, 2 + close + 1))
}

fn find_unescaped_byte(bytes: &[u8], needle: u8) -> (Option<usize>, usize) {
    let mut i = 0usize;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == needle {
            return (Some(i), scanned);
        }
        i += 1;
    }
    (None, scanned)
}

fn find_matching_paren_simple(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let mut saw_dest = false;
    let mut prev_was_ws = false;
    let bytes = s.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            if in_quote.is_none() {
                saw_dest = true;
                prev_was_ws = false;
            }
            i += 2;
            continue;
        }
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
                prev_was_ws = false;
            }
            i += 1;
            continue;
        }
        if depth == 1 && saw_dest && prev_was_ws && (b == b'"' || b == b'\'') {
            in_quote = Some(b);
            prev_was_ws = false;
        } else if b == b'(' {
            depth += 1;
            saw_dest = true;
            prev_was_ws = false;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
            prev_was_ws = false;
        } else if b.is_ascii_whitespace() {
            prev_was_ws = true;
        } else {
            saw_dest = true;
            prev_was_ws = false;
        }
        i += 1;
    }
    None
}

fn find_matching_paren_memo(
    input: &str,
    paren_start: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if paren_start >= memo.no_close_paren_after {
        return Ok(None);
    }
    if let Some(ref map) = memo.paren_match {
        return Ok(map.get(&(paren_start - 1)).copied());
    }
    let bytes = input.as_bytes();
    let mut depth = 1usize;
    let mut in_quote: Option<u8> = None;
    let mut saw_dest = false;
    let mut prev_was_ws = false;
    let mut saw_quote = false;
    let mut saw_close_paren = false;
    let mut i = paren_start;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            if in_quote.is_none() {
                saw_dest = true;
                prev_was_ws = false;
            }
            i += 2;
            continue;
        }
        if let Some(q) = in_quote {
            if b == b')' {
                saw_close_paren = true;
            }
            if b == q {
                in_quote = None;
                prev_was_ws = false;
            }
            i += 1;
            continue;
        }
        // Only open a link title quote after ASCII whitespace following the destination so an
        // apostrophe inside a URL (`https://x.test/Don't_Stop`) never swallows prose or poisons
        // the closing-paren memo.
        if depth == 1 && saw_dest && prev_was_ws && (b == b'"' || b == b'\'') {
            saw_quote = true;
            in_quote = Some(b);
            prev_was_ws = false;
        } else if b == b'(' {
            depth += 1;
            saw_dest = true;
            prev_was_ws = false;
        } else if b == b')' {
            saw_close_paren = true;
            depth -= 1;
            if depth == 0 {
                memo.charge_steps(scanned, ctx)?;
                return Ok(Some(i));
            }
            prev_was_ws = false;
        } else if b.is_ascii_whitespace() {
            prev_was_ws = true;
        } else {
            saw_dest = true;
            prev_was_ws = false;
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if !saw_close_paren {
        memo.no_close_paren_after = memo.no_close_paren_after.min(paren_start);
    } else if !saw_quote && scanned > 64 {
        memo.paren_match = Some(build_paren_match_map(input, memo, ctx)?);
    }
    Ok(None)
}

fn split_dest_and_title(raw: &str) -> (String, Option<String>) {
    let trimmed = raw.trim();
    if let Some(after_lt) = trimmed.strip_prefix('<')
        && let Some(gt) = after_lt.find('>')
    {
        let url = after_lt[..gt].trim().to_string();
        let rest = after_lt[gt + 1..].trim();
        let title = parse_quoted_title(rest);
        return (url, title);
    }
    // Split on first whitespace outside quotes.
    if let Some(ws_idx) = trimmed.find(char::is_whitespace) {
        let url = trimmed[..ws_idx].to_string();
        let rest = trimmed[ws_idx..].trim();
        let title = parse_quoted_title(rest);
        (url, title)
    } else {
        (trimmed.to_string(), None)
    }
}

fn parse_quoted_title(s: &str) -> Option<String> {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('(') && s.ends_with(')')))
    {
        let inner = s[1..s.len() - 1].trim();
        (!inner.is_empty()).then(|| inner.to_string())
    } else {
        None
    }
}

fn find_closing_ticks_memo(
    input: &str,
    search_start: usize,
    count: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if let Some(ref last_map) = memo.last_tick_run_pos
        && last_map.get(&count).copied().unwrap_or(0) < search_start
    {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    let mut i = search_start;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        if bytes[i] == b'`' {
            let run = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            scanned += run.saturating_sub(1);
            if run == count {
                memo.charge_steps(scanned, ctx)?;
                return Ok(Some(i));
            }
            i += run;
        } else {
            i += 1;
        }
    }
    memo.charge_steps(scanned, ctx)?;
    if memo.last_tick_run_pos.is_none() {
        let mut last_map = HashMap::new();
        let mut j = 0usize;
        while j < bytes.len() {
            if bytes[j] == b'`' {
                let run = bytes[j..].iter().take_while(|&&c| c == b'`').count();
                last_map.insert(run, j);
                j += run;
            } else {
                j += 1;
            }
        }
        memo.charge_steps(bytes.len(), ctx)?;
        memo.last_tick_run_pos = Some(last_map);
    }
    Ok(None)
}

fn find_delim_close_memo(
    input: &str,
    search_start: usize,
    delim: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<usize>, ImportError> {
    if delim == "~~" && search_start >= memo.no_close_tilde2_after {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    let d_bytes = delim.as_bytes();
    let mut i = search_start;
    let mut scanned = 0usize;
    while i + d_bytes.len() <= bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if &bytes[i..i + d_bytes.len()] == d_bytes {
            memo.charge_steps(scanned, ctx)?;
            return Ok(Some(i));
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if delim == "~~" {
        memo.no_close_tilde2_after = memo.no_close_tilde2_after.min(search_start);
    }
    Ok(None)
}

fn parse_single_token_delim_memo<'s>(
    input: &'s str,
    start: usize,
    delim: u8,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Option<(&'s str, usize)>, ImportError> {
    let no_close_after = if delim == b'~' {
        memo.no_close_tilde_after
    } else {
        memo.no_close_caret_after
    };
    if start + 1 >= no_close_after {
        return Ok(None);
    }
    let bytes = input.as_bytes();
    if bytes.get(start).copied() != Some(delim) || bytes.get(start + 1).copied() == Some(delim) {
        return Ok(None);
    }
    let mut i = start + 1;
    let mut scanned = 0usize;
    while i < bytes.len() {
        scanned += 1;
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            memo.charge_steps(scanned, ctx)?;
            return Ok(None);
        }
        if b == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if b == delim {
            memo.charge_steps(scanned, ctx)?;
            if i == start + 1 {
                return Ok(None);
            }
            return Ok(Some((&input[start + 1..i], i + 1 - start)));
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    if delim == b'~' {
        memo.no_close_tilde_after = memo.no_close_tilde_after.min(start + 1);
    } else {
        memo.no_close_caret_after = memo.no_close_caret_after.min(start + 1);
    }
    Ok(None)
}

#[derive(Clone, Copy)]
enum EmKind {
    Em,
    Strong,
    StrongEm,
}

enum EmSpanOutcome<'s> {
    Matched(&'s str, usize, EmKind),
    CannotOpen,
    NoCloser,
}

fn find_emphasis_span_memo<'s>(
    input: &'s str,
    start: usize,
    delim: u8,
    run_len: usize,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<EmSpanOutcome<'s>, ImportError> {
    let bytes = input.as_bytes();
    // Intraword underscore guard: `_` cannot open emphasis immediately after an alphanumeric char.
    if delim == b'_' && prev_char_is_alnum(input, start) {
        return Ok(EmSpanOutcome::CannotOpen);
    }
    // Opening delimiter cannot be immediately followed by whitespace.
    let content_start = start + run_len;
    let Some(first_inner) = input[content_start..].chars().next() else {
        return Ok(EmSpanOutcome::CannotOpen);
    };
    if first_inner.is_whitespace() {
        return Ok(EmSpanOutcome::CannotOpen);
    }

    let kind = match run_len {
        3 => EmKind::StrongEm,
        2 => EmKind::Strong,
        _ => EmKind::Em,
    };

    let mut i = content_start;
    let mut scanned = 0usize;
    let mut in_inner_strong = false;
    while i + run_len <= bytes.len() {
        scanned += 1;
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'`' {
            let ticks = bytes[i..].iter().take_while(|&&c| c == b'`').count();
            memo.charge_steps(scanned + ticks, ctx)?;
            scanned = 0;
            if let Some(close_abs) = find_closing_ticks_memo(input, i + ticks, ticks, memo, ctx)? {
                i = close_abs + ticks;
                continue;
            }
            i += ticks;
            continue;
        }
        if bytes[i] == delim {
            let close_run = bytes[i..].iter().take_while(|&&c| c == delim).count();
            scanned += close_run.saturating_sub(1);
            if i > content_start {
                let prev_ch = input[..i].chars().next_back();
                let next_pos = i + close_run;
                let next_ch = input[next_pos..].chars().next();
                let can_close_full = prev_ch.is_some_and(|c| !c.is_whitespace())
                    && !(delim == b'_' && next_ch.is_some_and(char::is_alphanumeric));
                let can_open_run = next_ch.is_some_and(|c| !c.is_whitespace())
                    && !(delim == b'_' && prev_ch.is_some_and(char::is_alphanumeric));

                if run_len == 1 {
                    if close_run == 1 {
                        if can_close_full {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    } else if close_run == 2 {
                        // Track paired `**...**` / `__...__` inside `*...*` / `_..._` so a
                        // single-delimiter emphasis span never closes prematurely on an inner
                        // strong closer (`*italic with **bold** inside*`).
                        if in_inner_strong && can_close_full {
                            in_inner_strong = false;
                            i += close_run;
                            continue;
                        }
                        if !in_inner_strong && can_open_run {
                            in_inner_strong = true;
                            i += close_run;
                            continue;
                        }
                        if can_close_full && !can_open_run {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    } else if close_run >= 3 {
                        if in_inner_strong && can_close_full {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i + 2],
                                i + 3 - start,
                                kind,
                            ));
                        }
                        if can_close_full && !can_open_run {
                            memo.charge_steps(scanned, ctx)?;
                            return Ok(EmSpanOutcome::Matched(
                                &input[content_start..i],
                                i + 1 - start,
                                kind,
                            ));
                        }
                    }
                } else if close_run >= run_len {
                    let end_pos = i + run_len;
                    let intraword_close = delim == b'_' && next_char_is_alnum(input, end_pos);
                    if prev_ch.is_some_and(|c| !c.is_whitespace()) && !intraword_close {
                        memo.charge_steps(scanned, ctx)?;
                        return Ok(EmSpanOutcome::Matched(
                            &input[content_start..i],
                            end_pos - start,
                            kind,
                        ));
                    }
                }
            }
            i += close_run;
            continue;
        }
        i += 1;
    }
    memo.charge_steps(scanned, ctx)?;
    Ok(EmSpanOutcome::NoCloser)
}

fn prev_char_is_alnum(s: &str, byte_idx: usize) -> bool {
    s[..byte_idx]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
}

fn next_char_is_alnum(s: &str, byte_idx: usize) -> bool {
    s[byte_idx..]
        .chars()
        .next()
        .is_some_and(char::is_alphanumeric)
}

fn starts_with_ascii_ci(s: &str, prefix_lower: &str) -> bool {
    let sb = s.as_bytes();
    let pb = prefix_lower.as_bytes();
    sb.len() >= pb.len()
        && sb[..pb.len()]
            .iter()
            .zip(pb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
}

fn find_ascii_ci(haystack: &str, needle_lower: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    for i in 0..=h.len() - n.len() {
        if h[i..i + n.len()]
            .iter()
            .zip(n.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        {
            return Some(i);
        }
    }
    None
}

fn strip_simple_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out
}

fn parse_inline_ruby(
    inner: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<Vec<Inline>, ImportError> {
    // Supports `<ruby>BASE<rt>RT</rt></ruby>` and optional `<rp>(</rp>` / `<rp>)</rp>` / multiple pairs.
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut no_close_rp_after = usize::MAX;
    while pos < inner.len() {
        memo.charge_steps(1, ctx)?;
        let rest = &inner[pos..];
        let Some(rt_open) = find_ascii_ci(rest, "<rt") else {
            memo.charge_steps(rest.len(), ctx)?;
            let stripped = strip_rp_and_tags(rest, memo, ctx)?;
            let tail = collapse_inline_ws(&decode_html_entities(&stripped));
            if !tail.is_empty() {
                push_text(&mut out, &tail, ctx)?;
            }
            break;
        };
        memo.charge_steps(rt_open + 3, ctx)?;
        let base_raw = &rest[..rt_open];
        let base_stripped = strip_rp_and_tags(base_raw, memo, ctx)?;
        let base = collapse_inline_ws(&decode_html_entities(&base_stripped))
            .trim()
            .to_string();
        let after_rt_start = &rest[rt_open..];
        let Some(gt) = after_rt_start.find('>') else {
            memo.charge_steps(after_rt_start.len(), ctx)?;
            if !base.is_empty() {
                push_text(&mut out, &base, ctx)?;
            }
            break;
        };
        memo.charge_steps(gt + 1, ctx)?;
        let after_gt = &after_rt_start[gt + 1..];
        let (rt_text, next_pos) = if let Some(rt_close) = find_ascii_ci(after_gt, "</rt>") {
            memo.charge_steps(rt_close + 5, ctx)?;
            (
                &after_gt[..rt_close],
                Some(pos + rt_open + gt + 1 + rt_close + 5),
            )
        } else {
            // HTML5 permits omitting `</rt>` before `</ruby>` (e.g. `<ruby>大阪<rt>おおさか</ruby>`).
            memo.charge_steps(after_gt.len(), ctx)?;
            (after_gt, None)
        };
        let rt_stripped = strip_rp_and_tags(rt_text, memo, ctx)?;
        let annotation = collapse_inline_ws(&decode_html_entities(&rt_stripped))
            .trim()
            .to_string();
        if !base.is_empty() && !annotation.is_empty() {
            ctx.content_budget.add_inlines(1)?;
            ctx.content_budget.add_text_words(&base)?;
            ctx.content_budget.add_text_words(&annotation)?;
            out.push(Inline::Ruby { base, annotation });
        } else if !base.is_empty() {
            push_text(&mut out, &base, ctx)?;
        } else if !annotation.is_empty() {
            push_text(&mut out, &annotation, ctx)?;
        }
        let Some(advance_to) = next_pos else {
            break;
        };
        pos = advance_to;
        // Consume any trailing `<rp>...</rp>` immediately following `</rt>` in O(1) prefix checks.
        loop {
            let trimmed = inner[pos..].trim_start();
            pos = inner.len() - trimmed.len();
            if !starts_with_ascii_ci(trimmed, "<rp") {
                break;
            }
            memo.charge_steps(3, ctx)?;
            if pos >= no_close_rp_after {
                break;
            }
            if let Some(rp_close) = find_ascii_ci(trimmed, "</rp>") {
                memo.charge_steps(rp_close + 5, ctx)?;
                pos += rp_close + 5;
            } else {
                memo.charge_steps(trimmed.len(), ctx)?;
                no_close_rp_after = no_close_rp_after.min(pos);
                break;
            }
        }
    }
    Ok(out)
}

fn strip_rp_and_tags(
    s: &str,
    memo: &mut InlineScanMemo,
    ctx: &mut ImportContext<'_>,
) -> Result<String, ImportError> {
    let mut cleaned = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let Some(rp_open) = find_ascii_ci(rest, "<rp") else {
            memo.charge_steps(rest.len(), ctx)?;
            cleaned.push_str(rest);
            break;
        };
        memo.charge_steps(rp_open + 3, ctx)?;
        cleaned.push_str(&rest[..rp_open]);
        if let Some(rp_close) = find_ascii_ci(&rest[rp_open..], "</rp>") {
            memo.charge_steps(rp_close + 5, ctx)?;
            rest = &rest[rp_open + rp_close + 5..];
        } else {
            memo.charge_steps(rest.len() - rp_open, ctx)?;
            cleaned.push_str(&rest[rp_open..]);
            break;
        }
    }
    Ok(strip_simple_tags(&cleaned))
}

fn push_text(
    out: &mut Vec<Inline>,
    text: &str,
    ctx: &mut ImportContext<'_>,
) -> Result<(), ImportError> {
    if text.is_empty() {
        return Ok(());
    }
    ctx.content_budget.add_text_words(text)?;
    if let Some(Inline::Text(prev)) = out.last_mut() {
        if prev.ends_with(' ') && text.starts_with(' ') {
            prev.push_str(text.trim_start_matches(' '));
        } else {
            prev.push_str(text);
        }
    } else {
        ctx.content_budget.add_inlines(1)?;
        out.push(Inline::Text(text.to_string()));
    }
    Ok(())
}

fn append_merged_inlines(dst: &mut Vec<Inline>, src: Vec<Inline>) {
    for inl in src {
        match (dst.last_mut(), inl) {
            (Some(Inline::Text(prev)), Inline::Text(next)) => {
                if prev.ends_with(' ') && next.starts_with(' ') {
                    prev.push_str(next.trim_start_matches(' '));
                } else {
                    prev.push_str(&next);
                }
            }
            (_, other) => dst.push(other),
        }
    }
}

/// Decodes a single HTML5 numeric or named character reference at the start of `s` (which must
/// begin with `&`) in O(1) bounded lookahead (`P5-03`). Returns `(decoded_char, bytes_consumed)`.
fn decode_html_entity_at(s: &str) -> Option<(char, usize)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'&') || bytes.len() < 3 {
        return None;
    }
    if bytes[1] == b'#' {
        if bytes.len() >= 4 && matches!(bytes[2], b'x' | b'X') {
            let mut end = 3usize;
            let limit = bytes.len().min(3 + 6);
            while end < limit && bytes[end].is_ascii_hexdigit() {
                end += 1;
            }
            if end > 3 && bytes.get(end) == Some(&b';') {
                let cp = u32::from_str_radix(&s[3..end], 16).ok()?;
                let ch = if cp == 0 {
                    '\u{FFFD}'
                } else {
                    char::from_u32(cp).unwrap_or('\u{FFFD}')
                };
                return Some((ch, end + 1));
            }
            return None;
        }
        let mut end = 2usize;
        let limit = bytes.len().min(2 + 7);
        while end < limit && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end > 2 && bytes.get(end) == Some(&b';') {
            let cp = s[2..end].parse::<u32>().ok()?;
            let ch = if cp == 0 {
                '\u{FFFD}'
            } else {
                char::from_u32(cp).unwrap_or('\u{FFFD}')
            };
            return Some((ch, end + 1));
        }
        return None;
    }
    if !bytes[1].is_ascii_alphabetic() {
        return None;
    }
    let mut end = 2usize;
    let limit = bytes.len().min(1 + 12);
    while end < limit && bytes[end].is_ascii_alphanumeric() {
        end += 1;
    }
    if bytes.get(end) != Some(&b';') {
        return None;
    }
    let name = &s[1..end];
    let ch = lookup_html5_book_entity(name)?;
    Some((ch, end + 1))
}

fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut plain_start = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&'
            && let Some((ch, consumed)) = decode_html_entity_at(&s[i..])
        {
            out.push_str(&s[plain_start..i]);
            out.push(ch);
            i += consumed;
            plain_start = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&s[plain_start..]);
    out
}

fn lookup_html5_book_entity(name: &str) -> Option<char> {
    Some(match name {
        // Core XML/HTML markup entities
        "amp" | "AMP" => '&',
        "lt" | "LT" => '<',
        "gt" | "GT" => '>',
        "quot" | "QUOT" => '"',
        "apos" => '\'',
        // Whitespace and bidi/joiner controls
        "nbsp" => '\u{00A0}',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "hairsp" => '\u{200A}',
        "numsp" => '\u{2007}',
        "puncsp" => '\u{2008}',
        "shy" => '\u{00AD}',
        "zwnj" => '\u{200C}',
        "zwj" => '\u{200D}',
        "lrm" => '\u{200E}',
        "rlm" => '\u{200F}',
        // Typography, dashes, quotes, and editorial punctuation
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "horbar" => '\u{2015}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "sbquo" => '\u{201A}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "bdquo" => '\u{201E}',
        "laquo" => '\u{00AB}',
        "raquo" => '\u{00BB}',
        "lsaquo" => '\u{2039}',
        "rsaquo" => '\u{203A}',
        "bull" => '\u{2022}',
        "middot" => '\u{00B7}',
        "dagger" => '\u{2020}',
        "Dagger" => '\u{2021}',
        "sect" => '\u{00A7}',
        "para" => '\u{00B6}',
        "permil" => '\u{2030}',
        "prime" => '\u{2032}',
        "Prime" => '\u{2033}',
        "iexcl" => '\u{00A1}',
        "iquest" => '\u{00BF}',
        "brvbar" => '\u{00A6}',
        "oline" => '\u{203E}',
        "frasl" => '\u{2044}',
        // Legal, currency, math, and book symbols
        "copy" | "COPY" => '\u{00A9}',
        "reg" | "REG" => '\u{00AE}',
        "trade" | "TRADE" => '\u{2122}',
        "times" => '\u{00D7}',
        "divide" => '\u{00F7}',
        "minus" => '\u{2212}',
        "plusmn" => '\u{00B1}',
        "deg" => '\u{00B0}',
        "frac12" => '\u{00BD}',
        "frac14" => '\u{00BC}',
        "frac34" => '\u{00BE}',
        "sup1" => '\u{00B9}',
        "sup2" => '\u{00B2}',
        "sup3" => '\u{00B3}',
        "ordf" => '\u{00AA}',
        "ordm" => '\u{00BA}',
        "micro" => '\u{00B5}',
        "not" => '\u{00AC}',
        "macr" => '\u{00AF}',
        "acute" => '\u{00B4}',
        "cedil" => '\u{00B8}',
        "uml" => '\u{00A8}',
        "curren" => '\u{00A4}',
        "cent" => '\u{00A2}',
        "pound" => '\u{00A3}',
        "yen" => '\u{00A5}',
        "euro" => '\u{20AC}',
        "larr" => '\u{2190}',
        "uarr" => '\u{2191}',
        "rarr" => '\u{2192}',
        "darr" => '\u{2193}',
        "harr" => '\u{2194}',
        "infin" => '\u{221E}',
        "ne" => '\u{2260}',
        "le" => '\u{2264}',
        "ge" => '\u{2265}',
        "asymp" => '\u{2248}',
        "equiv" => '\u{2261}',
        "radic" => '\u{221A}',
        "sum" => '\u{2211}',
        "prod" => '\u{220F}',
        "int" => '\u{222B}',
        "part" => '\u{2202}',
        "loz" => '\u{25CA}',
        "spades" => '\u{2660}',
        "clubs" => '\u{2663}',
        "hearts" => '\u{2665}',
        "diams" => '\u{2666}',
        "check" => '\u{2713}',
        "cross" => '\u{2717}',
        // Common Latin-1 and European diacritics
        "Agrave" => '\u{00C0}',
        "Aacute" => '\u{00C1}',
        "Acirc" => '\u{00C2}',
        "Atilde" => '\u{00C3}',
        "Auml" => '\u{00C4}',
        "Aring" => '\u{00C5}',
        "AElig" => '\u{00C6}',
        "Ccedil" => '\u{00C7}',
        "Egrave" => '\u{00C8}',
        "Eacute" => '\u{00C9}',
        "Ecirc" => '\u{00CA}',
        "Euml" => '\u{00CB}',
        "Igrave" => '\u{00CC}',
        "Iacute" => '\u{00CD}',
        "Icirc" => '\u{00CE}',
        "Iuml" => '\u{00CF}',
        "ETH" => '\u{00D0}',
        "Ntilde" => '\u{00D1}',
        "Ograve" => '\u{00D2}',
        "Oacute" => '\u{00D3}',
        "Ocirc" => '\u{00D4}',
        "Otilde" => '\u{00D5}',
        "Ouml" => '\u{00D6}',
        "Oslash" => '\u{00D8}',
        "Ugrave" => '\u{00D9}',
        "Uacute" => '\u{00DA}',
        "Ucirc" => '\u{00DB}',
        "Uuml" => '\u{00DC}',
        "Yacute" => '\u{00DD}',
        "THORN" => '\u{00DE}',
        "szlig" => '\u{00DF}',
        "agrave" => '\u{00E0}',
        "aacute" => '\u{00E1}',
        "acirc" => '\u{00E2}',
        "atilde" => '\u{00E3}',
        "auml" => '\u{00E4}',
        "aring" => '\u{00E5}',
        "aelig" => '\u{00E6}',
        "ccedil" => '\u{00E7}',
        "egrave" => '\u{00E8}',
        "eacute" => '\u{00E9}',
        "ecirc" => '\u{00EA}',
        "euml" => '\u{00EB}',
        "igrave" => '\u{00EC}',
        "iacute" => '\u{00ED}',
        "icirc" => '\u{00EE}',
        "iuml" => '\u{00EF}',
        "eth" => '\u{00F0}',
        "ntilde" => '\u{00F1}',
        "ograve" => '\u{00F2}',
        "oacute" => '\u{00F3}',
        "ocirc" => '\u{00F4}',
        "otilde" => '\u{00F5}',
        "ouml" => '\u{00F6}',
        "oslash" => '\u{00F8}',
        "ugrave" => '\u{00F9}',
        "uacute" => '\u{00FA}',
        "ucirc" => '\u{00FB}',
        "uuml" => '\u{00FC}',
        "yacute" => '\u{00FD}',
        "thorn" => '\u{00FE}',
        "yuml" => '\u{00FF}',
        "OElig" => '\u{0152}',
        "oelig" => '\u{0153}',
        "Scaron" => '\u{0160}',
        "scaron" => '\u{0161}',
        "Yuml" => '\u{0178}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
    use crate::importer::zip_io::ZipBudget;
    use crate::warning_classify::WarningDetail;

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
        // F-2 prose guard: `# Chapter` + direct prose + `## Subheading` MUST stay flat chapters!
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

        // Fenced code block -> BlockQuote
        assert!(matches!(&blocks[7], Block::BlockQuote(_)));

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
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::MarkdownCodeBlocksFlattened { count: 1 })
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
        // between a leading `---` and a later `---` scene break is never silently dropped (P5-02).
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

        // R2-13: explicit `dir:` and `direction:` frontmatter keys (rtl, ltr, vertical-rl).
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

    #[test]
    fn markdown_gfm_table_caps_columns_bills_rows_and_preserves_cell_images() {
        use base64::Engine as _;

        // 1,000-column header + 10,000 `|` rows (W4C-02): must stay bounded in memory, cap at 64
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

        // Embedded `data:` image inside a table cell must be preserved rather than discarded (W4C-18).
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
        // W4C-05: 4 `#` chapters (2 with direct prose + `##` subheading, 2 pure containers) MUST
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
        // W4C-07: YAML block scalars must preserve frontmatter cleanly with zero malformed warnings!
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
        // W4C-05: Flat 4-chapter book, ZERO Parts!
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

        // W4C-15: Truncated Markdown title must use format-neutral wording (never "EPUB").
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
    fn markdown_n1_n2_n4_linear_delimiter_runs_ruby_scans_and_pipe_lines() {
        use std::time::{Duration, Instant};

        let run_budgeted = |label: &str, md: &str, expect_steps: bool| -> (Work, usize, Duration) {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename: Some("stress.md"),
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

        // N1: 200,000 repeated `*` and `_` runs must scan in linear charged steps and < 200 ms.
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
            ("N1 a + 200k *", &star_run, true),
            ("N1 a + 200k _", &under_run, true),
            ("N1 bare 200k _", &bare_under, false),
            ("N1 bare 200k *", &bare_star, false),
        ] {
            let (work, _, elapsed) = run_budgeted(label, md, expect_steps);
            assert!(!work.tree.is_empty(), "{label} produced empty tree");
            assert!(
                elapsed < limit,
                "{label} took {elapsed:?}, expected < {limit:?}"
            );
        }

        // N2: `<ruby>` / `<rt>` / `<rp>` stress patterns (both open and closed) must stay linear.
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
            ("N2 unclosed ruby + 30k rt", &ruby_rt_open),
            ("N2 closed ruby + 30k rt", &ruby_rt_closed),
            ("N2 unclosed ruby + 30k rp", &ruby_rp_open),
            ("N2 closed ruby + 30k rp", &ruby_rp_closed),
            ("N2 closed ruby + 30k rt + unclosed rp", &ruby_rt_rp_closed),
        ] {
            let (work, _, elapsed) = run_budgeted(label, md, true);
            assert!(!work.tree.is_empty(), "{label} produced empty tree");
            assert!(
                elapsed < ruby_limit,
                "{label} took {elapsed:?}, expected < {ruby_limit:?}"
            );
        }

        // N4: two lines of 200,000 `|` must reject GFM table detection immediately without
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
        let (pipes_work, _, pipes_elapsed) = run_budgeted("N4 2x200k pipes", &pipes_md, true);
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
    fn markdown_n3_n9_frontmatter_thematic_break_guard_and_block_scalars() {
        // N3: leading `---` followed by blank line, `# Chapter 1`, prose, and another `---`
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

        // N9: YAML block scalars (`title: >-`, `author: |`, `lang: >-`) collect & fold values.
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
    fn markdown_n5_n6_n7_n8_nested_emphasis_wrapped_inlines_link_apostrophe_and_year_lines() {
        let first_para_inlines = |md: &str| -> Vec<Inline> {
            let work = import_md(Some("inline.md"), md).unwrap();
            match &work.tree[0].blocks[0] {
                Block::Paragraph { content, .. } => content.clone(),
                other => panic!("expected Paragraph, got {other:?}"),
            }
        };

        // N5: emphasis containing strong with the same delimiter (`*` and `_`).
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

        // N6: inlines crossing soft newlines in hard-wrapped paragraphs + explicit hard breaks.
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

        // N7: apostrophe inside a link URL must not open a title quote or poison later links.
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

        // N8: arbitrary `N.` line (`1987.`) must not interrupt a paragraph; `1.` still does.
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
    fn markdown_p5_frontmatter_trap_entities_and_bundle_roundtrips() {
        // P5-02: leading `---` + `Key: value` prose + blank line + body prose + scene break `---`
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

        // P5-03: HTML5 named and numeric entities decode cleanly in prose, <sup>/<sub>, and <ruby>,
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
    fn r3a_10_inline_html_comments_flanking_prose_are_never_dropped() {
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
    fn wave5_r4_markdown_empty_headings_ordered_list_start_and_html_comments() {
        use crate::export::docx::export_docx;
        use crate::export::epub::export_epub;
        use crate::export::markdown::export_markdown;
        use crate::export::{ExportManuscriptArgs, ExportManuscriptFormat};
        use crate::model::{OrderedListStyle, Project};
        use crate::typeset::markup::generate_typst_source;
        use std::collections::{BTreeMap, HashMap};

        // R4-07 / F2: empty ATX `# ` headings preserve chapter boundaries when a book has untitled
        // chapters (including optional BackMatter like `# Colophon {#colophon .unnumbered}`), while
        // stray empty `#` lines in titled H1 or H2 books never create phantom chapters or collapse.
        let untitled_md = "# \n\nEmma Woodhouse.\n\n# \n\nMr Knightley.\n\n# \n\nHarriet Smith.\n\n# Colophon {#colophon .unnumbered}\n\nSet in a free typeface.\n";
        let untitled = import_md(Some("untitled.md"), untitled_md).expect("import untitled md");
        let titles: Vec<&str> = untitled.tree.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Chapter 1",
                "Chapter 2",
                "Chapter 3",
                "Colophon {#colophon .unnumbered}"
            ]
        );
        assert!(
            untitled
                .import_warnings
                .iter()
                .any(|w| w.contains("empty headings")),
            "expected empty heading warning: {:?}",
            untitled.import_warnings
        );

        // F2 (a): stray empty `#` after titled `# Chapter One` must NOT split into 0-block
        // `"Chapter One"` + phantom `"Chapter 1"`.
        let stray_after_h1 =
            "# Chapter One\n\n#\n\nBody of chapter one.\n\n# Chapter Two\n\nBody of chapter two.\n";
        let stray_h1_work = import_md(Some("stray.md"), stray_after_h1).expect("import stray h1");
        let stray_titles: Vec<&str> = stray_h1_work
            .tree
            .iter()
            .map(|n| n.title.as_str())
            .collect();
        assert_eq!(stray_titles, vec!["Chapter One", "Chapter Two"]);
        assert_eq!(
            stray_h1_work.tree[0].blocks.len(),
            1,
            "Chapter One must keep its body paragraph"
        );
        assert!(
            !stray_h1_work
                .import_warnings
                .iter()
                .any(|w| w.contains("empty heading")),
            "unexpected empty heading warning: {:?}",
            stray_h1_work.import_warnings
        );

        // F2 (b): stray empty `#` before intro in an H2-chaptered book must preserve front matter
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

        // R4-10: ordered list starting at 3 preserves start: Some(3) across Typst, Markdown,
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

        // R4-15: inline and multi-line HTML comments are stripped while preserving quire:kind,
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
}

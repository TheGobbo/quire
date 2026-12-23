mod align;
mod dom;
mod figures;
mod footnotes;
mod head;
mod lower;
mod ruby;
mod sections;
mod tags;
mod toc_scan;
mod white_space;

use std::collections::{HashMap, HashSet};

use quick_xml::escape::unescape;

use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog};
use quire_core::importer::outline::{OutlineItem, split_heading_title_and_footnotes};
use quire_core::importer::postprocess::{
    collapse_inline_ws, collapse_ws, duplicate_leading_heading_range, names_prose_matter,
    remove_title_repeat, title_repeat_has_paragraph,
};
use quire_core::model::{
    AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, TextAlign, TextDirection,
};

use crate::css::{CssRules, OriginAllocator, OriginId};

use figures::ImageImporter;
use footnotes::{ScannedDoc, index_footnotes};
use lower::{DocumentInput, lower_document};
use sections::SectionInput;

pub(crate) use align::ComplexCssRuleCache;
pub(crate) use figures::{ImageSource, upgrade_lightbox_thumbnails};
pub(crate) use footnotes::CrossFileFootnotes;
pub(crate) use toc_scan::{ScannedAnchors, scan_toc_anchors};

/// A spine document's source: its decoded text, which is dropped once its tree is built, or
/// the tree that a cross-file note scan built ahead of the document's turn.
pub(crate) enum SpineDoc {
    Text(String),
    Scanned(Box<ScannedDoc>),
}

impl SpineDoc {
    /// Builds a document whose build an earlier turn already charged, under a spare budget.
    pub(crate) fn build_spare(xhtml: &str, path: &str) -> Result<Self, ImportError> {
        let doc = ScannedDoc::build(xhtml, path, &mut ImportContentBudget::new())?;
        Ok(Self::Scanned(Box::new(doc)))
    }
}

/// The inline formatting that encloses a text run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TextStyle {
    pub(super) em: bool,
    pub(super) strong: bool,
    pub(super) sup: bool,
    pub(super) sub: bool,
}

#[derive(Debug, Default)]
pub(crate) struct XhtmlDocMeta {
    pub(crate) dir: Option<TextDirection>,
    pub(crate) lang: Option<String>,
    pub(crate) has_vertical_style: bool,
    pub(crate) title: Option<String>,
    pub(crate) authors: Vec<String>,
    /// Reading-system `<nav>` lists left out of the navigation document.
    pub(crate) skipped_navs: usize,
    /// TOC fragment splits whose anchor the document lacks; the TOC entries dangle.
    pub(crate) missing_split_anchors: usize,
    /// Inline formatting reopenings recovered across block boundaries in this document.
    pub(crate) reopened_formatting_count: usize,
    /// Note definitions left unclosed at EOF and therefore not indexed as footnotes.
    pub(crate) unclosed_note_defs_at_eof: usize,
    /// Text that a raw-text element without its end tag hid.
    pub(crate) hidden_by_unclosed: Option<dom::HiddenText>,
}

/// What the parser knows about an emitted block that the block itself cannot carry. One entry
/// per block, kept in step with the block list.
///
/// `CssClass` and `Quote` record that an alignment came from a CSS class rule, so dominant
/// body-class boilerplate can be suppressed book-wide without discarding explicit inline/HTML
/// overrides. `HeadingLeadImage` marks an image that sits inside the heading right after it
/// (`<h2><img/>Title</h2>`), so a chapter split at that heading takes the image along.
#[derive(Debug, Clone)]
pub(crate) enum BlockAlignOrigin {
    None,
    CssClass(OriginId),
    Quote(Vec<Option<OriginId>>),
    HeadingLeadImage,
}

pub(crate) struct ParsedSection {
    pub(crate) title: String,
    pub(crate) blocks: Vec<Block>,
    pub(crate) align_origins: Vec<BlockAlignOrigin>,
    pub(crate) is_continuation: bool,
    pub(crate) is_lightbox_wrapper: bool,
    pub(crate) is_explicit_frontmatter: bool,
    pub(crate) is_endnotes_section: bool,
    pub(crate) explicit_node_kind: Option<NodeKind>,
    pub(crate) has_quire_chapter_title: bool,
    /// Quire exported the section as a node with no title of its own ([`crate::UNTITLED_CLASS`]).
    pub(crate) untitled: bool,
    pub(crate) used_html_title_fallback: bool,
    pub(crate) matched_fragment: Option<String>,
    pub(crate) skipped_footnote_ids: Vec<String>,
}

pub(crate) struct PendingNode {
    pub(crate) kind: NodeKind,
    pub(crate) title: String,
    pub(crate) blocks: Vec<Block>,
    pub(crate) align_origins: Vec<BlockAlignOrigin>,
    pub(crate) has_quire_chapter_title: bool,
    pub(crate) container_id: Option<usize>,
    pub(crate) self_container_id: Option<usize>,
    /// A TOC entry started the node, rather than the importer (a cover, a navigation document,
    /// a spine file no entry points into).
    pub(crate) toc_entry: bool,
}

impl PendingNode {
    /// Whether text that opens the next spine file, before the TOC entry that points into it,
    /// continues this node: a chapter, or matter of running prose that a TOC entry started (a
    /// Prologue is front matter, an Epilogue back matter). Other matter (a Contents page, a
    /// Copyright page, a Glossary) does not take it, so the text never hides in an excluded node
    /// or lifts a short one into print.
    pub(crate) fn accepts_leading_continuation(&self) -> bool {
        self.kind == NodeKind::Chapter || (self.toc_entry && names_prose_matter(&self.title))
    }
}

/// Strips duplicate leading heading blocks from each pending node, keeping their notes, while
/// keeping parallel `align_origins` synchronized and clearing any `HeadingLeadImage` markers
/// that belonged to a removed heading. A removed paragraph is reported in `warnings`.
pub(crate) fn strip_duplicate_leading_headings(
    pending_nodes: &mut [PendingNode],
    warnings: &mut ImportWarningLog,
) {
    for pn in pending_nodes {
        if pn.has_quire_chapter_title {
            continue;
        }
        if let Some(range) = duplicate_leading_heading_range(&pn.blocks, &pn.title) {
            if title_repeat_has_paragraph(&pn.blocks, &range) {
                warnings.push_structured_with(|| {
                    StructuredWarning::import_title_paragraph_removed(pn.title.clone())
                });
            }
            let mut prev = range.start.min(pn.align_origins.len());
            while prev > 0
                && matches!(
                    pn.align_origins[prev - 1],
                    BlockAlignOrigin::HeadingLeadImage
                )
            {
                pn.align_origins[prev - 1] = BlockAlignOrigin::None;
                prev -= 1;
            }
            let kept_notes = remove_title_repeat(&mut pn.blocks, range.clone());
            if range.start < pn.align_origins.len() {
                let end = range.end.min(pn.align_origins.len());
                pn.align_origins.splice(
                    range.start..end,
                    kept_notes.then_some(BlockAlignOrigin::None),
                );
            }
        }
    }
}

/// Suppresses start-edge CSS-class alignment that covers the dominant body paragraphs
/// (e.g. Calibre `.calibre1 { text-align: left }` on >50% of paragraphs) so Quire's
/// `LayoutSpec.justify` stays authoritative, then converts `pending_nodes` into `LiteraryNode`s
/// and returns per-node `HeadingLeadImage` block indices.
pub(crate) fn finalize_pending_nodes_with_alignment(
    pending_nodes: Vec<PendingNode>,
    origin_count: usize,
    book_is_rtl: bool,
    tree: &mut Vec<LiteraryNode>,
) -> Vec<Vec<usize>> {
    let start_edge = if book_is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };
    let mut total_paragraphs = 0usize;
    let mut start_edge_counts = vec![0usize; origin_count];
    for pn in &pending_nodes {
        for (blk, origin) in pn.blocks.iter().zip(pn.align_origins.iter()) {
            match (blk, origin) {
                (Block::Paragraph { align, .. }, BlockAlignOrigin::CssClass(origin_id)) => {
                    total_paragraphs += 1;
                    if *align == Some(start_edge)
                        && let Some(slot) = start_edge_counts.get_mut(origin_id.0 as usize)
                    {
                        *slot += 1;
                    }
                }
                (Block::Paragraph { .. }, _) => {
                    total_paragraphs += 1;
                }
                (Block::BlockQuote(children), BlockAlignOrigin::Quote(child_origins)) => {
                    for (cb, co) in children.iter().zip(child_origins.iter()) {
                        if let Block::Paragraph { align, .. } = cb {
                            total_paragraphs += 1;
                            if *align == Some(start_edge)
                                && let Some(origin_id) = co
                                && let Some(slot) = start_edge_counts.get_mut(origin_id.0 as usize)
                            {
                                *slot += 1;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut any_suppressed = false;
    let suppressed_origins: Vec<bool> = if total_paragraphs >= 4 {
        start_edge_counts
            .into_iter()
            .map(|count| {
                let suppress = count * 2 > total_paragraphs;
                if suppress {
                    any_suppressed = true;
                }
                suppress
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut heading_lead_images: Vec<Vec<usize>> = Vec::with_capacity(pending_nodes.len());
    for (next_node_id, mut pn) in (1u32..).zip(pending_nodes) {
        if any_suppressed {
            for (blk, origin) in pn.blocks.iter_mut().zip(pn.align_origins.iter()) {
                match (blk, origin) {
                    (
                        Block::Paragraph { align, .. } | Block::Heading { align, .. },
                        BlockAlignOrigin::CssClass(origin_id),
                    ) if *align == Some(start_edge)
                        && suppressed_origins
                            .get(origin_id.0 as usize)
                            .copied()
                            .unwrap_or(false) =>
                    {
                        *align = None;
                    }
                    (Block::BlockQuote(children), BlockAlignOrigin::Quote(child_origins)) => {
                        for (cb, co) in children.iter_mut().zip(child_origins.iter()) {
                            if let (
                                Block::Paragraph { align, .. } | Block::Heading { align, .. },
                                Some(origin_id),
                            ) = (cb, co)
                                && *align == Some(start_edge)
                                && suppressed_origins
                                    .get(origin_id.0 as usize)
                                    .copied()
                                    .unwrap_or(false)
                            {
                                *align = None;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        heading_lead_images.push(
            pn.align_origins
                .iter()
                .enumerate()
                .filter_map(|(idx, origin)| {
                    matches!(origin, BlockAlignOrigin::HeadingLeadImage).then_some(idx)
                })
                .collect(),
        );
        tree.push(LiteraryNode {
            id: NodeId(next_node_id),
            kind: pn.kind,
            title: pn.title,
            blocks: pn.blocks,
            children: Vec::new(),
        });
    }
    heading_lead_images
}

/// Turns a node's blocks into the shared Outline IR (`DA-12`): each heading becomes an
/// [`OutlineItem::Heading`] with its notes kept apart from its title, and an image that opens a
/// heading (`lead_images`, as [`finalize_pending_nodes_with_alignment`] returns them) follows
/// that heading, so a split at the heading takes the image into the heading's chapter.
pub(crate) fn push_outline_items(
    blocks: Vec<Block>,
    lead_images: &[usize],
    items: &mut Vec<OutlineItem>,
) {
    let plain = |block| OutlineItem::Block {
        block,
        align_explicit: false,
    };
    let mut lead = lead_images.iter().copied().peekable();
    let mut deferred: Vec<Block> = Vec::new();
    for (idx, block) in blocks.into_iter().enumerate() {
        while lead.next_if(|&l| l < idx).is_some() {}
        if lead.next_if_eq(&idx).is_some() {
            deferred.push(block);
            continue;
        }
        match block {
            Block::Heading {
                level,
                content,
                align,
            } => {
                let (title, footnotes) = split_heading_title_and_footnotes(&content);
                items.push(OutlineItem::Heading {
                    level,
                    title,
                    inlines: content,
                    align,
                    explicit_kind: None,
                    footnotes,
                });
                items.extend(deferred.drain(..).map(plain));
            }
            other => {
                items.extend(deferred.drain(..).map(plain));
                items.push(plain(other));
            }
        }
    }
    items.extend(deferred.into_iter().map(plain));
}

/// What the TOC decided for one spine document.
#[derive(Default)]
pub(crate) struct SectionToc<'b> {
    /// The title of the document's first section, before any heading names it.
    pub(crate) default_title: &'b str,
    /// Book-level title from OPF metadata, used to reject repeated book titles in `<title>` fallbacks.
    pub(crate) book_title: &'b str,
    /// Whether the spine holds more than one content document.
    pub(crate) has_multiple_spine_files: bool,
    /// The fragment ids that start a new section, with their titles.
    pub(crate) fragment_splits: Option<&'b HashMap<&'b str, &'b str>>,
    /// A TOC entry that splits points at the whole document.
    pub(crate) has_unfragmented_toc: bool,
    /// Content before the first split continues the previous chapter.
    pub(crate) allow_leading_continuation: bool,
    pub(crate) skip_reading_system_navs: bool,
}

/// Result of worker-thread parallel pre-parsing of one EPUB spine XHTML file on native targets.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) enum PreparsedSpineDoc {
    /// Chapter had no images, `<style>`, `<a href>`, footnote definitions, or complex CSS rules,
    /// so it was fully lowered on the worker thread.
    Lowered {
        sections: Vec<ParsedSection>,
        meta: XhtmlDocMeta,
    },
    /// Chapter needs archive/asset/footnote/origin state from the sequential loop, so only DOM
    /// construction and footnote indexing ran in parallel.
    Scanned(Box<ScannedDoc>),
}

/// Parses a single EPUB spine document on a worker thread (native only) starting from a snapshot
/// of the book's remaining `base_budget` so no worker can ever exceed the book's remaining limit,
/// with isolated warnings that the caller merges in deterministic spine order.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn preparse_spine_chapter(
    raw_bytes: Vec<u8>,
    source_path: &str,
    file_dir: &str,
    toc: SectionToc<'_>,
    manifest_css_rules: &CssRules,
    book_is_rtl: bool,
    base_budget: &ImportContentBudget,
) -> Result<(PreparsedSpineDoc, ImportContentBudget, ImportWarningLog), ImportError> {
    let mut local_budget = base_budget.clone();
    let mut local_warnings = ImportWarningLog::new();
    let xhtml = quire_core::importer::zip_io::decode_xml_bytes_owned(
        raw_bytes,
        source_path,
        &mut local_warnings,
    );
    let built = dom::build(&xhtml, source_path, &mut local_budget)?;
    drop(xhtml);
    if let Some(err) = built.error {
        return Err(ImportError::Parse(err));
    }
    let index = index_footnotes(&built.dom, source_path, file_dir, &mut local_budget)?;
    let can_lower_in_parallel = built.dom.is_parallel_lower_safe()
        && index.defs.is_empty()
        && manifest_css_rules.complex_rules.is_empty();
    let scanned = ScannedDoc { built, index };
    if !can_lower_in_parallel {
        return Ok((
            PreparsedSpineDoc::Scanned(Box::new(scanned)),
            local_budget,
            local_warnings,
        ));
    }

    let mut dummy_origin = OriginAllocator::new();
    let mut local_css_cache = ComplexCssRuleCache::default();
    let mut dummy_assets = quire_core::model::AssetStore::default();
    let mut dummy_seen = HashMap::new();
    let mut dummy_failed = HashSet::new();
    let mut dummy_seq = 0usize;
    let mut dummy_links = HashMap::new();
    let (sections, meta) = parse_xhtml_sections(
        SpineDoc::Scanned(Box::new(scanned)),
        source_path,
        file_dir,
        toc,
        false,
        manifest_css_rules,
        &mut dummy_origin,
        &mut local_css_cache,
        book_is_rtl,
        ImageSource::Standalone,
        None,
        &mut local_budget,
        &mut dummy_assets,
        &mut dummy_seen,
        &mut dummy_failed,
        &mut dummy_seq,
        &mut dummy_links,
        &mut local_warnings,
    )?;
    Ok((
        PreparsedSpineDoc::Lowered { sections, meta },
        local_budget,
        local_warnings,
    ))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_xhtml_sections<'b, 'a>(
    doc: SpineDoc,
    source_path: &'b str,
    file_dir: &'b str,
    toc: SectionToc<'b>,
    isolate_preface_container: bool,
    manifest_css_rules: &'b CssRules,
    origin_alloc: &'b mut OriginAllocator,
    shared_css_cache: &'b mut ComplexCssRuleCache,
    book_is_rtl: bool,
    image_source: ImageSource<'b, 'a>,
    cross_file_footnotes: Option<&'b mut CrossFileFootnotes>,
    content_budget: &'b mut ImportContentBudget,
    assets: &'b mut quire_core::model::AssetStore,
    seen_assets: &'b mut HashMap<String, AssetId>,
    failed_assets: &'b mut HashSet<String>,
    data_uri_seq: &'b mut usize,
    linked_image_targets: &'b mut HashMap<AssetId, String>,
    import_warnings: &'b mut ImportWarningLog,
) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
    let (built, index) = match doc {
        SpineDoc::Scanned(scanned) => {
            let ScannedDoc { built, index } = *scanned;
            (built, Some(index))
        }
        SpineDoc::Text(xhtml) => (dom::build(&xhtml, source_path, content_budget)?, None),
    };
    if let Some(err) = built.error {
        return Err(ImportError::Parse(err));
    }
    let reopened_formatting_count = built.reopened_formatting;
    let hidden_by_unclosed = built.hidden_by_unclosed;
    let dom = built.dom;
    let index = match index {
        Some(index) => index,
        None => index_footnotes(&dom, source_path, file_dir, content_budget)?,
    };
    let unclosed_note_defs_at_eof = index.unclosed_eof_defs;
    let head = head::read_head(
        &dom,
        source_path,
        manifest_css_rules,
        origin_alloc,
        content_budget,
        import_warnings,
    )?;
    let input = SectionInput {
        source_path,
        file_dir,
        default_title: toc.default_title,
        book_title: toc.book_title,
        has_multiple_spine_files: toc.has_multiple_spine_files,
        fragment_splits: toc.fragment_splits,
        has_unfragmented_toc: toc.has_unfragmented_toc,
        allow_leading_continuation: toc.allow_leading_continuation,
        isolate_preface_container,
        skip_reading_system_navs: toc.skip_reading_system_navs,
        manifest_css_rules,
        book_is_rtl,
    };
    let (sections, counts) = lower_document(
        &dom,
        DocumentInput {
            input: &input,
            images: ImageImporter {
                source_path,
                file_dir,
                source: image_source,
                assets,
                seen_assets,
                failed_assets,
                data_uri_seq,
                linked_image_targets,
            },
            head: &head,
            index,
            cross: cross_file_footnotes,
            shared_css_cache,
            budget: content_budget,
            warnings: import_warnings,
        },
    )?;
    let mut meta = head.meta;
    meta.skipped_navs = counts.skipped_navs;
    meta.missing_split_anchors = counts.missing_split_anchors;
    meta.reopened_formatting_count = reopened_formatting_count;
    meta.unclosed_note_defs_at_eof = unclosed_note_defs_at_eof;
    meta.hidden_by_unclosed = hidden_by_unclosed;
    let title = collapse_ws(&head.title);
    if !title.is_empty() {
        meta.title = Some(title);
    }
    Ok((sections, meta))
}

fn push_styled_text(
    inlines: &mut Vec<Inline>,
    raw: &str,
    style: TextStyle,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    content_budget.add_text_words(raw)?;
    let text = collapse_inline_ws(raw);
    if text.is_empty() {
        return Ok(());
    }
    push_styled_inlines(inlines, text, style, content_budget)
}

fn push_styled_inlines(
    inlines: &mut Vec<Inline>,
    text: String,
    style: TextStyle,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if style.sup {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Superscript(text));
    } else if style.sub {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Subscript(text));
    } else if style.strong && style.em {
        content_budget.add_inlines(3)?;
        inlines.push(Inline::Strong(vec![Inline::Emphasis(vec![Inline::Text(
            text,
        )])]));
    } else if style.strong {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Strong(vec![Inline::Text(text)]));
    } else if style.em {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Emphasis(vec![Inline::Text(text)]));
    } else if matches!(inlines.last(), Some(Inline::LineBreak)) && text.starts_with(' ') {
        // A space at the start of a line goes, as a reader drops it.
        let text = text.trim_start_matches(' ');
        if !text.is_empty() {
            content_budget.add_inlines(1)?;
            inlines.push(Inline::Text(text.to_string()));
        }
    } else if let Some(Inline::Text(prev)) = inlines.last_mut() {
        if !(prev.ends_with(' ') && text.starts_with(' ')) {
            prev.push_str(&text);
        } else {
            prev.push_str(text.trim_start());
        }
    } else {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Text(text));
    }
    Ok(())
}

/// Resolves an XML/HTML entity reference without heap allocation for standard named and numeric
/// entities, falling back to `quick_xml::escape::unescape` for rare HTML5 names.
pub(crate) fn decode_entity_ref<'a>(
    raw: &str,
    utf8_buf: &'a mut [u8; 4],
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    match raw {
        "amp" => return Cow::Borrowed("&"),
        "lt" => return Cow::Borrowed("<"),
        "gt" => return Cow::Borrowed(">"),
        "quot" => return Cow::Borrowed("\""),
        "apos" => return Cow::Borrowed("'"),
        "nbsp" => return Cow::Borrowed("\u{00A0}"),
        "mdash" => return Cow::Borrowed("\u{2014}"),
        "ndash" => return Cow::Borrowed("\u{2013}"),
        "rsquo" => return Cow::Borrowed("\u{2019}"),
        "lsquo" => return Cow::Borrowed("\u{2018}"),
        "ldquo" => return Cow::Borrowed("\u{201C}"),
        "rdquo" => return Cow::Borrowed("\u{201D}"),
        "hellip" => return Cow::Borrowed("\u{2026}"),
        "shy" => return Cow::Borrowed("\u{00AD}"),
        "thinsp" => return Cow::Borrowed("\u{2009}"),
        "ensp" => return Cow::Borrowed("\u{2002}"),
        "emsp" => return Cow::Borrowed("\u{2003}"),
        "copy" => return Cow::Borrowed("\u{00A9}"),
        "reg" => return Cow::Borrowed("\u{00AE}"),
        "trade" => return Cow::Borrowed("\u{2122}"),
        "times" => return Cow::Borrowed("\u{00D7}"),
        "deg" => return Cow::Borrowed("\u{00B0}"),
        "laquo" => return Cow::Borrowed("\u{00AB}"),
        "raquo" => return Cow::Borrowed("\u{00BB}"),
        "sect" => return Cow::Borrowed("\u{00A7}"),
        "para" => return Cow::Borrowed("\u{00B6}"),
        "bull" => return Cow::Borrowed("\u{2022}"),
        "middot" => return Cow::Borrowed("\u{00B7}"),
        _ => {}
    }
    if let Some(num) = raw.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            (!hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(hex, 16).ok())
                .flatten()
        } else {
            (!num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()))
                .then(|| num.parse::<u32>().ok())
                .flatten()
        };
        if let Some(n) = code
            && matches!(n, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
            && let Some(ch) = char::from_u32(n)
        {
            return Cow::Borrowed(ch.encode_utf8(utf8_buf));
        }
    }
    if raw.len() <= 60 {
        let mut stack = [0u8; 64];
        stack[0] = b'&';
        stack[1..1 + raw.len()].copy_from_slice(raw.as_bytes());
        stack[1 + raw.len()] = b';';
        if let Ok(wrapped) = std::str::from_utf8(&stack[..raw.len() + 2]) {
            return match unescape(wrapped) {
                Ok(resolved) => Cow::Owned(resolved.into_owned()),
                Err(_) => Cow::Borrowed(" "),
            };
        }
    }
    let wrapped = format!("&{raw};");
    match unescape(&wrapped) {
        Ok(resolved) => Cow::Owned(resolved.into_owned()),
        Err(_) => Cow::Borrowed(" "),
    }
}

pub(crate) fn push_entity_ref(raw: &str, out: &mut String) {
    let mut utf8_buf = [0u8; 4];
    out.push_str(&decode_entity_ref(raw, &mut utf8_buf));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write as _};

    /// Parses `body` as a chapter file next to a one-image archive and returns its blocks.
    fn parse_body(body: &str) -> Vec<Block> {
        use quire_core::importer::zip_io::{ZipBudget, ZipIndex};
        use zip::ZipArchive;

        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            zw.start_file("OEBPS/img.svg", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
                .unwrap();
            zw.finish().unwrap();
        }
        let raw = buf.into_inner();
        let mut cur = Cursor::new(raw.as_slice());
        let reader: &mut dyn quire_core::importer::ReadSeek = &mut cur;
        let mut archive = ZipArchive::new(reader).unwrap();
        let mut warnings = ImportWarningLog::new();
        let zip_index = ZipIndex::build(&archive, &mut warnings).unwrap();
        let mut zip_budget = ZipBudget::new();
        let manifest_by_path = HashMap::new();
        let xhtml = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>{body}</body></html>"#
        );
        let css_rules = CssRules::default();
        let mut origin_alloc = OriginAllocator::new();
        let mut shared_css_cache = ComplexCssRuleCache::default();
        let (sections, _) = parse_xhtml_sections(
            SpineDoc::Text(xhtml),
            "OEBPS/ch1.xhtml",
            "OEBPS",
            SectionToc {
                default_title: "Chapter 1",
                ..SectionToc::default()
            },
            false,
            &css_rules,
            &mut origin_alloc,
            &mut shared_css_cache,
            false,
            ImageSource::Zip {
                archive: &mut archive,
                zip_index: &zip_index,
                zip_budget: &mut zip_budget,
                manifest_by_path: &manifest_by_path,
            },
            None,
            &mut ImportContentBudget::new(),
            &mut quire_core::model::AssetStore::default(),
            &mut HashMap::new(),
            &mut HashSet::new(),
            &mut 0,
            &mut HashMap::new(),
            &mut warnings,
        )
        .unwrap();
        sections.into_iter().flat_map(|s| s.blocks).collect()
    }

    fn image_caption(blocks: &[Block]) -> Option<&str> {
        blocks.iter().find_map(|b| match b {
            Block::Image { caption, .. } => Some(caption.as_deref()),
            _ => None,
        })?
    }

    #[test]
    fn figcaption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<p>Before.</p><figure><img src="img.svg" alt="Press"/><figcaption>Fig. 1. The <em>standing</em> press.</figcaption></figure><p>After.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("Fig. 1. The standing press."));
        assert_eq!(blocks.len(), 3, "caption must not stay a loose paragraph");
        assert_eq!(blocks[2].plain_text(), "After.");
    }

    #[test]
    fn gutenberg_figure_wrapper_caption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<div class="figcenter" style="width: 300px;"><img src="img.svg" alt=""/><div class="caption"><p>FIG. 3.—Sewing frame.</p></div></div><p>Body text.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("FIG. 3.—Sewing frame."));
        assert_eq!(blocks.len(), 2, "caption must not stay a loose paragraph");
    }

    #[test]
    fn chapter_div_keeps_its_prose() {
        // A chapter wrapper is not a figure container, so its `.caption`-looking prose stays.
        let blocks = parse_body(
            r#"<div class="chapter"><img src="img.svg" alt=""/><p class="caption">A long opening paragraph.</p><p>More prose.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert_eq!(blocks.len(), 3);

        // A figure container with two images cannot tell which one the caption belongs to.
        let blocks = parse_body(
            r#"<div class="figure"><img src="img.svg" alt="a"/><img src="img.svg" alt="b"/><p class="caption">Plates I and II.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert!(blocks.iter().any(|b| b.plain_text() == "Plates I and II."));
    }

    #[test]
    fn decode_entity_ref_rejects_signed_numeric_entities() {
        let mut buf = [0u8; 4];
        assert_eq!(decode_entity_ref("#65", &mut buf), "A");
        assert_eq!(decode_entity_ref("#x41", &mut buf), "A");
        assert_eq!(decode_entity_ref("#X41", &mut buf), "A");
        assert_eq!(decode_entity_ref("#+65", &mut buf), " ");
        assert_eq!(decode_entity_ref("#x+41", &mut buf), " ");
        assert_eq!(decode_entity_ref("#-65", &mut buf), " ");
    }
}

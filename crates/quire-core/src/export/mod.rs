//! Headless manuscript and Typst source exporters.
//!
//! All manuscript exporters (Clean EPUB 3.3, Styled `.docx`, Clean Markdown) share one image,
//! caption, hidden-image, XML sanitization, and `MAX_ARCHIVE_TOTAL_BYTES` (`256 MiB`) policy.

pub mod docx;
pub mod epub;
pub mod markdown;
pub mod preset;
pub mod typst_bundle;

pub use preset::{
    ApplyPresetArgs, CraftPreset, ExportPresetArgs, InspectPresetArgs, MAX_PRESET_JSON_BYTES,
    PRESET_SCHEMA_VERSION, PresetAccentTargets, PresetApplied, PresetAssetRef, PresetDirectionSpec,
    PresetDropCapSpec, PresetExported, PresetImpositionSpec, PresetInspection, PresetKeptSettings,
    PresetLayoutSpec, PresetPageArtworkFraming, PresetPageNumberStart, PresetPageOrnament,
    PresetTocConfig,
};

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Write};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::StructuredWarning;
use crate::error::SessionError;
use crate::importer::postprocess::is_text_scene_break;
use crate::model::{
    AssetId, Block, Caption, ImagePlacement, ImageSpec, Inline, LayoutSpec, LiteraryNode, NodeId,
    NodeKind, PageDirection, Project, QUIRE_VERSION, SourceWritingMode, TextDirection, Work,
    image_source_caption, is_rtl_language,
};
use crate::policy::MAX_SAFE_FILENAME_LEN;

fn default_true() -> bool {
    true
}

/// Output format for [`crate::command::CoreCommand::ExportManuscript`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ExportManuscriptFormat {
    Epub,
    Docx,
    Markdown,
    TypstBundle,
}

/// Scope of literary content included in a manuscript export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ExportScope {
    /// Export the entire literary tree (honoring `include_excluded`).
    #[default]
    Work,
    /// Export a single physical volume (`volume_id`, defaulting to the first volume).
    Volume,
}

/// Arguments for [`crate::command::CoreCommand::ExportManuscript`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ExportManuscriptArgs {
    /// Target export format (`epub`, `docx`, `markdown`, or `typst_bundle`).
    pub format: ExportManuscriptFormat,
    /// Export scope (`work` or `volume`; `typst_bundle` always targets one physical volume).
    #[serde(default)]
    pub scope: ExportScope,
    /// Optional 1-based physical volume ID (used when `scope == "volume"` or `format == "typst_bundle"`; defaults to the first volume).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub volume_id: Option<u32>,
    /// Include chapters excluded from physical volumes when `scope == "work"` (default: `false`).
    #[serde(default)]
    pub include_excluded: bool,
    /// Bundle Markdown illustrations into a `.zip` (`manuscript.md` + `images/*`) when images exist (default: `true`).
    #[serde(default = "default_true")]
    pub bundle_images: bool,
    /// Bundle referenced OS system fonts whose OpenType `OS/2.fsType` permits editable redistribution into Typst `.zip` exports (default: `true`).
    #[serde(default = "default_true")]
    pub include_system_fonts: bool,
    /// Include illustrations marked `ImagePlacement::Hidden` in manuscript exports (default: `false`).
    #[serde(default)]
    pub include_hidden_images: bool,
    /// Lay a `.docx` out as the printed book: title, contents, added, divider and end pages, running heads, page numbers and chapter openings. Those extra pages are left out again on import (default: `false`).
    #[serde(default)]
    pub include_book_layout: bool,
    /// Optional RFC 3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) for package metadata; omitted uses a deterministic core timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub modified_utc: Option<String>,
}

impl ExportManuscriptArgs {
    pub fn new(format: ExportManuscriptFormat) -> Self {
        Self {
            format,
            scope: ExportScope::Work,
            volume_id: None,
            include_excluded: false,
            bundle_images: true,
            include_system_fonts: true,
            include_hidden_images: false,
            include_book_layout: false,
            modified_utc: None,
        }
    }
}

/// JSON-serializable export report (binary bytes travel separately from JSON metadata).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ManuscriptExportReport {
    pub format: ExportManuscriptFormat,
    pub filename_ext: String,
    pub mime_type: String,
    pub bytes: usize,
    pub hidden_images_omitted: usize,
    pub warnings: Vec<String>,
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Complete binary + diagnostic output of a manuscript or Typst bundle export.
#[derive(Debug, Clone)]
pub struct ManuscriptExportResult {
    pub format: ExportManuscriptFormat,
    pub bytes: Vec<u8>,
    pub filename_ext: String,
    pub mime_type: String,
    pub hidden_images_omitted: usize,
    pub warnings: Vec<String>,
    pub structured_warnings: Vec<StructuredWarning>,
}

impl ManuscriptExportResult {
    pub fn report(&self) -> ManuscriptExportReport {
        ManuscriptExportReport {
            format: self.format,
            filename_ext: self.filename_ext.clone(),
            mime_type: self.mime_type.clone(),
            bytes: self.bytes.len(),
            hidden_images_omitted: self.hidden_images_omitted,
            warnings: self.warnings.clone(),
            structured_warnings: self.structured_warnings.clone(),
        }
    }
}

/// Filtered literary tree node ready for manuscript export.
pub(crate) struct ExportNode<'a> {
    pub(crate) node_id: NodeId,
    pub(crate) kind: NodeKind,
    pub(crate) title: &'a str,
    pub(crate) blocks: &'a [Block],
    pub(crate) children: Vec<ExportNode<'a>>,
}

/// Resolved export view of a literary project (filtered tree, effective title, and layout hint).
pub(crate) struct ExportSelection<'a> {
    pub(crate) title: String,
    pub(crate) nodes: Vec<ExportNode<'a>>,
    pub(crate) layout: &'a LayoutSpec,
}

/// Resolves the physical volume targeted by `volume_id` (defaulting to the first volume when omitted).
pub(crate) fn resolve_target_volume(
    project: &Project,
    volume_id: Option<u32>,
) -> Result<&crate::model::PhysicalBook, SessionError> {
    if let Some(vid) = volume_id {
        if vid == 0 {
            return Err(SessionError::InvalidInput(
                "invalid 'volume_id': must be >= 1".into(),
            ));
        }
        project
            .volumes
            .iter()
            .find(|v| v.id == vid)
            .ok_or(SessionError::VolumeNotFound(vid))
    } else {
        project.volumes.first().ok_or_else(|| {
            SessionError::InvalidInput("project contains no physical volumes".into())
        })
    }
}

/// Filters `work.tree` according to `scope`, `volume_id`, and `include_excluded`.
pub(crate) fn resolve_export_selection<'a>(
    project: &'a Project,
    work: &'a Work,
    args: &ExportManuscriptArgs,
) -> Result<ExportSelection<'a>, SessionError> {
    let default_layout =
        project.volumes.first().map(|v| &v.layout).ok_or_else(|| {
            SessionError::InvalidInput("project contains no physical volumes".into())
        })?;

    let (included_leaves, title, layout): (Option<HashSet<NodeId>>, String, &'a LayoutSpec) =
        match args.scope {
            ExportScope::Work => {
                if let Some(vid) = args.volume_id {
                    // Validate volume_id eagerly even on Work scope if caller supplied one.
                    let _ = resolve_target_volume(project, Some(vid))?;
                }
                let included = if args.include_excluded {
                    None
                } else {
                    let node_map = work.node_map();
                    let mut set = HashSet::new();
                    for vol in &project.volumes {
                        let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                            .unwrap_or_else(|_| vol.node_ids.clone());
                        set.extend(expanded);
                    }
                    Some(set)
                };
                (included, work.metadata.title.clone(), default_layout)
            }
            ExportScope::Volume => {
                let vol = resolve_target_volume(project, args.volume_id)?;
                let node_map = work.node_map();
                let expanded = Work::expand_node_ids_with_map(&vol.node_ids, &node_map)
                    .unwrap_or_else(|_| vol.node_ids.clone());
                let set: HashSet<NodeId> = expanded.into_iter().collect();
                let title = if project.volumes.len() > 1 {
                    match vol
                        .subtitle
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(sub) => format!("{}: {sub}", vol.title),
                        None => vol.title.clone(),
                    }
                } else {
                    work.metadata.title.clone()
                };
                (Some(set), title, &vol.layout)
            }
        };

    let nodes = filter_nodes(&work.tree, included_leaves.as_ref());
    if !has_any_leaf(&nodes) {
        return Err(SessionError::InvalidInput(
            "no included chapters to export; include at least one chapter or enable include_excluded"
                .into(),
        ));
    }

    Ok(ExportSelection {
        title,
        nodes,
        layout,
    })
}

fn filter_nodes<'a>(
    nodes: &'a [LiteraryNode],
    included: Option<&HashSet<NodeId>>,
) -> Vec<ExportNode<'a>> {
    let mut out = Vec::with_capacity(nodes.len());
    for node in nodes {
        let self_included = included.is_none_or(|set| set.contains(&node.id));
        if !node.children.is_empty() {
            let children = filter_nodes(&node.children, included);
            let own_blocks: &'a [Block] = if self_included && !node.blocks.is_empty() {
                &node.blocks
            } else {
                &[]
            };
            if !own_blocks.is_empty() || !children.is_empty() {
                out.push(ExportNode {
                    node_id: node.id,
                    kind: node.kind,
                    title: &node.title,
                    blocks: own_blocks,
                    children,
                });
            }
        } else if self_included {
            out.push(ExportNode {
                node_id: node.id,
                kind: node.kind,
                title: &node.title,
                blocks: &node.blocks,
                children: Vec::new(),
            });
        }
    }
    out
}

fn has_any_leaf(nodes: &[ExportNode<'_>]) -> bool {
    nodes.iter().any(|n| {
        !n.blocks.is_empty()
            || (n.children.is_empty()
                && !matches!(n.kind, NodeKind::Book | NodeKind::Volume | NodeKind::Part))
            || has_any_leaf(&n.children)
    })
}

/// One resolved export block yielded by [`resolve_export_blocks`] after applying
/// `ImagePlacement::Hidden` omission and the caption overrides of `ImageSpec`.
pub(crate) enum ExportBlock<'a> {
    Paragraph {
        content: &'a [Inline],
        align: Option<crate::model::TextAlign>,
    },
    Heading {
        level: u8,
        content: &'a [Inline],
        align: Option<crate::model::TextAlign>,
    },
    SceneBreak,
    BlockQuote(Vec<ExportBlock<'a>>),
    List {
        ordered: bool,
        items: &'a [Vec<Inline>],
        start: Option<u32>,
        list_style: Option<crate::model::OrderedListStyle>,
    },
    Table {
        headers: &'a [Vec<Inline>],
        rows: &'a [Vec<Vec<Inline>>],
    },
    Image {
        asset_id: &'a AssetId,
        alt: &'a str,
        caption: Option<String>,
        /// Whether the next block is the paragraph that captions the image.
        caption_follows: bool,
    },
    Preformatted {
        content: &'a [Inline],
        language: Option<&'a str>,
    },
}

/// Resolves a chapter's blocks through the shared manuscript export image and override policy.
///
/// A paired caption (the short paragraph under a picture that print uses as its caption) stays a
/// paragraph after the image, so its styling and line breaks come back on import and print pairs
/// it again. Only a caption override replaces it: the override becomes the image caption and the
/// paragraph is left out, as in print. Hidden images are left out and counted.
pub(crate) fn resolve_export_blocks<'a>(
    node_id: NodeId,
    blocks: &'a [Block],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    include_hidden_images: bool,
    hidden_images_omitted: &mut usize,
) -> Vec<ExportBlock<'a>> {
    resolve_export_blocks_with_source(
        node_id,
        blocks,
        image_overrides,
        include_hidden_images,
        hidden_images_omitted,
    )
    .into_iter()
    .map(|(_, block)| block)
    .collect()
}

/// [`resolve_export_blocks`], each block with the indices in `blocks` that it holds: one, or two
/// for an image that took in its paired caption.
pub(crate) fn resolve_export_blocks_with_source<'a>(
    node_id: NodeId,
    blocks: &'a [Block],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    include_hidden_images: bool,
    hidden_images_omitted: &mut usize,
) -> Vec<(Range<usize>, ExportBlock<'a>)> {
    resolve_export_blocks_inner(
        node_id,
        &[],
        blocks,
        image_overrides,
        include_hidden_images,
        hidden_images_omitted,
    )
}

fn resolve_export_blocks_inner<'a>(
    node_id: NodeId,
    path_prefix: &[usize],
    blocks: &'a [Block],
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    include_hidden_images: bool,
    hidden_images_omitted: &mut usize,
) -> Vec<(Range<usize>, ExportBlock<'a>)> {
    let mut out = Vec::with_capacity(blocks.len());
    let mut idx = 0usize;
    while idx < blocks.len() {
        let one = idx..idx + 1;
        match &blocks[idx] {
            Block::Paragraph { content, align } => {
                out.push((
                    one,
                    ExportBlock::Paragraph {
                        content,
                        align: *align,
                    },
                ));
                idx += 1;
            }
            Block::Heading {
                level,
                content,
                align,
            } => {
                out.push((
                    one,
                    ExportBlock::Heading {
                        level: *level,
                        content,
                        align: *align,
                    },
                ));
                idx += 1;
            }
            Block::SceneBreak => {
                out.push((one, ExportBlock::SceneBreak));
                idx += 1;
            }
            Block::BlockQuote(inner) => {
                let mut next_path = Vec::with_capacity(path_prefix.len() + 1);
                next_path.extend_from_slice(path_prefix);
                next_path.push(idx);
                let resolved = resolve_export_blocks_inner(
                    node_id,
                    &next_path,
                    inner,
                    image_overrides,
                    include_hidden_images,
                    hidden_images_omitted,
                );
                if !resolved.is_empty() {
                    let inner = resolved.into_iter().map(|(_, block)| block).collect();
                    out.push((one, ExportBlock::BlockQuote(inner)));
                }
                idx += 1;
            }
            Block::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                out.push((
                    one,
                    ExportBlock::List {
                        ordered: *ordered,
                        items,
                        start: *start,
                        list_style: *list_style,
                    },
                ));
                idx += 1;
            }
            Block::Table { headers, rows } => {
                out.push((one, ExportBlock::Table { headers, rows }));
                idx += 1;
            }
            Block::Preformatted { content, language } => {
                // Every exporter writes the hint verbatim (a fence info string, a class name), so
                // only a value that `code_language_hint` keeps unchanged leaves the core.
                let language = language
                    .as_deref()
                    .filter(|l| crate::model::code_language_hint(l).as_deref() == Some(*l));
                out.push((one, ExportBlock::Preformatted { content, language }));
                idx += 1;
            }
            Block::Image { asset_id, alt, .. } => {
                let spec = image_overrides.get(asset_id);
                let hidden = !include_hidden_images
                    && spec.is_some_and(|s| s.placement == ImagePlacement::Hidden);
                let source = image_source_caption(blocks, idx);
                let mut consumed_caption = false;
                if hidden {
                    *hidden_images_omitted = hidden_images_omitted.saturating_add(1);
                } else {
                    let resolved = match spec {
                        Some(s) if !s.occurrence_caption_overrides.is_empty() => {
                            let mut path = Vec::with_capacity(path_prefix.len() + 1);
                            path.extend_from_slice(path_prefix);
                            path.push(idx);
                            let occ_key = ImageSpec::occurrence_key_path(node_id, &path);
                            s.resolve_caption_for_key(&occ_key, source)
                        }
                        Some(s) => s.resolve_caption(source),
                        None => source,
                    };
                    // Unchanged, a paired caption is written next, as itself.
                    let caption_follows = matches!(resolved, Some(Caption::Paired(_)));
                    let caption = match resolved {
                        Some(Caption::Paired(_)) => None,
                        other => {
                            consumed_caption = matches!(source, Some(Caption::Paired(_)));
                            other
                                .map(|c| c.plain_text().trim().to_string())
                                .filter(|s| !s.is_empty())
                        }
                    };
                    let held = 1 + usize::from(consumed_caption);
                    out.push((
                        idx..idx + held,
                        ExportBlock::Image {
                            asset_id,
                            alt,
                            caption,
                            caption_follows,
                        },
                    ));
                }
                idx += if consumed_caption { 2 } else { 1 };
            }
        }
    }
    out
}

/// Validates an optional RFC 3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) or derives a deterministic
/// timestamp from [`QUIRE_VERSION`] so `wasm32` and core tests stay 100% deterministic.
pub(crate) fn resolve_modified_utc(raw: Option<&str>) -> Result<String, SessionError> {
    if let Some(ts) = raw {
        let trimmed = ts.trim();
        if !is_valid_rfc3339_utc_seconds(trimmed) {
            return Err(SessionError::InvalidInput(format!(
                "invalid 'modified_utc': expected UTC timestamp 'YYYY-MM-DDTHH:MM:SSZ' (got '{trimmed}')"
            )));
        }
        return Ok(trimmed.to_string());
    }
    Ok(default_modified_utc())
}

pub(crate) fn default_modified_utc() -> String {
    let mut parts = QUIRE_VERSION.split('.');
    if let (Some(y_s), Some(m_s), Some(d_s)) = (parts.next(), parts.next(), parts.next())
        && let (Ok(y), Ok(m), Ok(d)) = (y_s.parse::<u32>(), m_s.parse::<u32>(), d_s.parse::<u32>())
        && (1970..=9999).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && d <= days_in_month(y, m)
    {
        return format!("{y:04}-{m:02}-{d:02}T00:00:00Z");
    }
    "2026-01-01T00:00:00Z".to_string()
}

fn is_valid_rfc3339_utc_seconds(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 20 {
        return false;
    }
    if b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return false;
    }
    let digit_indices = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18];
    if !digit_indices.iter().all(|&i| b[i].is_ascii_digit()) {
        return false;
    }
    let year: u32 = s[0..4].parse().unwrap_or(0);
    let month: u32 = s[5..7].parse().unwrap_or(0);
    let day: u32 = s[8..10].parse().unwrap_or(0);
    let hour: u32 = s[11..13].parse().unwrap_or(99);
    let min: u32 = s[14..16].parse().unwrap_or(99);
    let sec: u32 = s[17..19].parse().unwrap_or(99);
    (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && day >= 1
        && day <= days_in_month(year, month)
        && hour <= 23
        && min <= 59
        && sec <= 59
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Deterministic fixed ZIP timestamp (`2026-01-01 00:00:00`) so ZIP archives are byte-reproducible.
pub(crate) fn deterministic_zip_datetime() -> DateTime {
    DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).unwrap_or_default()
}

/// Strips XML 1.0 disallowed characters (`0x00..=0x08`, `0x0B`, `0x0C`, `0x0E..=0x1F`, `0xFFFE`, `0xFFFF`).
pub(crate) fn is_valid_xml_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

pub(crate) fn push_xml_text(out: &mut String, raw: &str) {
    for ch in raw.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

pub(crate) fn push_xml_attr(out: &mut String, raw: &str) {
    for ch in raw.chars() {
        if !is_valid_xml_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
}

pub(crate) fn escape_xml_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    push_xml_text(&mut out, raw);
    out
}

pub(crate) fn escape_xml_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    push_xml_attr(&mut out, raw);
    out
}

/// Computes plain text of an inline slice, with each footnote in brackets.
pub(crate) fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut s = String::new();
    for inl in inlines {
        inl.plain_text(&mut s);
    }
    s
}

/// Whether an importer would take a paragraph with this text for a scene break.
pub(crate) fn reads_back_as_scene_break(inlines: &[Inline]) -> bool {
    let mut plain = inlines_plain_text(inlines);
    // The XML writers leave these characters out.
    plain.retain(is_valid_xml_char);
    is_text_scene_break(&plain)
}

/// Returns `true` when the first visible text run of a list item starts with a bullet glyph
/// that `strip_leading_list_bullet` would otherwise strip (`•`, `·`, `▪`).
pub(crate) fn list_item_starts_with_literal_bullet(inlines: &[Inline]) -> bool {
    let Some(Inline::Text(first)) = inlines.first() else {
        return false;
    };
    let trimmed = first.trim_start();
    trimmed.starts_with('•') || trimmed.starts_with('·') || trimmed.starts_with('▪')
}

/// Deterministic 64-bit FNV-1a hash helper (zero external crypto deps).
pub(crate) fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01B3;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

pub(crate) const FNV1A_64_OFFSET: u64 = 0xCBF2_9CE4_8422_2325;

/// Resolves whether exported horizontal text flows right-to-left (shared across EPUB, DOCX and
/// Markdown). The side of the spine does not say so: a translated manga is bound on the right and
/// reads left-to-right. Vertical-rl CJK books progress pages right-to-left
/// (`page-progression-direction="rtl"`) while keeping inline text progression top-to-bottom
/// (`dir="ltr"` unless `layout.text_direction` is RTL).
pub(crate) fn is_export_horizontal_rtl(
    work: &Work,
    layout: &LayoutSpec,
    lang: Option<&str>,
) -> bool {
    let is_vertical_rl = work.source_writing_mode == Some(SourceWritingMode::VerticalRl);
    work.source_writing_mode == Some(SourceWritingMode::HorizontalRtl)
        || layout.text_direction == TextDirection::Rtl
        || (!is_vertical_rl && lang.is_some_and(is_rtl_language))
}

/// The side of the spine in an exported file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExportBinding {
    pub(crate) side: PageDirection,
    /// Whether the way the text runs already puts the spine there: on the right for vertical-rl and
    /// horizontal RTL text, else on the left. A file has to name any other side.
    pub(crate) follows_text: bool,
}

/// Resolves the side of the spine (shared across EPUB, DOCX and Markdown): the one that the book
/// prints with. Vertical-rl text whose source names no side is the exception. Quire prints it in
/// horizontal lines and so starts it on the left, but the file keeps the vertical ones.
pub(crate) fn export_binding(
    work: &Work,
    layout: &LayoutSpec,
    is_horizontal_rtl: bool,
) -> ExportBinding {
    let is_vertical_rl = work.source_writing_mode == Some(SourceWritingMode::VerticalRl);
    let text_side = if is_vertical_rl || is_horizontal_rtl {
        PageDirection::Rtl
    } else {
        PageDirection::Ltr
    };
    let side = if is_vertical_rl && work.source_page_direction.is_none() {
        text_side
    } else {
        layout.page_direction
    };
    ExportBinding {
        side,
        follows_text: side == text_side,
    }
}

/// Charges `len` uncompressed bytes against a running export budget, aborting with
/// [`SessionError::ProjectArchiveFull`] before unbounded XML/text/media buffers accumulate.
pub(crate) fn charge_export_bytes(
    used: &mut usize,
    max_total_bytes: usize,
    len: usize,
) -> Result<(), SessionError> {
    let next = used
        .checked_add(len)
        .ok_or(SessionError::ProjectArchiveFull {
            max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
        })?;
    if next > max_total_bytes {
        return Err(SessionError::ProjectArchiveFull {
            max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
        });
    }
    *used = next;
    Ok(())
}

/// Canonicalizes an exported image asset's `(mime, ext)` via magic-byte sniffing first,
/// falling back to normalized stored MIME (`image/jpg` -> `("image/jpeg", "jpg")`).
/// Returns `None` when neither magic bytes nor stored MIME identify a supported image format.
pub(crate) fn canonical_export_image_mime_ext(
    stored_mime: &str,
    bytes: &[u8],
) -> Option<(&'static str, &'static str)> {
    if let Some(sniffed) = crate::images::sniff_safe_image_mime(bytes) {
        return Some((sniffed, crate::images::image_mime_to_ext(sniffed)));
    }
    match stored_mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some(("image/png", "png")),
        "image/jpeg" | "image/jpg" => Some(("image/jpeg", "jpg")),
        "image/gif" => Some(("image/gif", "gif")),
        "image/webp" => Some(("image/webp", "webp")),
        "image/svg+xml" => Some(("image/svg+xml", "svg")),
        _ => None,
    }
}

/// Sanitizes a font ZIP filename segment, preserving a validated font extension (`.ttf`, `.otf`,
/// `.ttc`, `.woff2`) separately from the sanitized and length-bounded stem so non-ASCII filenames
/// (such as `游明朝.ttf`) and long names never lose their extension.
pub(crate) fn sanitize_font_zip_member_name(raw: &str, idx: usize, bytes: &[u8]) -> String {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_start_matches('.');
    let magic_ext = if bytes.starts_with(b"ttcf") {
        "ttc"
    } else if bytes.starts_with(b"OTTO") {
        "otf"
    } else if bytes.starts_with(b"wOF2") {
        "woff2"
    } else {
        "ttf"
    };
    let (raw_stem, ext) = match base.rsplit_once('.') {
        Some((stem, ext_raw)) => match ext_raw.trim().to_ascii_lowercase().as_str() {
            "ttf" => (stem, "ttf"),
            "otf" => (stem, "otf"),
            "ttc" => (stem, "ttc"),
            "woff2" => (stem, "woff2"),
            _ => (base, magic_ext),
        },
        None => (base, magic_ext),
    };
    let mut clean = String::with_capacity(raw_stem.len().min(MAX_SAFE_FILENAME_LEN));
    for ch in raw_stem.chars() {
        if clean.len() >= MAX_SAFE_FILENAME_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            clean.push(ch);
        } else if ch.is_whitespace() {
            clean.push('-');
        }
    }
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    let stem = clean.trim_matches(['.', '-']);
    if stem.is_empty() {
        format!("font-{idx}.{ext}")
    } else {
        format!("{stem}.{ext}")
    }
}

/// Memory-bounded ZIP writer enforcing `MAX_ARCHIVE_TOTAL_BYTES` (`256 MiB`) across all ZIP exports.
pub(crate) struct BoundedZipWriter {
    writer: ZipWriter<Cursor<Vec<u8>>>,
    uncompressed_bytes: usize,
    max_total_bytes: usize,
}

impl BoundedZipWriter {
    pub(crate) fn with_limit(max_total_bytes: usize) -> Self {
        Self {
            writer: ZipWriter::new(Cursor::new(Vec::new())),
            uncompressed_bytes: 0,
            max_total_bytes,
        }
    }

    fn charge(&mut self, len: usize) -> Result<(), SessionError> {
        let next = self.uncompressed_bytes.saturating_add(len);
        if next > self.max_total_bytes {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            });
        }
        self.uncompressed_bytes = next;
        Ok(())
    }

    /// Writes an entry with `CompressionMethod::Stored` and zero extra-field bytes
    /// (required for EPUB 3.3 OCF `mimetype` entry).
    pub(crate) fn write_stored_no_extra(
        &mut self,
        name: &str,
        bytes: &[u8],
    ) -> Result<(), SessionError> {
        self.charge(bytes.len())?;
        // Omit `last_modified_time` and `large_file` so `zip` writes 0 local extra-field bytes.
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(DateTime::default());
        self.writer
            .start_file(name, opts)
            .map_err(|e| SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}")))?;
        self.writer
            .write_all(bytes)
            .map_err(|e| SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}")))?;
        Ok(())
    }

    /// Writes a deflated text/XML/binary entry with deterministic timestamp.
    pub(crate) fn write_deflated(&mut self, name: &str, bytes: &[u8]) -> Result<(), SessionError> {
        self.write_deflated_slices(name, &[bytes])
    }

    /// Writes a deflated entry directly from slices without concatenating them in memory.
    pub(crate) fn write_deflated_slices(
        &mut self,
        name: &str,
        slices: &[&[u8]],
    ) -> Result<(), SessionError> {
        let total_len = slices
            .iter()
            .try_fold(0usize, |acc, s| acc.checked_add(s.len()))
            .ok_or(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            })?;
        self.charge(total_len)?;
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(deterministic_zip_datetime());
        self.writer
            .start_file(name, opts)
            .map_err(|e| SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}")))?;
        for slice in slices {
            self.writer.write_all(slice).map_err(|e| {
                SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}"))
            })?;
        }
        Ok(())
    }

    /// Writes an already-compressed binary entry (images/fonts) using `Stored`.
    pub(crate) fn write_stored(&mut self, name: &str, bytes: &[u8]) -> Result<(), SessionError> {
        self.charge(bytes.len())?;
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(deterministic_zip_datetime());
        self.writer
            .start_file(name, opts)
            .map_err(|e| SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}")))?;
        self.writer
            .write_all(bytes)
            .map_err(|e| SessionError::InvalidInput(format!("write ZIP entry '{name}': {e}")))?;
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<u8>, SessionError> {
        let cursor = self
            .writer
            .finish()
            .map_err(|e| SessionError::InvalidInput(format!("finalize ZIP archive: {e}")))?;
        let out = cursor.into_inner();
        if out.len() > self.max_total_bytes {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            });
        }
        Ok(out)
    }
}

/// Checks whether a normalized MIME type should use `Stored` (already compressed) vs `Deflated`.
pub(crate) fn is_already_compressed_mime(mime: &str) -> bool {
    matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::importer::postprocess::{collapse_title_ws, collapse_ws};

    #[test]
    fn bounded_zip_writer_enforces_byte_limit() {
        let mut zw = BoundedZipWriter::with_limit(64);
        zw.write_stored("small.bin", &[0u8; 32]).unwrap();
        let err = zw
            .write_stored("overflow.bin", &[1u8; 40])
            .expect_err("must reject bytes exceeding limit");
        assert!(matches!(err, SessionError::ProjectArchiveFull { .. }));
    }

    /// An importer sees the text that the XML writer wrote, after it collapses the spaces. Some
    /// importers keep typographic spaces and some do not.
    #[test]
    fn a_paragraph_reads_back_as_a_scene_break_when_its_written_text_does() {
        let mut only_short_once_collapsed = 0;
        for glyph in ["*", "§", "❦", "—", "a"] {
            for count in 0..=15 {
                for gap in [
                    "",
                    " ",
                    "  ",
                    "\t \t",
                    "\u{a0}",
                    "\u{2009}\u{a0}",
                    "\u{3000}",
                    "\u{b}",
                    "\0",
                    "\u{feff}",
                ] {
                    let typed = vec![glyph; count].join(gap);
                    let written = escape_xml_text(&typed);
                    let is_break = is_text_scene_break(&collapse_ws(&written));
                    let with_typed_spaces = is_text_scene_break(&collapse_title_ws(&written));
                    assert_eq!(with_typed_spaces, is_break, "{typed:?}");
                    only_short_once_collapsed += usize::from(is_break && typed.len() > 40);
                    let text = Inline::Text(typed.clone());
                    for inlines in [vec![text.clone()], vec![Inline::Emphasis(vec![text])]] {
                        assert_eq!(reads_back_as_scene_break(&inlines), is_break, "{typed:?}");
                    }
                }
            }
        }
        assert!(
            only_short_once_collapsed > 20,
            "{only_short_once_collapsed}"
        );

        // A note keeps the line in the book, on both sides.
        let note = Inline::Footnote(vec![Inline::Text("*".into())]);
        assert!(!reads_back_as_scene_break(&[
            Inline::Text("* * *".into()),
            note
        ]));
    }

    #[test]
    fn sanitize_font_zip_member_name_preserves_extension_for_cjk_and_long_names() {
        assert_eq!(
            sanitize_font_zip_member_name("游明朝.ttf", 1, b""),
            "font-1.ttf"
        );
        assert_eq!(
            sanitize_font_zip_member_name("fonts/subdir/游明朝.otf", 3, b""),
            "font-3.otf"
        );
        let long_name = format!("{}.woff2", "a".repeat(120));
        let sanitized = sanitize_font_zip_member_name(&long_name, 2, b"");
        assert!(
            sanitized.ends_with(".woff2"),
            "long font filename must preserve .woff2 extension: {sanitized}"
        );
        assert!(
            sanitized.len() <= 96,
            "sanitized font name must stay bounded: {sanitized}"
        );
        assert_eq!(
            sanitize_font_zip_member_name("../../Noto..Sans.ttc", 4, b""),
            "Noto.Sans.ttc"
        );
        assert_eq!(
            sanitize_font_zip_member_name("noext", 5, b"OTTO\x00\x01"),
            "noext.otf"
        );
    }

    #[test]
    fn exporters_omit_unknown_mime_unrecognized_magic_images_with_warning() {
        use std::io::Read;
        use zip::ZipArchive;

        use crate::diagnostics::WarningDetail;
        use crate::model::{AssetStore, WorkMetadata};

        let mut assets = AssetStore::default();
        let bad_id = assets.insert(
            "mystery-blob",
            "application/octet-stream",
            b"NOT_AN_IMAGE_MAGIC_BYTES_PAYLOAD".to_vec(),
        );
        let work = Work {
            metadata: WorkMetadata {
                title: "Unknown Asset Book".into(),
                language: Some("en".into()),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter One".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Prose before mystery blob.".into())]),
                    Block::Image {
                        asset_id: bad_id,
                        alt: "Mystery".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        };
        let project = Project::from_work(work);

        // 1. EPUB omits the blob with ExportImageOmitted and never writes `.bin` or `application/octet-stream`.
        let epub = epub::export_epub(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export epub");
        assert!(epub.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "mystery-blob"
        )));
        let mut ez = ZipArchive::new(Cursor::new(&epub.bytes)).expect("open epub");
        let epub_names: Vec<String> = (0..ez.len())
            .map(|i| ez.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert!(
            !epub_names.iter().any(|n| n.ends_with(".bin")),
            "EPUB must never export .bin image entries: {epub_names:?}"
        );
        let mut opf = String::new();
        ez.by_name("OEBPS/content.opf")
            .unwrap()
            .read_to_string(&mut opf)
            .unwrap();
        assert!(!opf.contains("application/octet-stream"));

        // 2. DOCX omits the blob with ExportImageOmitted and never writes `.bin` or `application/octet-stream`.
        let docx = docx::export_docx(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .expect("export docx");
        assert!(docx.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "mystery-blob"
        )));
        let mut dz = ZipArchive::new(Cursor::new(&docx.bytes)).expect("open docx");
        let docx_names: Vec<String> = (0..dz.len())
            .map(|i| dz.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert!(
            !docx_names.iter().any(|n| n.ends_with(".bin")),
            "DOCX must never export .bin image entries: {docx_names:?}"
        );
        let mut ct = String::new();
        dz.by_name("[Content_Types].xml")
            .unwrap()
            .read_to_string(&mut ct)
            .unwrap();
        assert!(!ct.contains("application/octet-stream"));

        // 3. Markdown omits the blob with ExportImageOmitted and emits clean `.md` (no `.bin` zip).
        let md = markdown::export_markdown(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown),
        )
        .expect("export markdown");
        assert!(md.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "mystery-blob"
        )));
        assert_eq!(md.filename_ext, "md");
        let md_str = String::from_utf8(md.bytes).expect("utf8 md");
        assert!(!md_str.contains(".bin"));
    }
}

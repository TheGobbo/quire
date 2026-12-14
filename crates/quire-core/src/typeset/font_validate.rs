use std::collections::{HashMap, HashSet};
use std::fmt;

use skrifa::MetadataProvider;
use skrifa::color::{Brush, ColorGlyphFormat, ColorPainter, CompositeMode, PaintError, Transform};
use skrifa::prelude::LocationRef;
use skrifa::raw::tables::cmap::CmapSubtable;
use skrifa::raw::tables::colr::{Colr, Paint};
use skrifa::raw::types::BoundingBox;
use skrifa::raw::{FontRef, ReadError, TableProvider};
use thiserror::Error;

use crate::policy::{MAX_COLR_GLYPH_PAINTS, MAX_COLR_TOTAL_PAINTS, MAX_TTC_FACES};
use crate::sha256::sha256_bytes;

use super::fonts::{Os2EmbedPolicy, raw_os2_fs_type_policy};

const MAX_UNICODE_SCALAR: u32 = 0x10_FFFF;
const MAX_UNICODE_CODEPOINTS: u64 = 0x11_0000;
const MAX_TOTAL_CMAP_CODEPOINTS: u64 = 4 * MAX_UNICODE_CODEPOINTS;
const MAX_CMAP_ENCODING_RECORDS: usize = 256;
const MAX_CMAP_OPERATIONS: usize = 524_288;
const MAX_COLR_GRAPH_DEPTH: usize = 64;

/// Outline table format detected on an admitted font face or file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontOutlineKind {
    TrueType,
    Cff,
    Cff2,
    None,
}

impl FontOutlineKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TrueType => "true_type",
            Self::Cff => "cff",
            Self::Cff2 => "cff2",
            Self::None => "none",
        }
    }
}

/// Color table format detected on an admitted font face or file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontColorFormat {
    None,
    ColrV0,
    ColrV1,
    BitmapOrSvg,
}

impl FontColorFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ColrV0 => "colr_v0",
            Self::ColrV1 => "colr_v1",
            Self::BitmapOrSvg => "bitmap_or_svg",
        }
    }
}

fn serialize_os2_embed_policy<S: serde::Serializer>(
    policy: &Os2EmbedPolicy,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let label = match policy {
        Os2EmbedPolicy::Installable => "installable",
        Os2EmbedPolicy::Editable => "editable",
        Os2EmbedPolicy::PreviewAndPrint => "preview_and_print",
        Os2EmbedPolicy::Restricted => "restricted",
    };
    serializer.serialize_str(label)
}

/// Structured admission record returned when an untrusted font file passes validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct FontAdmissionRecord {
    pub face_count: usize,
    pub outline_kind: FontOutlineKind,
    pub color_format: FontColorFormat,
    #[serde(serialize_with = "serialize_os2_embed_policy")]
    pub embed_policy: Os2EmbedPolicy,
}

/// Machine-readable rejection code for font admission failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontAdmissionErrorCode {
    InvalidContainer,
    TooManyCollectionFaces,
    DuplicateFaceOffset,
    DuplicateTableTag,
    TableOutOfBounds,
    InvalidCmap,
    InvalidTableHeader,
    InvalidLoca,
    InvalidCpal,
    InvalidColr,
    UnclippedColrFill,
    ColrBudgetExceeded,
    ColrCycleOrDepth,
    InvalidPaletteIndex,
    OpenTypeParseFailed,
    EmptyFamilyName,
    ShapingOrSubsettingFailed,
    InternalParserPanic,
}

impl FontAdmissionErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidContainer => "invalid_container",
            Self::TooManyCollectionFaces => "too_many_collection_faces",
            Self::DuplicateFaceOffset => "duplicate_face_offset",
            Self::DuplicateTableTag => "duplicate_table_tag",
            Self::TableOutOfBounds => "table_out_of_bounds",
            Self::InvalidCmap => "invalid_cmap",
            Self::InvalidTableHeader => "invalid_table_header",
            Self::InvalidLoca => "invalid_loca",
            Self::InvalidCpal => "invalid_cpal",
            Self::InvalidColr => "invalid_colr",
            Self::UnclippedColrFill => "unclipped_colr_fill",
            Self::ColrBudgetExceeded => "colr_budget_exceeded",
            Self::ColrCycleOrDepth => "colr_cycle_or_depth",
            Self::InvalidPaletteIndex => "invalid_palette_index",
            Self::OpenTypeParseFailed => "opentype_parse_failed",
            Self::EmptyFamilyName => "empty_family_name",
            Self::ShapingOrSubsettingFailed => "shaping_or_subsetting_failed",
            Self::InternalParserPanic => "internal_parser_panic",
        }
    }
}

/// Typed admission failure emitted by font container, table, COLR/CPAL, and Typst probes.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub struct FontAdmissionError {
    code: FontAdmissionErrorCode,
    message: String,
}

impl FontAdmissionError {
    pub(super) fn new(code: FontAdmissionErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub const fn code(&self) -> FontAdmissionErrorCode {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for FontAdmissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

use FontAdmissionErrorCode as Code;

#[inline]
fn cerr(code: Code, msg: impl Into<String>) -> FontAdmissionError {
    FontAdmissionError::new(code, msg)
}

#[inline]
fn ferr(code: Code, face: u32, detail: impl fmt::Display) -> FontAdmissionError {
    FontAdmissionError::new(code, format!("font face {face} {detail}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct FaceProbeSignature {
    /// SHA-256 digest of the face's SFNT flavor tag and sorted table directory `(tag, off, len)`.
    table_dir_digest: [u8; 32],
    has_outlines: bool,
    #[cfg(test)]
    pub(super) glyf: Option<(u32, u32)>,
    #[cfg(test)]
    pub(super) loca: Option<(u32, u32)>,
}

impl FaceProbeSignature {
    pub(super) fn has_outlines(&self) -> bool {
        self.has_outlines
    }
}

pub(super) struct ValidatedFaceInfo {
    pub(super) signature: FaceProbeSignature,
    pub(super) outline_kind: FontOutlineKind,
    pub(super) color_format: FontColorFormat,
}

#[inline]
fn read_u32_be(data: &[u8], off: usize) -> Option<u32> {
    let s = data.get(off..off.checked_add(4)?)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn is_sfnt_flavor(tag: &[u8]) -> bool {
    matches!(tag, b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1")
}

/// Single shared SFNT / TrueType Collection (`.ttf`, `.otf`, `.ttc`) container reader used by
/// admission checks, `OS/2` embed policy inspection, `fvar` detection, and font loaders.
pub(crate) struct SfntContainer<'a> {
    bytes: &'a [u8],
    face_offsets: Vec<usize>,
    is_collection: bool,
}

impl<'a> SfntContainer<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self, FontAdmissionError> {
        let bad = |m: &str| cerr(Code::InvalidContainer, m);
        if bytes.len() < 12 {
            return Err(bad("font file is truncated (<12 bytes)"));
        }
        if bytes.starts_with(b"ttcf") {
            let num_fonts = read_u32_be(bytes, 8).unwrap_or(0) as usize;
            if num_fonts == 0 {
                return Err(bad("font collection declares zero faces"));
            }
            if num_fonts > MAX_TTC_FACES {
                return Err(cerr(
                    Code::TooManyCollectionFaces,
                    format!(
                        "collection declares {num_fonts} faces, exceeding the limit of {MAX_TTC_FACES}"
                    ),
                ));
            }
            let table_end = num_fonts
                .checked_mul(4)
                .and_then(|n| 12usize.checked_add(n))
                .filter(|&end| end <= bytes.len())
                .ok_or_else(|| bad("font collection offset table truncated"))?;
            let mut seen = HashSet::with_capacity(num_fonts);
            let mut face_offsets = Vec::with_capacity(num_fonts);
            for i in 0..num_fonts {
                let raw_off = read_u32_be(bytes, 12 + i * 4).unwrap_or(0);
                if !seen.insert(raw_off) {
                    return Err(cerr(
                        Code::DuplicateFaceOffset,
                        format!("duplicate face offset 0x{raw_off:08x}"),
                    ));
                }
                let off = raw_off as usize;
                if off < table_end || off.checked_add(12).is_none_or(|e| e > bytes.len()) {
                    return Err(cerr(
                        Code::InvalidContainer,
                        format!("collection face {i} offset {off} out of bounds"),
                    ));
                }
                face_offsets.push(off);
            }
            return Ok(Self {
                bytes,
                face_offsets,
                is_collection: true,
            });
        }

        let single = Self {
            bytes,
            face_offsets: vec![0],
            is_collection: false,
        };
        single.raw_face_records(0)?;
        Ok(single)
    }

    pub(crate) fn face_count(&self) -> u32 {
        self.face_offsets.len() as u32
    }

    pub(crate) fn is_collection(&self) -> bool {
        self.is_collection
    }

    fn raw_face_records(&self, face: u32) -> Result<([u8; 4], &'a [u8]), FontAdmissionError> {
        let bad = |d: &str| ferr(Code::InvalidContainer, face, d);
        let dir_off = *self
            .face_offsets
            .get(face as usize)
            .ok_or_else(|| bad("index OOB"))?;
        let header = dir_off
            .checked_add(12)
            .and_then(|end| self.bytes.get(dir_off..end))
            .ok_or_else(|| bad("SFNT header truncated"))?;
        if !is_sfnt_flavor(&header[..4]) {
            return Err(bad("unrecognized SFNT signature"));
        }
        let num_tables = u16::from_be_bytes([header[4], header[5]]) as usize;
        if num_tables == 0 {
            return Err(bad("table directory is empty"));
        }
        let records = num_tables
            .checked_mul(16)
            .and_then(|n| (dir_off + 12).checked_add(n))
            .and_then(|end| self.bytes.get(dir_off + 12..end))
            .ok_or_else(|| bad("table directory truncated"))?;
        Ok(([header[0], header[1], header[2], header[3]], records))
    }

    pub(crate) fn face_directory(
        &self,
        face: u32,
        strict_bounds: bool,
    ) -> Result<SfntFaceDirectory, FontAdmissionError> {
        let (flavor, records) = self.raw_face_records(face)?;
        let mut sorted: Vec<([u8; 4], u32, u32)> = Vec::with_capacity(records.len() / 16);
        for rec in records.as_chunks::<16>().0 {
            let tag = [rec[0], rec[1], rec[2], rec[3]];
            let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]);
            let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]);
            let in_bounds = (off as usize)
                .checked_add(len as usize)
                .is_some_and(|end| end <= self.bytes.len());
            let critical = matches!(
                &tag,
                b"glyf"
                    | b"loca"
                    | b"head"
                    | b"maxp"
                    | b"hhea"
                    | b"hmtx"
                    | b"post"
                    | b"CFF "
                    | b"CFF2"
                    | b"cmap"
                    | b"COLR"
                    | b"CPAL"
            );
            if !in_bounds {
                if strict_bounds || critical {
                    let t = String::from_utf8_lossy(&tag);
                    return Err(ferr(
                        Code::TableOutOfBounds,
                        face,
                        format!("table '{t}' OOB"),
                    ));
                }
                continue;
            }
            sorted.push((tag, off, len));
        }
        // Reject duplicate 4-byte SFNT table tags: parsers disagree on first-vs-last winner.
        sorted.sort_unstable();
        if let Some(dup) = sorted.windows(2).find(|p| p[0].0 == p[1].0) {
            let t = String::from_utf8_lossy(&dup[0].0);
            return Err(ferr(
                Code::DuplicateTableTag,
                face,
                format!("duplicate SFNT table tag '{t}'"),
            ));
        }
        Ok(SfntFaceDirectory {
            flavor,
            records: sorted,
        })
    }

    pub(crate) fn any_face_has_tag(&self, tag: &[u8; 4]) -> bool {
        (0..self.face_count()).any(|idx| {
            self.raw_face_records(idx)
                .is_ok_and(|(_, recs)| recs.as_chunks::<16>().0.iter().any(|r| &r[0..4] == tag))
        })
    }

    pub(crate) fn raw_face_os2_policy(&self, face: u32) -> Os2EmbedPolicy {
        let Ok((_, records)) = self.raw_face_records(face) else {
            return Os2EmbedPolicy::Restricted;
        };
        let mut worst = Os2EmbedPolicy::Installable;
        for rec in records.as_chunks::<16>().0 {
            if &rec[0..4] == b"OS/2" {
                let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
                let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
                let Some(raw) = off.checked_add(len).and_then(|e| self.bytes.get(off..e)) else {
                    return Os2EmbedPolicy::Restricted;
                };
                worst = worst.max(raw_os2_fs_type_policy(raw));
            }
        }
        worst
    }
}

pub(crate) struct SfntFaceDirectory {
    flavor: [u8; 4],
    records: Vec<([u8; 4], u32, u32)>,
}

impl SfntFaceDirectory {
    fn entry(&self, tag: &[u8; 4]) -> Option<(u32, u32)> {
        self.records
            .binary_search_by_key(tag, |(t, _, _)| *t)
            .ok()
            .map(|idx| (self.records[idx].1, self.records[idx].2))
    }

    fn outline_kind(&self) -> FontOutlineKind {
        if self.entry(b"glyf").is_some() {
            FontOutlineKind::TrueType
        } else if self.entry(b"CFF ").is_some() {
            FontOutlineKind::Cff
        } else if self.entry(b"CFF2").is_some() {
            FontOutlineKind::Cff2
        } else {
            FontOutlineKind::None
        }
    }

    fn has_bitmap_or_svg_color(&self) -> bool {
        self.entry(b"SVG ").is_some()
            || self.entry(b"CBDT").is_some()
            || self.entry(b"sbix").is_some()
    }

    fn table_dir_digest(&self) -> [u8; 32] {
        let mut input = Vec::with_capacity(4 + self.records.len() * 12);
        input.extend_from_slice(&self.flavor);
        for &(tag, off, len) in &self.records {
            input.extend_from_slice(&tag);
            input.extend_from_slice(&off.to_be_bytes());
            input.extend_from_slice(&len.to_be_bytes());
        }
        sha256_bytes(&input)
    }
}

fn check_cmap_range_groups<I: Iterator<Item = (u32, u32)>>(
    iter: I,
    count: usize,
    face: u32,
    ops: &mut usize,
) -> Result<u64, FontAdmissionError> {
    let bad = |d: &str| ferr(Code::InvalidCmap, face, d);
    *ops = ops.saturating_add(count);
    if *ops > MAX_CMAP_OPERATIONS {
        return Err(bad("cmap exceeds record/group budget"));
    }
    let mut span = 0u64;
    for (start, end) in iter {
        if start > end || end > MAX_UNICODE_SCALAR {
            return Err(ferr(
                Code::InvalidCmap,
                face,
                format!("cmap invalid range 0x{start:X}..=0x{end:X}"),
            ));
        }
        span = span.saturating_add((end as u64 - start as u64) + 1);
        if span > MAX_UNICODE_CODEPOINTS {
            return Err(bad("cmap codepoint span exceeds Unicode max"));
        }
    }
    Ok(span)
}

/// Guards OpenType `cmap` encoding records and subtables via `skrifa` before `Font::new` so
/// compact range bombs (`endCharCode = 0xFFFFFFFF` or overlapping full-range groups) cannot
/// trigger multi-gigabyte allocations inside Typst's coverage builder.
fn validate_cmap_with_skrifa(font_ref: &FontRef<'_>, face: u32) -> Result<(), FontAdmissionError> {
    let bad = |d: &str| ferr(Code::InvalidCmap, face, d);
    let cmap = font_ref
        .cmap()
        .map_err(|e| ferr(Code::InvalidCmap, face, format!("cmap: {e}")))?;
    let records = cmap.encoding_records();
    if records.len() > MAX_CMAP_ENCODING_RECORDS {
        return Err(bad("cmap exceeds encoding record limit"));
    }
    let (mut total, mut ops) = (0u64, 0usize);
    for (idx, rec) in records.iter().enumerate() {
        ops = ops.saturating_add(1);
        if ops > MAX_CMAP_OPERATIONS {
            return Err(bad("cmap exceeds record/group budget"));
        }
        let sub = match rec.subtable(cmap.offset_data()) {
            Ok(s) => s,
            Err(ReadError::InvalidFormat(_)) => continue,
            Err(e) => {
                return Err(ferr(
                    Code::InvalidCmap,
                    face,
                    format!("cmap subtable {idx}: {e}"),
                ));
            }
        };
        let span = match sub {
            CmapSubtable::Format0(t) => t.glyph_id_array().len().min(256) as u64,
            CmapSubtable::Format2(_) => 65_536,
            CmapSubtable::Format4(t) => {
                let (seg_x2, starts, ends) =
                    (t.seg_count_x2() as usize, t.start_code(), t.end_code());
                if seg_x2 < 2 || !seg_x2.is_multiple_of(2) || starts.len() != ends.len() {
                    return Err(bad("cmap format 4 invalid segments"));
                }
                ops = ops.saturating_add(starts.len());
                if ops > MAX_CMAP_OPERATIONS {
                    return Err(bad("cmap exceeds record/group budget"));
                }
                let mut span = 0u64;
                for (s, e) in starts.iter().zip(ends.iter()) {
                    let (start, end) = (s.get(), e.get());
                    if start > end {
                        return Err(bad("cmap format 4 start > end"));
                    }
                    if !(start == 0xFFFF && end == 0xFFFF) {
                        span = span.saturating_add((end - start) as u64 + 1);
                        if span > MAX_UNICODE_CODEPOINTS {
                            return Err(bad("cmap format 4 span overflow"));
                        }
                    }
                }
                span
            }
            CmapSubtable::Format6(t) => t.glyph_id_array().len() as u64,
            CmapSubtable::Format8(t) => {
                let g = t.groups();
                let it = g.iter().map(|r| (r.start_char_code(), r.end_char_code()));
                check_cmap_range_groups(it, g.len(), face, &mut ops)?
            }
            CmapSubtable::Format10(t) => {
                let n = t.num_chars();
                if n as usize > t.glyph_id_array().len() {
                    return Err(bad("cmap format 10 glyph array truncated"));
                }
                let last = (t.start_char_code() as u64)
                    .saturating_add(n as u64)
                    .saturating_sub(1);
                if n > 0 && last > MAX_UNICODE_SCALAR as u64 {
                    return Err(bad("cmap format 10 exceeds U+10FFFF"));
                }
                n as u64
            }
            CmapSubtable::Format12(t) => {
                let g = t.groups();
                let it = g.iter().map(|r| (r.start_char_code(), r.end_char_code()));
                check_cmap_range_groups(it, g.len(), face, &mut ops)?
            }
            CmapSubtable::Format13(t) => {
                let g = t.groups();
                let it = g.iter().map(|r| (r.start_char_code(), r.end_char_code()));
                check_cmap_range_groups(it, g.len(), face, &mut ops)?
            }
            CmapSubtable::Format14(_) => 0,
        };
        total = total.saturating_add(span);
        if total > MAX_TOTAL_CMAP_CODEPOINTS {
            return Err(bad("cmap total codepoint span exceeds limit"));
        }
    }
    Ok(())
}

/// Validates TrueType `loca` monotonicity and `glyf` upper bounds through `skrifa::raw::FontRef`.
fn validate_loca_bounds(
    font_ref: &FontRef<'_>,
    glyf_len: usize,
    num_glyphs: usize,
    face: u32,
) -> Result<(), FontAdmissionError> {
    let bad = |d: &str| ferr(Code::InvalidLoca, face, d);
    if glyf_len == 0 {
        return Err(bad("has empty glyf table"));
    }
    let head = font_ref
        .head()
        .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("head: {e}")))?;
    let is_long = match head.index_to_loc_format() {
        0 => false,
        1 => true,
        other => {
            return Err(ferr(
                Code::InvalidLoca,
                face,
                format!("bad indexToLocFormat {other}"),
            ));
        }
    };
    let loca = font_ref
        .loca(Some(is_long))
        .map_err(|e| ferr(Code::InvalidLoca, face, format!("loca: {e}")))?;
    let mut prev = 0u32;
    for i in 0..=num_glyphs {
        let off = loca.get_raw(i).ok_or_else(|| bad("loca table truncated"))?;
        if off < prev || (off as usize) > glyf_len {
            return Err(ferr(
                Code::InvalidLoca,
                face,
                format!("loca/glyf OOB at glyph {i}"),
            ));
        }
        prev = off;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct DagNodeSummary {
    height: usize,
    expanded_visits: usize,
    /// `true` when this subtree triggers `skrifa`'s `PaintGlyph` fallback second pass.
    triggers_glyph_fallback: bool,
    /// `true` when any reachable solid or gradient fill in this subtree is NOT enclosed by a
    /// `PaintGlyph`, so it can emit an unclipped fill at some variation coordinate unless the
    /// top-level base glyph carries a valid `ClipBox`.
    may_fill_unclipped: bool,
}

/// Linear-time memoized COLR v1 structural validator and DAG cost estimator.
/// Rejects cycles, deep nesting, exponential DAG fan-out, out-of-bounds CPAL palette indices,
/// and unclipped fills across ALL variation instances before invoking `ColorGlyph::paint`.
struct ColrDagBudget<'a> {
    colr: &'a Colr<'a>,
    face: u32,
    num_glyphs: usize,
    num_palette_entries: usize,
    num_color_records: usize,
    in_stack: HashSet<usize>,
    memo: HashMap<usize, DagNodeSummary>,
}

impl<'a> ColrDagBudget<'a> {
    fn check_palette(&self, palette_index: u16) -> Result<(), FontAdmissionError> {
        if palette_index == u16::MAX {
            return Ok(());
        }
        let idx = usize::from(palette_index);
        if idx >= self.num_palette_entries || idx >= self.num_color_records {
            return Err(ferr(
                Code::InvalidPaletteIndex,
                self.face,
                format!("COLR paletteIndex {palette_index} exceeds CPAL bounds"),
            ));
        }
        Ok(())
    }

    fn visit(
        &mut self,
        paint: &Paint<'a>,
        depth: usize,
    ) -> Result<DagNodeSummary, FontAdmissionError> {
        let face = self.face;
        let cyc = |d: &str| ferr(Code::ColrCycleOrDepth, face, d);
        if depth > MAX_COLR_GRAPH_DEPTH {
            return Err(cyc("COLR v1 exceeds depth limit"));
        }
        let paint_id = paint.offset_data().as_ref().as_ptr() as usize;
        if !self.in_stack.insert(paint_id) {
            return Err(cyc("COLR v1 contains a cycle"));
        }
        if let Some(&cached) = self.memo.get(&paint_id) {
            self.in_stack.remove(&paint_id);
            if depth.saturating_add(cached.height) > MAX_COLR_GRAPH_DEPTH {
                return Err(cyc("COLR v1 exceeds depth limit"));
            }
            return Ok(cached);
        }
        let res = self.visit_inner(paint, depth);
        self.in_stack.remove(&paint_id);
        if let Ok(summary) = res {
            self.memo.insert(paint_id, summary);
        }
        res
    }

    fn visit_child(
        &mut self,
        child_res: Result<Paint<'a>, ReadError>,
        depth: usize,
    ) -> Result<DagNodeSummary, FontAdmissionError> {
        let child = child_res
            .map_err(|e| ferr(Code::InvalidColr, self.face, format!("COLR child: {e}")))?;
        let s = self.visit(&child, depth + 1)?;
        Ok(DagNodeSummary {
            height: s.height + 1,
            expanded_visits: s.expanded_visits.saturating_add(1),
            triggers_glyph_fallback: s.triggers_glyph_fallback,
            may_fill_unclipped: s.may_fill_unclipped,
        })
    }

    fn visit_color_line(
        &self,
        res: Result<skrifa::raw::tables::colr::ColorLine<'a>, ReadError>,
    ) -> Result<DagNodeSummary, FontAdmissionError> {
        let line =
            res.map_err(|e| ferr(Code::InvalidColr, self.face, format!("ColorLine: {e}")))?;
        let stops = line.color_stops();
        for stop in stops {
            self.check_palette(stop.palette_index())?;
        }
        Ok(DagNodeSummary {
            height: 0,
            expanded_visits: 1usize.saturating_add(stops.len()),
            triggers_glyph_fallback: false,
            may_fill_unclipped: !stops.is_empty(),
        })
    }

    fn visit_var_color_line(
        &self,
        res: Result<skrifa::raw::tables::colr::VarColorLine<'a>, ReadError>,
    ) -> Result<DagNodeSummary, FontAdmissionError> {
        let line =
            res.map_err(|e| ferr(Code::InvalidColr, self.face, format!("VarColorLine: {e}")))?;
        let stops = line.color_stops();
        for stop in stops {
            self.check_palette(stop.palette_index())?;
        }
        Ok(DagNodeSummary {
            height: 0,
            expanded_visits: 1usize.saturating_add(stops.len()),
            triggers_glyph_fallback: false,
            may_fill_unclipped: !stops.is_empty(),
        })
    }

    fn visit_inner(
        &mut self,
        paint: &Paint<'a>,
        depth: usize,
    ) -> Result<DagNodeSummary, FontAdmissionError> {
        let face = self.face;
        let bad = |d: &str| ferr(Code::InvalidColr, face, d);

        let summary = match paint {
            Paint::ColrLayers(layers) => {
                let (first, count) = (
                    layers.first_layer_index() as usize,
                    layers.num_layers() as usize,
                );
                let (mut height, mut visits, mut triggers, mut unclipped) =
                    (0usize, 1usize, false, false);
                for i in 0..count {
                    let idx = first
                        .checked_add(i)
                        .ok_or_else(|| bad("COLR v1 layer overflow"))?;
                    let (child, _) = self.colr.v1_layer(idx).map_err(|e| {
                        ferr(
                            Code::InvalidColr,
                            self.face,
                            format!("COLR layer {idx}: {e}"),
                        )
                    })?;
                    let s = self.visit(&child, depth + 1)?;
                    height = height.max(s.height + 1);
                    visits = visits.saturating_add(s.expanded_visits);
                    triggers |= s.triggers_glyph_fallback;
                    unclipped |= s.may_fill_unclipped;
                    if visits > MAX_COLR_GLYPH_PAINTS {
                        return Err(ferr(
                            Code::ColrBudgetExceeded,
                            self.face,
                            "COLR per-glyph budget exceeded",
                        ));
                    }
                }
                DagNodeSummary {
                    height,
                    expanded_visits: visits,
                    triggers_glyph_fallback: triggers,
                    may_fill_unclipped: unclipped,
                }
            }
            Paint::Solid(p) => {
                self.check_palette(p.palette_index())?;
                DagNodeSummary {
                    height: 0,
                    expanded_visits: 1,
                    triggers_glyph_fallback: false,
                    may_fill_unclipped: true,
                }
            }
            Paint::VarSolid(p) => {
                self.check_palette(p.palette_index())?;
                DagNodeSummary {
                    height: 0,
                    expanded_visits: 1,
                    triggers_glyph_fallback: false,
                    may_fill_unclipped: true,
                }
            }
            Paint::LinearGradient(p) => self.visit_color_line(p.color_line())?,
            Paint::VarLinearGradient(p) => self.visit_var_color_line(p.color_line())?,
            Paint::RadialGradient(p) => self.visit_color_line(p.color_line())?,
            Paint::VarRadialGradient(p) => self.visit_var_color_line(p.color_line())?,
            Paint::SweepGradient(p) => self.visit_color_line(p.color_line())?,
            Paint::VarSweepGradient(p) => self.visit_var_color_line(p.color_line())?,
            Paint::Glyph(p) => {
                if (p.glyph_id().to_u16() as usize) >= self.num_glyphs {
                    return Err(bad("COLR v1 PaintGlyph gid OOB"));
                }
                let child = self.visit_child(p.paint(), depth)?;
                let cost = if child.triggers_glyph_fallback {
                    child.expanded_visits.saturating_mul(2)
                } else {
                    child.expanded_visits
                };
                DagNodeSummary {
                    height: child.height,
                    expanded_visits: cost,
                    triggers_glyph_fallback: true,
                    may_fill_unclipped: false,
                }
            }
            Paint::ColrGlyph(p) => {
                let gid = p.glyph_id();
                if (gid.to_u16() as usize) >= self.num_glyphs {
                    return Err(bad("COLR v1 PaintColrGlyph gid OOB"));
                }
                let (base_paint, _) = self
                    .colr
                    .v1_base_glyph(gid.into())
                    .map_err(|e| ferr(Code::InvalidColr, self.face, format!("ColrGlyph: {e}")))?
                    .ok_or_else(|| bad("COLR v1 ColrGlyph missing"))?;
                let child = self.visit(&base_paint, depth + 1)?;
                // `skrifa` pushes the nested ColrGlyph's own ClipBox (when present) before
                // traversing its base paint, so a valid nested ClipBox clips any child fill.
                let has_nested_clip = self.colr.v1_clip_box(gid.into()).ok().flatten().is_some();
                DagNodeSummary {
                    height: child.height + 1,
                    expanded_visits: child.expanded_visits.saturating_add(1),
                    triggers_glyph_fallback: true,
                    may_fill_unclipped: child.may_fill_unclipped && !has_nested_clip,
                }
            }
            Paint::Composite(p) => {
                let s1 = self.visit_child(p.backdrop_paint(), depth)?;
                let s2 = self.visit_child(p.source_paint(), depth)?;
                DagNodeSummary {
                    height: s1.height.max(s2.height),
                    expanded_visits: s1.expanded_visits.saturating_add(s2.expanded_visits),
                    triggers_glyph_fallback: true,
                    may_fill_unclipped: s1.may_fill_unclipped || s2.may_fill_unclipped,
                }
            }
            other => self.visit_child(single_transform_child(other), depth)?,
        };
        if summary.expanded_visits > MAX_COLR_GLYPH_PAINTS {
            return Err(ferr(
                Code::ColrBudgetExceeded,
                self.face,
                "COLR per-glyph budget exceeded",
            ));
        }
        Ok(summary)
    }
}

fn single_transform_child<'a>(paint: &Paint<'a>) -> Result<Paint<'a>, ReadError> {
    macro_rules! dispatch {
        ($($var:ident),+ $(,)?) => {
            match paint {
                $(Paint::$var(p) => p.paint(),)+
                _ => unreachable!("handled by caller"),
            }
        };
    }
    dispatch!(
        Transform,
        VarTransform,
        Translate,
        VarTranslate,
        Scale,
        VarScale,
        ScaleAroundCenter,
        VarScaleAroundCenter,
        ScaleUniform,
        VarScaleUniform,
        ScaleUniformAroundCenter,
        VarScaleUniformAroundCenter,
        Rotate,
        VarRotate,
        RotateAroundCenter,
        VarRotateAroundCenter,
        Skew,
        VarSkew,
        SkewAroundCenter,
        VarSkewAroundCenter,
    )
}

/// Upstream-aligned `skrifa::color::ColorPainter` verifying every color glyph through the exact
/// `read-fonts` `v1_clip_box` binary search and traversal semantics used by `krilla`.
struct ColrSafetyPainter {
    face: u32,
    current_gid: u32,
    num_glyphs: usize,
    num_palette_entries: usize,
    num_color_records: usize,
    clip_depth: usize,
    glyph_callbacks: usize,
    total_callbacks: usize,
    first_error: Option<FontAdmissionError>,
}

impl ColrSafetyPainter {
    fn new(
        face: u32,
        num_glyphs: usize,
        num_palette_entries: usize,
        num_color_records: usize,
    ) -> Self {
        Self {
            face,
            current_gid: 0,
            num_glyphs,
            num_palette_entries,
            num_color_records,
            clip_depth: 0,
            glyph_callbacks: 0,
            total_callbacks: 0,
            first_error: None,
        }
    }

    fn begin_glyph(&mut self, gid: u32) {
        self.current_gid = gid;
        self.clip_depth = 0;
        self.glyph_callbacks = 0;
    }

    fn record_err(&mut self, code: Code, detail: impl fmt::Display) {
        if self.first_error.is_none() {
            self.first_error = Some(ferr(code, self.face, detail));
        }
    }

    fn charge(&mut self, count: usize) {
        self.glyph_callbacks = self.glyph_callbacks.saturating_add(count);
        self.total_callbacks = self.total_callbacks.saturating_add(count);
        if self.glyph_callbacks > MAX_COLR_GLYPH_PAINTS {
            self.record_err(
                Code::ColrBudgetExceeded,
                "COLR per-glyph paint budget exceeded",
            );
        } else if self.total_callbacks > MAX_COLR_TOTAL_PAINTS {
            self.record_err(Code::ColrBudgetExceeded, "COLR total paint budget exceeded");
        }
    }

    fn check_palette(&mut self, palette_index: u16) {
        if palette_index == u16::MAX {
            return;
        }
        let idx = usize::from(palette_index);
        if idx >= self.num_palette_entries || idx >= self.num_color_records {
            self.record_err(
                Code::InvalidPaletteIndex,
                format!("COLR paletteIndex {palette_index} exceeds CPAL bounds"),
            );
        }
    }
}

impl ColorPainter for ColrSafetyPainter {
    fn push_transform(&mut self, _: Transform) {
        self.charge(1);
    }
    fn pop_transform(&mut self) {}
    fn push_clip_glyph(&mut self, glyph_id: skrifa::GlyphId) {
        self.charge(1);
        if (glyph_id.to_u32() as usize) >= self.num_glyphs {
            self.record_err(Code::InvalidColr, "COLR clip glyph id OOB");
        }
        self.clip_depth += 1;
    }
    fn push_clip_box(&mut self, _: BoundingBox<f32>) {
        self.charge(1);
        self.clip_depth += 1;
    }
    fn pop_clip(&mut self) {
        self.clip_depth = self.clip_depth.saturating_sub(1);
    }
    fn fill(&mut self, brush: Brush<'_>) {
        if self.clip_depth == 0 {
            self.record_err(
                Code::UnclippedColrFill,
                format!(
                    "COLR v1 glyph {} paints fill without PaintGlyph or ClipBox",
                    self.current_gid
                ),
            );
        }
        match brush {
            Brush::Solid { palette_index, .. } => {
                self.charge(1);
                self.check_palette(palette_index);
            }
            Brush::LinearGradient { color_stops, .. }
            | Brush::RadialGradient { color_stops, .. }
            | Brush::SweepGradient { color_stops, .. } => {
                self.charge(1usize.saturating_add(color_stops.len()));
                for stop in color_stops {
                    self.check_palette(stop.palette_index);
                }
            }
        }
    }
    fn push_layer(&mut self, _: CompositeMode) {
        self.charge(1);
    }
    fn pop_layer(&mut self) {}
}

fn validate_cpal_with_skrifa(
    font_ref: &FontRef<'_>,
    face: u32,
) -> Result<(usize, usize), FontAdmissionError> {
    let bad = |d: &str| ferr(Code::InvalidCpal, face, d);
    let cpal = font_ref
        .cpal()
        .map_err(|e| ferr(Code::InvalidCpal, face, format!("CPAL: {e}")))?;
    if cpal.version() > 1 {
        return Err(bad("unsupported CPAL version"));
    }
    let (num_entries, num_palettes) = (
        usize::from(cpal.num_palette_entries()),
        usize::from(cpal.num_palettes()),
    );
    let records = cpal
        .color_records_array()
        .ok_or_else(|| bad("CPAL colorRecords offset is null"))?
        .map_err(|e| ferr(Code::InvalidCpal, face, format!("CPAL colorRecords: {e}")))?;
    if num_entries == 0 || num_palettes == 0 || records.is_empty() {
        return Err(bad("CPAL declares empty palettes or color records"));
    }
    let palettes = font_ref.color_palettes();
    if (0..cpal.num_palettes()).any(|p| palettes.get(p).is_none()) {
        return Err(bad("CPAL palette index exceeds numColorRecords"));
    }
    if cpal.version() == 1 {
        for res in [
            cpal.palette_types_array().map(|r| r.map(|_| ())),
            cpal.palette_labels_array().map(|r| r.map(|_| ())),
            cpal.palette_entry_labels_array().map(|r| r.map(|_| ())),
        ] {
            if let Some(Err(e)) = res {
                return Err(ferr(Code::InvalidCpal, face, format!("CPAL v1 array: {e}")));
            }
        }
    }
    Ok((num_entries, records.len()))
}

fn map_paint_error(face: u32, err: PaintError) -> FontAdmissionError {
    let code = match err {
        PaintError::PaintCycleDetected | PaintError::DepthLimitExceeded => Code::ColrCycleOrDepth,
        PaintError::ParseError(_) | PaintError::GlyphNotFound(_) => Code::InvalidColr,
    };
    ferr(code, face, format!("COLR v1 {err}"))
}

fn validate_colr_and_cpal_with_skrifa(
    font_ref: &FontRef<'_>,
    face: u32,
    has_colr: bool,
    has_cpal: bool,
    num_glyphs: Option<usize>,
) -> Result<FontColorFormat, FontAdmissionError> {
    if !has_colr && !has_cpal {
        return Ok(FontColorFormat::None);
    }
    let cpal_bounds = has_cpal
        .then(|| validate_cpal_with_skrifa(font_ref, face))
        .transpose()?;
    if !has_colr {
        return Ok(FontColorFormat::None);
    }
    let bad = |d: &str| ferr(Code::InvalidColr, face, d);
    let (num_entries, num_records) =
        cpal_bounds.ok_or_else(|| ferr(Code::InvalidCpal, face, "COLR without CPAL"))?;
    let num_glyphs =
        num_glyphs.ok_or_else(|| ferr(Code::InvalidTableHeader, face, "COLR requires maxp"))?;
    let colr = font_ref
        .colr()
        .map_err(|e| ferr(Code::InvalidColr, face, format!("COLR: {e}")))?;
    if colr.version() > 1 {
        return Err(bad("unsupported COLR version"));
    }

    let color_glyphs = font_ref.color_glyphs();
    let mut painter = ColrSafetyPainter::new(face, num_glyphs, num_entries, num_records);
    let mut detected = FontColorFormat::None;

    if let Some(v0_res) = colr.base_glyph_records() {
        let records = v0_res.map_err(|e| ferr(Code::InvalidColr, face, format!("COLR v0: {e}")))?;
        for rec in records {
            let gid = rec.glyph_id().to_u16();
            if usize::from(gid) >= num_glyphs {
                return Err(bad("COLR v0 base glyph exceeds numGlyphs"));
            }
            let cg = color_glyphs
                .get_with_format(rec.glyph_id().into(), ColorGlyphFormat::ColrV0)
                .ok_or_else(|| bad("COLR v0 records unsorted or unreadable"))?;
            painter.begin_glyph(u32::from(gid));
            cg.paint(LocationRef::default(), &mut painter)
                .map_err(|e| map_paint_error(face, e))?;
            if let Some(err) = painter.first_error.take() {
                return Err(err);
            }
            detected = FontColorFormat::ColrV0;
        }
    }

    if let Some(v1_res) = colr.base_glyph_list() {
        let base_list =
            v1_res.map_err(|e| ferr(Code::InvalidColr, face, format!("COLR v1: {e}")))?;
        let (records, offset_data) = (
            base_list.base_glyph_paint_records(),
            base_list.offset_data(),
        );
        let mut dag = ColrDagBudget {
            colr: &colr,
            face,
            num_glyphs,
            num_palette_entries: num_entries,
            num_color_records: num_records,
            in_stack: HashSet::new(),
            memo: HashMap::new(),
        };
        let mut total_dag_visits = 0usize;
        for rec in records {
            let gid = rec.glyph_id().to_u16();
            if usize::from(gid) >= num_glyphs {
                return Err(bad("COLR v1 base glyph exceeds numGlyphs"));
            }
            let root = rec
                .paint(offset_data)
                .map_err(|e| ferr(Code::InvalidColr, face, format!("COLR v1 glyph {gid}: {e}")))?;
            let summary = dag.visit(&root, 0)?;
            if summary.may_fill_unclipped
                && !colr
                    .v1_clip_box(rec.glyph_id().into())
                    .is_ok_and(|b| b.is_some())
            {
                return Err(ferr(
                    Code::UnclippedColrFill,
                    face,
                    format!("COLR v1 glyph {gid} paints fill without PaintGlyph or ClipBox"),
                ));
            }
            total_dag_visits = total_dag_visits.saturating_add(summary.expanded_visits);
            if total_dag_visits > MAX_COLR_TOTAL_PAINTS {
                return Err(ferr(
                    Code::ColrBudgetExceeded,
                    face,
                    "COLR v1 total paint budget exceeded",
                ));
            }
        }
        if let Some(Err(e)) = colr.var_index_map() {
            return Err(ferr(
                Code::InvalidColr,
                face,
                format!("COLR varIndexMap: {e}"),
            ));
        }
        if let Some(Err(e)) = colr.item_variation_store() {
            return Err(ferr(
                Code::InvalidColr,
                face,
                format!("COLR itemVariationStore: {e}"),
            ));
        }
        for rec in records {
            let gid = rec.glyph_id().to_u16();
            let cg = color_glyphs
                .get_with_format(rec.glyph_id().into(), ColorGlyphFormat::ColrV1)
                .ok_or_else(|| bad("COLR v1 BaseGlyphList unsorted or unreadable"))?;
            painter.begin_glyph(u32::from(gid));
            cg.paint(LocationRef::default(), &mut painter)
                .map_err(|e| map_paint_error(face, e))?;
            if let Some(err) = painter.first_error.take() {
                return Err(err);
            }
            detected = FontColorFormat::ColrV1;
        }
        if let Some(clip_res) = colr.clip_list() {
            let clip_list = clip_res
                .map_err(|e| ferr(Code::InvalidColr, face, format!("COLR ClipList: {e}")))?;
            let mut prev_end: Option<u16> = None;
            for clip in clip_list.clips() {
                let (s, e) = (clip.start_glyph_id().to_u16(), clip.end_glyph_id().to_u16());
                if s > e || prev_end.is_some_and(|p| s <= p) || clip.clip_box_offset().is_null() {
                    return Err(bad(
                        "COLR v1 ClipList unsorted, overlapping, or null offset",
                    ));
                }
                prev_end = Some(e);
            }
        }
    }
    Ok(detected)
}

/// Fast pre-parse SFNT safety check run on every face BEFORE `Font::new` / Typst / `krilla`.
#[cfg(test)]
pub(super) fn validate_sfnt_face_tables(
    bytes: &[u8],
    face_index: u32,
) -> Result<ValidatedFaceInfo, FontAdmissionError> {
    let container = SfntContainer::parse(bytes)?;
    validate_sfnt_face_in_container(&container, face_index, true)
}

/// Pre-parse SFNT safety check for host OS system fonts (tolerates out-of-bounds optional tables
/// such as `OS/2`, which `font_file_embed_policy` fails closed on).
pub(super) fn validate_system_sfnt_face_tables(
    container: &SfntContainer<'_>,
    face_index: u32,
) -> Result<(), FontAdmissionError> {
    validate_sfnt_face_in_container(container, face_index, false).map(|_| ())
}

pub(super) fn validate_sfnt_face_in_container(
    container: &SfntContainer<'_>,
    face: u32,
    strict_full: bool,
) -> Result<ValidatedFaceInfo, FontAdmissionError> {
    let hdr = |d: &str| ferr(Code::InvalidTableHeader, face, d);
    let dir = container.face_directory(face, strict_full)?;
    let font_ref = FontRef::from_index(container.bytes, face).map_err(|e| {
        ferr(
            Code::OpenTypeParseFailed,
            face,
            format!("OpenType parse: {e}"),
        )
    })?;

    if dir.entry(b"cmap").is_some() {
        validate_cmap_with_skrifa(&font_ref, face)?;
    }
    if dir.entry(b"head").is_some() {
        let head = font_ref
            .head()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("head: {e}")))?;
        if head.units_per_em() == 0 {
            return Err(hdr("head.unitsPerEm is zero"));
        }
    }
    let num_glyphs_opt = if dir.entry(b"maxp").is_some() {
        let maxp = font_ref
            .maxp()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("maxp: {e}")))?;
        let n = usize::from(maxp.num_glyphs());
        if n == 0 {
            return Err(hdr("maxp declares zero glyphs"));
        }
        Some(n)
    } else {
        None
    };
    if dir.entry(b"hhea").is_some() {
        let hhea = font_ref
            .hhea()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("hhea: {e}")))?;
        let num_h = usize::from(hhea.number_of_h_metrics());
        if num_h == 0 {
            return Err(hdr("hhea.numberOfHMetrics is zero"));
        }
        if let Some(num_glyphs) = num_glyphs_opt {
            if num_h > num_glyphs {
                return Err(hdr("hhea.numberOfHMetrics > numGlyphs"));
            }
            if dir.entry(b"hmtx").is_some() {
                let hmtx = font_ref
                    .hmtx()
                    .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("hmtx: {e}")))?;
                if hmtx.left_side_bearings().len() < num_glyphs - num_h {
                    return Err(hdr("hmtx table is truncated"));
                }
            }
        }
    }
    if dir.entry(b"post").is_some() {
        let post = font_ref
            .post()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("post: {e}")))?;
        if post.version() == skrifa::raw::types::Version16Dot16::VERSION_2_0
            && post.glyph_name_index().is_none()
        {
            return Err(hdr("post v2.0 glyphNameIndex truncated"));
        }
    }
    if strict_full && (dir.entry(b"glyf").is_some() || dir.entry(b"loca").is_some()) {
        let glyf_len = dir
            .entry(b"glyf")
            .ok_or_else(|| ferr(Code::InvalidLoca, face, "missing glyf table"))?
            .1 as usize;
        let num_glyphs = num_glyphs_opt.ok_or_else(|| hdr("missing maxp table"))?;
        validate_loca_bounds(&font_ref, glyf_len, num_glyphs, face)?;
    }
    if dir.entry(b"CFF ").is_some() {
        font_ref
            .cff()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("CFF: {e}")))?;
    }
    if dir.entry(b"CFF2").is_some() {
        font_ref
            .cff2()
            .map_err(|e| ferr(Code::InvalidTableHeader, face, format!("CFF2: {e}")))?;
    }

    let mut color_format = validate_colr_and_cpal_with_skrifa(
        &font_ref,
        face,
        dir.entry(b"COLR").is_some(),
        dir.entry(b"CPAL").is_some(),
        num_glyphs_opt,
    )?;
    if color_format == FontColorFormat::None && dir.has_bitmap_or_svg_color() {
        color_format = FontColorFormat::BitmapOrSvg;
    }

    let outline_kind = dir.outline_kind();
    Ok(ValidatedFaceInfo {
        signature: FaceProbeSignature {
            table_dir_digest: dir.table_dir_digest(),
            has_outlines: outline_kind != FontOutlineKind::None,
            #[cfg(test)]
            glyf: dir.entry(b"glyf"),
            #[cfg(test)]
            loca: dir.entry(b"loca"),
        },
        outline_kind,
        color_format,
    })
}

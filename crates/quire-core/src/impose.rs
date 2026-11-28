use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::PageDirection;

const MM_TO_PT: f64 = 72.0 / 25.4;

pub const MAX_SHEETS_PER_SIGNATURE: usize = 64;
pub const MAX_CUSTOM_SIGNATURES: usize = 512;
pub const MAX_FLYLEAVES: usize = 8;
pub const MAX_SEWING_STATIONS: usize = 12;
pub const MAX_PAGE_RANGE_PAGES: usize = 10_000;
/// Maximum raw source PDF size accepted for direct import and `.quire` archival (128 MiB).
pub const MAX_SOURCE_PDF_BYTES: usize = 128 * 1024 * 1024;
/// Per-page decompressed content-stream byte budget when merging `/Contents` arrays (16 MiB).
const MAX_PAGE_CONTENT_DECOMPRESS_BYTES: usize = 16 * 1024 * 1024;

fn default_true() -> bool {
    true
}

fn default_folio_pages_per_sheet() -> usize {
    4
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImposeError {
    #[error("file is not a valid PDF document")]
    NotAPdf,
    #[error("source PDF is encrypted or password-protected")]
    EncryptedDocument,
    #[error("failed to parse source PDF")]
    Pdf(#[from] lopdf::Error),
    #[error("invalid PDF structure: {0}")]
    InvalidStructure(String),
    #[error("source PDF contains no pages")]
    EmptyDocument,
    #[error("invalid imposition option: {0}")]
    InvalidOption(String),
    #[error("failed to serialize imposed PDF")]
    Io(#[from] std::io::Error),
}

/// Summary extracted by inspecting an arbitrary user-supplied PDF before import.
#[derive(Debug, Clone)]
pub struct InspectedPdf {
    pub title: String,
    pub authors: Vec<String>,
    pub page_direction: Option<PageDirection>,
    pub info: crate::model::PdfSourceInfo,
    pub warnings: Vec<String>,
}

/// Returns `true` if `bytes` starts with a `%PDF-` signature within the first 1,024 bytes
/// (matching the PDF specification allowance for leading junk bytes) and is not a ZIP archive
/// (preventing an EPUB storing an uncompressed PDF attachment in its first 1 KB from being
/// misclassified as a PDF).
pub fn is_pdf_bytes(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"PK\x05\x06")
        || bytes.starts_with(b"PK\x07\x08")
    {
        return false;
    }
    let head = &bytes[..bytes.len().min(1024)];
    head.windows(5).any(|w| w == b"%PDF-")
}

/// Loads a PDF from memory, rejecting non-PDF files and password-protected documents while
/// automatically unlocking owner-only restriction PDFs that use an empty user password.
fn load_and_decrypt_pdf(bytes: &[u8]) -> Result<Document, ImposeError> {
    if !is_pdf_bytes(bytes) {
        return Err(ImposeError::NotAPdf);
    }
    let mut doc = Document::load_mem(bytes)?;
    if doc.is_encrypted() && (doc.decrypt("").is_err() || doc.is_encrypted()) {
        return Err(ImposeError::EncryptedDocument);
    }
    Ok(doc)
}

/// Inspects an arbitrary PDF for direct imposition import: validates PDF size, structure, and
/// encryption, resolves every page's visible `/TrimBox` / `/CropBox` / `/MediaBox`, `/UserUnit`,
/// and inherited `/Rotate`, reads `/Info` metadata and `/ViewerPreferences /Direction`, and
/// surfaces non-fatal notices (such as mixed page sizes or damaged/truncated streams).
pub fn inspect_pdf(bytes: &[u8], filename: Option<&str>) -> Result<InspectedPdf, ImposeError> {
    if bytes.len() > MAX_SOURCE_PDF_BYTES {
        let mib = (bytes.len() as f64 / (1024.0 * 1024.0) * 10.0).ceil() / 10.0;
        return Err(ImposeError::InvalidStructure(format!(
            "source PDF is too large ({mib:.1} MiB; maximum is {} MiB)",
            MAX_SOURCE_PDF_BYTES / (1024 * 1024)
        )));
    }
    let doc = load_and_decrypt_pdf(bytes)?;
    let page_map: BTreeMap<u32, ObjectId> = doc.get_pages();
    if page_map.is_empty() {
        return Err(ImposeError::EmptyDocument);
    }
    let page_count = page_map.len();
    if page_count > MAX_PAGE_RANGE_PAGES {
        return Err(ImposeError::InvalidStructure(format!(
            "source PDF has {page_count} pages, exceeding the {MAX_PAGE_RANGE_PAGES}-page limit"
        )));
    }

    let mut first_dims_mm: Option<(f64, f64)> = None;
    let mut mixed_page_sizes = false;
    let mut min_w = f64::INFINITY;
    let mut max_w = 0.0f64;
    let mut min_h = f64::INFINITY;
    let mut max_h = 0.0f64;
    let mut pages_with_missing_contents = 0usize;

    for page_id in page_map.into_values() {
        let vis_box = resolve_visible_box(&doc, page_id)?;
        let rot = resolve_page_rotate(&doc, page_id);
        let user_unit = resolve_page_user_unit(&doc, page_id);
        let raw_w_pt = (vis_box[2] - vis_box[0]).abs().max(1.0) * user_unit;
        let raw_h_pt = (vis_box[3] - vis_box[1]).abs().max(1.0) * user_unit;
        let (eff_w_pt, eff_h_pt) = if rot == 90 || rot == 270 {
            (raw_h_pt, raw_w_pt)
        } else {
            (raw_w_pt, raw_h_pt)
        };
        let w_mm = eff_w_pt / MM_TO_PT;
        let h_mm = eff_h_pt / MM_TO_PT;
        min_w = min_w.min(w_mm);
        max_w = max_w.max(w_mm);
        min_h = min_h.min(h_mm);
        max_h = max_h.max(h_mm);
        if let Some((fw, fh)) = first_dims_mm {
            if (w_mm - fw).abs() > 1.0 || (h_mm - fh).abs() > 1.0 {
                mixed_page_sizes = true;
            }
        } else {
            first_dims_mm = Some((w_mm, h_mm));
        }
        if page_has_dangling_contents(&doc, page_id) {
            pages_with_missing_contents += 1;
        }
    }

    let (page_width_mm, page_height_mm) = first_dims_mm.unwrap_or((148.0, 210.0));
    let round_tenth = |v: f64| (v * 10.0).round() / 10.0;
    let page_width_mm = round_tenth(page_width_mm);
    let page_height_mm = round_tenth(page_height_mm);
    let max_page_width_mm = round_tenth(max_w.max(page_width_mm));
    let max_page_height_mm = round_tenth(max_h.max(page_height_mm));

    let mut warnings = Vec::new();
    let tail = &bytes[bytes.len().saturating_sub(2048)..];
    let missing_eof = !tail.windows(5).any(|w| w == b"%%EOF");
    if missing_eof || pages_with_missing_contents > 0 {
        let detail = match (missing_eof, pages_with_missing_contents) {
            (true, n) if n > 0 => format!(
                "missing %%EOF marker and {n} page(s) reference missing content objects (those pages will render blank)"
            ),
            (true, _) => {
                "missing %%EOF marker; cross-reference table was reconstructed and trailing pages may be incomplete"
                    .to_string()
            }
            (false, n) => format!(
                "{n} page(s) reference missing content objects and will render blank"
            ),
        };
        warnings.push(format!("source PDF appears damaged or truncated: {detail}"));
    }
    if mixed_page_sizes {
        warnings.push(format!(
            "source PDF contains mixed page sizes ({min_w:.1}–{max_w:.1} × {min_h:.1}–{max_h:.1} mm); each page will be scaled/placed individually inside its sheet cell"
        ));
    }

    let (meta_title, meta_author) = read_pdf_info_metadata(&doc);
    let title = meta_title
        .filter(|s| !s.is_empty())
        .or_else(|| filename.and_then(title_from_pdf_filename))
        .unwrap_or_else(|| "Untitled PDF".to_string());
    let authors = meta_author.into_iter().collect();
    let page_direction = read_pdf_viewer_direction(&doc);

    Ok(InspectedPdf {
        title,
        authors,
        page_direction,
        info: crate::model::PdfSourceInfo {
            page_count,
            page_width_mm,
            page_height_mm,
            max_page_width_mm: Some(max_page_width_mm),
            max_page_height_mm: Some(max_page_height_mm),
            mixed_page_sizes,
        },
        warnings,
    })
}

fn page_has_dangling_contents(doc: &Document, page_id: ObjectId) -> bool {
    let Ok(dict) = doc.get_dictionary(page_id) else {
        return false;
    };
    let Ok(contents) = dict.get(b"Contents") else {
        return false;
    };
    match contents {
        Object::Reference(id) => match doc.objects.get(id) {
            None => true,
            Some(Object::Array(items)) => items
                .iter()
                .any(|it| matches!(it, Object::Reference(r) if !doc.objects.contains_key(r))),
            _ => false,
        },
        Object::Array(items) => items
            .iter()
            .any(|it| matches!(it, Object::Reference(r) if !doc.objects.contains_key(r))),
        _ => false,
    }
}

fn title_from_pdf_filename(filename: &str) -> Option<String> {
    let base = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    if base.is_empty() || base.eq_ignore_ascii_case(".pdf") {
        return None;
    }
    // Strip only known document/archive extensions (e.g. `.pdf`, `.PDF`, `.epub`, `.bin`) safely
    // on char boundaries so versioned/dotted titles like `"Report v1.2"`, `"Notes.final"`, and
    // `"Dr. Jekyll"` are preserved intact.
    let stem = match base.rsplit_once('.') {
        Some((prefix, ext))
            if !prefix.is_empty()
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "pdf"
                        | "epub"
                        | "quire"
                        | "bin"
                        | "dat"
                        | "tmp"
                        | "txt"
                        | "zip"
                        | "ps"
                        | "eps"
                        | "xps"
                ) =>
        {
            prefix
        }
        _ => base,
    };
    let cleaned = sanitize_pdf_text(stem.replace('_', " ").as_str(), 500);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn read_pdf_info_metadata(doc: &Document) -> (Option<String>, Option<String>) {
    let Ok(info_obj) = doc.trailer.get(b"Info") else {
        return (None, None);
    };
    let info_dict = match info_obj {
        Object::Dictionary(d) => d,
        Object::Reference(r) => match doc.get_dictionary(*r) {
            Ok(d) => d,
            Err(_) => return (None, None),
        },
        _ => return (None, None),
    };
    let title = info_dict
        .get(b"Title")
        .ok()
        .and_then(|o| decode_pdf_string_obj(doc, o))
        .map(|s| sanitize_pdf_text(&s, 500))
        .filter(|s| !s.is_empty());
    let author = info_dict
        .get(b"Author")
        .ok()
        .and_then(|o| decode_pdf_string_obj(doc, o))
        .map(|s| sanitize_pdf_text(&s, 300))
        .filter(|s| !s.is_empty());
    (title, author)
}

/// Decodes a single byte according to ISO 32000-1 Annex D.2 (PDFDocEncoding).
fn decode_pdf_doc_encoding_byte(b: u8) -> Option<char> {
    match b {
        0x18 => Some('\u{02D8}'),
        0x19 => Some('\u{02C7}'),
        0x1A => Some('\u{02C6}'),
        0x1B => Some('\u{02D9}'),
        0x1C => Some('\u{02DD}'),
        0x1D => Some('\u{02DB}'),
        0x1E => Some('\u{02DA}'),
        0x1F => Some('\u{02DC}'),
        0x80 => Some('\u{2022}'),
        0x81 => Some('\u{2020}'),
        0x82 => Some('\u{2021}'),
        0x83 => Some('\u{2026}'),
        0x84 => Some('\u{2014}'),
        0x85 => Some('\u{2013}'),
        0x86 => Some('\u{0192}'),
        0x87 => Some('\u{2044}'),
        0x88 => Some('\u{2039}'),
        0x89 => Some('\u{203A}'),
        0x8A => Some('\u{2212}'),
        0x8B => Some('\u{2030}'),
        0x8C => Some('\u{201E}'),
        0x8D => Some('\u{201C}'),
        0x8E => Some('\u{201D}'),
        0x8F => Some('\u{2018}'),
        0x90 => Some('\u{2019}'),
        0x91 => Some('\u{201A}'),
        0x92 => Some('\u{2122}'),
        0x93 => Some('\u{FB01}'),
        0x94 => Some('\u{FB02}'),
        0x95 => Some('\u{0141}'),
        0x96 => Some('\u{0152}'),
        0x97 => Some('\u{0160}'),
        0x98 => Some('\u{0178}'),
        0x99 => Some('\u{017D}'),
        0x9A => Some('\u{0131}'),
        0x9B => Some('\u{0142}'),
        0x9C => Some('\u{0153}'),
        0x9D => Some('\u{0161}'),
        0x9E => Some('\u{017E}'),
        0x9F | 0xAD => None,
        0xA0 => Some('\u{20AC}'),
        other => Some(other as char),
    }
}

fn decode_pdf_string_obj(doc: &Document, obj: &Object) -> Option<String> {
    let resolved = match obj {
        Object::Reference(r) => doc.get_object(*r).ok()?,
        other => other,
    };
    let Object::String(bytes, _) = resolved else {
        return None;
    };
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        let decoded: String = char::decode_utf16(units)
            .map(|r| r.unwrap_or('\u{FFFD}'))
            .collect();
        return Some(decoded);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        let decoded: String = char::decode_utf16(units)
            .map(|r| r.unwrap_or('\u{FFFD}'))
            .collect();
        return Some(decoded);
    }
    if let Some(utf8_bom) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some(String::from_utf8_lossy(utf8_bom).into_owned());
    }
    if let Ok(utf8) = std::str::from_utf8(bytes) {
        return Some(utf8.to_string());
    }
    Some(
        bytes
            .iter()
            .filter_map(|&b| decode_pdf_doc_encoding_byte(b))
            .collect(),
    )
}

fn sanitize_pdf_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = true;
    for ch in raw.chars() {
        if ch == '\0' || (ch.is_control() && !ch.is_whitespace()) {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
        if out.chars().count() >= max_chars {
            break;
        }
    }
    out.trim().to_string()
}

fn read_pdf_viewer_direction(doc: &Document) -> Option<PageDirection> {
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .ok()?;
    let catalog = doc.get_dictionary(catalog_id).ok()?;
    let vp_obj = catalog.get(b"ViewerPreferences").ok()?;
    let vp_dict = match vp_obj {
        Object::Dictionary(d) => d,
        Object::Reference(r) => doc.get_dictionary(*r).ok()?,
        _ => return None,
    };
    let dir_name = vp_dict.get(b"Direction").ok()?.as_name().ok()?;
    match dir_name {
        b"R2L" => Some(PageDirection::Rtl),
        b"L2R" => Some(PageDirection::Ltr),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpositionFormat {
    /// 2-up (1 vertical fold, 4 pages per sheet). Classic A4 landscape → A5 signatures.
    #[default]
    Folio,
    /// 4-up (2 folds: horizontal head bolt + vertical spine, 8 pages per sheet, 2×2 grid).
    Quarto,
    /// 8-up (3 folds: fore-edge + horizontal head bolt + vertical spines, 16 pages per sheet, 4×2 grid).
    Octavo,
}

impl ImpositionFormat {
    pub const fn pages_per_sheet(self) -> usize {
        match self {
            Self::Folio => 4,
            Self::Quarto => 8,
            Self::Octavo => 16,
        }
    }

    /// Returns `(cols, rows)` of cells on each printed side of the physical sheet.
    pub const fn grid_dims(self) -> (usize, usize) {
        match self {
            Self::Folio => (2, 1),
            Self::Quarto => (2, 2),
            Self::Octavo => (4, 2),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlipEdge {
    /// Flip along the shorter physical sheet edge (landscape book-turn duplex; portrait flips vertically).
    ShortEdge,
    /// Flip along the longer physical sheet edge (portrait book-turn duplex; landscape flips vertically).
    LongEdge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplexMode {
    /// Standard automatic duplex: interleaved Front 1, Back 1, Front 2, Back 2, …
    #[default]
    Duplex,
    /// Single-sided / manual duplex: all Fronts first, then all Backs (optionally reversed).
    ManualDuplex,
    /// Emit only Front sides (first pass of a two-file manual duplex print).
    FrontsOnly,
    /// Emit only Back sides (second pass of a two-file manual duplex print).
    BacksOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScalingMode {
    /// True 1:1 print when pages fit the cell; shrinks proportionally only if oversized (with warning).
    #[default]
    Original,
    /// Scale proportionally (up or down, never distorting aspect ratio) to fit the cell minus sheet margin.
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PagePositioning {
    /// Align pages directly against their spine fold (and head-to-head fold in Quarto/Octavo).
    #[default]
    SpineAligned,
    /// Center each page horizontally and vertically inside its cell.
    Centered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkTone {
    /// Solid 100% black (sharpest on B&W laser printers with zero halftone dither).
    #[default]
    Black,
    /// Medium-dark neutral gray (~65% ink) for subtler guides.
    DarkGray,
    /// Light neutral gray (~38% ink) for barely-there fold and trim cues.
    LightGray,
}

impl MarkTone {
    pub const fn pdf_gray(self) -> f64 {
        match self {
            Self::Black => 0.0,
            Self::DarkGray => 0.35,
            Self::LightGray => 0.62,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkLineStyle {
    /// Continuous hairline strokes (default).
    #[default]
    Solid,
    /// Crisp short dashes (`[2.5 2]`) — stays visually light even in pure black on laser printers.
    Dashed,
    /// Fine pinpoint dots (`[0.7 1.5]`) — ultra-subtle without grayscale halftoning.
    Dotted,
}

impl MarkLineStyle {
    pub const fn pdf_dash_op(self) -> &'static str {
        match self {
            Self::Solid => "[] 0 d",
            Self::Dashed => "[2.5 2] 0 d",
            Self::Dotted => "[0.7 1.5] 0 d",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SewingMarkStyle {
    /// Horizontal hairline tick with center piercing dot (classic awl target).
    #[default]
    Crosshair,
    /// Minimal horizontal hairline tick only (no center square).
    Tick,
    /// Subtle micro-dot centered right on the spine fold (disappears under the awl hole).
    MicroDot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SewingMarksMode {
    /// Do not print sewing needle-station guides (default).
    #[default]
    None,
    /// Print needle-station guides along the outside spine fold of each signature's outermost sheet.
    SpineOutside,
    /// Print needle-station guides inside the centerfold sewing valley of each signature.
    SignatureCenter,
    /// Print needle-station guides along every sheet's spine fold.
    AllFolios,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SewingMarksSpec {
    pub mode: SewingMarksMode,
    /// Total sewing stations along the spine (2..=12; outer 2 are kettle-stitch stations).
    pub stations: usize,
    /// Distance (mm) from head and tail of the trimmed page to the outer kettle-stitch marks.
    pub margin_mm: f64,
    /// Width of linen sewing tapes (mm). `0.0` prints single holes; `> 0` prints paired holes straddling each inner tape.
    pub tape_width_mm: f64,
    /// Visual glyph style for sewing station marks (`crosshair`, `tick`, or `micro_dot`).
    #[serde(default)]
    pub style: SewingMarkStyle,
}

impl Default for SewingMarksSpec {
    fn default() -> Self {
        Self {
            mode: SewingMarksMode::None,
            stations: 5,
            margin_mm: 15.0,
            tape_width_mm: 0.0,
            style: SewingMarkStyle::Crosshair,
        }
    }
}

impl SewingMarksSpec {
    pub fn validate(&self) -> Result<(), String> {
        if !(2..=MAX_SEWING_STATIONS).contains(&self.stations) {
            return Err(format!(
                "sewing_marks.stations must be between 2 and {MAX_SEWING_STATIONS} (got {})",
                self.stations
            ));
        }
        if !self.margin_mm.is_finite() || !(2.0..=60.0).contains(&self.margin_mm) {
            return Err(format!(
                "sewing_marks.margin_mm must be between 2 and 60 mm (got {})",
                self.margin_mm
            ));
        }
        if !self.tape_width_mm.is_finite() || !(0.0..=25.0).contains(&self.tape_width_mm) {
            return Err(format!(
                "sewing_marks.tape_width_mm must be between 0 and 25 mm (got {})",
                self.tape_width_mm
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlankPlacement {
    /// Place all printer padding blanks at the end of the book (default).
    #[default]
    AllAtBack,
    /// Split printer padding blanks roughly evenly between front and back.
    Split,
    /// Place most printer padding blanks at the front (~2/3 front, ~1/3 back).
    MoreInFront,
    /// Place most printer padding blanks at the back (~1/3 front, ~2/3 back).
    MoreInBack,
    /// Place all printer padding blanks at the front of the book.
    AllAtFront,
}

/// Quarter turn applied to every imported source PDF page before it is scaled and placed in its
/// sheet cell (for example a landscape calendar or top-bound pad on a portrait cell).
///
/// The turn is composed after the page's own `/Rotate` (the page is first shown as a PDF viewer
/// shows it) and before the automatic 180° turns for head-to-head rows and back sides.
///
/// Odd and even refer to the 1-based page number in the source PDF, not to the position inside
/// `page_range`: `page_range` only selects pages and never renumbers them, so a test print of
/// pages `5-8` turns each page the same way as the full book.
///
/// Applies to PDF sources only. EPUB-typeset pages are always typeset upright and the session
/// ignores this value for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRotation {
    /// Place pages as they are (default).
    #[default]
    None,
    /// Turn every page 90° clockwise.
    Cw90,
    /// Turn every page 90° counter-clockwise.
    Ccw90,
    /// Turn odd pages 90° clockwise and even pages 90° counter-clockwise.
    OddCwEvenCcw,
    /// Turn odd pages 90° counter-clockwise and even pages 90° clockwise.
    OddCcwEvenCw,
}

impl SourceRotation {
    /// Quarter turns (`1` = 90° clockwise, `-1` = 90° counter-clockwise, `0` = none) for a
    /// 1-based source PDF page number.
    pub fn quarter_turns_for_page(self, source_page_1based: usize) -> i8 {
        let odd = source_page_1based % 2 == 1;
        match self {
            Self::None => 0,
            Self::Cw90 => 1,
            Self::Ccw90 => -1,
            Self::OddCwEvenCcw => {
                if odd {
                    1
                } else {
                    -1
                }
            }
            Self::OddCcwEvenCw => {
                if odd {
                    -1
                } else {
                    1
                }
            }
        }
    }

    /// Whether every page is turned a quarter, so its width and height swap on the sheet.
    pub fn swaps_dimensions(self) -> bool {
        self != Self::None
    }
}

/// Physical imposition specification (defaults to A4 duplex → A5 folio 16-page signatures).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpositionSpec {
    pub sheet_width_mm: f64,
    pub sheet_height_mm: f64,
    /// Folding format: Folio (2-up, 4 pp/sheet), Quarto (4-up, 8 pp/sheet), or Octavo (8-up, 16 pp/sheet).
    #[serde(default)]
    pub format: ImpositionFormat,
    pub sheets_per_signature: usize,
    pub balance_signatures: bool,
    /// Pad the final signature with blank sheets so every signature has the exact same
    /// `sheets_per_signature` count (e.g. `30 × 4` sheets instead of `29 × 4 + 1 × 3`).
    #[serde(default)]
    pub uniform_signatures: bool,
    /// Optional explicit sheets-per-signature schedule (e.g. `[4, 4, 4, 3]`), overriding `sheets_per_signature` + `balance_signatures`.
    #[serde(default)]
    pub custom_signatures: Option<Vec<usize>>,
    pub flip_edge: FlipEdge,
    /// Duplex vs manual single-sided printing order.
    #[serde(default)]
    pub duplex_mode: DuplexMode,
    /// For `manual_duplex` and `backs_only`, reverse back-side order so re-fed paper stacks match front-to-back.
    #[serde(default = "default_true")]
    pub reverse_manual_backs: bool,
    /// Total inward creep compensation (mm) from outermost sheet (0) to innermost sheet (`creep_mm`).
    pub creep_mm: f64,
    /// Back-side registration calibration offsets (mm).
    pub back_offset_x_mm: f64,
    pub back_offset_y_mm: f64,
    /// Outer non-printing margin inset (mm) around the sheet perimeter.
    #[serde(default)]
    pub sheet_margin_mm: f64,
    /// True 1:1 (`original`) vs proportional cell fit (`fit`).
    #[serde(default)]
    pub scaling_mode: ScalingMode,
    /// Hug spine/head folds (`spine_aligned`) vs center inside each cell (`centered`).
    #[serde(default)]
    pub page_positioning: PagePositioning,
    pub fold_marks: bool,
    pub trim_marks: bool,
    pub collation_marks: bool,
    /// Print subtle head/tail spine boundary ticks along the outer spine fold.
    #[serde(default)]
    pub spine_bounds_marks: bool,
    /// Ink tone/strength for bindery marks (`black`, `dark_gray`, or `light_gray`).
    #[serde(default)]
    pub mark_tone: MarkTone,
    /// Stroke style for fold, trim, and spine-bound guide lines (`solid`, `dashed`, or `dotted`).
    #[serde(default)]
    pub mark_line_style: MarkLineStyle,
    /// Needle-station and kettle-stitch sewing guides along the signature fold.
    #[serde(default)]
    pub sewing_marks: SewingMarksSpec,
    /// Physical page progression direction (`ltr` = left-bound, `rtl` = right-bound).
    #[serde(default)]
    pub page_direction: PageDirection,
    /// Where printer padding blank pages are placed relative to the book's text.
    #[serde(default)]
    pub blank_placement: BlankPlacement,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very front of the first signature.
    #[serde(default)]
    pub front_flyleaves: usize,
    /// Extra blank flyleaves (1 leaf = 2 pages) placed at the very back of the last signature.
    #[serde(default)]
    pub back_flyleaves: usize,
    /// Optional 1-based source page range filter for test prints or reprints (e.g. `"1-16"` or `"1-8, 25-32"`).
    #[serde(default)]
    pub page_range: Option<String>,
    /// Quarter turn applied to imported PDF source pages before placement (ignored for EPUB).
    #[serde(default)]
    pub source_rotation: SourceRotation,
}

impl ImpositionSpec {
    /// Size of a source page as it lands on the sheet after `source_rotation`.
    pub fn placed_source_dims<T: Copy>(&self, width: T, height: T) -> (T, T) {
        if self.source_rotation.swaps_dimensions() {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Returns `(avail_w_mm, avail_h_mm)` printable space for a single imposed page cell.
    pub fn cell_available_mm(&self) -> (f64, f64) {
        let (cols, rows) = self.format.grid_dims();
        let m = self.sheet_margin_mm.max(0.0);
        let avail_w = (self.sheet_width_mm / cols as f64 - m).max(1.0);
        let avail_h = if rows == 1 {
            (self.sheet_height_mm - 2.0 * m).max(1.0)
        } else {
            (self.sheet_height_mm / rows as f64 - m).max(1.0)
        };
        (avail_w, avail_h)
    }

    /// Whether the back PDF page must be pre-rotated 180° to come out upright after the printer's duplex flip.
    ///
    /// Horizontal book-turn flipping rotates around the vertical axis (length `sheet_height_mm`):
    /// - Landscape (`W >= H`): vertical axis is the SHORT edge → `ShortEdge` is upright, `LongEdge` rotates 180°.
    /// - Portrait  (`H > W`):  vertical axis is the LONG  edge → `LongEdge` is upright, `ShortEdge` rotates 180°.
    pub fn back_needs_180_rotation(&self) -> bool {
        let is_portrait = self.sheet_height_mm > self.sheet_width_mm;
        match self.flip_edge {
            FlipEdge::LongEdge => !is_portrait,
            FlipEdge::ShortEdge => is_portrait,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.sheet_width_mm.is_finite() || !(100.0..=1000.0).contains(&self.sheet_width_mm) {
            return Err(format!(
                "sheet_width_mm must be between 100 and 1000 mm (got {})",
                self.sheet_width_mm
            ));
        }
        if !self.sheet_height_mm.is_finite() || !(100.0..=1000.0).contains(&self.sheet_height_mm) {
            return Err(format!(
                "sheet_height_mm must be between 100 and 1000 mm (got {})",
                self.sheet_height_mm
            ));
        }
        if self.sheets_per_signature == 0 || self.sheets_per_signature > MAX_SHEETS_PER_SIGNATURE {
            return Err(format!(
                "sheets_per_signature must be between 1 and {MAX_SHEETS_PER_SIGNATURE} (got {})",
                self.sheets_per_signature
            ));
        }
        if let Some(ref custom) = self.custom_signatures {
            if custom.is_empty() || custom.len() > MAX_CUSTOM_SIGNATURES {
                return Err(format!(
                    "custom_signatures must contain between 1 and {MAX_CUSTOM_SIGNATURES} signature entries (got {}); pass null to return to automatic signatures",
                    custom.len()
                ));
            }
            for (idx, &sheets) in custom.iter().enumerate() {
                if sheets == 0 || sheets > MAX_SHEETS_PER_SIGNATURE {
                    return Err(format!(
                        "custom_signatures[{idx}] must be between 1 and {MAX_SHEETS_PER_SIGNATURE} (got {sheets})"
                    ));
                }
            }
        }
        if !self.creep_mm.is_finite() || !(0.0..=15.0).contains(&self.creep_mm) {
            return Err(format!(
                "creep_mm must be between 0 and 15 mm (got {})",
                self.creep_mm
            ));
        }
        if !self.back_offset_x_mm.is_finite() || !(-25.0..=25.0).contains(&self.back_offset_x_mm) {
            return Err(format!(
                "back_offset_x_mm must be between -25 and 25 mm (got {})",
                self.back_offset_x_mm
            ));
        }
        if !self.back_offset_y_mm.is_finite() || !(-25.0..=25.0).contains(&self.back_offset_y_mm) {
            return Err(format!(
                "back_offset_y_mm must be between -25 and 25 mm (got {})",
                self.back_offset_y_mm
            ));
        }
        if !self.sheet_margin_mm.is_finite() || !(0.0..=40.0).contains(&self.sheet_margin_mm) {
            return Err(format!(
                "sheet_margin_mm must be between 0 and 40 mm (got {})",
                self.sheet_margin_mm
            ));
        }
        let (cols, rows) = self.format.grid_dims();
        let min_cell_w = self.sheet_width_mm / cols as f64;
        let min_cell_h = if rows == 1 {
            self.sheet_height_mm * 0.5
        } else {
            self.sheet_height_mm / rows as f64
        };
        if self.sheet_margin_mm >= min_cell_w.min(min_cell_h) - 5.0 {
            return Err(format!(
                "sheet_margin_mm ({:.1} mm) leaves too little printable cell space on a {:.1}×{:.1} mm sheet",
                self.sheet_margin_mm, self.sheet_width_mm, self.sheet_height_mm
            ));
        }
        self.sewing_marks.validate()?;
        if self.front_flyleaves > MAX_FLYLEAVES {
            return Err(format!(
                "front_flyleaves must be between 0 and {MAX_FLYLEAVES} (got {})",
                self.front_flyleaves
            ));
        }
        if self.back_flyleaves > MAX_FLYLEAVES {
            return Err(format!(
                "back_flyleaves must be between 0 and {MAX_FLYLEAVES} (got {})",
                self.back_flyleaves
            ));
        }
        if let Some(ref raw) = self.page_range {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                validate_page_range_syntax(trimmed)?;
            }
        }
        Ok(())
    }
}

impl Default for ImpositionSpec {
    fn default() -> Self {
        Self {
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            format: ImpositionFormat::Folio,
            sheets_per_signature: 4,
            balance_signatures: true,
            uniform_signatures: false,
            custom_signatures: None,
            flip_edge: FlipEdge::ShortEdge,
            duplex_mode: DuplexMode::Duplex,
            reverse_manual_backs: true,
            creep_mm: 0.0,
            back_offset_x_mm: 0.0,
            back_offset_y_mm: 0.0,
            sheet_margin_mm: 0.0,
            scaling_mode: ScalingMode::Original,
            page_positioning: PagePositioning::SpineAligned,
            fold_marks: false,
            trim_marks: false,
            collation_marks: true,
            spine_bounds_marks: false,
            mark_tone: MarkTone::Black,
            mark_line_style: MarkLineStyle::Solid,
            sewing_marks: SewingMarksSpec::default(),
            page_direction: PageDirection::Ltr,
            blank_placement: BlankPlacement::AllAtBack,
            front_flyleaves: 0,
            back_flyleaves: 0,
            page_range: None,
            source_rotation: SourceRotation::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignaturePlan {
    pub logical_pages: usize,
    pub padded_pages: usize,
    pub blank_pages: usize,
    #[serde(default = "default_folio_pages_per_sheet")]
    pub pages_per_sheet: usize,
    #[serde(default)]
    pub front_flyleaf_pages: usize,
    #[serde(default)]
    pub back_flyleaf_pages: usize,
    #[serde(default)]
    pub leading_blank_pages: usize,
    #[serde(default)]
    pub trailing_blank_pages: usize,
    pub total_sheets: usize,
    /// Number of folded sheets per signature (each sheet = `pages_per_sheet` pages: 4 Folio, 8 Quarto, 16 Octavo).
    pub sheets_per_sig: Vec<usize>,
}

/// Validates syntax of a 1-based page range string such as `"1-16"` or `"1-8, 25-32, 40-"`.
pub fn validate_page_range_syntax(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("page_range cannot be empty".into());
    }
    for part in trimmed.split(',') {
        let tok = part.trim();
        if tok.is_empty() {
            return Err(format!("page_range '{raw}' contains an empty range entry"));
        }
        if let Some((start_s, end_s)) = tok.split_once('-') {
            let start: usize = start_s.trim().parse().map_err(|_| {
                format!("page_range '{raw}': invalid start page '{start_s}' in '{tok}'")
            })?;
            if start == 0 {
                return Err(format!(
                    "page_range '{raw}': page numbers are 1-based (got 0)"
                ));
            }
            let end_trimmed = end_s.trim();
            if !end_trimmed.is_empty() {
                let end: usize = end_trimmed.parse().map_err(|_| {
                    format!("page_range '{raw}': invalid end page '{end_s}' in '{tok}'")
                })?;
                if end < start {
                    return Err(format!(
                        "page_range '{raw}': end page {end} is smaller than start page {start}"
                    ));
                }
            }
        } else {
            let single: usize = tok
                .parse()
                .map_err(|_| format!("page_range '{raw}': invalid page number '{tok}'"))?;
            if single == 0 {
                return Err(format!(
                    "page_range '{raw}': page numbers are 1-based (got 0)"
                ));
            }
        }
    }
    Ok(())
}

/// Parses a 1-based page range string into ordered 0-based page indices validated against `total_pages`.
pub fn parse_page_range(raw: &str, total_pages: usize) -> Result<Vec<usize>, String> {
    validate_page_range_syntax(raw)?;
    let mut out = Vec::new();
    for part in raw.trim().split(',') {
        let tok = part.trim();
        let (start, end) = if let Some((start_s, end_s)) = tok.split_once('-') {
            let s: usize = start_s.trim().parse().unwrap();
            let e: usize = if end_s.trim().is_empty() {
                total_pages
            } else {
                end_s.trim().parse().unwrap()
            };
            (s, e)
        } else {
            let s: usize = tok.parse().unwrap();
            (s, s)
        };
        if start > total_pages || end > total_pages {
            return Err(format!(
                "page_range '{raw}' references page(s) past the document's {total_pages} page(s)"
            ));
        }
        let span = end - start + 1;
        if out.len() + span > MAX_PAGE_RANGE_PAGES {
            return Err(format!(
                "page_range selects more than {MAX_PAGE_RANGE_PAGES} pages"
            ));
        }
        for p in start..=end {
            out.push(p - 1);
        }
    }
    Ok(out)
}

/// Returns a short lowercase sheet-size tag (e.g. `"a4"`, `"a4-portrait"`, `"a3"`, `"letter"`, or `"250x180mm"`)
/// for accurate PDF download filenames.
pub fn sheet_size_slug(spec: &ImpositionSpec) -> String {
    let w = spec.sheet_width_mm;
    let h = spec.sheet_height_mm;
    let near = |a: f64, b: f64| (a - b).abs() < 0.6;
    if near(w, 297.0) && near(h, 210.0) {
        "a4".into()
    } else if near(w, 210.0) && near(h, 297.0) {
        "a4-portrait".into()
    } else if near(w, 279.4) && near(h, 215.9) {
        "letter".into()
    } else if near(w, 215.9) && near(h, 279.4) {
        "letter-portrait".into()
    } else if near(w, 355.6) && near(h, 215.9) {
        "legal".into()
    } else if near(w, 215.9) && near(h, 355.6) {
        "legal-portrait".into()
    } else if near(w, 420.0) && near(h, 297.0) {
        "a3".into()
    } else if near(w, 297.0) && near(h, 420.0) {
        "a3-portrait".into()
    } else if near(w, 431.8) && near(h, 279.4) {
        "tabloid".into()
    } else if near(w, 279.4) && near(h, 431.8) {
        "tabloid-portrait".into()
    } else {
        format!("{}x{}mm", w.round() as u32, h.round() as u32)
    }
}

/// Computes the number of logical pages that will actually be imposed after applying `spec.page_range`
/// (falling back to `total_pages` when no range is set or if `total_pages == 0`).
pub fn effective_logical_pages(total_pages: usize, spec: &ImpositionSpec) -> usize {
    if total_pages == 0 {
        return 0;
    }
    match spec.page_range.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => parse_page_range(raw, total_pages)
            .map(|sel| sel.len())
            .unwrap_or(total_pages),
        _ => total_pages,
    }
}

/// Computes signature layout for a document of `total_pages`, honoring `spec.page_range` if active.
pub fn plan_signatures_for_document(total_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    plan_signatures_for_spec(effective_logical_pages(total_pages, spec), spec)
}

/// Computes non-fatal imposition planning warnings (`page_range` duplicate pages and
/// `custom_signatures` short-extension / extra-blank-sheet notices) so `set_imposition`,
/// `compile_book`, and `impose_pdf` report identical guidance.
pub fn imposition_plan_warnings(total_pages: usize, spec: &ImpositionSpec) -> Vec<String> {
    let mut warnings = Vec::new();
    if total_pages == 0 {
        return warnings;
    }
    if let Some(raw) = spec.page_range.as_deref().map(str::trim)
        && !raw.is_empty()
        && let Ok(selected_indices) = parse_page_range(raw, total_pages)
    {
        let mut seen = std::collections::HashSet::with_capacity(selected_indices.len());
        let mut dup_pages: Vec<usize> = Vec::new();
        for &idx in &selected_indices {
            if !seen.insert(idx) {
                dup_pages.push(idx + 1);
            }
        }
        if !dup_pages.is_empty() {
            let sample: Vec<String> = dup_pages
                .iter()
                .take(4)
                .map(|p| format!("p. {p}"))
                .collect();
            warnings.push(format!(
                "page_range selects {} duplicate page(s) (e.g. {}) which will print more than once",
                dup_pages.len(),
                sample.join(", ")
            ));
        }
    }
    if let Some(ref custom) = spec.custom_signatures {
        let plan = plan_signatures_for_document(total_pages, spec);
        let requested: usize = custom.iter().sum();
        let min_needed = (plan.front_flyleaf_pages + plan.logical_pages + plan.back_flyleaf_pages)
            .div_ceil(plan.pages_per_sheet)
            .max(1);
        if requested < min_needed {
            warnings.push(format!(
                "custom_signatures sums to {requested} sheet(s), fewer than the {min_needed} sheet(s) required; added trailing signature(s) to fit all pages"
            ));
        } else if requested > min_needed {
            let extra = requested - min_needed;
            warnings.push(format!(
                "custom_signatures sums to {requested} sheet(s), adding {extra} extra blank sheet(s) ({} extra blank pages) beyond the {min_needed} sheet(s) needed",
                extra * plan.pages_per_sheet
            ));
        }
    }
    warnings
}

/// Computes folio signature layout with optional even balancing to avoid 1-sheet stub signatures.
pub fn plan_signatures(logical_pages: usize, target_sheets: usize, balance: bool) -> SignaturePlan {
    let spec = ImpositionSpec {
        sheets_per_signature: target_sheets,
        balance_signatures: balance,
        ..Default::default()
    };
    plan_signatures_for_spec(logical_pages, &spec)
}

/// Computes signature layout using full imposition settings (format, custom signatures, blanks, flyleaves).
pub fn plan_signatures_for_spec(logical_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    let pps = spec.format.pages_per_sheet();
    let target = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
    let front_flyleaf_pages = spec.front_flyleaves.min(MAX_FLYLEAVES) * 2;
    let back_flyleaf_pages = spec.back_flyleaves.min(MAX_FLYLEAVES) * 2;
    let placed_pages = front_flyleaf_pages + logical_pages + back_flyleaf_pages;
    let min_sheets = placed_pages.div_ceil(pps).max(1);

    let (sheets_per_sig, total_sheets) = match spec.custom_signatures.as_deref() {
        Some(custom) if !custom.is_empty() => {
            let mut v: Vec<usize> = custom
                .iter()
                .map(|&k| k.clamp(1, MAX_SHEETS_PER_SIGNATURE))
                .collect();
            let sum: usize = v.iter().sum();
            if sum < min_sheets {
                let tail = *v.last().unwrap_or(&target);
                let mut rem = min_sheets - sum;
                while rem > 0 {
                    let take = rem.min(tail);
                    v.push(take);
                    rem -= take;
                }
            }
            let total: usize = v.iter().sum();
            (v, total)
        }
        _ => {
            if spec.uniform_signatures {
                let num_sigs = min_sheets.div_ceil(target);
                let total = num_sigs * target;
                (vec![target; num_sigs], total)
            } else {
                let v = if !spec.balance_signatures {
                    let mut v = Vec::new();
                    let mut rem = min_sheets;
                    while rem > 0 {
                        let take = rem.min(target);
                        v.push(take);
                        rem -= take;
                    }
                    v
                } else {
                    let num_sigs = min_sheets.div_ceil(target);
                    let base = min_sheets / num_sigs;
                    let extra = min_sheets % num_sigs;
                    (0..num_sigs)
                        .map(|i| base + usize::from(i < extra))
                        .collect()
                };
                (v, min_sheets)
            }
        }
    };

    let padded_pages = total_sheets * pps;
    let blank_pages = padded_pages.saturating_sub(placed_pages);
    let leading_blank_pages = match spec.blank_placement {
        BlankPlacement::AllAtBack => 0,
        BlankPlacement::MoreInBack => blank_pages / 3,
        BlankPlacement::Split => blank_pages / 2,
        BlankPlacement::MoreInFront => (blank_pages * 2).div_ceil(3),
        BlankPlacement::AllAtFront => blank_pages,
    };
    let trailing_blank_pages = blank_pages.saturating_sub(leading_blank_pages);

    SignaturePlan {
        logical_pages,
        padded_pages,
        blank_pages,
        pages_per_sheet: pps,
        front_flyleaf_pages,
        back_flyleaf_pages,
        leading_blank_pages,
        trailing_blank_pages,
        total_sheets,
        sheets_per_sig,
    }
}

/// One physical duplex sheet side placing optional 0-indexed source pages on left/right halves (Folio 2-up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FolioSide {
    pub sig_index: usize,
    pub sheet_in_sig: usize,
    pub sheets_in_sig: usize,
    pub is_back: bool,
    pub left_page: Option<usize>,
    pub right_page: Option<usize>,
}

/// One grid cell on an imposed sheet side (supports Folio 2×1, Quarto 2×2, and Octavo 4×2).
///
/// `col` runs left-to-right (`0..cols`), `row` runs bottom-to-top (`0` = bottom row, `1` = top row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetCell {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub page: Option<usize>,
}

/// One physical printed sheet side (Front or Back) carrying all placed page cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetSide {
    pub sig_index: usize,
    pub sheet_in_sig: usize,
    pub sheets_in_sig: usize,
    pub is_back: bool,
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<SheetCell>,
}

/// Generates the ordered sequence of duplex sheet sides (Front, Back, Front, Back, ...)
/// for left-bound (`ltr`) folio 2-up signature imposition.
pub fn build_folio_sides(plan: &SignaturePlan) -> Vec<FolioSide> {
    build_folio_sides_with_direction(plan, PageDirection::Ltr)
}

/// Generates the ordered sequence of duplex sheet sides (Front, Back, Front, Back, ...)
/// for folio 2-up signature imposition in either left-bound (`ltr`) or right-bound (`rtl`) order.
pub fn build_folio_sides_with_direction(
    plan: &SignaturePlan,
    page_direction: PageDirection,
) -> Vec<FolioSide> {
    let mut sides = Vec::with_capacity(plan.total_sheets * 2);
    let mut page_offset = 0usize;
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;

    for (sig_index, &k) in plan.sheets_per_sig.iter().enumerate() {
        let sig_pages = k * 4;
        let map_page = |local: usize| -> Option<usize> {
            let global = page_offset + local;
            (global >= content_start && global < content_end).then(|| global - content_start)
        };

        for s in 0..k {
            let (front_left, front_right, back_left, back_right) = match page_direction {
                // Left-bound (spine on left):
                // Front (outside): [4k - 1 - 2s | 2s]
                // Back  (inside):  [2s + 1      | 4k - 2 - 2s]
                PageDirection::Ltr => (
                    sig_pages - 1 - 2 * s,
                    2 * s,
                    2 * s + 1,
                    sig_pages - 2 - 2 * s,
                ),
                // Right-bound (spine on right):
                // Front (outside): [2s          | 4k - 1 - 2s]
                // Back  (inside):  [4k - 2 - 2s | 2s + 1]
                PageDirection::Rtl => (
                    2 * s,
                    sig_pages - 1 - 2 * s,
                    sig_pages - 2 - 2 * s,
                    2 * s + 1,
                ),
            };
            sides.push(FolioSide {
                sig_index,
                sheet_in_sig: s,
                sheets_in_sig: k,
                is_back: false,
                left_page: map_page(front_left),
                right_page: map_page(front_right),
            });
            sides.push(FolioSide {
                sig_index,
                sheet_in_sig: s,
                sheets_in_sig: k,
                is_back: true,
                left_page: map_page(back_left),
                right_page: map_page(back_right),
            });
        }
        page_offset += sig_pages;
    }

    sides
}

/// Generates the full interleaved sequence of `SheetSide`s (Front, Back, Front, Back, …)
/// for Folio (2-up), Quarto (4-up), or Octavo (8-up) in either left-bound (`ltr`) or right-bound (`rtl`) order.
pub fn build_sheet_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
) -> Vec<SheetSide> {
    let pps = format.pages_per_sheet();
    let (cols, rows) = format.grid_dims();
    let mut sides = Vec::with_capacity(plan.total_sheets * 2);
    let mut page_offset = 0usize;
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;

    for (sig_index, &k) in plan.sheets_per_sig.iter().enumerate() {
        let sig_pages = k * pps;
        let map_page = |local: usize| -> Option<usize> {
            let global = page_offset + local;
            (global >= content_start && global < content_end).then(|| global - content_start)
        };

        for s in 0..k {
            match format {
                ImpositionFormat::Folio => {
                    let (fl, fr, bl, br) = match page_direction {
                        PageDirection::Ltr => (
                            sig_pages - 1 - 2 * s,
                            2 * s,
                            2 * s + 1,
                            sig_pages - 2 - 2 * s,
                        ),
                        PageDirection::Rtl => (
                            2 * s,
                            sig_pages - 1 - 2 * s,
                            sig_pages - 2 - 2 * s,
                            2 * s + 1,
                        ),
                    };
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: false,
                        cols,
                        rows,
                        cells: vec![
                            SheetCell {
                                col: 0,
                                row: 0,
                                rotate_180: false,
                                page: map_page(fl),
                            },
                            SheetCell {
                                col: 1,
                                row: 0,
                                rotate_180: false,
                                page: map_page(fr),
                            },
                        ],
                    });
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: true,
                        cols,
                        rows,
                        cells: vec![
                            SheetCell {
                                col: 0,
                                row: 0,
                                rotate_180: false,
                                page: map_page(bl),
                            },
                            SheetCell {
                                col: 1,
                                row: 0,
                                rotate_180: false,
                                page: map_page(br),
                            },
                        ],
                    });
                }
                ImpositionFormat::Quarto => {
                    // Sheet s holds first 4 pages [a..a+4] and last 4 pages [b..b+4].
                    // Standard head-to-head Quarto (Fold 1: horizontal top behind bottom; Fold 2: vertical spine):
                    // LTR Front: Top(180°)=[b, a+3], Bot(0°)=[b+3, a]
                    // LTR Back:  Top(180°)=[a+2, b+1], Bot(0°)=[a+1, b+2]
                    // RTL mirrors columns horizontally so spine sits on the right.
                    let a = 4 * s;
                    let b = sig_pages - 4 - 4 * s;
                    let (f_top, f_bot, b_top, b_bot) = match page_direction {
                        PageDirection::Ltr => {
                            ([b, a + 3], [b + 3, a], [a + 2, b + 1], [a + 1, b + 2])
                        }
                        PageDirection::Rtl => {
                            ([a + 3, b], [a, b + 3], [b + 1, a + 2], [b + 2, a + 1])
                        }
                    };
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: false,
                        cols,
                        rows,
                        cells: vec![
                            SheetCell {
                                col: 0,
                                row: 0,
                                rotate_180: false,
                                page: map_page(f_bot[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 0,
                                rotate_180: false,
                                page: map_page(f_bot[1]),
                            },
                            SheetCell {
                                col: 0,
                                row: 1,
                                rotate_180: true,
                                page: map_page(f_top[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 1,
                                rotate_180: true,
                                page: map_page(f_top[1]),
                            },
                        ],
                    });
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: true,
                        cols,
                        rows,
                        cells: vec![
                            SheetCell {
                                col: 0,
                                row: 0,
                                rotate_180: false,
                                page: map_page(b_bot[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 0,
                                rotate_180: false,
                                page: map_page(b_bot[1]),
                            },
                            SheetCell {
                                col: 0,
                                row: 1,
                                rotate_180: true,
                                page: map_page(b_top[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 1,
                                rotate_180: true,
                                page: map_page(b_top[1]),
                            },
                        ],
                    });
                }
                ImpositionFormat::Octavo => {
                    // Sheet s holds first 8 pages [a..a+8] and last 8 pages [b..b+8].
                    // Standard 3-fold Octavo (Fold 1: vertical center fore-edge; Fold 2: horizontal head bolt; Fold 3: vertical spine):
                    // LTR Front: Top(180°)=[a+4, b+3, b+0, a+7], Bot(0°)=[a+3, b+4, b+7, a+0]
                    // LTR Back:  Top(180°)=[a+6, b+1, b+2, a+5], Bot(0°)=[a+1, b+6, b+5, a+2]
                    // RTL mirrors columns horizontally (`c -> 3 - c`).
                    let a = 8 * s;
                    let b = sig_pages - 8 - 8 * s;
                    let (f_top, f_bot, b_top, b_bot) = match page_direction {
                        PageDirection::Ltr => (
                            [a + 4, b + 3, b, a + 7],
                            [a + 3, b + 4, b + 7, a],
                            [a + 6, b + 1, b + 2, a + 5],
                            [a + 1, b + 6, b + 5, a + 2],
                        ),
                        PageDirection::Rtl => (
                            [a + 7, b, b + 3, a + 4],
                            [a, b + 7, b + 4, a + 3],
                            [a + 5, b + 2, b + 1, a + 6],
                            [a + 2, b + 5, b + 6, a + 1],
                        ),
                    };
                    let make_cells = |bot: [usize; 4], top: [usize; 4]| -> Vec<SheetCell> {
                        vec![
                            SheetCell {
                                col: 0,
                                row: 0,
                                rotate_180: false,
                                page: map_page(bot[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 0,
                                rotate_180: false,
                                page: map_page(bot[1]),
                            },
                            SheetCell {
                                col: 2,
                                row: 0,
                                rotate_180: false,
                                page: map_page(bot[2]),
                            },
                            SheetCell {
                                col: 3,
                                row: 0,
                                rotate_180: false,
                                page: map_page(bot[3]),
                            },
                            SheetCell {
                                col: 0,
                                row: 1,
                                rotate_180: true,
                                page: map_page(top[0]),
                            },
                            SheetCell {
                                col: 1,
                                row: 1,
                                rotate_180: true,
                                page: map_page(top[1]),
                            },
                            SheetCell {
                                col: 2,
                                row: 1,
                                rotate_180: true,
                                page: map_page(top[2]),
                            },
                            SheetCell {
                                col: 3,
                                row: 1,
                                rotate_180: true,
                                page: map_page(top[3]),
                            },
                        ]
                    };
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: false,
                        cols,
                        rows,
                        cells: make_cells(f_bot, f_top),
                    });
                    sides.push(SheetSide {
                        sig_index,
                        sheet_in_sig: s,
                        sheets_in_sig: k,
                        is_back: true,
                        cols,
                        rows,
                        cells: make_cells(b_bot, b_top),
                    });
                }
            }
        }
        page_offset += sig_pages;
    }

    sides
}

/// Orders interleaved `[F0, B0, F1, B1, ...]` sheet sides according to `DuplexMode`
/// and optional 1-based `signature_index` filter.
pub fn order_sides_for_output(
    all_sides: Vec<SheetSide>,
    duplex_mode: DuplexMode,
    reverse_manual_backs: bool,
    signature_index: Option<usize>,
) -> Vec<SheetSide> {
    let filtered: Vec<SheetSide> = match signature_index {
        Some(sig_1based) => all_sides
            .into_iter()
            .filter(|s| s.sig_index + 1 == sig_1based)
            .collect(),
        None => all_sides,
    };

    match duplex_mode {
        DuplexMode::Duplex => filtered,
        DuplexMode::FrontsOnly => filtered.into_iter().filter(|s| !s.is_back).collect(),
        DuplexMode::BacksOnly => {
            let mut backs: Vec<SheetSide> = filtered.into_iter().filter(|s| s.is_back).collect();
            if reverse_manual_backs {
                backs.reverse();
            }
            backs
        }
        DuplexMode::ManualDuplex => {
            let mut fronts = Vec::with_capacity(filtered.len() / 2);
            let mut backs = Vec::with_capacity(filtered.len() / 2);
            for s in filtered {
                if s.is_back {
                    backs.push(s);
                } else {
                    fronts.push(s);
                }
            }
            if reverse_manual_backs {
                backs.reverse();
            }
            fronts.extend(backs);
            fronts
        }
    }
}

pub struct ImposedResult {
    pub pdf_bytes: Vec<u8>,
    pub plan: SignaturePlan,
    pub output_pdf_pages: usize,
    /// Placement scale factor (`1.0` = true 1:1 print; `< 1.0` shrunk, `> 1.0` enlarged under `fit`).
    pub scale_factor: f64,
    /// Actionable imposition warnings (e.g. non-1:1 scaling on US Letter or oversized trim).
    pub warnings: Vec<String>,
}

struct FormPage {
    xobj_id: ObjectId,
    width_pt: f64,
    height_pt: f64,
}

/// Pure-Rust vector PDF imposer supporting Folio (2-up), Quarto (4-up), and Octavo (8-up).
///
/// Converts source pages into Form XObjects *in place* inside the loaded `lopdf::Document`
/// so fonts, images, and color spaces remain single shared PDF objects with minimal RAM overhead.
pub fn impose_folio_pdf(
    source_pdf: &[u8],
    spec: &ImpositionSpec,
) -> Result<ImposedResult, ImposeError> {
    impose_pdf_with_options(source_pdf, spec, None)
}

/// Pre-parsed and sanitized source PDF ready for repeated single-signature or full-book
/// imposition without re-parsing compressed streams and cross-reference tables on every call.
pub struct LoadedPdf {
    doc: Document,
    all_source_page_ids: Vec<ObjectId>,
    dangling_content_pages: HashSet<usize>,
    sanitized_object_ids: HashSet<ObjectId>,
    raw_len: usize,
    missing_eof: bool,
}

impl LoadedPdf {
    pub fn page_count(&self) -> usize {
        self.all_source_page_ids.len()
    }
}

/// Loads, decrypts, and sanitizes a PDF once so callers (such as batch signature ZIP export)
/// can impose multiple signatures without re-parsing the full source PDF `N` times.
pub fn load_pdf_for_imposition(source_pdf: &[u8]) -> Result<LoadedPdf, ImposeError> {
    let mut doc = load_and_decrypt_pdf(source_pdf)?;
    let page_map: BTreeMap<u32, ObjectId> = doc.get_pages();
    if page_map.is_empty() {
        return Err(ImposeError::EmptyDocument);
    }

    let initial_page_ids: Vec<ObjectId> = page_map.into_values().collect();
    // Snapshot original object IDs, detect dangling /Contents refs for warnings, and rewrite
    // every dangling indirect reference across the document to Null (ISO 32000-1 §7.3.10)
    // BEFORE allocating any Form XObjects so damaged PDFs never collide with new objects or
    // overflow `max_id` on huge dangling references (e.g. `u32::MAX 0 R`).
    let original_object_ids: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    let dangling_content_pages: HashSet<usize> = initial_page_ids
        .iter()
        .enumerate()
        .filter_map(|(idx, &pid)| page_has_dangling_contents(&doc, pid).then_some(idx))
        .collect();
    nullify_dangling_references(&mut doc, &original_object_ids);
    let all_source_page_ids = if doc.max_id >= 1_000_000 {
        doc.renumber_objects();
        doc.get_pages().into_values().collect::<Vec<ObjectId>>()
    } else {
        doc.max_id = doc.objects.keys().map(|&(n, _)| n).max().unwrap_or(0);
        initial_page_ids
    };
    let sanitized_object_ids: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    let tail = &source_pdf[source_pdf.len().saturating_sub(2048)..];
    let missing_eof = !tail.windows(5).any(|w| w == b"%%EOF");

    Ok(LoadedPdf {
        doc,
        all_source_page_ids,
        dangling_content_pages,
        sanitized_object_ids,
        raw_len: source_pdf.len(),
        missing_eof,
    })
}

/// Pure-Rust vector PDF imposer with optional 1-based `signature_index` to export a single
/// signature while preserving exact global page numbers, creep, and stepped collation positions.
pub fn impose_pdf_with_options(
    source_pdf: &[u8],
    spec: &ImpositionSpec,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    spec.validate().map_err(ImposeError::InvalidOption)?;
    let loaded = load_pdf_for_imposition(source_pdf)?;
    impose_loaded_pdf_with_options(&loaded, spec, signature_index)
}

/// Imposes a pre-loaded PDF (`load_pdf_for_imposition`) for all signatures or a single
/// 1-based `signature_index`.
pub fn impose_loaded_pdf_with_options(
    loaded: &LoadedPdf,
    spec: &ImpositionSpec,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    spec.validate().map_err(ImposeError::InvalidOption)?;

    let all_source_page_ids = &loaded.all_source_page_ids;
    let selected_indices: Vec<usize> = match spec.page_range.as_deref().map(str::trim) {
        Some(raw) if !raw.is_empty() => {
            parse_page_range(raw, all_source_page_ids.len()).map_err(ImposeError::InvalidOption)?
        }
        _ => (0..all_source_page_ids.len()).collect(),
    };
    if selected_indices.is_empty() {
        return Err(ImposeError::InvalidOption(
            "page_range selected 0 pages".into(),
        ));
    }

    let logical_pages = selected_indices.len();
    let plan = plan_signatures_for_spec(logical_pages, spec);
    let num_sigs = plan.sheets_per_sig.len().max(1);
    if let Some(sig_1based) = signature_index
        && (sig_1based == 0 || sig_1based > num_sigs)
    {
        return Err(ImposeError::InvalidOption(format!(
            "signature_index must be between 1 and {num_sigs} (got {sig_1based})"
        )));
    }

    let raw_sides = build_sheet_sides(&plan, spec.format, spec.page_direction);
    let sides = order_sides_for_output(
        raw_sides,
        spec.duplex_mode,
        spec.reverse_manual_backs,
        signature_index,
    );

    let mut doc = loaded.doc.clone();
    let mut page_warnings: Vec<String> = Vec::new();
    if loaded.missing_eof {
        page_warnings.push(
            "source PDF is missing its %%EOF marker; cross-reference table was reconstructed and trailing pages may be incomplete"
                .into(),
        );
    }

    // 1. Convert each unique referenced source /Page into a Form XObject in-place (preserving shared font/image refs).
    // When exporting a single signature, only convert the source pages that actually appear on its sheets.
    let referenced_src_indices: Vec<usize> = if signature_index.is_some() {
        let mut needed = BTreeSet::new();
        for side in &sides {
            for cell in &side.cells {
                if let Some(logical_idx) = cell.page
                    && let Some(&src_idx) = selected_indices.get(logical_idx)
                {
                    needed.insert(src_idx);
                }
            }
        }
        needed.into_iter().collect()
    } else {
        selected_indices.clone()
    };

    let mut forms_by_source: BTreeMap<usize, FormPage> = BTreeMap::new();
    for src_idx in referenced_src_indices {
        if let std::collections::btree_map::Entry::Vacant(e) = forms_by_source.entry(src_idx) {
            let page_id = all_source_page_ids[src_idx];
            if loaded.dangling_content_pages.contains(&src_idx) {
                page_warnings.push(format!(
                    "source PDF page {} referenced a missing content object and was rendered blank",
                    src_idx + 1
                ));
            }
            e.insert(page_to_form_xobject(
                &mut doc,
                page_id,
                src_idx + 1,
                &loaded.sanitized_object_ids,
                &mut page_warnings,
            )?);
        }
    }

    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;
    let (cols, rows) = spec.format.grid_dims();
    let cell_w = sheet_w / cols as f64;
    let cell_h = sheet_h / rows as f64;
    let margin_pt = spec.sheet_margin_mm * MM_TO_PT;
    let (avail_w_mm, avail_h_mm) = spec.cell_available_mm();
    let avail_w = avail_w_mm * MM_TO_PT;
    let avail_h = avail_h_mm * MM_TO_PT;

    let max_sheets_in_sig = plan.sheets_per_sig.iter().copied().max().unwrap_or(1);
    let creep_step_pt = if max_sheets_in_sig > 1 {
        spec.creep_mm * MM_TO_PT / (max_sheets_in_sig - 1) as f64
    } else {
        0.0
    };

    let mut reported_scale: Option<f64> = None;
    let mut min_scale = f64::INFINITY;
    let mut scaled_src_dims: Option<(f64, f64)> = None;
    let mut any_trim_marks_drawn = false;

    // 2. Create fresh root /Pages tree and attach new output sheet sides.
    let pages_root_id = doc.new_object_id();
    let mut new_page_ids: Vec<ObjectId> = Vec::with_capacity(sides.len());

    let back_rotate_180 = spec.back_needs_180_rotation();

    // Marks on a side with no page (a fully blank sheet side) still follow the trimmed page,
    // so sewing stations and trim ticks line up with every other signature.
    let (ref_placed_w, ref_placed_h) =
        forms_by_source
            .values()
            .next()
            .map_or((avail_w, avail_h), |f| {
                let (fw, fh) = spec.placed_source_dims(f.width_pt, f.height_pt);
                let scale = compute_placement_scale(fw, fh, avail_w, avail_h, spec.scaling_mode);
                (fw * scale, fh * scale)
            });

    for side in &sides {
        let mut xobjects = Dictionary::new();
        let mut ops = String::with_capacity(512);

        let creep_pt = creep_step_pt * side.sheet_in_sig as f64;

        // Back-side registration offset always acts in the back side's upright reading frame
        // (+X right, +Y up when viewing the BACK upright).
        let rotate_180 = side.is_back && back_rotate_180;
        let off_x = if side.is_back {
            spec.back_offset_x_mm * MM_TO_PT
        } else {
            0.0
        };
        let off_y = if side.is_back {
            spec.back_offset_y_mm * MM_TO_PT
        } else {
            0.0
        };

        ops.push_str("q\n");
        if rotate_180 {
            let _ = writeln!(
                ops,
                "-1 0 0 -1 {:.4} {:.4} cm",
                sheet_w - off_x,
                sheet_h - off_y
            );
        } else if off_x.abs() > 1e-6 || off_y.abs() > 1e-6 {
            let _ = writeln!(ops, "1 0 0 1 {:.4} {:.4} cm", off_x, off_y);
        }

        let mut placed_w = ref_placed_w;
        let mut placed_h = ref_placed_h;

        for (cell_idx, cell) in side.cells.iter().enumerate() {
            let Some(logical_idx) = cell.page else {
                continue;
            };
            let src_idx = selected_indices[logical_idx];
            let f = &forms_by_source[&src_idx];

            // Keep /PL and /PR names for Folio (preserves clean readability and test compatibility).
            let xobj_name = if spec.format == ImpositionFormat::Folio {
                if cell.col == 0 {
                    "PL".to_string()
                } else {
                    "PR".to_string()
                }
            } else {
                format!("P{cell_idx}")
            };
            xobjects.set(xobj_name.as_bytes(), Object::Reference(f.xobj_id));

            let turns = spec.source_rotation.quarter_turns_for_page(src_idx + 1);
            let (src_w, src_h) = spec.placed_source_dims(f.width_pt, f.height_pt);
            let scale = compute_placement_scale(src_w, src_h, avail_w, avail_h, spec.scaling_mode);
            if scale < min_scale {
                min_scale = scale;
                scaled_src_dims = Some((src_w / MM_TO_PT, src_h / MM_TO_PT));
            }
            if reported_scale.is_none() || scale < reported_scale.unwrap_or(f64::INFINITY) {
                reported_scale = Some(scale);
            }

            let w = src_w * scale;
            let h = src_h * scale;
            placed_w = w;
            placed_h = h;

            let clip_x = cell.col as f64 * cell_w;
            let clip_y = cell.row as f64 * cell_h;

            let pair = cell.col / 2;
            let pair_fold_x = (2 * pair + 1) as f64 * cell_w;
            let is_left_of_spine = cell.col % 2 == 0;
            let safe_x0 = if is_left_of_spine {
                pair_fold_x - avail_w
            } else {
                pair_fold_x
            };
            let safe_y0 = if rows == 1 || cell.row == 0 {
                margin_pt
            } else {
                cell_h
            };

            let px0 = match spec.page_positioning {
                PagePositioning::SpineAligned => {
                    if is_left_of_spine {
                        pair_fold_x - w + creep_pt
                    } else {
                        pair_fold_x - creep_pt
                    }
                }
                PagePositioning::Centered => {
                    let base = safe_x0 + (avail_w - w) * 0.5;
                    if is_left_of_spine {
                        base + creep_pt
                    } else {
                        base - creep_pt
                    }
                }
            };

            let py0 = if rows == 1 || spec.page_positioning == PagePositioning::Centered {
                safe_y0 + (avail_h - h) * 0.5
            } else if cell.row == 0 {
                // Bottom row upright: head hugs horizontal midline y = cell_h.
                cell_h - h
            } else {
                // Top row rotated 180°: head sits at bottom of box y = cell_h.
                cell_h
            };

            if turns != 0 {
                let [a, b, c, d, tx, ty] =
                    placement_matrix(turns, f.width_pt, f.height_pt, scale, cell.rotate_180, w, h);
                let _ = writeln!(
                    ops,
                    "q {:.4} {:.4} {:.4} {:.4} re W n {:.6} {:.6} {:.6} {:.6} {:.4} {:.4} cm /{xobj_name} Do Q",
                    clip_x,
                    clip_y,
                    cell_w,
                    cell_h,
                    a,
                    b,
                    c,
                    d,
                    px0 + tx,
                    py0 + ty
                );
            } else if cell.rotate_180 {
                let _ = writeln!(
                    ops,
                    "q {:.4} {:.4} {:.4} {:.4} re W n {:.6} 0 0 {:.6} {:.4} {:.4} cm /{xobj_name} Do Q",
                    clip_x,
                    clip_y,
                    cell_w,
                    cell_h,
                    -scale,
                    -scale,
                    px0 + w,
                    py0 + h
                );
            } else {
                let _ = writeln!(
                    ops,
                    "q {:.4} {:.4} {:.4} {:.4} re W n {:.6} 0 0 {:.6} {:.4} {:.4} cm /{xobj_name} Do Q",
                    clip_x, clip_y, cell_w, cell_h, scale, scale, px0, py0
                );
            }
        }

        // Vector print marks (fold ticks, trim corner ticks, spine bounds, stepped collation, sewing stations).
        if draw_print_marks(
            &mut ops, spec, side, num_sigs, sheet_w, sheet_h, cell_w, cell_h, avail_w, avail_h,
            margin_pt, placed_w, placed_h,
        ) {
            any_trim_marks_drawn = true;
        }

        ops.push_str("Q\n");

        let mut content_stream = Stream::new(Dictionary::new(), ops.into_bytes());
        let _ = content_stream.compress();
        let content_id = doc.add_object(Object::Stream(content_stream));

        let mut resources = Dictionary::new();
        if !xobjects.is_empty() {
            resources.set("XObject", Object::Dictionary(xobjects));
        }

        let mut page_dict = Dictionary::new();
        page_dict.set("Type", Object::Name(b"Page".to_vec()));
        page_dict.set("Parent", Object::Reference(pages_root_id));
        page_dict.set(
            "MediaBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(sheet_w as f32),
                Object::Real(sheet_h as f32),
            ]),
        );
        page_dict.set("Resources", Object::Dictionary(resources));
        page_dict.set("Contents", Object::Reference(content_id));

        let new_page_id = doc.add_object(Object::Dictionary(page_dict));
        new_page_ids.push(new_page_id);
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(
            new_page_ids
                .iter()
                .copied()
                .map(Object::Reference)
                .collect(),
        ),
    );
    pages_dict.set("Count", Object::Integer(new_page_ids.len() as i64));
    doc.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    // Update catalog to point to our new imposed page tree and drop stale un-imposed outlines,
    // destinations, actions, and AcroForm references so orphaned source pages are pruned cleanly.
    reparent_and_prune_catalog(
        &mut doc,
        pages_root_id,
        Some(build_viewer_preferences(spec)),
    )?;

    // Prune orphaned source /Page dictionaries and compact sparse object IDs so downstream
    // validators (Ghostscript, qpdf 12) accept partial/signature exports cleanly.
    doc.prune_objects();
    doc.renumber_objects();

    let mut out = Vec::with_capacity(if signature_index.is_some() {
        (loaded.raw_len / num_sigs.max(1)).max(16_384)
    } else {
        loaded.raw_len + sides.len() * 512
    });
    doc.save_to(&mut out)?;

    let final_scale = reported_scale.unwrap_or(1.0);
    let mut warnings = imposition_plan_warnings(all_source_page_ids.len(), spec);
    warnings.extend(page_warnings);
    if spec.scaling_mode == ScalingMode::Original && final_scale < 0.999 {
        let (sw, sh) = scaled_src_dims.unwrap_or((0.0, 0.0));
        let cell_desc = match spec.format {
            ImpositionFormat::Folio => "half of sheet",
            ImpositionFormat::Quarto => "quarter of sheet (Quarto 2×2)",
            ImpositionFormat::Octavo => "eighth of sheet (Octavo 4×2)",
        };
        warnings.push(format!(
            "source pages ({sw:.1}×{sh:.1} mm) exceed {cell_desc} ({avail_w_mm:.1}×{avail_h_mm:.1} mm) and were scaled down to {:.2}%; adjust trim, sheet size, or switch Scaling to Fit",
            final_scale * 100.0
        ));
    }
    if spec.trim_marks && !any_trim_marks_drawn {
        warnings.push(
            "trim_marks is enabled, but source pages fill the sheet cell with < 2.5 mm margin so corner trim marks were omitted (no trim allowance on full-bleed sheets)"
                .into(),
        );
    }
    if spec.collation_marks && num_sigs > 140 {
        warnings.push(format!(
            "collation_marks enabled with {num_sigs} signatures (> 140); stepped spine marks will pack closely and may become hard to distinguish visually"
        ));
    }

    Ok(ImposedResult {
        pdf_bytes: out,
        plan,
        output_pdf_pages: new_page_ids.len(),
        scale_factor: (final_scale * 10_000.0).round() / 10_000.0,
        warnings,
    })
}

/// Shared catalog cleanup used by both imposition and single-page extraction so stale
/// `/Outlines`, `/Dests`, `/Names -> /Dests`, `/OpenAction`, and `/AcroForm` references
/// can never keep pruned pages alive in the output PDF.
fn reparent_and_prune_catalog(
    doc: &mut Document,
    pages_root_id: ObjectId,
    viewer_prefs: Option<Dictionary>,
) -> Result<(), ImposeError> {
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|e| ImposeError::InvalidStructure(format!("missing PDF catalog: {e}")))?;
    let mut names_ref_to_strip: Option<ObjectId> = None;
    if let Ok(catalog) = doc.get_dictionary_mut(catalog_id) {
        catalog.set("Pages", Object::Reference(pages_root_id));
        if let Some(vp) = viewer_prefs {
            catalog.set("ViewerPreferences", Object::Dictionary(vp));
        }
        catalog.remove(b"Outlines");
        catalog.remove(b"StructTreeRoot");
        catalog.remove(b"PageLabels");
        catalog.remove(b"Dests");
        catalog.remove(b"OpenAction");
        catalog.remove(b"AcroForm");
        match catalog.get_mut(b"Names") {
            Ok(Object::Dictionary(names_dict)) => {
                names_dict.remove(b"Dests");
                if names_dict.is_empty() {
                    catalog.remove(b"Names");
                }
            }
            Ok(Object::Reference(id)) => {
                names_ref_to_strip = Some(*id);
            }
            _ => {}
        }
    }
    if let Some(names_id) = names_ref_to_strip {
        let mut names_empty = false;
        if let Ok(names_dict) = doc.get_dictionary_mut(names_id) {
            names_dict.remove(b"Dests");
            names_empty = names_dict.is_empty();
        }
        if names_empty && let Ok(catalog) = doc.get_dictionary_mut(catalog_id) {
            catalog.remove(b"Names");
        }
    }
    Ok(())
}

/// Extracts an ordered subset of distinct 1-based pages from a PDF into a compact standalone PDF,
/// preserving exact trim/media boxes, fonts, images, and vector streams for single-page test prints.
pub fn extract_pdf_pages(
    source_pdf: &[u8],
    pages_1based: &[usize],
) -> Result<Vec<u8>, ImposeError> {
    if pages_1based.is_empty() {
        return Err(ImposeError::InvalidOption(
            "pages_1based must contain at least one page".into(),
        ));
    }
    let loaded = load_pdf_for_imposition(source_pdf)?;
    let mut doc = loaded.doc;
    let all_page_ids = loaded.all_source_page_ids;
    let total = all_page_ids.len();

    let mut seen = HashSet::with_capacity(pages_1based.len());
    let mut kept_ids = Vec::with_capacity(pages_1based.len());
    for &p in pages_1based {
        if p == 0 || p > total {
            return Err(ImposeError::InvalidOption(format!(
                "page {p} is out of bounds for document with {total} page(s)"
            )));
        }
        if !seen.insert(p) {
            return Err(ImposeError::InvalidOption(format!(
                "duplicate page {p} in pages_1based"
            )));
        }
        kept_ids.push(all_page_ids[p - 1]);
    }

    let pages_root_id = doc.new_object_id();
    for &pid in &kept_ids {
        // Materialize inherited /MediaBox, /CropBox, /Resources, /Rotate before reparenting,
        // and drop interactive /Annots links that could pull pruned pages back into the file.
        let inherited_media = resolve_inherited_entry(&doc, pid, b"MediaBox");
        let inherited_crop = resolve_inherited_entry(&doc, pid, b"CropBox");
        let inherited_res = resolve_inherited_entry(&doc, pid, b"Resources");
        let inherited_rot = resolve_inherited_entry(&doc, pid, b"Rotate");
        if let Ok(page_dict) = doc.get_dictionary_mut(pid) {
            page_dict.set("Parent", Object::Reference(pages_root_id));
            page_dict.remove(b"Annots");
            if page_dict.get(b"MediaBox").is_err()
                && let Some(v) = inherited_media
            {
                page_dict.set("MediaBox", v);
            }
            if page_dict.get(b"CropBox").is_err()
                && let Some(v) = inherited_crop
            {
                page_dict.set("CropBox", v);
            }
            if page_dict.get(b"Resources").is_err()
                && let Some(v) = inherited_res
            {
                page_dict.set("Resources", v);
            }
            if page_dict.get(b"Rotate").is_err()
                && let Some(v) = inherited_rot
            {
                page_dict.set("Rotate", v);
            }
        }
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(kept_ids.iter().copied().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(kept_ids.len() as i64));
    doc.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    reparent_and_prune_catalog(&mut doc, pages_root_id, None)?;

    doc.prune_objects();
    doc.renumber_objects();

    let mut out = Vec::with_capacity(16_384);
    doc.save_to(&mut out)?;
    Ok(out)
}

fn resolve_inherited_entry(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut cur = Some(page_id);
    let mut depth = 0usize;
    while let Some(id) = cur {
        if depth > 32 {
            break;
        }
        depth += 1;
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(val) = dict.get(key) {
            return Some(val.clone());
        }
        cur = dict.get(b"Parent").ok().and_then(|o| o.as_reference().ok());
    }
    None
}

fn build_viewer_preferences(spec: &ImpositionSpec) -> Dictionary {
    let mut vp = Dictionary::new();
    vp.set("PrintScaling", Object::Name(b"None".to_vec()));
    let duplex_name = match spec.duplex_mode {
        DuplexMode::Duplex => match spec.flip_edge {
            FlipEdge::ShortEdge => b"DuplexFlipShortEdge".to_vec(),
            FlipEdge::LongEdge => b"DuplexFlipLongEdge".to_vec(),
        },
        DuplexMode::ManualDuplex | DuplexMode::FrontsOnly | DuplexMode::BacksOnly => {
            b"Simplex".to_vec()
        }
    };
    vp.set("Duplex", Object::Name(duplex_name));
    let dir_name = match spec.page_direction {
        PageDirection::Ltr => b"L2R".to_vec(),
        PageDirection::Rtl => b"R2L".to_vec(),
    };
    vp.set("Direction", Object::Name(dir_name));
    vp
}

/// Generates a 1-sheet (2-page: Front + Back) duplex alignment calibration PDF.
///
/// Print duplex with your normal settings, fold or hold up to a window/light source,
/// and read the exact X/Y registration error in 0.5mm ticks to set `back_offset_x_mm`
/// and `back_offset_y_mm`.
pub fn generate_calibration_sheet_pdf(spec: &ImpositionSpec) -> Result<Vec<u8>, ImposeError> {
    let mut doc = Document::with_version("1.5");
    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;

    // Built-in standard PDF Type1 Helvetica (zero external font bytes needed).
    let mut font_dict = Dictionary::new();
    font_dict.set("Type", Object::Name(b"Font".to_vec()));
    font_dict.set("Subtype", Object::Name(b"Type1".to_vec()));
    font_dict.set("BaseFont", Object::Name(b"Helvetica".to_vec()));
    let font_id = doc.add_object(Object::Dictionary(font_dict));

    let mut fonts = Dictionary::new();
    fonts.set("F1", Object::Reference(font_id));
    let mut resources = Dictionary::new();
    resources.set("Font", Object::Dictionary(fonts));
    let resources_id = doc.add_object(Object::Dictionary(resources));

    let pages_root_id = doc.new_object_id();
    let front_ops = build_calibration_side_ops(spec, false, sheet_w, sheet_h);
    let back_ops = build_calibration_side_ops(spec, true, sheet_w, sheet_h);

    let mut page_ids = Vec::with_capacity(2);
    for ops in [front_ops, back_ops] {
        let mut st = Stream::new(Dictionary::new(), ops.into_bytes());
        let _ = st.compress();
        let content_id = doc.add_object(Object::Stream(st));

        let mut page = Dictionary::new();
        page.set("Type", Object::Name(b"Page".to_vec()));
        page.set("Parent", Object::Reference(pages_root_id));
        page.set(
            "MediaBox",
            Object::Array(vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(sheet_w as f32),
                Object::Real(sheet_h as f32),
            ]),
        );
        page.set("Resources", Object::Reference(resources_id));
        page.set("Contents", Object::Reference(content_id));
        page_ids.push(doc.add_object(Object::Dictionary(page)));
    }

    let mut pages_dict = Dictionary::new();
    pages_dict.set("Type", Object::Name(b"Pages".to_vec()));
    pages_dict.set(
        "Kids",
        Object::Array(page_ids.into_iter().map(Object::Reference).collect()),
    );
    pages_dict.set("Count", Object::Integer(2));
    doc.objects
        .insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_root_id));
    catalog.set(
        "ViewerPreferences",
        Object::Dictionary(build_viewer_preferences(spec)),
    );
    let catalog_id = doc.add_object(Object::Dictionary(catalog));
    doc.trailer.set("Root", Object::Reference(catalog_id));

    let mut out = Vec::with_capacity(8192);
    doc.save_to(&mut out)?;
    Ok(out)
}

fn build_calibration_side_ops(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_w: f64,
    sheet_h: f64,
) -> String {
    let mut ops = String::with_capacity(3072);
    let cx = sheet_w * 0.5;
    let cy = sheet_h * 0.5;
    let margin = 15.0 * MM_TO_PT;
    let back_rot_180 = spec.back_needs_180_rotation();

    ops.push_str("q 0 0 0 RG 0 0 0 rg\n");

    if is_back {
        let off_x = spec.back_offset_x_mm * MM_TO_PT;
        let off_y = spec.back_offset_y_mm * MM_TO_PT;
        if back_rot_180 {
            let _ = writeln!(
                ops,
                "-1 0 0 -1 {:.4} {:.4} cm",
                sheet_w - off_x,
                sheet_h - off_y
            );
        } else if off_x.abs() > 1e-6 || off_y.abs() > 1e-6 {
            let _ = writeln!(ops, "1 0 0 1 {:.4} {:.4} cm", off_x, off_y);
        }
    }

    // Outer registration frame + center fold line (broken cleanly around header & footer text bands).
    let _ = writeln!(
        ops,
        "0.5 w {:.3} {:.3} {:.3} {:.3} re S",
        margin,
        margin,
        sheet_w - 2.0 * margin,
        sheet_h - 2.0 * margin
    );
    let fold_bot_end = margin + 12.0 * MM_TO_PT;
    let fold_top_start = sheet_h - margin - 14.0 * MM_TO_PT;
    let _ = writeln!(
        ops,
        "[3 3] 0 d {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S [] 0 d",
        cx,
        5.5 * MM_TO_PT,
        cx,
        margin - 1.0 * MM_TO_PT,
        cx,
        fold_bot_end,
        cx,
        fold_top_start
    );

    // Asymmetric flip-edge verification corner triangle:
    // Front places a filled wedge in TOP-LEFT; Back places a hollow outline wedge in TOP-RIGHT
    // so when turned horizontally like a book page, both overlap in the exact same physical corner.
    let corner_inset = margin + 3.0 * MM_TO_PT;
    let tri = 8.0 * MM_TO_PT;
    if !is_back {
        let x0 = corner_inset;
        let y0 = sheet_h - corner_inset;
        let _ = writeln!(
            ops,
            "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l h f",
            x0,
            y0,
            x0 + tri,
            y0,
            x0,
            y0 - tri
        );
        let _ = writeln!(
            ops,
            "BT /F1 7 Tf {:.3} {:.3} Td (FRONT TOP-LEFT) Tj ET",
            x0 + tri + 4.0,
            y0 - 6.0
        );
    } else {
        let x0 = sheet_w - corner_inset;
        let y0 = sheet_h - corner_inset;
        let _ = writeln!(
            ops,
            "0.8 w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} l h S",
            x0,
            y0,
            x0 - tri,
            y0,
            x0,
            y0 - tri
        );
        let back_label = "BACK: MUST OVERLAP FRONT WEDGE";
        let avail_w = (x0 - tri - margin - 6.0).max(40.0);
        let label_fs = (avail_w / (back_label.len() as f64 * 0.62)).clamp(4.0, 7.0);
        let label_w = back_label.len() as f64 * label_fs * 0.62;
        let label_x = (x0 - tri - label_w - 4.0).max(margin + 3.0);
        let _ = writeln!(
            ops,
            "BT /F1 {label_fs:.2} Tf {label_x:.3} {:.3} Td ({back_label}) Tj ET",
            y0 - 6.0
        );
    }

    // Center & 4 corner crosshairs.
    // Graduated 0.5 mm / 1.0 mm ticks and +X/+Y arrows live on BACK (reading side) so there is
    // ZERO mental mirroring across the paper; FRONT draws the clean alignment square.
    let targets = [
        (cx, cy, 20.0),
        (margin + 18.0 * MM_TO_PT, margin + 22.0 * MM_TO_PT, 10.0),
        (
            sheet_w - margin - 18.0 * MM_TO_PT,
            margin + 22.0 * MM_TO_PT,
            10.0,
        ),
        (
            margin + 18.0 * MM_TO_PT,
            sheet_h - margin - 26.0 * MM_TO_PT,
            10.0,
        ),
        (
            sheet_w - margin - 18.0 * MM_TO_PT,
            sheet_h - margin - 26.0 * MM_TO_PT,
            10.0,
        ),
    ];

    for (t_idx, (tx, ty, arm_mm)) in targets.into_iter().enumerate() {
        let arm = arm_mm * MM_TO_PT;
        let _ = writeln!(
            ops,
            "0.5 w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
            tx - arm,
            ty,
            tx + arm,
            ty,
            tx,
            ty - arm,
            tx,
            ty + arm
        );
        if is_back {
            let max_step = if t_idx == 0 { 20i32 } else { 10i32 };
            for step in -max_step..=max_step {
                if step == 0 {
                    continue;
                }
                let d = (step as f64) * 0.5 * MM_TO_PT;
                let five_mm = step % 10 == 0;
                let major = step % 2 == 0;
                let lw = if five_mm {
                    0.65
                } else if major {
                    0.45
                } else {
                    0.25
                };
                let tick = if five_mm {
                    4.0
                } else if major {
                    2.6
                } else {
                    1.4
                } * MM_TO_PT;
                let _ = writeln!(
                    ops,
                    "{lw:.2} w {:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                    tx + d,
                    ty - tick * 0.5,
                    tx + d,
                    ty + tick * 0.5,
                    tx - tick * 0.5,
                    ty + d,
                    tx + tick * 0.5,
                    ty + d
                );
            }
            if t_idx == 0 {
                // Clear +X / +Y axis labels on the center target at ±5mm and ±10mm (read directly on BACK upright).
                let five = 5.0 * MM_TO_PT;
                let ten = 10.0 * MM_TO_PT;
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+5mm) Tj ET",
                    tx + five - 6.0,
                    ty + 8.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+10mm +X) Tj ET",
                    tx + ten + 2.0,
                    ty + 3.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-5mm) Tj ET",
                    tx - five - 9.0,
                    ty + 8.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-10mm) Tj ET",
                    tx - ten - 24.0,
                    ty + 3.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+5mm) Tj ET",
                    tx + 8.0,
                    ty + five - 2.0
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (+10mm +Y) Tj ET",
                    tx + 4.0,
                    ty + ten + 2.5
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-5mm) Tj ET",
                    tx + 8.0,
                    ty - five - 2.5
                );
                let _ = writeln!(
                    ops,
                    "BT /F1 7 Tf {:.3} {:.3} Td (-10mm) Tj ET",
                    tx + 4.0,
                    ty - ten - 8.5
                );
            }
        } else {
            let box_r = 2.0 * MM_TO_PT;
            let _ = writeln!(
                ops,
                "0.75 w {:.3} {:.3} {:.3} {:.3} re S",
                tx - box_r,
                ty - box_r,
                box_r * 2.0,
                box_r * 2.0
            );
        }
    }

    let flip_label = match (spec.flip_edge, back_rot_180) {
        (FlipEdge::ShortEdge, false) => "SHORT-EDGE DUPLEX (landscape standard)",
        (FlipEdge::ShortEdge, true) => "SHORT-EDGE DUPLEX (portrait: back rotated 180 deg)",
        (FlipEdge::LongEdge, false) => "LONG-EDGE DUPLEX (portrait standard)",
        (FlipEdge::LongEdge, true) => "LONG-EDGE DUPLEX (landscape: back rotated 180 deg)",
    };
    let side_title = if is_back {
        format!(
            "QUIRE {} CALIBRATION - BACK (READ THIS SIDE UPRIGHT)  |  offset X={:+.2}mm Y={:+.2}mm",
            crate::model::QUIRE_VERSION,
            spec.back_offset_x_mm,
            spec.back_offset_y_mm
        )
    } else {
        format!(
            "QUIRE {} CALIBRATION - FRONT  |  {}",
            crate::model::QUIRE_VERSION,
            flip_label
        )
    };
    let hint = if is_back {
        "Hold to light with BACK facing you upright. Read residual FRONT square offset on BACK ticks (minor=0.5mm, major=1mm, range +-10mm) and ADD it to your current back_offset_x_mm / back_offset_y_mm."
    } else {
        match (spec.flip_edge, back_rot_180) {
            (FlipEdge::ShortEdge, false) => {
                "Print 1:1 Actual Size with SHORT-EDGE duplex. Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::ShortEdge, true) => {
                "Print 1:1 Actual Size with SHORT-EDGE duplex (back pre-rotated 180 deg). Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::LongEdge, false) => {
                "Print 1:1 Actual Size with LONG-EDGE duplex. Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            (FlipEdge::LongEdge, true) => {
                "Print 1:1 Actual Size with LONG-EDGE duplex (back pre-rotated 180 deg). Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
        }
    };

    // Scale title & hint cleanly to fit narrow or portrait sheets (down to 100x100 mm) without clipping.
    let inner_w = (sheet_w - 2.0 * margin - 12.0 * MM_TO_PT).max(40.0);
    let title_fs = (inner_w / (side_title.len().max(1) as f64 * 0.56)).clamp(4.0, 9.5);
    let text_x = margin + 6.0 * MM_TO_PT;
    let _ = writeln!(
        ops,
        "BT /F1 {title_fs:.2} Tf {text_x:.3} {:.3} Td ({}) Tj ET",
        sheet_h - margin - 14.5 * MM_TO_PT,
        pdf_escape_literal(&side_title)
    );
    let hint_lines = wrap_calibration_text(hint, inner_w, 7.5);
    let max_line_len = hint_lines.iter().map(String::len).max().unwrap_or(1);
    let hint_fs = (inner_w / (max_line_len as f64 * 0.52)).clamp(3.8, 7.5);
    let line_gap = hint_fs * 1.25;
    for (li, line) in hint_lines.iter().enumerate() {
        let y = margin + 4.5 * MM_TO_PT + ((hint_lines.len() - 1 - li) as f64) * line_gap;
        let _ = writeln!(
            ops,
            "BT /F1 {hint_fs:.2} Tf {text_x:.3} {y:.3} Td ({}) Tj ET",
            pdf_escape_literal(line)
        );
    }

    ops.push_str("Q\n");
    ops
}

fn wrap_calibration_text(text: &str, max_width_pt: f64, target_fs: f64) -> Vec<String> {
    let single_w = text.len() as f64 * target_fs * 0.52;
    if single_w <= max_width_pt {
        return vec![text.to_string()];
    }
    let max_chars = ((max_width_pt / (target_fs * 0.52)).floor() as usize).max(36);
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > max_chars && lines.len() < 2 {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn pdf_escape_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() => out.push(c),
            _ => out.push('-'),
        }
    }
    out
}

/// Matrix that places a `form_w × form_h` source Form XObject into a `placed_w × placed_h` box at
/// the origin: a quarter turn (`turns`: `1` clockwise, `-1` counter-clockwise), then `scale`, then
/// the cell's optional 180° head-to-head turn. The caller adds the box origin to the translation.
fn placement_matrix(
    turns: i8,
    form_w: f64,
    form_h: f64,
    scale: f64,
    rotate_180: bool,
    placed_w: f64,
    placed_h: f64,
) -> [f64; 6] {
    // Quarter turn into a box of the swapped size (form units).
    let turn: [f64; 6] = match turns {
        1 => [0.0, -1.0, 1.0, 0.0, 0.0, form_w],
        -1 => [0.0, 1.0, -1.0, 0.0, form_h, 0.0],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let scaled = turn.map(|v| v * scale);
    if rotate_180 {
        [
            -scaled[0],
            -scaled[1],
            -scaled[2],
            -scaled[3],
            placed_w - scaled[4],
            placed_h - scaled[5],
        ]
    } else {
        scaled
    }
}

fn compute_placement_scale(
    src_w: f64,
    src_h: f64,
    avail_w: f64,
    avail_h: f64,
    mode: ScalingMode,
) -> f64 {
    match mode {
        ScalingMode::Original => {
            if src_w <= avail_w + 0.5 && src_h <= avail_h + 0.5 {
                1.0
            } else {
                (avail_w / src_w).min(avail_h / src_h)
            }
        }
        ScalingMode::Fit => (avail_w / src_w).min(avail_h / src_h),
    }
}

/// Returns the X coordinate of the signature's primary outer spine fold on the bottom row.
fn primary_spine_fold_x(spec: &ImpositionSpec, sheet_w: f64) -> f64 {
    match spec.format {
        ImpositionFormat::Folio | ImpositionFormat::Quarto => sheet_w * 0.5,
        ImpositionFormat::Octavo => match spec.page_direction {
            PageDirection::Ltr => sheet_w * 0.75,
            PageDirection::Rtl => sheet_w * 0.25,
        },
    }
}

/// Computes the trimmed vertical `[bot_y, top_y]` bounds of a placed page in `row`.
fn placed_row_vertical_span(
    spec: &ImpositionSpec,
    row: usize,
    rows: usize,
    cell_h: f64,
    avail_h: f64,
    margin_pt: f64,
    placed_h: f64,
) -> (f64, f64) {
    if rows == 1 {
        let bot = (margin_pt + (avail_h - placed_h) * 0.5).max(0.0);
        (bot, (bot + placed_h).min(cell_h))
    } else if spec.page_positioning == PagePositioning::Centered {
        let safe_y0 = if row == 0 { margin_pt } else { cell_h };
        let bot = (safe_y0 + (avail_h - placed_h) * 0.5).max(0.0);
        (bot, (bot + placed_h).min(cell_h * 2.0))
    } else if row == 0 {
        ((cell_h - placed_h).max(0.0), cell_h)
    } else {
        (cell_h, (cell_h + placed_h).min(cell_h * 2.0))
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_print_marks(
    ops: &mut String,
    spec: &ImpositionSpec,
    side: &SheetSide,
    num_sigs: usize,
    sheet_w: f64,
    sheet_h: f64,
    cell_w: f64,
    cell_h: f64,
    avail_w: f64,
    avail_h: f64,
    margin_pt: f64,
    placed_w: f64,
    placed_h: f64,
) -> bool {
    let want_sewing = spec.sewing_marks.mode != SewingMarksMode::None;
    if !spec.fold_marks
        && !spec.trim_marks
        && !spec.collation_marks
        && !spec.spine_bounds_marks
        && !want_sewing
    {
        return false;
    }

    let (_, rows) = spec.format.grid_dims();
    let primary_fold_x = primary_spine_fold_x(spec, sheet_w);
    let mut drew_trim_marks = false;
    let gray = spec.mark_tone.pdf_gray();
    let dash_op = spec.mark_line_style.pdf_dash_op();
    if spec.mark_tone == MarkTone::Black {
        let _ = writeln!(ops, "q 0 0 0 RG 0 0 0 rg 0.25 w {dash_op}");
    } else {
        let _ = writeln!(
            ops,
            "q {gray:.2} {gray:.2} {gray:.2} RG {gray:.2} {gray:.2} {gray:.2} rg 0.25 w {dash_op}"
        );
    }

    if spec.fold_marks {
        // Place fold hairlines inside laser-printable margins (5.5..10.5 mm from sheet edges),
        // cleanly outside typical 4-5 mm printer dead zones and safely outside the text block.
        let inset = 5.5 * MM_TO_PT;
        let len = 5.0 * MM_TO_PT;
        let vert_folds: &[f64] = match spec.format {
            ImpositionFormat::Folio | ImpositionFormat::Quarto => &[sheet_w * 0.5],
            ImpositionFormat::Octavo => &[sheet_w * 0.25, sheet_w * 0.5, sheet_w * 0.75],
        };
        for &fx in vert_folds {
            let _ = writeln!(
                ops,
                "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                fx,
                inset,
                fx,
                inset + len,
                fx,
                sheet_h - inset - len,
                fx,
                sheet_h - inset
            );
        }
        if rows == 2 {
            let fy = sheet_h * 0.5;
            let _ = writeln!(
                ops,
                "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                inset,
                fy,
                inset + len,
                fy,
                sheet_w - inset - len,
                fy,
                sheet_w - inset,
                fy
            );
            // Subtle center intersection crosshairs where vertical and horizontal folds cross.
            let cross = 2.5 * MM_TO_PT;
            for &fx in vert_folds {
                let _ = writeln!(
                    ops,
                    "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                    fx - cross,
                    fy,
                    fx + cross,
                    fy,
                    fx,
                    fy - cross,
                    fx,
                    fy + cross
                );
            }
        }
    }

    if spec.trim_marks {
        // Emit crisp corner crop marks outside the outer spread/grid perimeter whenever there is
        // real trim margin (>= 2.5 mm from physical sheet edge).
        let (left_x, right_x) = match spec.format {
            ImpositionFormat::Folio | ImpositionFormat::Quarto => {
                let fx = sheet_w * 0.5;
                match spec.page_positioning {
                    PagePositioning::SpineAligned => {
                        ((fx - placed_w).max(0.0), (fx + placed_w).min(sheet_w))
                    }
                    PagePositioning::Centered => {
                        let pad = (avail_w - placed_w) * 0.5;
                        (
                            (margin_pt + pad).max(0.0),
                            (sheet_w - margin_pt - pad).min(sheet_w),
                        )
                    }
                }
            }
            ImpositionFormat::Octavo => {
                let left_fold = sheet_w * 0.25;
                let right_fold = sheet_w * 0.75;
                match spec.page_positioning {
                    PagePositioning::SpineAligned => (
                        (left_fold - placed_w).max(0.0),
                        (right_fold + placed_w).min(sheet_w),
                    ),
                    PagePositioning::Centered => {
                        let pad = (avail_w - placed_w) * 0.5;
                        (
                            (margin_pt + pad).max(0.0),
                            (sheet_w - margin_pt - pad).min(sheet_w),
                        )
                    }
                }
            }
        };
        let (bot_y, _) =
            placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin_pt, placed_h);
        let (_, top_y) =
            placed_row_vertical_span(spec, rows - 1, rows, cell_h, avail_h, margin_pt, placed_h);
        let min_margin = 2.5 * MM_TO_PT;
        let gap = 1.5 * MM_TO_PT;
        let len = 3.5 * MM_TO_PT;
        if left_x >= min_margin && bot_y >= min_margin {
            drew_trim_marks = true;
            let mut draw_corner = |cx: f64, cy: f64, sx: f64, sy: f64| {
                let hx0 = (cx + sx * gap).clamp(0.0, sheet_w);
                let hx1 = (cx + sx * (gap + len)).clamp(0.0, sheet_w);
                let vy0 = (cy + sy * gap).clamp(0.0, sheet_h);
                let vy1 = (cy + sy * (gap + len)).clamp(0.0, sheet_h);
                let _ = writeln!(
                    ops,
                    "{hx0:.3} {cy:.3} m {hx1:.3} {cy:.3} l {cx:.3} {vy0:.3} m {cx:.3} {vy1:.3} l S"
                );
            };
            draw_corner(left_x, bot_y, -1.0, -1.0);
            draw_corner(right_x, bot_y, 1.0, -1.0);
            draw_corner(left_x, top_y, -1.0, 1.0);
            draw_corner(right_x, top_y, 1.0, 1.0);
        }
    }

    // Subtle head/tail spine bounds ticks along the outer signature spine.
    // Keep ticks inside typical laser-printable margins (>= 4.5 mm from sheet edge), and when
    // the head sits on the Quarto/Octavo midline fold crosshair, draw paired flanking ticks outside
    // the ±2.5 mm crosshair so both marks stay unmistakably distinct.
    if spec.spine_bounds_marks && !side.is_back && side.sheet_in_sig == 0 {
        let (seg_bot, seg_top) =
            placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin_pt, placed_h);
        let half_tick = 2.2 * MM_TO_PT;
        let dead_zone = 4.5 * MM_TO_PT;
        let _ = writeln!(ops, "0.4 w");
        if seg_bot >= dead_zone && seg_bot <= sheet_h - dead_zone {
            let _ = writeln!(
                ops,
                "{:.3} {:.3} m {:.3} {:.3} l S",
                primary_fold_x - half_tick,
                seg_bot,
                primary_fold_x + half_tick,
                seg_bot
            );
        }
        if seg_top >= dead_zone && seg_top <= sheet_h - dead_zone {
            if rows == 2 && spec.fold_marks && (seg_top - sheet_h * 0.5).abs() < 1.0 {
                let inner_gap = 3.2 * MM_TO_PT;
                let outer_end = 5.4 * MM_TO_PT;
                let _ = writeln!(
                    ops,
                    "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
                    primary_fold_x - outer_end,
                    seg_top,
                    primary_fold_x - inner_gap,
                    seg_top,
                    primary_fold_x + inner_gap,
                    seg_top,
                    primary_fold_x + outer_end,
                    seg_top
                );
            } else {
                let _ = writeln!(
                    ops,
                    "{:.3} {:.3} m {:.3} {:.3} l S",
                    primary_fold_x - half_tick,
                    seg_top,
                    primary_fold_x + half_tick,
                    seg_top
                );
            }
        }
        let _ = writeln!(ops, "0.25 w");
    }

    // Stepped spine collation mark on the OUTSIDE fold of each signature's outermost sheet (s == 0, front, bottom row).
    // Automatically scales bar height smoothly for large signature counts so neighboring bars never overlap.
    if spec.collation_marks && !side.is_back && side.sheet_in_sig == 0 {
        ops.push_str("[] 0 d\n");
        let (seg_bot, seg_top) =
            placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin_pt, placed_h);
        let seg_h = (seg_top - seg_bot).max(12.0 * MM_TO_PT);
        let mark_w = 1.4 * MM_TO_PT;
        let pad = (22.0 * MM_TO_PT).min(seg_h * 0.16);
        let total_span = (seg_h - 2.0 * pad).max(8.0 * MM_TO_PT);
        let raw_step = if num_sigs > 1 {
            (total_span / num_sigs as f64).min(6.0 * MM_TO_PT)
        } else {
            6.0 * MM_TO_PT
        };
        let mark_h = (4.0 * MM_TO_PT).min((raw_step * 0.72).max(1.0 * MM_TO_PT));
        let usable = (total_span - mark_h).max(mark_h);
        let step = if num_sigs > 1 {
            (usable / (num_sigs - 1) as f64).min(6.0 * MM_TO_PT)
        } else {
            0.0
        };
        let y_top = seg_top - pad - (side.sig_index as f64) * step;
        let y_bot = (y_top - mark_h).max(seg_bot + pad);
        let _ = writeln!(
            ops,
            "{:.3} {:.3} {:.3} {:.3} re f",
            primary_fold_x - mark_w * 0.5,
            y_bot,
            mark_w,
            mark_h
        );
    }

    // Needle-station & kettle-stitch sewing guides along the spine fold(s).
    if want_sewing {
        draw_sewing_marks(
            ops,
            spec,
            side,
            sheet_w,
            cell_h,
            avail_h,
            margin_pt,
            placed_h,
            primary_fold_x,
        );
    }

    let _ = cell_w; // retained for symmetry across helpers
    ops.push_str("Q\n");
    drew_trim_marks
}

#[allow(clippy::too_many_arguments)]
fn draw_sewing_marks(
    ops: &mut String,
    spec: &ImpositionSpec,
    side: &SheetSide,
    sheet_w: f64,
    cell_h: f64,
    avail_h: f64,
    margin_pt: f64,
    placed_h: f64,
    primary_fold_x: f64,
) {
    let (_, rows) = spec.format.grid_dims();
    let is_innermost = side.sheet_in_sig + 1 == side.sheets_in_sig;

    // Collect `(fold_x, seg_bot, seg_top)` spine segments to mark on this printed side.
    let mut segments: Vec<(f64, f64, f64)> = Vec::new();
    match spec.sewing_marks.mode {
        SewingMarksMode::None => return,
        SewingMarksMode::SpineOutside => {
            if !side.is_back && side.sheet_in_sig == 0 {
                let (b, t) =
                    placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin_pt, placed_h);
                segments.push((primary_fold_x, b, t));
            }
        }
        SewingMarksMode::SignatureCenter => {
            // Exact centerfold valley where the bookbinder pierces with an awl:
            // - Folio:  innermost sheet BACK, full height at x = W/2
            // - Quarto: innermost sheet FRONT, top row at x = W/2
            // - Octavo: innermost sheet FRONT, top row at primary spine fold (3W/4 LTR, W/4 RTL)
            match spec.format {
                ImpositionFormat::Folio => {
                    if side.is_back && is_innermost {
                        let (b, t) = placed_row_vertical_span(
                            spec, 0, rows, cell_h, avail_h, margin_pt, placed_h,
                        );
                        segments.push((primary_fold_x, b, t));
                    }
                }
                ImpositionFormat::Quarto | ImpositionFormat::Octavo => {
                    if !side.is_back && is_innermost {
                        let (b, t) = placed_row_vertical_span(
                            spec, 1, rows, cell_h, avail_h, margin_pt, placed_h,
                        );
                        segments.push((primary_fold_x, b, t));
                    }
                }
            }
        }
        SewingMarksMode::AllFolios => {
            // Draw on every sheet's spine fold (front side so marks stay consistent on each folio).
            if !side.is_back {
                let folds: &[f64] = match spec.format {
                    ImpositionFormat::Folio | ImpositionFormat::Quarto => &[sheet_w * 0.5],
                    ImpositionFormat::Octavo => &[sheet_w * 0.25, sheet_w * 0.75],
                };
                for r in 0..rows {
                    let (b, t) = placed_row_vertical_span(
                        spec, r, rows, cell_h, avail_h, margin_pt, placed_h,
                    );
                    for &fx in folds {
                        segments.push((fx, b, t));
                    }
                }
            }
        }
    }

    if segments.is_empty() {
        return;
    }

    let stations = spec.sewing_marks.stations.clamp(2, MAX_SEWING_STATIONS);
    let tape_pt = spec.sewing_marks.tape_width_mm * MM_TO_PT;
    let tick_half = 1.4 * MM_TO_PT;
    let subtle_tick_half = 1.15 * MM_TO_PT;
    let dot_r = 0.42 * MM_TO_PT;
    let micro_dot_r = 0.28 * MM_TO_PT;

    ops.push_str("[] 0 d 0.35 w\n");
    for (fx, seg_bot, seg_top) in segments {
        let seg_h = seg_top - seg_bot;
        if seg_h < 8.0 * MM_TO_PT {
            continue;
        }
        let end_inset = (spec.sewing_marks.margin_mm * MM_TO_PT).min(seg_h * 0.35);
        let span = (seg_h - 2.0 * end_inset).max(1.0);
        let step = span / (stations - 1) as f64;
        let half_tape = (tape_pt * 0.5).min(step * 0.40);

        let mut ys = Vec::with_capacity(stations * 2);
        for i in 0..stations {
            let cy = seg_bot + end_inset + step * i as f64;
            let is_kettle = i == 0 || i + 1 == stations;
            if !is_kettle && half_tape > 0.4 {
                ys.push(cy - half_tape);
                ys.push(cy + half_tape);
            } else {
                ys.push(cy);
            }
        }

        for y in ys {
            match spec.sewing_marks.style {
                SewingMarkStyle::Crosshair => {
                    let _ = writeln!(
                        ops,
                        "{:.3} {:.3} m {:.3} {:.3} l S {:.3} {:.3} {:.3} {:.3} re f",
                        fx - tick_half,
                        y,
                        fx + tick_half,
                        y,
                        fx - dot_r,
                        y - dot_r,
                        dot_r * 2.0,
                        dot_r * 2.0
                    );
                }
                SewingMarkStyle::Tick => {
                    let _ = writeln!(
                        ops,
                        "0.3 w {:.3} {:.3} m {:.3} {:.3} l S",
                        fx - subtle_tick_half,
                        y,
                        fx + subtle_tick_half,
                        y
                    );
                }
                SewingMarkStyle::MicroDot => {
                    let _ = writeln!(
                        ops,
                        "{:.3} {:.3} {:.3} {:.3} re f",
                        fx - micro_dot_r,
                        y - micro_dot_r,
                        micro_dot_r * 2.0,
                        micro_dot_r * 2.0
                    );
                }
            }
        }
    }
}

fn nullify_dangling_references(doc: &mut Document, existing: &HashSet<ObjectId>) {
    fn rewrite(obj: &mut Object, existing: &HashSet<ObjectId>, depth: usize) {
        if depth > 64 {
            return;
        }
        match obj {
            Object::Reference(id) if !existing.contains(id) => {
                *obj = Object::Null;
            }
            Object::Array(items) => {
                for item in items {
                    rewrite(item, existing, depth + 1);
                }
            }
            Object::Dictionary(dict) => {
                for (_, val) in dict.iter_mut() {
                    rewrite(val, existing, depth + 1);
                }
            }
            Object::Stream(st) => {
                for (_, val) in st.dict.iter_mut() {
                    rewrite(val, existing, depth + 1);
                }
            }
            _ => {}
        }
    }
    for obj in doc.objects.values_mut() {
        rewrite(obj, existing, 0);
    }
    for (_, val) in doc.trailer.iter_mut() {
        rewrite(val, existing, 0);
    }
}

fn resolve_int_obj(
    doc: &Document,
    obj: &Object,
    original_object_ids: &HashSet<ObjectId>,
) -> Option<i64> {
    match obj {
        Object::Integer(v) => Some(*v),
        Object::Reference(r) if original_object_ids.contains(r) => {
            doc.get_object(*r).ok().and_then(|o| o.as_i64().ok())
        }
        _ => None,
    }
}

fn resolve_name_obj<'a>(
    doc: &'a Document,
    obj: &'a Object,
    original_object_ids: &HashSet<ObjectId>,
) -> Option<&'a [u8]> {
    match obj {
        Object::Name(n) => Some(n.as_slice()),
        Object::Reference(r) if original_object_ids.contains(r) => {
            doc.get_object(*r).ok().and_then(|o| o.as_name().ok())
        }
        _ => None,
    }
}

struct FlattenedAnnot {
    ap_id: ObjectId,
    ctm: [f64; 6],
}

fn parse_pdf_matrix(doc: &Document, obj: Option<&Object>) -> [f64; 6] {
    let default = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let Some(obj) = obj else {
        return default;
    };
    let arr = match obj {
        Object::Array(a) => a,
        Object::Reference(r) => match doc.get_object(*r).and_then(Object::as_array) {
            Ok(a) => a,
            Err(_) => return default,
        },
        _ => return default,
    };
    if arr.len() != 6 {
        return default;
    }
    let mut out = default;
    for (i, item) in arr.iter().enumerate() {
        let resolved = match item {
            Object::Reference(r) => match doc.get_object(*r) {
                Ok(o) => o,
                Err(_) => return default,
            },
            other => other,
        };
        out[i] = match resolved {
            Object::Real(v) => f64::from(*v),
            Object::Integer(v) => *v as f64,
            _ => return default,
        };
        if !out[i].is_finite() {
            return default;
        }
    }
    out
}

fn collect_printable_annots(
    doc: &mut Document,
    page_id: ObjectId,
    page_num_1based: usize,
    page_resources: &Object,
    original_object_ids: &HashSet<ObjectId>,
    warnings: &mut Vec<String>,
) -> Vec<FlattenedAnnot> {
    let annots_obj = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Annots").ok())
        .cloned();
    let annot_items = match annots_obj {
        Some(Object::Array(items)) => items,
        Some(Object::Reference(r)) if original_object_ids.contains(&r) => {
            match doc.get_object(r).and_then(Object::as_array) {
                Ok(items) => items.clone(),
                Err(_) => return Vec::new(),
            }
        }
        _ => return Vec::new(),
    };

    let mut out = Vec::new();
    let mut missing_ap_count = 0usize;

    for item in annot_items {
        let annot_dict = match item {
            Object::Dictionary(d) => d,
            Object::Reference(r) if original_object_ids.contains(&r) => {
                match doc.get_dictionary(r) {
                    Ok(d) => d.clone(),
                    Err(_) => continue,
                }
            }
            _ => continue,
        };

        // Resolve direct or indirect annotation flags (/F), falling back to /Parent for split AcroForm widgets.
        let flags = annot_dict
            .get(b"F")
            .ok()
            .and_then(|o| resolve_int_obj(doc, o, original_object_ids))
            .or_else(|| {
                annot_dict
                    .get(b"Parent")
                    .ok()
                    .and_then(|o| o.as_reference().ok())
                    .filter(|r| original_object_ids.contains(r))
                    .and_then(|r| doc.get_dictionary(r).ok())
                    .and_then(|p| p.get(b"F").ok())
                    .and_then(|o| resolve_int_obj(doc, o, original_object_ids))
            })
            .unwrap_or(0);

        // ISO 32000-1 §12.5.3: bit 2 (2) = Hidden, bit 3 (4) = Print.
        if (flags & 4) == 0 || (flags & 2) != 0 {
            continue;
        }

        let subtype = annot_dict
            .get(b"Subtype")
            .ok()
            .and_then(|o| resolve_name_obj(doc, o, original_object_ids))
            .unwrap_or(b"");

        let rect = match annot_dict
            .get(b"Rect")
            .ok()
            .cloned()
            .and_then(|o| parse_pdf_rect(doc, o, "Annot Rect").ok())
        {
            Some(r) if (r[2] - r[0]) > 0.1 && (r[3] - r[1]) > 0.1 => r,
            _ => continue,
        };

        let ap_dict = match annot_dict.get(b"AP").ok() {
            Some(Object::Dictionary(d)) => Some(d.clone()),
            Some(Object::Reference(r)) if original_object_ids.contains(r) => {
                doc.get_dictionary(*r).ok().cloned()
            }
            _ => None,
        };

        let normal_ap = ap_dict.as_ref().and_then(|ap| ap.get(b"N").ok()).cloned();
        let mut intentionally_off = false;
        let resolve_state_map = |state_map: &Dictionary,
                                 off_flag: &mut bool|
         -> Option<(Option<ObjectId>, Option<Stream>)> {
            // ISO 32000-1 §12.5.5: default appearance state for stateful widgets without /AS is /Off.
            let state_key = annot_dict
                .get(b"AS")
                .ok()
                .and_then(|o| resolve_name_obj(doc, o, original_object_ids))
                .unwrap_or(b"Off");
            match state_map.get(state_key).ok() {
                Some(Object::Reference(sr))
                    if original_object_ids.contains(sr)
                        && matches!(doc.get_object(*sr), Ok(Object::Stream(_))) =>
                {
                    Some((Some(*sr), None))
                }
                Some(Object::Stream(st)) => Some((None, Some(st.clone()))),
                _ => {
                    if state_key == b"Off" {
                        *off_flag = true;
                    }
                    None
                }
            }
        };
        let resolved_ap = match normal_ap {
            Some(Object::Reference(r)) if original_object_ids.contains(&r) => {
                match doc.get_object(r) {
                    Ok(Object::Stream(_)) => Some((Some(r), None)),
                    Ok(Object::Dictionary(state_map)) => {
                        resolve_state_map(state_map, &mut intentionally_off)
                    }
                    _ => None,
                }
            }
            Some(Object::Stream(st)) => Some((None, Some(st))),
            Some(Object::Dictionary(state_map)) => {
                resolve_state_map(&state_map, &mut intentionally_off)
            }
            _ => None,
        };

        let Some((existing_id, inline_stream)) = resolved_ap else {
            if !intentionally_off
                && !matches!(subtype, b"Link" | b"Popup" | b"TrapNet" | b"PrinterMark")
            {
                missing_ap_count += 1;
            }
            continue;
        };

        let (ap_id, bbox, ap_matrix) = if let Some(id) = existing_id {
            let Ok(Object::Stream(st)) = doc.get_object(id) else {
                continue;
            };
            let Ok(bbox_obj) = st.dict.get(b"BBox").cloned() else {
                continue;
            };
            let Ok(bbox) = parse_pdf_rect(doc, bbox_obj, "Annot BBox") else {
                continue;
            };
            let mat = parse_pdf_matrix(doc, st.dict.get(b"Matrix").ok());
            let needs_form_header =
                st.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) != Some(b"Form");
            let missing_resources = st.dict.get(b"Resources").is_err();
            let final_id = if needs_form_header || missing_resources {
                let mut cloned = st.clone();
                if needs_form_header {
                    cloned.dict.set("Type", Object::Name(b"XObject".to_vec()));
                    cloned.dict.set("Subtype", Object::Name(b"Form".to_vec()));
                    cloned.dict.set("FormType", Object::Integer(1));
                }
                if missing_resources {
                    cloned.dict.set("Resources", page_resources.clone());
                }
                doc.add_object(Object::Stream(cloned))
            } else {
                id
            };
            (final_id, bbox, mat)
        } else if let Some(mut st) = inline_stream {
            let Ok(bbox_obj) = st.dict.get(b"BBox").cloned() else {
                continue;
            };
            let Ok(bbox) = parse_pdf_rect(doc, bbox_obj, "Annot BBox") else {
                continue;
            };
            let mat = parse_pdf_matrix(doc, st.dict.get(b"Matrix").ok());
            st.dict.set("Type", Object::Name(b"XObject".to_vec()));
            st.dict.set("Subtype", Object::Name(b"Form".to_vec()));
            st.dict.set("FormType", Object::Integer(1));
            if st.dict.get(b"Resources").is_err() {
                st.dict.set("Resources", page_resources.clone());
            }
            let id = doc.add_object(Object::Stream(st));
            (id, bbox, mat)
        } else {
            continue;
        };

        // ISO 32000-1 §12.5.5: transform appearance BBox by its /Matrix, then scale/translate into /Rect.
        let [a, b, c, d, e, f] = ap_matrix;
        let corners = [
            (bbox[0], bbox[1]),
            (bbox[2], bbox[1]),
            (bbox[0], bbox[3]),
            (bbox[2], bbox[3]),
        ];
        let mut tx0 = f64::INFINITY;
        let mut ty0 = f64::INFINITY;
        let mut tx1 = f64::NEG_INFINITY;
        let mut ty1 = f64::NEG_INFINITY;
        for (cx, cy) in corners {
            let tx = a * cx + c * cy + e;
            let ty = b * cx + d * cy + f;
            tx0 = tx0.min(tx);
            ty0 = ty0.min(ty);
            tx1 = tx1.max(tx);
            ty1 = ty1.max(ty);
        }
        let tw = tx1 - tx0;
        let th = ty1 - ty0;
        if tw < 1e-6 || th < 1e-6 || !tw.is_finite() || !th.is_finite() {
            continue;
        }
        let sx = (rect[2] - rect[0]) / tw;
        let sy = (rect[3] - rect[1]) / th;
        let dx = rect[0] - tx0 * sx;
        let dy = rect[1] - ty0 * sy;
        if !sx.is_finite() || !sy.is_finite() || !dx.is_finite() || !dy.is_finite() {
            continue;
        }
        out.push(FlattenedAnnot {
            ap_id,
            ctm: [sx, 0.0, 0.0, sy, dx, dy],
        });
    }

    if missing_ap_count > 0 {
        warnings.push(format!(
            "source PDF page {page_num_1based} has {missing_ap_count} printable annotation(s) without an appearance stream (/AP /N) that could not be flattened"
        ));
    }
    out
}

fn page_to_form_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    page_num_1based: usize,
    original_object_ids: &HashSet<ObjectId>,
    warnings: &mut Vec<String>,
) -> Result<FormPage, ImposeError> {
    let vis_box = resolve_visible_box(doc, page_id)?;
    let rotate = resolve_page_rotate(doc, page_id);
    let user_unit = resolve_page_user_unit(doc, page_id);
    let resources = resolve_inherited_obj(doc, page_id, b"Resources")
        .unwrap_or_else(|| Object::Dictionary(Dictionary::new()));
    let page_group = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Group").ok())
        .cloned();

    let x0 = vis_box[0];
    let y0 = vis_box[1];
    let x1 = vis_box[2];
    let y1 = vis_box[3];
    let bw = (x1 - x0).abs().max(1.0);
    let bh = (y1 - y0).abs().max(1.0);

    // Bake non-zero TrimBox/CropBox/MediaBox origin translation, inherited /Rotate (0/90/180/270° CW),
    // and /UserUnit directly into the Form XObject's /Matrix so it spans [0, 0, width_pt, height_pt].
    let (raw_w, raw_h, raw_matrix): (f64, f64, [f64; 6]) = match rotate {
        90 => (bh, bw, [0.0, -1.0, 1.0, 0.0, -y0, x1]),
        180 => (bw, bh, [-1.0, 0.0, 0.0, -1.0, x1, y1]),
        270 => (bh, bw, [0.0, 1.0, -1.0, 0.0, y1, -x0]),
        _ => (bw, bh, [1.0, 0.0, 0.0, 1.0, -x0, -y0]),
    };
    let width_pt = raw_w * user_unit;
    let height_pt = raw_h * user_unit;
    let matrix = [
        raw_matrix[0] * user_unit,
        raw_matrix[1] * user_unit,
        raw_matrix[2] * user_unit,
        raw_matrix[3] * user_unit,
        raw_matrix[4] * user_unit,
        raw_matrix[5] * user_unit,
    ];

    let contents_obj = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Contents").ok())
        .cloned();

    let resolved_contents = match contents_obj {
        Some(Object::Reference(id)) if original_object_ids.contains(&id) => {
            doc.get_object(id).ok().cloned()
        }
        Some(Object::Reference(_)) | Some(Object::Null) => None,
        other => other,
    };

    let mut form_stream = match resolved_contents {
        Some(Object::Stream(st)) => clone_passthrough_stream(st),
        Some(Object::Array(items)) => {
            let mut valid_streams: Vec<Stream> = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Object::Reference(r) if original_object_ids.contains(&r) => {
                        if let Ok(Object::Stream(st)) = doc.get_object(r) {
                            valid_streams.push(st.clone());
                        }
                    }
                    Object::Stream(st) => valid_streams.push(st),
                    _ => {}
                }
            }
            if valid_streams.is_empty() {
                Stream::new(Dictionary::new(), Vec::new())
            } else if valid_streams.len() == 1 {
                // Single-stream array fast path: reuse compressed bytes verbatim (zero decode cost).
                clone_passthrough_stream(valid_streams.pop().unwrap())
            } else {
                let mut merged = Vec::new();
                let mut page_budget = MAX_PAGE_CONTENT_DECOMPRESS_BYTES;
                let mut skipped_undecodable = 0usize;
                for st in &valid_streams {
                    match st.decompressed_content_with_limit(page_budget) {
                        Ok(bytes) => {
                            page_budget = page_budget.saturating_sub(bytes.len());
                            merged.extend_from_slice(&bytes);
                            merged.push(b'\n');
                        }
                        Err(lopdf::Error::Decompress(
                            lopdf::DecompressError::MemoryLimitExceeded { .. },
                        )) => {
                            return Err(ImposeError::InvalidStructure(format!(
                                "source PDF page {page_num_1based} content exceeds per-page decompressed size limit ({} MiB)",
                                MAX_PAGE_CONTENT_DECOMPRESS_BYTES / (1024 * 1024)
                            )));
                        }
                        Err(_) => {
                            skipped_undecodable += 1;
                        }
                    }
                }
                if skipped_undecodable > 0 {
                    warnings.push(format!(
                        "source PDF page {page_num_1based} contained {skipped_undecodable} undecodable content stream(s) that were skipped"
                    ));
                }
                let mut s = Stream::new(Dictionary::new(), merged);
                let _ = s.compress();
                s
            }
        }
        _ => Stream::new(Dictionary::new(), Vec::new()),
    };

    let bbox_arr = Object::Array(vec![
        Object::Real(x0 as f32),
        Object::Real(y0 as f32),
        Object::Real(x1 as f32),
        Object::Real(y1 as f32),
    ]);
    let is_identity = (matrix[0] - 1.0).abs() < 1e-6
        && matrix[1].abs() < 1e-6
        && matrix[2].abs() < 1e-6
        && (matrix[3] - 1.0).abs() < 1e-6
        && matrix[4].abs() < 1e-6
        && matrix[5].abs() < 1e-6;

    let printable_annots = collect_printable_annots(
        doc,
        page_id,
        page_num_1based,
        &resources,
        original_object_ids,
        warnings,
    );

    form_stream
        .dict
        .set("Type", Object::Name(b"XObject".to_vec()));
    form_stream
        .dict
        .set("Subtype", Object::Name(b"Form".to_vec()));
    form_stream.dict.set("FormType", Object::Integer(1));
    form_stream.dict.set("BBox", bbox_arr.clone());
    form_stream.dict.set("Resources", resources);
    form_stream
        .dict
        .set("Length", Object::Integer(form_stream.content.len() as i64));

    let xobj_id = if printable_annots.is_empty() {
        if !is_identity {
            form_stream.dict.set(
                "Matrix",
                Object::Array(matrix.into_iter().map(|v| Object::Real(v as f32)).collect()),
            );
        }
        if let Some(group) = page_group {
            form_stream.dict.set("Group", group);
        }
        doc.add_object(Object::Stream(form_stream))
    } else {
        // Isolate base page content in its own Form XObject and layer flattened printable
        // annotation appearances above it inside a wrapper Form XObject with the page matrix/clip.
        let base_id = doc.add_object(Object::Stream(form_stream));
        let mut xobjs = Dictionary::new();
        xobjs.set("QBase", Object::Reference(base_id));
        let mut ops = String::from("q /QBase Do Q\n");
        for (idx, ann) in printable_annots.iter().enumerate() {
            let name = format!("QAnn{idx}");
            xobjs.set(name.as_bytes(), Object::Reference(ann.ap_id));
            let [a, b, c, d, e, f] = ann.ctm;
            let _ = writeln!(
                ops,
                "q {a:.6} {b:.6} {c:.6} {d:.6} {e:.4} {f:.4} cm /{name} Do Q"
            );
        }
        let mut wrapper_res = Dictionary::new();
        wrapper_res.set("XObject", Object::Dictionary(xobjs));
        let mut wrapper = Stream::new(Dictionary::new(), ops.into_bytes());
        let _ = wrapper.compress();
        wrapper.dict.set("Type", Object::Name(b"XObject".to_vec()));
        wrapper.dict.set("Subtype", Object::Name(b"Form".to_vec()));
        wrapper.dict.set("FormType", Object::Integer(1));
        wrapper.dict.set("BBox", bbox_arr);
        if !is_identity {
            wrapper.dict.set(
                "Matrix",
                Object::Array(matrix.into_iter().map(|v| Object::Real(v as f32)).collect()),
            );
        }
        if let Some(group) = page_group {
            wrapper.dict.set("Group", group);
        }
        wrapper
            .dict
            .set("Resources", Object::Dictionary(wrapper_res));
        wrapper
            .dict
            .set("Length", Object::Integer(wrapper.content.len() as i64));
        doc.add_object(Object::Stream(wrapper))
    };

    Ok(FormPage {
        xobj_id,
        width_pt,
        height_pt,
    })
}

fn clone_passthrough_stream(st: Stream) -> Stream {
    let mut dict = Dictionary::new();
    if let Ok(f) = st.dict.get(b"Filter") {
        dict.set("Filter", f.clone());
    }
    if let Ok(dp) = st.dict.get(b"DecodeParms") {
        dict.set("DecodeParms", dp.clone());
    }
    Stream::new(dict, st.content)
}

fn resolve_inherited_obj(doc: &Document, mut id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut visited = HashSet::new();
    while visited.insert(id) && visited.len() <= 256 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(val) = dict.get(key) {
            return Some(val.clone());
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn parse_pdf_rect(doc: &Document, obj: Object, name: &str) -> Result<[f64; 4], ImposeError> {
    let arr = match obj {
        Object::Array(a) => a,
        Object::Reference(r) => doc.get_object(r).and_then(Object::as_array)?.clone(),
        _ => {
            return Err(ImposeError::InvalidStructure(format!(
                "invalid {name} object"
            )));
        }
    };
    if arr.len() != 4 {
        return Err(ImposeError::InvalidStructure(format!(
            "{name} must have 4 elements"
        )));
    }
    let mut out = [0.0; 4];
    for (i, item) in arr.iter().enumerate() {
        let resolved = match item {
            Object::Reference(r) => doc.get_object(*r)?,
            other => other,
        };
        out[i] = match resolved {
            Object::Real(v) => f64::from(*v),
            Object::Integer(v) => *v as f64,
            _ => {
                return Err(ImposeError::InvalidStructure(format!(
                    "non-numeric {name} value"
                )));
            }
        };
    }
    let x0 = out[0].min(out[2]);
    let y0 = out[1].min(out[3]);
    let x1 = out[0].max(out[2]);
    let y1 = out[1].max(out[3]);
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return Err(ImposeError::InvalidStructure(format!(
            "non-finite {name} coordinates"
        )));
    }
    Ok([x0, y0, x1, y1])
}

fn intersect_rects(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let ix0 = a[0].max(b[0]);
    let iy0 = a[1].max(b[1]);
    let ix1 = a[2].min(b[2]);
    let iy1 = a[3].min(b[3]);
    (ix1 - ix0 > 0.5 && iy1 - iy0 > 0.5).then_some([ix0, iy0, ix1, iy1])
}

/// Resolves the page's visible finished-trim rectangle: prefers page `/TrimBox` (clipped inside
/// inherited `/CropBox` ∩ `/MediaBox`) so print-ready PDFs with bleed impose at true trim size,
/// falling back to `/CropBox` ∩ `/MediaBox` and finally `/MediaBox`.
fn resolve_visible_box(doc: &Document, page_id: ObjectId) -> Result<[f64; 4], ImposeError> {
    let media_obj = resolve_inherited_obj(doc, page_id, b"MediaBox")
        .ok_or_else(|| ImposeError::InvalidStructure("page missing MediaBox".into()))?;
    let mut visible = parse_pdf_rect(doc, media_obj, "MediaBox")?;
    if let Some(crop_obj) = resolve_inherited_obj(doc, page_id, b"CropBox")
        && let Ok(crop) = parse_pdf_rect(doc, crop_obj, "CropBox")
        && let Some(inter) = intersect_rects(visible, crop)
    {
        visible = inter;
    }
    if let Ok(page_dict) = doc.get_dictionary(page_id)
        && let Ok(trim_obj) = page_dict.get(b"TrimBox")
        && let Ok(trim) = parse_pdf_rect(doc, trim_obj.clone(), "TrimBox")
        && let Some(inter) = intersect_rects(visible, trim)
    {
        visible = inter;
    }
    Ok(visible)
}

/// Resolves the page's optional `/UserUnit` scale factor (ISO 32000-1 Table 30; default `1.0`).
fn resolve_page_user_unit(doc: &Document, page_id: ObjectId) -> f64 {
    let Ok(dict) = doc.get_dictionary(page_id) else {
        return 1.0;
    };
    let Ok(obj) = dict.get(b"UserUnit") else {
        return 1.0;
    };
    let resolved = match obj {
        Object::Reference(r) => match doc.get_object(*r) {
            Ok(o) => o,
            Err(_) => return 1.0,
        },
        other => other,
    };
    let val = match resolved {
        Object::Real(v) => f64::from(*v),
        Object::Integer(v) => *v as f64,
        _ => return 1.0,
    };
    if val.is_finite() && (0.001..=75_000.0).contains(&val) {
        val
    } else {
        1.0
    }
}

/// Resolves inherited `/Rotate` normalized to `0`, `90`, `180`, or `270` degrees clockwise.
fn resolve_page_rotate(doc: &Document, page_id: ObjectId) -> i64 {
    let Some(obj) = resolve_inherited_obj(doc, page_id, b"Rotate") else {
        return 0;
    };
    let resolved = match obj {
        Object::Reference(r) => match doc.get_object(r) {
            Ok(o) => o,
            Err(_) => return 0,
        },
        ref other => other,
    };
    let deg = match resolved {
        Object::Integer(v) => *v,
        Object::Real(v) => v.round() as i64,
        _ => return 0,
    };
    let norm = deg.rem_euclid(360);
    match norm {
        90 | 180 | 270 => norm,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_balancing_avoids_one_sheet_stubs() {
        let p = plan_signatures(50, 4, true);
        assert_eq!(p.total_sheets, 13);
        assert_eq!(p.padded_pages, 52);
        assert_eq!(p.blank_pages, 2);
        assert_eq!(p.pages_per_sheet, 4);
        assert_eq!(p.sheets_per_sig, vec![4, 3, 3, 3]);
    }

    #[test]
    fn uniform_signatures_pads_final_gathering_to_exact_sheet_count() {
        let spec = ImpositionSpec {
            sheets_per_signature: 4,
            uniform_signatures: true,
            ..Default::default()
        };
        let p = plan_signatures_for_spec(476, &spec);
        assert_eq!(p.total_sheets, 120);
        assert_eq!(p.padded_pages, 480);
        assert_eq!(p.blank_pages, 4);
        assert_eq!(p.sheets_per_sig, vec![4; 30]);
    }

    #[test]
    fn folio_sheet_order_for_8_page_signature() {
        let plan = plan_signatures(8, 2, true);
        let sides = build_folio_sides(&plan);
        assert_eq!(sides.len(), 4);
        // Outer sheet: front [8 | 1], back [2 | 7] (0-indexed: [7 | 0], [1 | 6])
        assert_eq!(
            (sides[0].left_page, sides[0].right_page),
            (Some(7), Some(0))
        );
        assert_eq!(
            (sides[1].left_page, sides[1].right_page),
            (Some(1), Some(6))
        );
        // Inner sheet: front [6 | 3], back [4 | 5] (0-indexed: [5 | 2], [3 | 4])
        assert_eq!(
            (sides[2].left_page, sides[2].right_page),
            (Some(5), Some(2))
        );
        assert_eq!(
            (sides[3].left_page, sides[3].right_page),
            (Some(3), Some(4))
        );
    }
}

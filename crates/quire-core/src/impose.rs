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
/// Upper bound on `ImpositionPreviewQuery::logical_pages` to prevent unbounded preview allocations.
pub const MAX_PREVIEW_LOGICAL_PAGES: usize = 100_000;
/// Minimum clearance between placed pages and the physical sheet edge required to draw corner trim marks.
pub const TRIM_MIN_MARGIN_MM: f64 = 2.5;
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

fn effective_page_size_pt(doc: &Document, page_id: ObjectId) -> Result<(f64, f64), ImposeError> {
    let vis_box = resolve_visible_box(doc, page_id)?;
    let rot = resolve_page_rotate(doc, page_id);
    let user_unit = resolve_page_user_unit(doc, page_id);
    let raw_w_pt = (vis_box[2] - vis_box[0]).abs().max(1.0) * user_unit;
    let raw_h_pt = (vis_box[3] - vis_box[1]).abs().max(1.0) * user_unit;
    if rot == 90 || rot == 270 {
        Ok((raw_h_pt, raw_w_pt))
    } else {
        Ok((raw_w_pt, raw_h_pt))
    }
}

/// Picks the modal (most frequent) page size in points across a sequence of `(w_pt, h_pt)` pairs
/// (1 pt tolerance), breaking ties by larger page area and then earlier occurrence.
fn dominant_page_size_pt(dims: impl IntoIterator<Item = (f64, f64)>) -> Option<(f64, f64)> {
    let mut counts: BTreeMap<(i64, i64), (usize, usize, f64, f64)> = BTreeMap::new();
    for (order_idx, (w_pt, h_pt)) in dims.into_iter().enumerate() {
        let key = (w_pt.round() as i64, h_pt.round() as i64);
        counts
            .entry(key)
            .and_modify(|entry| entry.0 += 1)
            .or_insert((1, order_idx, w_pt, h_pt));
    }
    counts
        .into_values()
        .max_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| (a.2 * a.3).total_cmp(&(b.2 * b.3)))
                .then_with(|| b.1.cmp(&a.1))
        })
        .map(|(_, _, w_pt, h_pt)| (w_pt, h_pt))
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
    let mut all_dims_pt: Vec<(f64, f64)> = Vec::with_capacity(page_count);
    let mut mixed_page_sizes = false;
    let mut min_w = f64::INFINITY;
    let mut max_w = 0.0f64;
    let mut min_h = f64::INFINITY;
    let mut max_h = 0.0f64;
    let mut pages_with_missing_contents = 0usize;

    for page_id in page_map.into_values() {
        let (eff_w_pt, eff_h_pt) = effective_page_size_pt(&doc, page_id)?;
        all_dims_pt.push((eff_w_pt, eff_h_pt));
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

    let (page_width_mm, page_height_mm) = dominant_page_size_pt(all_dims_pt)
        .map(|(w_pt, h_pt)| (w_pt / MM_TO_PT, h_pt / MM_TO_PT))
        .or(first_dims_mm)
        .unwrap_or((148.0, 210.0));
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

/// Which half of a signature's pages on sheet `s` a fold cell draws from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetHalf {
    /// First half of the signature's pages on sheet `s`: `half_pages * s + offset`.
    Front,
    /// Second half of the signature's pages on sheet `s`: `sig_pages - half_pages - half_pages * s + offset`.
    Back,
}

/// Declarative template for one cell on a left-bound (`ltr`) printed sheet side.
/// Right-bound (`rtl`) imposition mirrors `col -> cols - 1 - col` automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldCellTemplate {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub half: SheetHalf,
    pub offset: usize,
}

impl FoldCellTemplate {
    /// Returns the 0-based page index inside a signature of `sig_pages` pages for sheet `s`.
    pub const fn sig_page(self, sig_pages: usize, pages_per_sheet: usize, s: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => half * s + self.offset,
            SheetHalf::Back => sig_pages - half - half * s + self.offset,
        }
    }

    /// Returns the nested leaf depth within a single folded sheet (`0` = outermost leaf).
    pub const fn leaf_depth(self, pages_per_sheet: usize) -> usize {
        let half = pages_per_sheet / 2;
        match self.half {
            SheetHalf::Front => self.offset / 2,
            SheetHalf::Back => (half - 1 - self.offset) / 2,
        }
    }
}

/// Single declarative geometry table for a sewn-signature fold format.
/// Drives page ordering, fold/trim/collation/sewing marks, diagnostics descriptions, and Studio preview.
#[derive(Debug, Clone, Copy)]
pub struct FoldLayout {
    pub format: ImpositionFormat,
    pub cols: usize,
    pub rows: usize,
    pub pages_per_sheet: usize,
    /// Paper layers wrapped by the spine fold (doubles for every fold made before the spine fold).
    pub spine_fold_layers: usize,
    pub cell_desc_short: &'static str,
    pub cell_desc_long: &'static str,
    /// Vertical fold axes as fractions of `sheet_width_mm`.
    pub vertical_fold_fracs: &'static [f64],
    /// Vertical spine fold axes (subset of `vertical_fold_fracs` where sheets are sewn/trimmed along spines).
    pub spine_fold_fracs: &'static [f64],
    /// Horizontal fold axes as fractions of `sheet_height_mm`.
    pub horizontal_fold_fracs: &'static [f64],
    /// Primary outer spine fold X fraction for left-bound (`ltr`) signatures.
    pub primary_spine_frac_ltr: f64,
    /// Primary outer spine fold X fraction for right-bound (`rtl`) signatures.
    pub primary_spine_frac_rtl: f64,
    /// Whether the innermost signature centerfold valley appears on the BACK side (`true` for Folio, `false` for Quarto/Octavo).
    pub centerfold_is_back: bool,
    /// Grid row holding the signature centerfold valley for `SewingMarksMode::SignatureCenter`.
    pub centerfold_row: usize,
    pub front_cells_ltr: &'static [FoldCellTemplate],
    pub back_cells_ltr: &'static [FoldCellTemplate],
}

const FOLIO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
];

const FOLIO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 0,
    },
];

const QUARTO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 3,
    },
];

const QUARTO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
];

const OCTAVO_FRONT_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 3,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 4,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 7,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 4,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 7,
    },
];

const OCTAVO_BACK_LTR: &[FoldCellTemplate] = &[
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 6,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 5,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 6,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 5,
    },
];

const SEXTODECIMO_FRONT_LTR: &[FoldCellTemplate] = &[
    // Row 0 (bottom, upright): (col 0..3) = pages 8, 25, 32, 1
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 7,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 8,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 15,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 0,
    },
    // Row 1 (head-to-head upside down): (col 0..3) = pages 9, 24, 17, 16 (centerfold 16|17 at x=0.75)
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 8,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 7,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 0,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 15,
    },
    // Row 2 (upright): (col 0..3) = pages 12, 21, 20, 13
    FoldCellTemplate {
        col: 0,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 11,
    },
    FoldCellTemplate {
        col: 1,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 4,
    },
    FoldCellTemplate {
        col: 2,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 3,
    },
    FoldCellTemplate {
        col: 3,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 12,
    },
    // Row 3 (head-to-head upside down): (col 0..3) = pages 5, 28, 29, 4
    FoldCellTemplate {
        col: 0,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 4,
    },
    FoldCellTemplate {
        col: 1,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 11,
    },
    FoldCellTemplate {
        col: 2,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 12,
    },
    FoldCellTemplate {
        col: 3,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 3,
    },
];

const SEXTODECIMO_BACK_LTR: &[FoldCellTemplate] = &[
    // Row 0 (bottom, upright): (col 0..3) = pages 2, 31, 26, 7
    FoldCellTemplate {
        col: 0,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 1,
    },
    FoldCellTemplate {
        col: 1,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 14,
    },
    FoldCellTemplate {
        col: 2,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 9,
    },
    FoldCellTemplate {
        col: 3,
        row: 0,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 6,
    },
    // Row 1 (head-to-head upside down): (col 0..3) = pages 15, 18, 23, 10
    FoldCellTemplate {
        col: 0,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 14,
    },
    FoldCellTemplate {
        col: 1,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 1,
    },
    FoldCellTemplate {
        col: 2,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 6,
    },
    FoldCellTemplate {
        col: 3,
        row: 1,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 9,
    },
    // Row 2 (upright): (col 0..3) = pages 14, 19, 22, 11
    FoldCellTemplate {
        col: 0,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 13,
    },
    FoldCellTemplate {
        col: 1,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 2,
    },
    FoldCellTemplate {
        col: 2,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Back,
        offset: 5,
    },
    FoldCellTemplate {
        col: 3,
        row: 2,
        rotate_180: false,
        half: SheetHalf::Front,
        offset: 10,
    },
    // Row 3 (head-to-head upside down): (col 0..3) = pages 3, 30, 27, 6
    FoldCellTemplate {
        col: 0,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 2,
    },
    FoldCellTemplate {
        col: 1,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 13,
    },
    FoldCellTemplate {
        col: 2,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Back,
        offset: 10,
    },
    FoldCellTemplate {
        col: 3,
        row: 3,
        rotate_180: true,
        half: SheetHalf::Front,
        offset: 5,
    },
];

static FOLIO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Folio,
    cols: 2,
    rows: 1,
    pages_per_sheet: 4,
    spine_fold_layers: 1,
    cell_desc_short: "half of sheet",
    cell_desc_long: "half of the configured imposition sheet",
    vertical_fold_fracs: &[0.5],
    spine_fold_fracs: &[0.5],
    horizontal_fold_fracs: &[],
    primary_spine_frac_ltr: 0.5,
    primary_spine_frac_rtl: 0.5,
    centerfold_is_back: true,
    centerfold_row: 0,
    front_cells_ltr: FOLIO_FRONT_LTR,
    back_cells_ltr: FOLIO_BACK_LTR,
};

static QUARTO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Quarto,
    cols: 2,
    rows: 2,
    pages_per_sheet: 8,
    spine_fold_layers: 2,
    cell_desc_short: "quarter of sheet (Quarto 2×2)",
    cell_desc_long: "a quarter of the configured Quarto sheet (2×2)",
    vertical_fold_fracs: &[0.5],
    spine_fold_fracs: &[0.5],
    horizontal_fold_fracs: &[0.5],
    primary_spine_frac_ltr: 0.5,
    primary_spine_frac_rtl: 0.5,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: QUARTO_FRONT_LTR,
    back_cells_ltr: QUARTO_BACK_LTR,
};

static OCTAVO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Octavo,
    cols: 4,
    rows: 2,
    pages_per_sheet: 16,
    spine_fold_layers: 4,
    cell_desc_short: "eighth of sheet (Octavo 4×2)",
    cell_desc_long: "an eighth of the configured Octavo sheet (4×2)",
    vertical_fold_fracs: &[0.25, 0.5, 0.75],
    spine_fold_fracs: &[0.25, 0.75],
    horizontal_fold_fracs: &[0.5],
    primary_spine_frac_ltr: 0.75,
    primary_spine_frac_rtl: 0.25,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: OCTAVO_FRONT_LTR,
    back_cells_ltr: OCTAVO_BACK_LTR,
};

static SEXTODECIMO_LAYOUT: FoldLayout = FoldLayout {
    format: ImpositionFormat::Sextodecimo,
    cols: 4,
    rows: 4,
    pages_per_sheet: 32,
    spine_fold_layers: 8,
    cell_desc_short: "sixteenth of sheet (Sextodecimo 4×4)",
    cell_desc_long: "a sixteenth of the configured Sextodecimo sheet (4×4)",
    vertical_fold_fracs: &[0.25, 0.5, 0.75],
    spine_fold_fracs: &[0.25, 0.75],
    horizontal_fold_fracs: &[0.25, 0.5, 0.75],
    primary_spine_frac_ltr: 0.75,
    primary_spine_frac_rtl: 0.25,
    centerfold_is_back: false,
    centerfold_row: 1,
    front_cells_ltr: SEXTODECIMO_FRONT_LTR,
    back_cells_ltr: SEXTODECIMO_BACK_LTR,
};

impl FoldLayout {
    pub const fn primary_spine_frac(&self, dir: PageDirection) -> f64 {
        match dir {
            PageDirection::Ltr => self.primary_spine_frac_ltr,
            PageDirection::Rtl => self.primary_spine_frac_rtl,
        }
    }

    pub const fn side_templates(&self, is_back: bool) -> &'static [FoldCellTemplate] {
        if is_back {
            self.back_cells_ltr
        } else {
            self.front_cells_ltr
        }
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
    /// 16-up (4 right-angle folds, 32 pages per sheet, 4×4 grid).
    Sextodecimo,
}

impl ImpositionFormat {
    /// Returns the single declarative geometry table for this fold format.
    pub const fn layout(self) -> &'static FoldLayout {
        match self {
            Self::Folio => &FOLIO_LAYOUT,
            Self::Quarto => &QUARTO_LAYOUT,
            Self::Octavo => &OCTAVO_LAYOUT,
            Self::Sextodecimo => &SEXTODECIMO_LAYOUT,
        }
    }

    pub const fn pages_per_sheet(self) -> usize {
        self.layout().pages_per_sheet
    }

    /// Returns `(cols, rows)` of cells on each printed side of the physical sheet.
    pub const fn grid_dims(self) -> (usize, usize) {
        let l = self.layout();
        (l.cols, l.rows)
    }

    /// Paper layers wrapped by the spine fold.
    pub const fn spine_fold_layers(self) -> usize {
        self.layout().spine_fold_layers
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
    /// Folding format: Folio (2-up, 4 pp/sheet), Quarto (4-up, 8 pp/sheet), Octavo (8-up, 16 pp/sheet), or Sextodecimo (16-up, 32 pp/sheet).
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
    /// Total inward creep compensation (mm) from outermost bifolium (0) to innermost bifolium (`creep_mm`).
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
        let span = end.saturating_sub(start).saturating_add(1);
        if out.len().saturating_add(span) > MAX_PAGE_RANGE_PAGES {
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

/// One grid cell on an imposed sheet side (driven by `FoldLayout`).
///
/// `col` runs left-to-right (`0..cols`), `row` runs bottom-to-top (`0` = bottom row).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetCell {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    pub leaf_depth: usize,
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

/// Builds the ordered `(row, col)` cells for one printed side of sheet `s` in a `k`-sheet signature.
fn build_side_cells_from_layout(
    layout: &FoldLayout,
    page_direction: PageDirection,
    sig_pages: usize,
    sheet_in_sig: usize,
    is_back: bool,
    mut map_page: impl FnMut(usize) -> Option<usize>,
) -> Vec<SheetCell> {
    let templates = layout.side_templates(is_back);
    let mut cells: Vec<SheetCell> = templates
        .iter()
        .map(|t| {
            let col = match page_direction {
                PageDirection::Ltr => t.col,
                PageDirection::Rtl => layout.cols - 1 - t.col,
            };
            let local = t.sig_page(sig_pages, layout.pages_per_sheet, sheet_in_sig);
            SheetCell {
                col,
                row: t.row,
                rotate_180: t.rotate_180,
                leaf_depth: t.leaf_depth(layout.pages_per_sheet),
                page: map_page(local),
            }
        })
        .collect();
    cells.sort_by_key(|c| (c.row, c.col));
    cells
}

/// Generates the full interleaved sequence of `SheetSide`s (Front, Back, Front, Back, …)
/// for any `ImpositionFormat` in either left-bound (`ltr`) or right-bound (`rtl`) order,
/// driven directly by `ImpositionFormat::layout()`.
pub fn build_sheet_sides(
    plan: &SignaturePlan,
    format: ImpositionFormat,
    page_direction: PageDirection,
) -> Vec<SheetSide> {
    let layout = format.layout();
    let pps = layout.pages_per_sheet;
    let mut sides = Vec::with_capacity(plan.total_sheets * 2);
    let mut page_offset = 0usize;
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;

    for (sig_index, &k) in plan.sheets_per_sig.iter().enumerate() {
        let sig_pages = k * pps;
        for s in 0..k {
            for is_back in [false, true] {
                let cells = build_side_cells_from_layout(
                    layout,
                    page_direction,
                    sig_pages,
                    s,
                    is_back,
                    |local| {
                        let global = page_offset + local;
                        (global >= content_start && global < content_end)
                            .then(|| global - content_start)
                    },
                );
                sides.push(SheetSide {
                    sig_index,
                    sheet_in_sig: s,
                    sheets_in_sig: k,
                    is_back,
                    cols: layout.cols,
                    rows: layout.rows,
                    cells,
                });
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
    dominant_page_size_pt: Option<(f64, f64)>,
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
    let dominant_page_size_pt = dominant_page_size_pt(
        all_source_page_ids
            .iter()
            .filter_map(|&pid| effective_page_size_pt(&doc, pid).ok()),
    );
    let tail = &source_pdf[source_pdf.len().saturating_sub(2048)..];
    let missing_eof = !tail.windows(5).any(|w| w == b"%%EOF");

    Ok(LoadedPdf {
        doc,
        all_source_page_ids,
        dominant_page_size_pt,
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
    let total_creep_pt = spec.creep_mm * MM_TO_PT;

    let mut reported_scale: Option<f64> = None;
    let mut min_scale = f64::INFINITY;
    let mut scaled_src_dims: Option<(f64, f64)> = None;
    let mut any_trim_marks_drawn = false;

    // 2. Create fresh root /Pages tree and attach new output sheet sides.
    let pages_root_id = doc.new_object_id();
    let mut new_page_ids: Vec<ObjectId> = Vec::with_capacity(sides.len());

    let back_rotate_180 = spec.back_needs_180_rotation();

    // Marks on every sheet (including blank sides, page_range subsets, and single-signature
    // exports) follow the document's modal page size computed once on `LoadedPdf`, matching
    // `inspect_pdf` and the Studio preview without rescanning pages per signature.
    let (ref_placed_w, ref_placed_h) =
        loaded
            .dominant_page_size_pt
            .map_or((avail_w, avail_h), |(w_pt, h_pt)| {
                let (fw, fh) = spec.placed_source_dims(w_pt, h_pt);
                let scale = compute_placement_scale(fw, fh, avail_w, avail_h, spec.scaling_mode);
                (fw * scale, fh * scale)
            });

    for side in &sides {
        let mut xobjects = Dictionary::new();
        let mut ops = String::with_capacity(512);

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

            let clip_x = cell.col as f64 * cell_w;
            let clip_y = cell.row as f64 * cell_h;
            let creep_pt = cell_creep(
                total_creep_pt,
                side.sheet_in_sig,
                cell.leaf_depth,
                max_sheets_in_sig,
                spec.format,
            );

            let (px0, py0) = cell_origin(
                spec, cell.col, cell.row, rows, cell_w, cell_h, avail_w, avail_h, margin_pt, w, h,
                creep_pt,
            );

            let [a, b, c, d, tx, ty] =
                placement_matrix(turns, f.width_pt, f.height_pt, scale, cell.rotate_180, w, h);
            if b == 0.0 && c == 0.0 {
                let _ = writeln!(
                    ops,
                    "q {:.4} {:.4} {:.4} {:.4} re W n {:.6} 0 0 {:.6} {:.4} {:.4} cm /{xobj_name} Do Q",
                    clip_x,
                    clip_y,
                    cell_w,
                    cell_h,
                    a,
                    d,
                    px0 + tx,
                    py0 + ty
                );
            } else {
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
            }
        }

        // Vector print marks (fold ticks, trim corner ticks, spine bounds, stepped collation, sewing stations).
        // Use reference placed dimensions (`ref_placed_w/h`) so mixed-page-size PDFs keep consistent marks.
        if draw_print_marks(
            &mut ops,
            spec,
            side,
            num_sigs,
            ref_placed_w / MM_TO_PT,
            ref_placed_h / MM_TO_PT,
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
        let cell_desc = spec.format.layout().cell_desc_short;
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
    let clean = |v: f64| if v == 0.0 { 0.0 } else { v };
    if rotate_180 {
        [
            clean(-scaled[0]),
            clean(-scaled[1]),
            clean(-scaled[2]),
            clean(-scaled[3]),
            clean(placed_w - scaled[4]),
            clean(placed_h - scaled[5]),
        ]
    } else {
        scaled.map(clean)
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
    sheet_w * spec.format.layout().primary_spine_frac(spec.page_direction)
}

/// Computes the horizontal creep shift (in the same unit as `total_creep`) for a cell at
/// `(sheet_in_sig, leaf_depth)` inside a signature whose largest gathering has `max_sheets_in_sig`
/// sheets of `format`. Each nested bifolium inside Quarto, Octavo, and Sextodecimo sheets shifts
/// individually by its true nesting depth from outside (`0`) to centerfold (`total_bifolia - 1`).
fn cell_creep(
    total_creep: f64,
    sheet_in_sig: usize,
    leaf_depth: usize,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let layers = format.spine_fold_layers();
    let total_bifolia = max_sheets_in_sig.max(1) * layers;
    if total_bifolia <= 1 || total_creep == 0.0 {
        return 0.0;
    }
    let bifolium_idx = sheet_in_sig * layers + leaf_depth;
    total_creep * bifolium_idx as f64 / (total_bifolia - 1) as f64
}

/// Computes the unclamped bottom-left `(px0, py0)` placement origin for one cell.
/// Unit-agnostic (points or millimetres as long as every length shares the same unit) and shared
/// identically by PDF page placement and `compute_sheet_geometry` so preview and PDF cannot drift.
#[allow(clippy::too_many_arguments)]
fn cell_origin(
    spec: &ImpositionSpec,
    col: usize,
    row: usize,
    rows: usize,
    cell_w: f64,
    cell_h: f64,
    avail_w: f64,
    avail_h: f64,
    margin: f64,
    placed_w: f64,
    placed_h: f64,
    creep: f64,
) -> (f64, f64) {
    let pair = col / 2;
    let pair_fold_x = (2 * pair + 1) as f64 * cell_w;
    let is_left_of_spine = col.is_multiple_of(2);
    let safe_x0 = if is_left_of_spine {
        pair_fold_x - avail_w
    } else {
        pair_fold_x
    };
    let px0 = match spec.page_positioning {
        PagePositioning::SpineAligned => {
            if is_left_of_spine {
                pair_fold_x - placed_w + creep
            } else {
                pair_fold_x - creep
            }
        }
        PagePositioning::Centered => {
            let base = safe_x0 + (avail_w - placed_w) * 0.5;
            if is_left_of_spine {
                base + creep
            } else {
                base - creep
            }
        }
    };
    let py0 = if rows == 1 {
        margin + (avail_h - placed_h) * 0.5
    } else if spec.page_positioning == PagePositioning::Centered {
        // Mirror across every head fold (even rows upright, odd rows upside-down) so all 2 or 4
        // rows register head-to-head and foot-to-foot with zero vertical offset when folded.
        let safe_y0 = if row.is_multiple_of(2) {
            row as f64 * cell_h + margin
        } else {
            row as f64 * cell_h
        };
        safe_y0 + (avail_h - placed_h) * 0.5
    } else {
        let pair_mid_y = (2 * (row / 2) + 1) as f64 * cell_h;
        if row.is_multiple_of(2) {
            pair_mid_y - placed_h
        } else {
            pair_mid_y
        }
    };
    (px0, py0)
}

/// Computes the sheet-clamped vertical `[bot_y, top_y]` bounds of a placed page in `row` for print marks.
/// Works identically in points or millimetres as long as `cell_h`, `avail_h`, `margin`, and `placed_h`
/// share the same unit.
fn placed_row_vertical_span(
    spec: &ImpositionSpec,
    row: usize,
    rows: usize,
    cell_h: f64,
    avail_h: f64,
    margin: f64,
    placed_h: f64,
) -> (f64, f64) {
    let sheet_h = cell_h * rows as f64;
    let (_, raw_bot) = cell_origin(
        spec, 0, row, rows, 0.0, cell_h, 0.0, avail_h, margin, 0.0, placed_h, 0.0,
    );
    let bot = raw_bot.max(0.0);
    let top = (raw_bot + placed_h).min(sheet_h);
    (bot, top)
}

/// Vector stroke segment in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkLine {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    /// Stroke width in PDF points.
    pub width_pt: f64,
    /// Whether the PDF applies `mark_line_style` dashing to this stroke.
    pub styled: bool,
}

/// Filled rectangle in sheet millimetres (PDF origin bottom-left, +Y up).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Complete vector print-mark geometry for one sheet side, shared identically by the PDF imposer
/// and the Studio sheet preview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SheetMarksGeometry {
    pub fold: Vec<MarkLine>,
    pub trim: Vec<MarkLine>,
    pub spine_bounds: Vec<MarkLine>,
    pub collation: Vec<MarkBox>,
    pub sewing_lines: Vec<MarkLine>,
    pub sewing_dots: Vec<MarkBox>,
}

/// One placed cell on an imposed sheet side in millimetres (PDF bottom-left origin).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacedCellGeometry {
    pub col: usize,
    pub row: usize,
    pub rotate_180: bool,
    /// `source_rotation` turn of this page (`-1` = 90° CCW, `0` = upright, `1` = 90° CW).
    pub quarter_turn: i8,
    /// 1-based page number within the signature.
    pub label: usize,
    /// Placed page rectangle, already clipped to its cell.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Full sheet-side geometry returned to the Studio preview (exact mirror of what `impose_pdf` draws).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SheetGeometry {
    pub sheet_w: f64,
    pub sheet_h: f64,
    pub cols: usize,
    pub rows: usize,
    pub margin: f64,
    pub cells: Vec<PlacedCellGeometry>,
    /// Whole side is turned 180° in the PDF (`back_needs_180_rotation`).
    pub rotate_180: bool,
    pub off_x: f64,
    pub off_y: f64,
    pub vertical_folds: Vec<f64>,
    pub horizontal_folds: Vec<f64>,
    pub marks: SheetMarksGeometry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedTokenKind {
    Front,
    Back,
    Gap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedToken {
    pub kind: FeedTokenKind,
    pub n: isize,
}

/// Suggested 90° turn for an imported PDF whose pages lie cross-grain against the sheet cell.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct SourceTurnSuggestion {
    pub scale: f64,
    pub turned_scale: f64,
}

/// Lightweight engine-computed imposition metrics embedded in `VolumeSettingsView` and
/// `ImpositionPreviewResult` so UI controls never duplicate Rust geometry or bindery math.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpositionSummary {
    pub pages_per_sheet: usize,
    pub spine_fold_layers: usize,
    pub max_sewing_stations: usize,
    pub back_needs_180: bool,
    pub centerfold_is_back: bool,
    pub vertical_fold_fracs: Vec<f64>,
    pub horizontal_fold_fracs: Vec<f64>,
    /// True when placed pages leave less than `trim_min_margin_mm` to the sheet edge, so corner
    /// trim marks would be omitted if `trim_marks` is enabled.
    pub trim_suppressed: bool,
    pub trim_clearance_mm: f64,
    pub trim_min_margin_mm: f64,
    pub suggested_creep_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_turn_suggestion: Option<SourceTurnSuggestion>,
}

/// Stateless query describing which sheet side and book context to preview.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImpositionPreviewQuery {
    #[serde(default)]
    pub is_back: bool,
    #[serde(default)]
    pub sheet_in_sig: usize,
    #[serde(default)]
    pub sig_index: usize,
    #[serde(default)]
    pub logical_pages: Option<usize>,
    #[serde(default)]
    pub source_page_w_mm: Option<f64>,
    #[serde(default)]
    pub source_page_h_mm: Option<f64>,
    #[serde(default)]
    pub upright_source: bool,
    #[serde(default)]
    pub caliper_mm: Option<f64>,
    #[serde(default)]
    pub include_registration_front: bool,
}

/// Single-source-of-truth imposition preview payload returned by Rust to the Studio UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpositionPreviewResult {
    pub sheet: SheetGeometry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration_front: Option<SheetGeometry>,
    pub plan: SignaturePlan,
    pub feed_order: Vec<FeedToken>,
    pub summary: ImpositionSummary,
}

/// Suggested creep (mm) to align fore-edges of the largest signature: the innermost bifolium
/// wraps `max_sheets_in_sig * spine_fold_layers - 1` outer layers of paper, pushing out by
/// roughly one leaf caliper per wrapped layer.
pub fn suggested_creep_mm(
    caliper_mm: f64,
    max_sheets_in_sig: usize,
    format: ImpositionFormat,
) -> f64 {
    let total_bifolia = max_sheets_in_sig * format.spine_fold_layers();
    if total_bifolia <= 1 || !caliper_mm.is_finite() || caliper_mm <= 0.0 {
        return 0.0;
    }
    let raw = caliper_mm * (total_bifolia - 1) as f64;
    ((raw * 20.0).round() / 20.0).min(15.0)
}

/// Summarizes the printer feed sequence for `total_sheets` physical sheets under `spec.duplex_mode`.
/// Always runs in O(1) time and memory regardless of `total_sheets`.
pub fn compute_feed_order(spec: &ImpositionSpec, total_sheets: usize) -> Vec<FeedToken> {
    let total = total_sheets.max(1);
    let reverse = spec.reverse_manual_backs;
    let run = |kind: FeedTokenKind, descending: bool| -> Vec<FeedToken> {
        if total <= 4 {
            return if descending {
                (1..=total)
                    .rev()
                    .map(|n| FeedToken {
                        kind,
                        n: n as isize,
                    })
                    .collect()
            } else {
                (1..=total)
                    .map(|n| FeedToken {
                        kind,
                        n: n as isize,
                    })
                    .collect()
            };
        }
        let (first, second, last) = if descending {
            (total as isize, (total - 1) as isize, 1isize)
        } else {
            (1isize, 2isize, total as isize)
        };
        vec![
            FeedToken { kind, n: first },
            FeedToken { kind, n: second },
            FeedToken {
                kind: FeedTokenKind::Gap,
                n: 0,
            },
            FeedToken { kind, n: last },
        ]
    };
    match spec.duplex_mode {
        DuplexMode::FrontsOnly => run(FeedTokenKind::Front, false),
        DuplexMode::BacksOnly => run(FeedTokenKind::Back, reverse),
        DuplexMode::ManualDuplex => {
            let mut out = run(FeedTokenKind::Front, false);
            out.push(FeedToken {
                kind: FeedTokenKind::Gap,
                n: -1,
            });
            out.extend(run(FeedTokenKind::Back, reverse));
            out
        }
        DuplexMode::Duplex => {
            let mut out = Vec::new();
            for i in 1..=total.min(3) as isize {
                out.push(FeedToken {
                    kind: FeedTokenKind::Front,
                    n: i,
                });
                out.push(FeedToken {
                    kind: FeedTokenKind::Back,
                    n: i,
                });
            }
            if total > 3 {
                out.push(FeedToken {
                    kind: FeedTokenKind::Gap,
                    n: 0,
                });
            }
            out
        }
    }
}

/// Computes `ImpositionSummary` for a volume or preview without generating a full PDF.
pub fn compute_imposition_summary(
    spec: &ImpositionSpec,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    caliper_mm: f64,
    max_sheets_in_sig: usize,
) -> ImpositionSummary {
    let layout = spec.format.layout();
    let (avail_w, avail_h) = spec.cell_available_mm();
    let (src_w, src_h) = match source_page_mm {
        Some((w, h)) => {
            if upright_source {
                (w, h)
            } else {
                spec.placed_source_dims(w, h)
            }
        }
        None => (avail_w, avail_h),
    };
    let scale = compute_placement_scale(
        src_w * MM_TO_PT,
        src_h * MM_TO_PT,
        avail_w * MM_TO_PT,
        avail_h * MM_TO_PT,
        spec.scaling_mode,
    );
    let placed_w = src_w * scale;
    let placed_h = src_h * scale;
    let (_, _, _, _, trim_room, trim_clearance_mm) =
        compute_trim_bounds_mm(spec, placed_w, placed_h);

    // Suggest a 90° source rotation for imported PDFs whose pages lie cross-grain against the cell.
    let source_turn_suggestion = if !upright_source && spec.source_rotation == SourceRotation::None
    {
        source_page_mm.and_then(|(pw, ph)| {
            let turned_scale = compute_placement_scale(
                ph * MM_TO_PT,
                pw * MM_TO_PT,
                avail_w * MM_TO_PT,
                avail_h * MM_TO_PT,
                spec.scaling_mode,
            );
            let page_landscape = pw > ph;
            let cell_landscape = avail_w > avail_h;
            if page_landscape != cell_landscape && scale < 0.999 && turned_scale > scale + 0.005 {
                Some(SourceTurnSuggestion {
                    scale,
                    turned_scale,
                })
            } else {
                None
            }
        })
    } else {
        None
    };

    ImpositionSummary {
        pages_per_sheet: layout.pages_per_sheet,
        spine_fold_layers: layout.spine_fold_layers,
        max_sewing_stations: MAX_SEWING_STATIONS,
        back_needs_180: spec.back_needs_180_rotation(),
        centerfold_is_back: layout.centerfold_is_back,
        vertical_fold_fracs: layout.vertical_fold_fracs.to_vec(),
        horizontal_fold_fracs: layout.horizontal_fold_fracs.to_vec(),
        trim_suppressed: !trim_room,
        trim_clearance_mm,
        trim_min_margin_mm: TRIM_MIN_MARGIN_MM,
        suggested_creep_mm: suggested_creep_mm(caliper_mm, max_sheets_in_sig, spec.format),
        source_turn_suggestion,
    }
}

/// Computes `(left_x, right_x, bot_y, top_y, has_trim_room, min_clearance_mm)` from placed page
/// dimensions (mm) using `FoldLayout`. Shared identically by `compute_imposition_summary` and
/// `compute_sheet_marks_mm`.
fn compute_trim_bounds_mm(
    spec: &ImpositionSpec,
    placed_w_mm: f64,
    placed_h_mm: f64,
) -> (f64, f64, f64, f64, bool, f64) {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let rows = layout.rows;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (avail_w, avail_h) = spec.cell_available_mm();

    let (left_x, right_x) = match spec.page_positioning {
        PagePositioning::SpineAligned => {
            let left_fold = sheet_w * layout.spine_fold_fracs[0];
            let right_fold = sheet_w * layout.spine_fold_fracs[layout.spine_fold_fracs.len() - 1];
            (
                (left_fold - placed_w_mm).max(0.0),
                (right_fold + placed_w_mm).min(sheet_w),
            )
        }
        PagePositioning::Centered => {
            let pad = (avail_w - placed_w_mm) * 0.5;
            (
                (margin + pad).max(0.0),
                (sheet_w - margin - pad).min(sheet_w),
            )
        }
    };
    let (bot_y, _) = placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin, placed_h_mm);
    let (_, top_y) =
        placed_row_vertical_span(spec, rows - 1, rows, cell_h, avail_h, margin, placed_h_mm);
    let clearance = left_x.min(bot_y).max(0.0);
    let trim_room = left_x >= TRIM_MIN_MARGIN_MM && bot_y >= TRIM_MIN_MARGIN_MM;
    (left_x, right_x, bot_y, top_y, trim_room, clearance)
}

/// Computes all vector print-mark primitives in sheet millimetres (PDF bottom-left origin).
/// Shared as the single source of truth between PDF rendering (`draw_print_marks`) and Studio preview.
#[allow(clippy::too_many_arguments)]
fn compute_sheet_marks_mm(
    spec: &ImpositionSpec,
    is_back: bool,
    sig_index: usize,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    num_sigs: usize,
    placed_w_mm: f64,
    placed_h_mm: f64,
) -> (SheetMarksGeometry, bool, f64) {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let rows = layout.rows;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (_avail_w, avail_h) = spec.cell_available_mm();
    let primary_fold_x = primary_spine_fold_x(spec, sheet_w);

    let line = |x1: f64, y1: f64, x2: f64, y2: f64, width_pt: f64, styled: bool| MarkLine {
        x1,
        y1,
        x2,
        y2,
        width_pt,
        styled,
    };

    let mut marks = SheetMarksGeometry::default();

    if spec.fold_marks {
        let inset = 5.5;
        let len = 5.0;
        for &frac in layout.vertical_fold_fracs {
            let fx = sheet_w * frac;
            marks
                .fold
                .push(line(fx, inset, fx, inset + len, 0.25, true));
            marks.fold.push(line(
                fx,
                sheet_h - inset - len,
                fx,
                sheet_h - inset,
                0.25,
                true,
            ));
        }
        for &hfrac in layout.horizontal_fold_fracs {
            let fy = sheet_h * hfrac;
            marks
                .fold
                .push(line(inset, fy, inset + len, fy, 0.25, true));
            marks.fold.push(line(
                sheet_w - inset - len,
                fy,
                sheet_w - inset,
                fy,
                0.25,
                true,
            ));
            let cross = 2.5;
            for &vfrac in layout.vertical_fold_fracs {
                let fx = sheet_w * vfrac;
                marks
                    .fold
                    .push(line(fx - cross, fy, fx + cross, fy, 0.25, true));
                marks
                    .fold
                    .push(line(fx, fy - cross, fx, fy + cross, 0.25, true));
            }
        }
    }

    let (left_x, right_x, bot_y, top_y, trim_room, trim_clearance_mm) =
        compute_trim_bounds_mm(spec, placed_w_mm, placed_h_mm);

    if spec.trim_marks && trim_room {
        let gap = 1.5;
        let len = 3.5;
        let mut draw_corner = |cx: f64, cy: f64, sx: f64, sy: f64| {
            let hx0 = (cx + sx * gap).clamp(0.0, sheet_w);
            let hx1 = (cx + sx * (gap + len)).clamp(0.0, sheet_w);
            let vy0 = (cy + sy * gap).clamp(0.0, sheet_h);
            let vy1 = (cy + sy * (gap + len)).clamp(0.0, sheet_h);
            marks.trim.push(line(hx0, cy, hx1, cy, 0.25, true));
            marks.trim.push(line(cx, vy0, cx, vy1, 0.25, true));
        };
        draw_corner(left_x, bot_y, -1.0, -1.0);
        draw_corner(right_x, bot_y, 1.0, -1.0);
        draw_corner(left_x, top_y, -1.0, 1.0);
        draw_corner(right_x, top_y, 1.0, 1.0);
    }

    let outer_front = !is_back && sheet_in_sig == 0;
    let (seg_bot, seg_top) =
        placed_row_vertical_span(spec, 0, rows, cell_h, avail_h, margin, placed_h_mm);

    if spec.spine_bounds_marks && outer_front {
        let half_tick = 2.2;
        let dead_zone = 4.5;
        if seg_bot >= dead_zone && seg_bot <= sheet_h - dead_zone {
            marks.spine_bounds.push(line(
                primary_fold_x - half_tick,
                seg_bot,
                primary_fold_x + half_tick,
                seg_bot,
                0.4,
                true,
            ));
        }
        if seg_top >= dead_zone && seg_top <= sheet_h - dead_zone {
            let hits_hfold = spec.fold_marks
                && layout
                    .horizontal_fold_fracs
                    .iter()
                    .any(|&hf| (seg_top - sheet_h * hf).abs() * MM_TO_PT < 1.0);
            if hits_hfold {
                let inner_gap = 3.2;
                let outer_end = 5.4;
                marks.spine_bounds.push(line(
                    primary_fold_x - outer_end,
                    seg_top,
                    primary_fold_x - inner_gap,
                    seg_top,
                    0.4,
                    true,
                ));
                marks.spine_bounds.push(line(
                    primary_fold_x + inner_gap,
                    seg_top,
                    primary_fold_x + outer_end,
                    seg_top,
                    0.4,
                    true,
                ));
            } else {
                marks.spine_bounds.push(line(
                    primary_fold_x - half_tick,
                    seg_top,
                    primary_fold_x + half_tick,
                    seg_top,
                    0.4,
                    true,
                ));
            }
        }
    }

    if spec.collation_marks && outer_front {
        let seg_h = (seg_top - seg_bot).max(12.0);
        let mark_w = 1.4;
        let pad = 22.0f64.min(seg_h * 0.16);
        let total_span = (seg_h - 2.0 * pad).max(8.0);
        let raw_step = if num_sigs > 1 {
            (total_span / num_sigs as f64).min(6.0)
        } else {
            6.0
        };
        let mark_h = 4.0f64.min((raw_step * 0.72).max(1.0));
        let usable = (total_span - mark_h).max(mark_h);
        let step = if num_sigs > 1 {
            (usable / (num_sigs - 1) as f64).min(6.0)
        } else {
            0.0
        };
        let y_top = seg_top - pad - (sig_index as f64) * step;
        let y_bot = (y_top - mark_h).max(seg_bot + pad);
        marks.collation.push(MarkBox {
            x: primary_fold_x - mark_w * 0.5,
            y: y_bot,
            w: mark_w,
            h: y_top - y_bot,
        });
    }

    if spec.sewing_marks.mode != SewingMarksMode::None {
        let is_innermost = sheet_in_sig + 1 == sheets_in_sig;
        let mut segments: Vec<(f64, f64, f64)> = Vec::new();
        match spec.sewing_marks.mode {
            SewingMarksMode::None => {}
            SewingMarksMode::SpineOutside => {
                if outer_front {
                    segments.push((primary_fold_x, seg_bot, seg_top));
                }
            }
            SewingMarksMode::SignatureCenter => {
                if is_back == layout.centerfold_is_back && is_innermost {
                    let (b, t) = placed_row_vertical_span(
                        spec,
                        layout.centerfold_row,
                        rows,
                        cell_h,
                        avail_h,
                        margin,
                        placed_h_mm,
                    );
                    segments.push((primary_fold_x, b, t));
                }
            }
            SewingMarksMode::AllFolios => {
                if !is_back {
                    for r in 0..rows {
                        let (b, t) = placed_row_vertical_span(
                            spec,
                            r,
                            rows,
                            cell_h,
                            avail_h,
                            margin,
                            placed_h_mm,
                        );
                        for &frac in layout.spine_fold_fracs {
                            segments.push((sheet_w * frac, b, t));
                        }
                    }
                }
            }
        }

        let stations = spec.sewing_marks.stations.clamp(2, MAX_SEWING_STATIONS);
        let pt_in_mm = 1.0 / MM_TO_PT;
        for (fx, sbot, stop) in segments {
            let seg_h = stop - sbot;
            if seg_h < 8.0 {
                continue;
            }
            let end_inset = spec.sewing_marks.margin_mm.min(seg_h * 0.35);
            let span = (seg_h - 2.0 * end_inset).max(pt_in_mm);
            let step = span / (stations - 1) as f64;
            let half_tape = (spec.sewing_marks.tape_width_mm * 0.5).min(step * 0.40);

            let mut ys = Vec::with_capacity(stations * 2);
            for i in 0..stations {
                let cy = sbot + end_inset + step * i as f64;
                let is_kettle = i == 0 || i + 1 == stations;
                if !is_kettle && half_tape > 0.4 * pt_in_mm {
                    ys.push(cy - half_tape);
                    ys.push(cy + half_tape);
                } else {
                    ys.push(cy);
                }
            }

            for y in ys {
                match spec.sewing_marks.style {
                    SewingMarkStyle::Crosshair => {
                        marks
                            .sewing_lines
                            .push(line(fx - 1.4, y, fx + 1.4, y, 0.35, false));
                        marks.sewing_dots.push(MarkBox {
                            x: fx - 0.42,
                            y: y - 0.42,
                            w: 0.84,
                            h: 0.84,
                        });
                    }
                    SewingMarkStyle::Tick => {
                        marks
                            .sewing_lines
                            .push(line(fx - 1.15, y, fx + 1.15, y, 0.3, false));
                    }
                    SewingMarkStyle::MicroDot => {
                        marks.sewing_dots.push(MarkBox {
                            x: fx - 0.28,
                            y: y - 0.28,
                            w: 0.56,
                            h: 0.56,
                        });
                    }
                }
            }
        }
    }

    (marks, trim_room, trim_clearance_mm)
}

/// Computes the exact `SheetGeometry` for a single sheet side in millimetres.
#[allow(clippy::too_many_arguments)]
pub fn compute_sheet_geometry(
    spec: &ImpositionSpec,
    is_back: bool,
    sheet_in_sig: usize,
    sheets_in_sig: usize,
    max_sheets_in_sig: usize,
    sig_index: usize,
    num_sigs: usize,
    source_page_mm: Option<(f64, f64)>,
    upright_source: bool,
    source_page_of: Option<&dyn Fn(usize) -> Option<usize>>,
) -> SheetGeometry {
    let layout = spec.format.layout();
    let sheet_w = spec.sheet_width_mm;
    let sheet_h = spec.sheet_height_mm;
    let cols = layout.cols;
    let rows = layout.rows;
    let cell_w = sheet_w / cols as f64;
    let cell_h = sheet_h / rows as f64;
    let margin = spec.sheet_margin_mm.max(0.0);
    let (avail_w, avail_h) = spec.cell_available_mm();

    let effective_rotation = if upright_source {
        SourceRotation::None
    } else {
        spec.source_rotation
    };
    let (src_w, src_h) = match source_page_mm {
        Some((w, h)) => {
            if effective_rotation == SourceRotation::None {
                (w, h)
            } else {
                (h, w)
            }
        }
        None => (avail_w, avail_h),
    };
    let scale = compute_placement_scale(
        src_w * MM_TO_PT,
        src_h * MM_TO_PT,
        avail_w * MM_TO_PT,
        avail_h * MM_TO_PT,
        spec.scaling_mode,
    );
    let placed_w = src_w * scale;
    let placed_h = src_h * scale;

    let sheets_in_sig = sheets_in_sig.max(1);
    let sheet_in_sig = sheet_in_sig.min(sheets_in_sig - 1);
    let max_sheets_in_sig = max_sheets_in_sig.max(sheets_in_sig);

    let sig_pages = sheets_in_sig * layout.pages_per_sheet;
    let side_cells = build_side_cells_from_layout(
        layout,
        spec.page_direction,
        sig_pages,
        sheet_in_sig,
        is_back,
        Some,
    );

    let cells = side_cells
        .into_iter()
        .map(|c| {
            let sig_page_1based = c.page.unwrap_or(0) + 1;
            let creep = cell_creep(
                spec.creep_mm,
                sheet_in_sig,
                c.leaf_depth,
                max_sheets_in_sig,
                spec.format,
            );
            let (px0, py0) = cell_origin(
                spec, c.col, c.row, rows, cell_w, cell_h, avail_w, avail_h, margin, placed_w,
                placed_h, creep,
            );
            let clip_x0 = c.col as f64 * cell_w;
            let clip_y0 = c.row as f64 * cell_h;
            let x0 = px0.max(clip_x0);
            let y0 = py0.max(clip_y0);
            let x1 = (px0 + placed_w).min(clip_x0 + cell_w);
            let y1 = (py0 + placed_h).min(clip_y0 + cell_h);
            let src_page = source_page_of
                .and_then(|f| f(sig_page_1based))
                .unwrap_or(sig_page_1based);
            PlacedCellGeometry {
                col: c.col,
                row: c.row,
                rotate_180: c.rotate_180,
                quarter_turn: effective_rotation.quarter_turns_for_page(src_page),
                label: sig_page_1based,
                x: x0,
                y: y0,
                w: (x1 - x0).max(0.0),
                h: (y1 - y0).max(0.0),
            }
        })
        .collect();

    let (marks, _, _) = compute_sheet_marks_mm(
        spec,
        is_back,
        sig_index,
        sheet_in_sig,
        sheets_in_sig,
        num_sigs.max(1),
        placed_w,
        placed_h,
    );

    let vertical_folds: Vec<f64> = layout
        .vertical_fold_fracs
        .iter()
        .map(|&f| sheet_w * f)
        .collect();
    let horizontal_folds: Vec<f64> = layout
        .horizontal_fold_fracs
        .iter()
        .map(|&f| sheet_h * f)
        .collect();

    SheetGeometry {
        sheet_w,
        sheet_h,
        cols,
        rows,
        margin,
        cells,
        rotate_180: is_back && spec.back_needs_180_rotation(),
        off_x: if is_back { spec.back_offset_x_mm } else { 0.0 },
        off_y: if is_back { spec.back_offset_y_mm } else { 0.0 },
        vertical_folds,
        horizontal_folds,
        marks,
    }
}

/// Computes the complete, single-source-of-truth imposition preview payload for the Studio UI.
/// Validates `spec` and bounds `query` so malformed or extreme inputs fail cleanly without
/// panicking or exhausting memory.
pub fn preview_imposition(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
) -> Result<ImpositionPreviewResult, String> {
    spec.validate()?;

    if let Some(total) = query.logical_pages
        && total > MAX_PREVIEW_LOGICAL_PAGES
    {
        return Err(format!(
            "logical_pages exceeds preview limit of {MAX_PREVIEW_LOGICAL_PAGES} (got {total})"
        ));
    }
    if let Some(w) = query.source_page_w_mm
        && (!w.is_finite() || !(1.0..=5000.0).contains(&w))
    {
        return Err(format!(
            "source_page_w_mm must be between 1 and 5000 mm (got {w})"
        ));
    }
    if let Some(h) = query.source_page_h_mm
        && (!h.is_finite() || !(1.0..=5000.0).contains(&h))
    {
        return Err(format!(
            "source_page_h_mm must be between 1 and 5000 mm (got {h})"
        ));
    }
    if let Some(c) = query.caliper_mm
        && (!c.is_finite() || !(0.01..=2.0).contains(&c))
    {
        return Err(format!(
            "caliper_mm must be between 0.01 and 2 mm (got {c})"
        ));
    }

    let source_page_mm = match (query.source_page_w_mm, query.source_page_h_mm) {
        (Some(w), Some(h)) => Some((w, h)),
        _ => None,
    };

    let raw_pages = query.logical_pages;
    let selected_pages = match (spec.page_range.as_deref(), raw_pages) {
        (Some(raw), Some(total)) if !raw.trim().is_empty() && total > 0 => {
            parse_page_range(raw, total).ok()
        }
        _ => None,
    };

    let plan = match raw_pages {
        Some(total) if total > 0 => plan_signatures_for_document(total, spec),
        _ => {
            let fallback_sheets = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
            let pps = spec.format.pages_per_sheet();
            SignaturePlan {
                logical_pages: 0,
                padded_pages: fallback_sheets * pps,
                blank_pages: fallback_sheets * pps,
                pages_per_sheet: pps,
                front_flyleaf_pages: spec.front_flyleaves.min(MAX_FLYLEAVES) * 2,
                back_flyleaf_pages: spec.back_flyleaves.min(MAX_FLYLEAVES) * 2,
                leading_blank_pages: 0,
                trailing_blank_pages: fallback_sheets * pps,
                total_sheets: fallback_sheets,
                sheets_per_sig: vec![fallback_sheets],
            }
        }
    };

    let num_sigs = plan.sheets_per_sig.len().max(1);
    let sig_index = query.sig_index.min(num_sigs - 1);
    let sheets_in_sig = plan
        .sheets_per_sig
        .get(sig_index)
        .copied()
        .unwrap_or(1)
        .max(1);
    let max_sheets_in_sig = plan
        .sheets_per_sig
        .iter()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);
    let sheet_in_sig = query.sheet_in_sig.min(sheets_in_sig - 1);

    let sig_page_offset: usize = plan.sheets_per_sig[..sig_index]
        .iter()
        .map(|&k| k * plan.pages_per_sheet)
        .sum();
    let content_start = plan.front_flyleaf_pages + plan.leading_blank_pages;
    let content_end = content_start + plan.logical_pages;

    let resolve_source_page = |sig_page_1based: usize| -> Option<usize> {
        let global = sig_page_offset + sig_page_1based.saturating_sub(1);
        if global < content_start || global >= content_end {
            return None;
        }
        let logical_idx = global - content_start;
        if let Some(ref sel) = selected_pages {
            sel.get(logical_idx).map(|&idx| idx + 1)
        } else {
            Some(logical_idx + 1)
        }
    };

    let source_fn: Option<&dyn Fn(usize) -> Option<usize>> = raw_pages
        .filter(|&p| p > 0)
        .map(|_| &resolve_source_page as _);

    let sheet = compute_sheet_geometry(
        spec,
        query.is_back,
        sheet_in_sig,
        sheets_in_sig,
        max_sheets_in_sig,
        sig_index,
        num_sigs,
        source_page_mm,
        query.upright_source,
        source_fn,
    );

    let registration_front = if query.include_registration_front {
        Some(compute_sheet_geometry(
            spec,
            false,
            0,
            1,
            max_sheets_in_sig,
            0,
            1,
            source_page_mm,
            query.upright_source,
            None,
        ))
    } else {
        None
    };

    let caliper = query
        .caliper_mm
        .unwrap_or(crate::model::DEFAULT_PAPER_CALIPER_MM);
    let summary = compute_imposition_summary(
        spec,
        source_page_mm,
        query.upright_source,
        caliper,
        max_sheets_in_sig,
    );
    let feed_order = compute_feed_order(spec, plan.total_sheets);

    Ok(ImpositionPreviewResult {
        sheet,
        registration_front,
        plan,
        feed_order,
        summary,
    })
}

fn draw_print_marks(
    ops: &mut String,
    spec: &ImpositionSpec,
    side: &SheetSide,
    num_sigs: usize,
    placed_w_mm: f64,
    placed_h_mm: f64,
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

    let (marks, trim_room, _) = compute_sheet_marks_mm(
        spec,
        side.is_back,
        side.sig_index,
        side.sheet_in_sig,
        side.sheets_in_sig,
        num_sigs,
        placed_w_mm,
        placed_h_mm,
    );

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

    // Drive stroke width and dash pattern directly from each `MarkLine` so PDF and preview
    // always reflect the exact same mark primitives.
    let mut cur_width_pt = 0.25f64;
    let mut cur_styled = true;
    fn emit_line(
        ops: &mut String,
        l: &MarkLine,
        dash_op: &str,
        cur_width_pt: &mut f64,
        cur_styled: &mut bool,
    ) {
        if l.styled != *cur_styled {
            if l.styled {
                let _ = writeln!(ops, "{dash_op}");
            } else {
                ops.push_str("[] 0 d\n");
            }
            *cur_styled = l.styled;
        }
        if (l.width_pt - *cur_width_pt).abs() > 1e-6 {
            let _ = writeln!(ops, "{} w", l.width_pt);
            *cur_width_pt = l.width_pt;
        }
        let _ = writeln!(
            ops,
            "{:.3} {:.3} m {:.3} {:.3} l S",
            l.x1 * MM_TO_PT,
            l.y1 * MM_TO_PT,
            l.x2 * MM_TO_PT,
            l.y2 * MM_TO_PT
        );
    }

    for l in &marks.fold {
        emit_line(ops, l, dash_op, &mut cur_width_pt, &mut cur_styled);
    }
    for l in &marks.trim {
        emit_line(ops, l, dash_op, &mut cur_width_pt, &mut cur_styled);
    }
    for l in &marks.spine_bounds {
        emit_line(ops, l, dash_op, &mut cur_width_pt, &mut cur_styled);
    }
    if !marks.collation.is_empty() {
        if cur_styled {
            ops.push_str("[] 0 d\n");
            cur_styled = false;
        }
        for b in &marks.collation {
            let _ = writeln!(
                ops,
                "{:.3} {:.3} {:.3} {:.3} re f",
                b.x * MM_TO_PT,
                b.y * MM_TO_PT,
                b.w * MM_TO_PT,
                b.h * MM_TO_PT
            );
        }
    }
    for l in &marks.sewing_lines {
        emit_line(ops, l, dash_op, &mut cur_width_pt, &mut cur_styled);
    }
    if !marks.sewing_dots.is_empty() {
        if cur_styled {
            ops.push_str("[] 0 d\n");
        }
        for b in &marks.sewing_dots {
            let _ = writeln!(
                ops,
                "{:.3} {:.3} {:.3} {:.3} re f",
                b.x * MM_TO_PT,
                b.y * MM_TO_PT,
                b.w * MM_TO_PT,
                b.h * MM_TO_PT
            );
        }
    }

    ops.push_str("Q\n");
    spec.trim_marks && trim_room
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
        let sides = build_sheet_sides(&plan, ImpositionFormat::Folio, PageDirection::Ltr);
        assert_eq!(sides.len(), 4);
        // Outer sheet: front [8 | 1], back [2 | 7] (0-indexed: [7 | 0], [1 | 6])
        assert_eq!(
            (sides[0].cells[0].page, sides[0].cells[1].page),
            (Some(7), Some(0))
        );
        assert_eq!(
            (sides[1].cells[0].page, sides[1].cells[1].page),
            (Some(1), Some(6))
        );
        // Inner sheet: front [6 | 3], back [4 | 5] (0-indexed: [5 | 2], [3 | 4])
        assert_eq!(
            (sides[2].cells[0].page, sides[2].cells[1].page),
            (Some(5), Some(2))
        );
        assert_eq!(
            (sides[3].cells[0].page, sides[3].cells[1].page),
            (Some(3), Some(4))
        );
    }

    #[test]
    fn preview_imposition_matches_fold_layout_and_suggests_source_rotation() {
        // Landscape PDF on portrait A4 Folio cells -> suggests 90° turn.
        let spec = ImpositionSpec {
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            format: ImpositionFormat::Folio,
            sheets_per_signature: 4,
            trim_marks: true,
            ..Default::default()
        };
        let preview = preview_imposition(
            &spec,
            &ImpositionPreviewQuery {
                is_back: false,
                sheet_in_sig: 0,
                sig_index: 0,
                logical_pages: Some(32),
                source_page_w_mm: Some(210.0),
                source_page_h_mm: Some(148.0),
                upright_source: false,
                caliper_mm: Some(0.105),
                include_registration_front: true,
            },
        )
        .expect("valid preview query");
        assert_eq!(preview.sheet.cells.len(), 2);
        assert_eq!(preview.plan.sheets_per_sig, vec![4, 4]);
        let turn = preview
            .summary
            .source_turn_suggestion
            .expect("landscape PDF on portrait A5 cell should suggest 90° turn");
        assert!(turn.turned_scale > turn.scale + 0.1);
        assert!(preview.registration_front.is_some());
    }

    #[test]
    fn preview_imposition_rejects_invalid_dimensions_and_extreme_page_counts() {
        // Negative / zero sheet dimensions must return Err instead of panicking on clamp().
        for bad_w in [-1.0, 0.0, f64::NAN] {
            let bad_spec = ImpositionSpec {
                sheet_width_mm: bad_w,
                sheet_margin_mm: 10.0,
                trim_marks: true,
                page_positioning: PagePositioning::Centered,
                ..Default::default()
            };
            assert!(
                preview_imposition(&bad_spec, &ImpositionPreviewQuery::default()).is_err(),
                "expected Err for sheet_width_mm={bad_w}"
            );
        }

        // Extreme logical_pages must fail validation instead of exhausting memory.
        let valid_spec = ImpositionSpec {
            duplex_mode: DuplexMode::ManualDuplex,
            ..Default::default()
        };
        assert!(
            preview_imposition(
                &valid_spec,
                &ImpositionPreviewQuery {
                    logical_pages: Some(2_000_000_000),
                    ..Default::default()
                },
            )
            .is_err()
        );

        // `compute_feed_order` stays O(1) even for huge sheet counts.
        let tokens = compute_feed_order(&valid_spec, 1_000_000_000);
        assert_eq!(tokens.len(), 9);
        assert_eq!(
            tokens[0],
            FeedToken {
                kind: FeedTokenKind::Front,
                n: 1
            }
        );
        assert_eq!(
            tokens[3],
            FeedToken {
                kind: FeedTokenKind::Front,
                n: 1_000_000_000
            }
        );
        assert_eq!(
            tokens[5],
            FeedToken {
                kind: FeedTokenKind::Back,
                n: 1_000_000_000
            }
        );
        assert_eq!(
            tokens[8],
            FeedToken {
                kind: FeedTokenKind::Back,
                n: 1
            }
        );

        // Modal reference page size ignores a single odd-sized cover page.
        let modal = dominant_page_size_pt([
            (612.0, 792.0), // 1 Letter cover
            (419.5, 595.3), // 7 A5 body pages
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
            (419.5, 595.3),
        ]);
        assert_eq!(modal, Some((419.5, 595.3)));
    }

    #[test]
    fn fold_layout_tables_are_internally_consistent() {
        for fmt in [
            ImpositionFormat::Folio,
            ImpositionFormat::Quarto,
            ImpositionFormat::Octavo,
            ImpositionFormat::Sextodecimo,
        ] {
            let l = fmt.layout();
            assert_eq!(l.pages_per_sheet, l.cols * l.rows * 2);
            assert_eq!(l.spine_fold_layers, l.pages_per_sheet / 4);
            assert_eq!(l.front_cells_ltr.len(), l.cols * l.rows);
            assert_eq!(l.back_cells_ltr.len(), l.cols * l.rows);
            assert!(l.centerfold_row < l.rows);
            assert_eq!(l.spine_fold_fracs.len(), l.cols / 2);

            let mut seen_pages = BTreeSet::new();
            for side in [l.front_cells_ltr, l.back_cells_ltr] {
                let mut seen_pos = BTreeSet::new();
                for c in side {
                    assert!(c.col < l.cols && c.row < l.rows);
                    assert!(seen_pos.insert((c.col, c.row)), "duplicate cell in {fmt:?}");
                    assert!(c.leaf_depth(l.pages_per_sheet) < l.spine_fold_layers);
                    let p = c.sig_page(l.pages_per_sheet, l.pages_per_sheet, 0);
                    assert!(p < l.pages_per_sheet);
                    assert!(seen_pages.insert(p), "duplicate sig_page in {fmt:?}");
                }
            }
            assert_eq!(seen_pages.len(), l.pages_per_sheet);
        }
    }
}

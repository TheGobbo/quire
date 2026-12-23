pub(crate) mod annotations;
pub(crate) mod contents;
pub(crate) mod preferences;

use std::collections::{BTreeMap, HashMap, HashSet};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use thiserror::Error;

use crate::diagnostics::{StructuredWarning, WarningCode};
use crate::error::ErrorReason;
use crate::model::{MAX_PAGE_RANGE_PAGES, MM_TO_PT, PageDirection, PdfSourceInfo};
use crate::policy::{PAGE_TREE_DEPTH, PDF_RENUMBER_AT_ID};
use contents::PageContents;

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
    #[error("{0}")]
    TooLarge(String),
    #[error("page lookup exceeds {PAGE_TREE_DEPTH} levels. Flatten the PDF page tree")]
    PageTreeLimit,
    #[error(
        "source PDF page {page} exceeds {} MiB after decoding. Simplify or exclude this page",
        crate::policy::MAX_PAGE_CONTENT_DECOMPRESS_BYTES / (1024 * 1024)
    )]
    PageContentLimit { page: usize },
    #[error("failed to serialize imposed PDF")]
    Io(#[from] std::io::Error),
}

impl ImposeError {
    pub const fn reason(&self) -> Option<ErrorReason> {
        Some(match self {
            Self::NotAPdf | Self::Pdf(_) | Self::InvalidStructure(_) => ErrorReason::PdfInvalid,
            Self::EncryptedDocument => ErrorReason::PdfEncrypted,
            Self::EmptyDocument => ErrorReason::PdfEmpty,
            Self::TooLarge(_) => ErrorReason::PdfTooLarge,
            Self::PageTreeLimit => ErrorReason::PdfPageTreeLimit,
            Self::PageContentLimit { .. } => ErrorReason::PdfPageContentLimit,
            Self::InvalidOption(_) => ErrorReason::InvalidImposeOption,
            Self::Io(_) => return None,
        })
    }
}

/// Summary extracted by inspecting an arbitrary user-supplied PDF before import.
#[derive(Debug, Clone)]
pub struct InspectedPdf {
    pub title: String,
    pub authors: Vec<String>,
    pub page_direction: Option<PageDirection>,
    pub info: PdfSourceInfo,
    pub warnings: Vec<StructuredWarning>,
    /// Re-serialized valid PDF bytes when the source PDF was damaged or truncated;
    /// `None` for intact PDFs so clean source files remain bit-for-bit untouched.
    pub repaired_bytes: Option<Vec<u8>>,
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
pub(crate) fn load_and_decrypt_pdf(bytes: &[u8]) -> Result<Document, ImposeError> {
    if !is_pdf_bytes(bytes) {
        return Err(ImposeError::NotAPdf);
    }
    let mut doc = Document::load_mem(bytes)?;
    if doc.is_encrypted() && (doc.decrypt("").is_err() || doc.is_encrypted()) {
        return Err(ImposeError::EncryptedDocument);
    }
    Ok(doc)
}

pub(crate) fn effective_page_size_pt(
    doc: &Document,
    page_id: ObjectId,
) -> Result<(f64, f64), ImposeError> {
    Ok(VisiblePage::resolve(doc, page_id)?.size_pt())
}

/// Rectangles are in PDF user space. A fraction of one unit can represent
/// a full page, so apply /UserUnit before interpreting physical dimensions.
pub(crate) struct VisiblePage {
    pub bounds: [f64; 4],
    pub unit: f64,
    pub rotation: i64,
}

impl VisiblePage {
    pub fn resolve(doc: &Document, page_id: ObjectId) -> Result<Self, ImposeError> {
        let bounds = resolve_visible_box(doc, page_id)?;
        if bounds[2] <= bounds[0] || bounds[3] <= bounds[1] {
            return Err(ImposeError::InvalidStructure(
                "empty visible page box".into(),
            ));
        }
        Ok(Self {
            bounds,
            unit: resolve_page_user_unit(doc, page_id),
            rotation: resolve_page_rotate(doc, page_id)?,
        })
    }

    pub fn size_pt(&self) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.bounds;
        let w = (x1 - x0) * self.unit;
        let h = (y1 - y0) * self.unit;
        if matches!(self.rotation, 90 | 270) {
            (h, w)
        } else {
            (w, h)
        }
    }
}

/// Picks the modal (most frequent) page size in points across a sequence of `(w_pt, h_pt)` pairs
/// (1 pt tolerance), breaking ties by larger page area and then earlier occurrence.
pub(crate) fn dominant_page_size_pt(
    dims: impl IntoIterator<Item = (f64, f64)>,
) -> Option<(f64, f64)> {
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

/// Track only the visible source dimensions of the pages in this job.
/// The page farthest from the book's reference trim illustrates the difference.
/// Break ties by source page, independent of sheet order or repeated selections.
#[derive(Default)]
pub(crate) struct PageSizeRange {
    min_w: f64,
    max_w: f64,
    min_h: f64,
    max_h: f64,
    example: Option<(f64, usize)>,
}

impl PageSizeRange {
    pub(crate) fn observe(&mut self, page: usize, (w, h): (f64, f64), reference: (f64, f64)) {
        if self.example.is_none() {
            self.min_w = w;
            self.min_h = h;
        }
        self.min_w = self.min_w.min(w);
        self.max_w = self.max_w.max(w);
        self.min_h = self.min_h.min(h);
        self.max_h = self.max_h.max(h);
        let delta = (w - reference.0).abs().max((h - reference.1).abs());
        if self
            .example
            .is_none_or(|(d, p)| delta > d || (delta == d && page < p))
        {
            self.example = Some((delta, page));
        }
    }

    pub(crate) fn warning(&self) -> Option<StructuredWarning> {
        let (_, page) = self.example?;
        (self.max_w - self.min_w > 1.0 || self.max_h - self.min_h > 1.0).then(|| {
            StructuredWarning::mixed_page_sizes(self.min_w, self.max_w, self.min_h, self.max_h)
                .on_page(Some(page))
        })
    }
}

/// Inspects an arbitrary PDF for direct imposition import: validates PDF size, structure, and
/// encryption, resolves every page's visible `/TrimBox` / `/CropBox` / `/MediaBox`, `/UserUnit`,
/// and inherited `/Rotate`, reads `/Info` metadata and `/ViewerPreferences /Direction`, and
/// surfaces non-fatal notices (such as mixed page sizes or damaged/truncated streams).
pub fn inspect_pdf(bytes: &[u8], filename: Option<&str>) -> Result<InspectedPdf, ImposeError> {
    inspect_pdf_with_limit(
        bytes,
        filename,
        crate::policy::runtime_max_source_pdf_bytes(),
    )
    .map(|(inspected, _)| inspected)
}

/// Inspects a PDF AND returns a ready-to-impose [`LoadedPdf`] from the SAME single `lopdf` parse
/// when the PDF required no repair (or `None` when repaired bytes must be parsed separately),
/// eliminating the double full-PDF parse on `import_pdf` -> `impose_pdf`.
pub(crate) fn inspect_pdf_and_load(
    bytes: &[u8],
    filename: Option<&str>,
    max_bytes: usize,
) -> Result<(InspectedPdf, Option<LoadedPdf>), ImposeError> {
    inspect_pdf_with_limit(bytes, filename, max_bytes)
}

fn inspect_pdf_with_limit(
    bytes: &[u8],
    filename: Option<&str>,
    max_bytes: usize,
) -> Result<(InspectedPdf, Option<LoadedPdf>), ImposeError> {
    if bytes.len() > max_bytes {
        let mib = (bytes.len() as f64 / (1024.0 * 1024.0) * 10.0).ceil() / 10.0;
        return Err(ImposeError::TooLarge(format!(
            "source PDF is too large ({mib:.1} MiB; maximum is {} MiB)",
            max_bytes / (1024 * 1024)
        )));
    }
    let mut doc = load_and_decrypt_pdf(bytes)?;
    let page_map: BTreeMap<u32, ObjectId> = doc.get_pages();
    if page_map.is_empty() {
        return Err(ImposeError::EmptyDocument);
    }
    let page_ids: Vec<ObjectId> = page_map.into_values().collect();
    let page_count = page_ids.len();
    if page_count > MAX_PAGE_RANGE_PAGES {
        return Err(ImposeError::TooLarge(format!(
            "source PDF has {page_count} pages, exceeding the {MAX_PAGE_RANGE_PAGES}-page limit"
        )));
    }

    let mut all_dims_pt = Vec::with_capacity(page_count);
    for &page_id in &page_ids {
        all_dims_pt.push(effective_page_size_pt(&doc, page_id)?);
    }

    // Preserve the print geometry. Even rounding to a tenth of a millimetre can
    // change whether a pair of sewing marks fits on the trimmed spine.
    let (w, h) =
        dominant_page_size_pt(all_dims_pt.iter().copied()).ok_or(ImposeError::EmptyDocument)?;
    let (page_width_mm, page_height_mm) = (w / MM_TO_PT, h / MM_TO_PT);
    let mut sizes = PageSizeRange::default();
    let mut page_sizes_mm = all_dims_pt;
    for (index, size) in page_sizes_mm.iter_mut().enumerate() {
        *size = (size.0 / MM_TO_PT, size.1 / MM_TO_PT);
        sizes.observe(index + 1, *size, (page_width_mm, page_height_mm));
    }

    let contents = PageContents::inspect(&doc, &page_ids);
    let tail_warning = pdf_tail_warning(bytes);
    let mixed = sizes.warning();
    let mixed_page_sizes = mixed.is_some();

    let (meta_title, meta_author) = read_pdf_info_metadata(&doc);
    let title = meta_title
        .filter(|s| !s.is_empty())
        .or_else(|| filename.and_then(title_from_pdf_filename))
        .unwrap_or_else(|| "Untitled PDF".to_string());
    let authors = meta_author.into_iter().collect();
    let page_direction = preferences::page_direction(&doc);
    let needs_repair = tail_warning.is_some() || !contents.damage.is_empty();
    // Repair is best-effort: if re-serialization fails or grows beyond `max_bytes`,
    // keep the original bytes so damaged PDFs remain importable with their warning.
    let repaired_bytes = if needs_repair {
        match repair_damaged_pdf_doc(&mut doc, page_ids.clone(), &contents) {
            Ok(repaired) if repaired.len() <= max_bytes => Some(repaired),
            _ => None,
        }
    } else {
        None
    };

    // Reuse the already-parsed `Document` directly as a ready `LoadedPdf` when intact (no repair
    // rewrite changed the working bytes), eliminating a full second `lopdf` parse on `impose_pdf`.
    let preloaded = if !needs_repair {
        let original_object_ids: HashSet<ObjectId> = doc.objects.keys().copied().collect();
        let all_source_page_ids =
            prepare_page_contents(&mut doc, page_ids, &original_object_ids, &contents)?;
        let source_objects = SourceObjects::capture(&doc);
        let shared_resource_ids = collect_shared_resource_ids(&doc, &all_source_page_ids);
        let loaded_page_sizes = if sizes.max_w > sizes.min_w || sizes.max_h > sizes.min_h {
            page_sizes_mm.clone()
        } else {
            Vec::new()
        };
        let preserved = contents::PreservedStreams::new(&doc, &all_source_page_ids);
        Some(LoadedPdf {
            doc,
            all_source_page_ids,
            dominant_page_size_pt: Some((w, h)),
            page_sizes_mm: loaded_page_sizes,
            facing_margins_mm: None,
            head_foot_clear_mm: None,
            edge_art_pages: Vec::new(),
            blank_pages: Vec::new(),
            page_damage: BTreeMap::new(),
            preserved,
            document_damage: Vec::new(),
            source_objects,
            shared_resource_ids,
            raw_len: bytes.len(),
        })
    } else {
        None
    };

    let inspected = InspectedPdf {
        title,
        authors,
        page_direction,
        info: PdfSourceInfo {
            page_count,
            page_width_mm,
            page_height_mm,
            max_page_width_mm: Some(sizes.max_w),
            max_page_height_mm: Some(sizes.max_h),
            mixed_page_sizes,
            // The public mixed-size flag tolerates minor differences, but
            // even a fraction of a millimetre can cross a printable edge.
            page_sizes_mm: if sizes.max_w > sizes.min_w || sizes.max_h > sizes.min_h {
                page_sizes_mm.into()
            } else {
                Default::default()
            },
        },
        warnings: tail_warning
            .into_iter()
            .chain(contents.damage.into_values())
            .chain(mixed)
            .collect(),
        repaired_bytes,
    };

    Ok((inspected, preloaded))
}

fn prune_dangling_page_tree_kids(doc: &mut Document, existing: &HashSet<ObjectId>) {
    let mut modified = false;
    for obj in doc.objects.values_mut() {
        if let Object::Dictionary(dict) = obj
            && dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Pages")
            && let Ok(Object::Array(kids)) = dict.get_mut(b"Kids")
        {
            let before = kids.len();
            kids.retain(|it| matches!(it, Object::Reference(r) if existing.contains(r)));
            if kids.len() != before {
                modified = true;
            }
        }
    }
    if !modified {
        return;
    }
    fn recount(doc: &mut Document, node_id: ObjectId, visited: &mut HashSet<ObjectId>) -> i64 {
        if !visited.insert(node_id) {
            return 0;
        }
        let Ok(dict) = doc.get_dictionary(node_id) else {
            return 0;
        };
        if dict.get(b"Type").and_then(Object::as_name).ok() != Some(b"Pages") {
            return 1;
        }
        let kids: Vec<ObjectId> = dict
            .get(b"Kids")
            .and_then(Object::as_array)
            .map(|arr| arr.iter().filter_map(|o| o.as_reference().ok()).collect())
            .unwrap_or_default();
        let total: i64 = kids.into_iter().map(|k| recount(doc, k, visited)).sum();
        if let Ok(dict) = doc.get_dictionary_mut(node_id) {
            dict.set("Count", Object::Integer(total));
        }
        total
    }
    if let Ok(catalog_id) = doc.trailer.get(b"Root").and_then(Object::as_reference)
        && let Ok(pages_id) = doc
            .get_dictionary(catalog_id)
            .and_then(|c| c.get(b"Pages"))
            .and_then(Object::as_reference)
    {
        let mut visited = HashSet::new();
        recount(doc, pages_id, &mut visited);
    }
}

fn repair_damaged_pdf_doc(
    doc: &mut Document,
    page_ids: Vec<ObjectId>,
    contents: &PageContents,
) -> Result<Vec<u8>, ImposeError> {
    // Reopening a repaired file must not mistake a broken visibility
    // condition for an explicitly null one and print previously hidden ink.
    // Leave the original bytes intact when the layer cannot be resolved.
    for annotation in page_ids
        .iter()
        .filter_map(|&id| doc.get_page_annotations(id).ok())
        .flatten()
    {
        if let Ok(layer) = annotation.get(b"OC") {
            doc.dereference(layer)?;
        }
    }
    let existing: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    prune_dangling_page_tree_kids(doc, &existing);
    prepare_page_contents(doc, page_ids, &existing, contents)?;
    let null_trailer_keys: Vec<Vec<u8>> = doc
        .trailer
        .iter()
        .filter(|(_, v)| matches!(v, Object::Null))
        .map(|(k, _)| k.clone())
        .collect();
    for key in null_trailer_keys {
        doc.trailer.remove(&key);
    }
    if doc.version.is_empty() {
        doc.version = "1.5".to_string();
    }
    let mut out = Vec::with_capacity(16_384);
    if doc.save_modern(&mut out).is_err() {
        out.clear();
        doc.save_to(&mut out)?;
    }
    Ok(out)
}

fn pdf_tail_warning(bytes: &[u8]) -> Option<StructuredWarning> {
    let tail = &bytes[bytes.len().saturating_sub(2048)..];
    let issue = match (
        tail.windows(5).any(|w| w == b"%%EOF"),
        tail.windows(9).any(|w| w == b"startxref"),
    ) {
        (false, false) => "missing startxref and %%EOF markers",
        (false, true) => "missing %%EOF marker",
        (true, false) => "missing startxref marker",
        (true, true) => return None,
    };
    Some(StructuredWarning::source_pdf_damaged(
        None,
        None,
        format!(
            "source PDF appears damaged or truncated: {issue}. Trailing pages may be incomplete. Check the last pages or import a fresh PDF before printing"
        ),
    ))
}

/// Clear broken references before allocating anything. Otherwise references
/// to missing objects can start pointing at new streams or overflow max_id.
fn prepare_page_contents(
    doc: &mut Document,
    mut page_ids: Vec<ObjectId>,
    existing: &HashSet<ObjectId>,
    contents: &PageContents,
) -> Result<Vec<ObjectId>, ImposeError> {
    nullify_dangling_references(doc, existing);
    if doc.max_id >= PDF_RENUMBER_AT_ID {
        let count = page_ids.len();
        doc.renumber_objects();
        page_ids = doc.get_pages().into_values().collect();
        if page_ids.len() != count {
            return Err(ImposeError::InvalidStructure(
                "page tree changed during PDF repair".into(),
            ));
        }
    } else {
        doc.max_id = doc.objects.keys().map(|&(n, _)| n).max().unwrap_or(0);
    }
    contents.apply(doc, &page_ids)?;
    Ok(page_ids)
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

/// Facts from the original document that survive pruning for a single signature.
pub(crate) struct SourceObjects {
    pub(crate) ids: HashSet<ObjectId>,
    needs_appearances: bool,
}

impl SourceObjects {
    pub(crate) fn capture(doc: &Document) -> Self {
        // ISO 32000-1 §12.7.2. Retaining /AcroForm itself would also retain fields
        // and page references outside the requested signature.
        let needs_appearances = doc
            .catalog()
            .and_then(|catalog| catalog.get_deref(b"AcroForm", doc))
            .and_then(|form| form.as_dict()?.get_deref(b"NeedAppearances", doc))
            .is_ok_and(|value| matches!(value, Object::Boolean(true)));
        Self {
            ids: doc.objects.keys().copied().collect(),
            needs_appearances,
        }
    }
}

/// Pre-parsed and sanitized source PDF ready for repeated single-signature or full-book
/// imposition without re-parsing compressed streams and cross-reference tables on every call.
pub struct LoadedPdf {
    pub(crate) doc: Document,
    pub(crate) all_source_page_ids: Vec<ObjectId>,
    pub(crate) dominant_page_size_pt: Option<(f64, f64)>,
    /// Only mixed-size sources need a table to check the common cut lines.
    pub(crate) page_sizes_mm: Vec<(f64, f64)>,
    /// Inner and outer margins, known only for books typeset in this session.
    pub(crate) facing_margins_mm: Option<(f64, f64)>,
    /// Blank head and foot strips of the trim, known only for books compiled in this session.
    pub(crate) head_foot_clear_mm: Option<(f64, f64)>,
    /// Pages whose artwork can print up to the trim, from the same compile.
    pub(crate) edge_art_pages: Vec<usize>,
    /// Empty pages known from the original typeset frames, before imposition padding.
    pub(crate) blank_pages: Vec<usize>,
    pub(crate) page_damage: BTreeMap<usize, StructuredWarning>,
    preserved: contents::PreservedStreams,
    pub(crate) document_damage: Vec<StructuredWarning>,
    pub(crate) source_objects: SourceObjects,
    /// Indirect `/Resources` object IDs referenced directly by more than one page (signals
    /// subset/signature imposition to prune unused resources per page).
    pub(crate) shared_resource_ids: HashSet<ObjectId>,
    pub(crate) raw_len: usize,
}

fn collect_shared_resource_ids(doc: &Document, page_ids: &[ObjectId]) -> HashSet<ObjectId> {
    let mut seen: HashSet<ObjectId> = HashSet::with_capacity(page_ids.len());
    let mut shared: HashSet<ObjectId> = HashSet::new();
    for &pid in page_ids {
        if let Ok(dict) = doc.get_dictionary(pid)
            && let Ok(Object::Reference(res_id)) = dict.get(b"Resources")
            && !seen.insert(*res_id)
        {
            shared.insert(*res_id);
        }
    }
    shared
}

impl LoadedPdf {
    /// Repaired bytes no longer contain the original defects. Keep the page
    /// identities recorded at import, including in a reopened project.
    pub(crate) fn restore_damage(&mut self, warnings: &[StructuredWarning]) {
        for warning in warnings
            .iter()
            .filter(|w| w.code == WarningCode::SourcePdfDamaged)
        {
            if let Some(page) = warning.page {
                self.page_damage
                    .entry(page)
                    .or_insert_with(|| warning.clone());
            } else if !self
                .document_damage
                .iter()
                .any(|w| w.detail == warning.detail)
            {
                self.document_damage.push(warning.clone());
            }
        }
    }

    pub(crate) fn page_warning(
        &self,
        doc: &Document,
        id: ObjectId,
        number: usize,
    ) -> Option<StructuredWarning> {
        self.page_damage
            .get(&number)
            .cloned()
            .or_else(|| self.preserved.warning(doc, id, number))
    }

    pub fn page_count(&self) -> usize {
        self.all_source_page_ids.len()
    }
}

/// Loads, decrypts, and sanitizes a PDF once so callers (such as batch signature ZIP export)
/// can impose multiple signatures without re-parsing the full source PDF `N` times.
pub fn load_pdf_for_imposition(source_pdf: &[u8]) -> Result<LoadedPdf, ImposeError> {
    let mut loaded = prepare_pdf_for_imposition(source_pdf)?;
    loaded.preserved = contents::PreservedStreams::new(&loaded.doc, &loaded.all_source_page_ids);
    Ok(loaded)
}

/// Quire's own typeset pages need the same geometry and pruning, without a
/// second pass over the streams Quire just encoded.
pub(crate) fn prepare_pdf_for_imposition(source_pdf: &[u8]) -> Result<LoadedPdf, ImposeError> {
    let mut doc = load_and_decrypt_pdf(source_pdf)?;
    let page_map: BTreeMap<u32, ObjectId> = doc.get_pages();
    if page_map.is_empty() {
        return Err(ImposeError::EmptyDocument);
    }

    let initial_page_ids: Vec<ObjectId> = page_map.into_values().collect();
    let original_object_ids: HashSet<ObjectId> = doc.objects.keys().copied().collect();
    let contents = PageContents::inspect(&doc, &initial_page_ids);
    let all_source_page_ids =
        prepare_page_contents(&mut doc, initial_page_ids, &original_object_ids, &contents)?;
    let source_objects = SourceObjects::capture(&doc);
    let shared_resource_ids = collect_shared_resource_ids(&doc, &all_source_page_ids);
    let sizes: Vec<_> = all_source_page_ids
        .iter()
        .map(|&pid| effective_page_size_pt(&doc, pid).ok())
        .collect();
    let dominant_page_size_pt = dominant_page_size_pt(sizes.iter().flatten().copied());
    let page_sizes_mm = match dominant_page_size_pt {
        Some(reference) if sizes.iter().flatten().any(|size| *size != reference) => sizes
            .into_iter()
            .map(|size| {
                // A damaged page still fails conversion if requested. Keep
                // its slot here so later page numbers never shift.
                let (w, h) = size.unwrap_or(reference);
                (w / MM_TO_PT, h / MM_TO_PT)
            })
            .collect(),
        _ => Vec::new(),
    };

    Ok(LoadedPdf {
        doc,
        all_source_page_ids,
        dominant_page_size_pt,
        page_sizes_mm,
        facing_margins_mm: None,
        head_foot_clear_mm: None,
        edge_art_pages: Vec::new(),
        blank_pages: Vec::new(),
        page_damage: contents.damage,
        preserved: contents::PreservedStreams::default(),
        document_damage: pdf_tail_warning(source_pdf).into_iter().collect(),
        source_objects,
        shared_resource_ids,
        raw_len: source_pdf.len(),
    })
}

/// Extracts an ordered subset of distinct 1-based pages from a PDF into a compact standalone PDF,
/// preserving exact trim/media boxes, fonts, images, and vector streams for single-page test prints.
pub fn extract_pdf_pages(
    source_pdf: &[u8],
    pages_1based: &[usize],
) -> Result<Vec<u8>, ImposeError> {
    extract_pdf_pages_with_warnings(
        load_pdf_for_imposition(source_pdf)?,
        pages_1based,
        &mut Vec::new(),
    )
}

/// Zero-clone extraction of a 1-based page subset from a pre-loaded [`LoadedPdf`] using
/// [`crate::impose::pdf_writer::PdfOverlay`] and shared `/Resources` pruning.
pub(crate) fn extract_pdf_pages_from_loaded(
    loaded: &LoadedPdf,
    pages_1based: &[usize],
    warnings: &mut Vec<StructuredWarning>,
) -> Result<Vec<u8>, ImposeError> {
    if pages_1based.is_empty() {
        return Err(ImposeError::InvalidOption(
            "pages_1based must contain at least one page".into(),
        ));
    }
    warnings.extend(loaded.document_damage.iter().cloned());
    let total = loaded.page_count();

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
        let id = loaded.all_source_page_ids[p - 1];
        warnings.extend(loaded.page_warning(&loaded.doc, id, p));
        kept_ids.push(id);
    }

    let doc = &loaded.doc;
    let is_subset = kept_ids.len() < total;
    let mut overlay = crate::impose::pdf_writer::PdfOverlay::new(doc);
    let mut hoisted_parent_resources: HashMap<ObjectId, ObjectId> = HashMap::new();
    let pages_root_id = overlay.new_object_id();
    let mut new_page_ids = Vec::with_capacity(kept_ids.len());

    for (&pid, &number) in kept_ids.iter().zip(pages_1based) {
        let mut page_dict = doc.get_dictionary(pid)?.clone();
        // Materialize inherited MediaBox/CropBox/Rotate before detaching from source /Pages tree.
        for key in [b"MediaBox".as_slice(), b"CropBox", b"Rotate"] {
            if let Some((owner, value)) = resolve_inherited_obj(doc, pid, key)?
                && owner != pid
            {
                page_dict.set(key, value.clone());
            }
        }
        let base_resources = resolve_page_resources_for_overlay(
            doc,
            &mut overlay,
            &mut hoisted_parent_resources,
            pid,
            is_subset,
            &loaded.shared_resource_ids,
            &loaded.source_objects,
        )?;

        let rotation = resolve_page_rotate(doc, pid)?;
        let mut alloc = |obj: Object| overlay.add_object(obj);
        let annots = annotations::collect_printable_annots(
            doc,
            &mut alloc,
            pid,
            number,
            rotation,
            &base_resources,
            &loaded.source_objects,
            warnings,
        );
        if annots.is_empty() {
            page_dict.set("Resources", base_resources);
        } else {
            let mut merged_res = overlay
                .dereference_dict(&base_resources)
                .cloned()
                .unwrap_or_default();
            let mut overlay_ops = String::from("\nQ\n");
            annots.paint(doc, &mut merged_res, &mut overlay_ops)?;
            let mut streams =
                vec![overlay.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()))];
            streams.extend(doc.get_page_contents(pid));
            streams
                .push(overlay.add_object(Stream::new(Dictionary::new(), overlay_ops.into_bytes())));
            page_dict.set("Resources", merged_res);
            page_dict.set(
                "Contents",
                Object::Array(streams.into_iter().map(Object::Reference).collect()),
            );
        }
        page_dict.set("Parent", Object::Reference(pages_root_id));
        page_dict.remove(b"Annots");
        let new_pid = overlay.add_object(Object::Dictionary(page_dict));
        new_page_ids.push(new_pid);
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
    overlay.insert(pages_root_id, Object::Dictionary(pages_dict));

    let print = preferences::for_print(None, preferences::page_direction(doc));
    let trailer = reparent_catalog_in_overlay(&mut overlay, doc, pages_root_id, print)?;
    let mut out = Vec::with_capacity(16_384);
    overlay.write_to(&trailer, &doc.version, &mut out)?;
    Ok(out)
}

/// Reparents the PDF catalog in `overlay` without cloning `doc`, stripping stale outlines,
/// destinations, actions, and AcroForm references.
pub(crate) fn reparent_catalog_in_overlay(
    overlay: &mut crate::impose::pdf_writer::PdfOverlay<'_>,
    doc: &Document,
    pages_root_id: ObjectId,
    viewer_prefs: Dictionary,
) -> Result<Dictionary, ImposeError> {
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|e| ImposeError::InvalidStructure(format!("missing PDF catalog: {e}")))?;
    let mut catalog = doc
        .get_dictionary(catalog_id)
        .map_err(|e| ImposeError::InvalidStructure(format!("missing PDF catalog: {e}")))?
        .clone();
    catalog.set("Pages", Object::Reference(pages_root_id));
    catalog.set("ViewerPreferences", viewer_prefs);
    for drop_key in [
        b"Outlines".as_slice(),
        b"StructTreeRoot",
        b"PageLabels",
        b"Dests",
        b"OpenAction",
        b"AcroForm",
    ] {
        catalog.remove(drop_key);
    }
    let mut indirect_names_id: Option<ObjectId> = None;
    match catalog.get_mut(b"Names") {
        Ok(Object::Dictionary(names_dict)) => {
            names_dict.remove(b"Dests");
            if names_dict.is_empty() {
                catalog.remove(b"Names");
            }
        }
        Ok(Object::Reference(id)) => {
            indirect_names_id = Some(*id);
        }
        _ => {}
    }
    if let Some(names_id) = indirect_names_id {
        if let Ok(names_dict) = doc.get_dictionary(names_id) {
            let mut stripped = names_dict.clone();
            stripped.remove(b"Dests");
            if stripped.is_empty() {
                catalog.remove(b"Names");
            } else {
                let new_names_id = overlay.add_object(Object::Dictionary(stripped));
                catalog.set("Names", Object::Reference(new_names_id));
            }
        } else {
            catalog.remove(b"Names");
        }
    }
    let new_catalog_id = overlay.add_object(Object::Dictionary(catalog));
    let mut trailer = doc.trailer.clone();
    trailer.set("Root", Object::Reference(new_catalog_id));
    Ok(trailer)
}

pub(crate) fn extract_pdf_pages_with_warnings(
    loaded: LoadedPdf,
    pages_1based: &[usize],
    warnings: &mut Vec<StructuredWarning>,
) -> Result<Vec<u8>, ImposeError> {
    extract_pdf_pages_from_loaded(&loaded, pages_1based, warnings)
}

fn nullify_dangling_references(doc: &mut Document, existing: &HashSet<ObjectId>) {
    fn rewrite(
        obj: &mut Object,
        existing: &HashSet<ObjectId>,
        nulls: &HashSet<ObjectId>,
        depth: usize,
    ) {
        if depth > 64 {
            return;
        }
        match obj {
            Object::Reference(id) if !existing.contains(id) => {
                *obj = Object::Null;
            }
            Object::Array(items) => {
                for item in items {
                    rewrite(item, existing, nulls, depth + 1);
                }
            }
            Object::Dictionary(dict) => {
                // An explicitly null annotation layer means no condition. A
                // broken reference must still reach the unreadable-layer guard.
                if dict.has(b"OC")
                    && let Ok(layer) = dict.get(b"OC")
                    && dict.has(b"Rect")
                    && dict.has(b"Subtype")
                    && (matches!(layer, Object::Null)
                        || matches!(layer, Object::Reference(id) if nulls.contains(id)))
                {
                    dict.remove(b"OC");
                }
                for (_, val) in dict.iter_mut() {
                    rewrite(val, existing, nulls, depth + 1);
                }
            }
            Object::Stream(st) => {
                for (_, val) in st.dict.iter_mut() {
                    rewrite(val, existing, nulls, depth + 1);
                }
            }
            _ => {}
        }
    }
    let nulls = doc
        .objects
        .iter()
        .filter_map(|(&id, value)| matches!(value, Object::Null).then_some(id))
        .collect();
    for obj in doc.objects.values_mut() {
        rewrite(obj, existing, &nulls, 0);
    }
    for (_, val) in doc.trailer.iter_mut() {
        rewrite(val, existing, &nulls, 0);
    }
}

pub(crate) fn resolve_int_obj(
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

pub(crate) fn resolve_name_obj<'a>(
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

// ISO 32000-1 §§7.3.9–10. A dictionary entry resolving to null is absent.
// Keep the original reference, including malformed values such as cycles.
fn non_null_entry<'a>(doc: &Document, dict: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let value = dict.get(key).ok()?;
    match doc.dereference(value) {
        Ok((_, Object::Null)) | Err(lopdf::Error::ObjectNotFound(_)) => None,
        _ => Some(value),
    }
}

fn resolve_inherited_obj<'a>(
    doc: &'a Document,
    mut id: ObjectId,
    key: &[u8],
) -> Result<Option<(ObjectId, &'a Object)>, ImposeError> {
    let mut visited = HashSet::new();
    while visited.insert(id) {
        if visited.len() > PAGE_TREE_DEPTH {
            return Err(ImposeError::PageTreeLimit);
        }
        let Ok(dict) = doc.get_dictionary(id) else {
            break;
        };
        if let Some(value) = non_null_entry(doc, dict, key) {
            return Ok(Some((id, value)));
        }
        let Ok(parent) = dict.get(b"Parent").and_then(Object::as_reference) else {
            break;
        };
        id = parent;
    }
    Ok(None)
}

/// Resolves a page's effective `/Resources` object for inclusion in a [`PdfOverlay`].
///
/// - On subset exports, prunes heavy shared/inherited `/Resources` down to entries actually used
///   by `page_id` and its printable annotations.
/// - Otherwise, when `/Resources` is a non-empty inline dictionary inherited from an ancestor
///   `/Pages` node, hoists it once into `overlay` so sibling pages/forms share one indirect
///   reference instead of duplicating the dictionary.
pub(crate) fn resolve_page_resources_for_overlay(
    doc: &Document,
    overlay: &mut crate::impose::pdf_writer::PdfOverlay<'_>,
    hoisted_parent_resources: &mut HashMap<ObjectId, ObjectId>,
    page_id: ObjectId,
    is_subset: bool,
    shared_resource_ids: &HashSet<ObjectId>,
    objects: &SourceObjects,
) -> Result<Object, ImposeError> {
    let Some((owner, res_obj)) = resolve_inherited_obj(doc, page_id, b"Resources")? else {
        return Ok(Object::Dictionary(Dictionary::new()));
    };
    let is_shared_res = owner != page_id
        || matches!(res_obj, Object::Reference(rid) if shared_resource_ids.contains(rid));
    if is_subset
        && is_shared_res
        && let Some(ap_streams) = annotations::collect_annot_ap_streams(doc, page_id, objects)
        && let Some(pruned) = crate::impose::resources::prune_shared_page_resources(
            doc,
            page_id,
            res_obj,
            &ap_streams,
            objects,
        )
    {
        return Ok(pruned);
    }
    if owner != page_id && matches!(res_obj, Object::Dictionary(d) if !d.is_empty()) {
        let hoisted_id = *hoisted_parent_resources
            .entry(owner)
            .or_insert_with(|| overlay.add_object(res_obj.clone()));
        return Ok(Object::Reference(hoisted_id));
    }
    Ok(res_obj.clone())
}

/// Use the same decimal coordinates that lopdf writes into the output PDF.
/// Widening an f32 directly can change a narrow box at a large offset by
/// several millimetres once the page's UserUnit is applied.
pub(crate) fn pdf_number(value: &Object) -> Option<f64> {
    match value {
        Object::Integer(n) => Some(*n as f64),
        Object::Real(n) if n.fract() == 0. && n.abs() <= 16_777_216. => Some(f64::from(*n)),
        Object::Real(n) if n.is_finite() => n.to_string().parse().ok(),
        _ => None,
    }
}

pub(crate) fn parse_pdf_rect(
    doc: &Document,
    obj: &Object,
    name: &str,
) -> Result<[f64; 4], ImposeError> {
    let arr = match obj {
        Object::Array(a) => a,
        Object::Reference(r) => doc.get_object(*r).and_then(Object::as_array)?,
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
        out[i] = pdf_number(resolved)
            .ok_or_else(|| ImposeError::InvalidStructure(format!("invalid {name} coordinate")))?;
    }
    let x0 = out[0].min(out[2]);
    let y0 = out[1].min(out[3]);
    let x1 = out[0].max(out[2]);
    let y1 = out[1].max(out[3]);
    Ok([x0, y0, x1, y1])
}

fn intersect_rects(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let ix0 = a[0].max(b[0]);
    let iy0 = a[1].max(b[1]);
    let ix1 = a[2].min(b[2]);
    let iy1 = a[3].min(b[3]);
    (ix1 > ix0 && iy1 > iy0).then_some([ix0, iy0, ix1, iy1])
}

/// Resolves the page's visible finished-trim rectangle: prefers page `/TrimBox` (clipped inside
/// inherited `/CropBox` ∩ `/MediaBox`) so print-ready PDFs with bleed impose at true trim size,
/// falling back to `/CropBox` ∩ `/MediaBox` and finally `/MediaBox`.
fn resolve_visible_box(doc: &Document, page_id: ObjectId) -> Result<[f64; 4], ImposeError> {
    let (_, media_obj) = resolve_inherited_obj(doc, page_id, b"MediaBox")?
        .ok_or_else(|| ImposeError::InvalidStructure("page missing MediaBox".into()))?;
    let mut visible = parse_pdf_rect(doc, media_obj, "MediaBox")?;
    if let Some((_, crop_obj)) = resolve_inherited_obj(doc, page_id, b"CropBox")?
        && let Ok(crop) = parse_pdf_rect(doc, crop_obj, "CropBox")
        && let Some(inter) = intersect_rects(visible, crop)
    {
        visible = inter;
    }
    if let Ok(page_dict) = doc.get_dictionary(page_id)
        && let Ok(trim_obj) = page_dict.get(b"TrimBox")
        && let Ok(trim) = parse_pdf_rect(doc, trim_obj, "TrimBox")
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
    pdf_number(resolved)
        .filter(|v| (0.001..=75_000.0).contains(v))
        .unwrap_or(1.)
}

/// Resolves inherited `/Rotate` normalized to `0`, `90`, `180`, or `270` degrees clockwise.
fn resolve_page_rotate(doc: &Document, page_id: ObjectId) -> Result<i64, ImposeError> {
    let Some((_, obj)) = resolve_inherited_obj(doc, page_id, b"Rotate")? else {
        return Ok(0);
    };
    let Ok((_, resolved)) = doc.dereference(obj) else {
        return Ok(0);
    };
    let deg = match resolved {
        Object::Integer(v) => *v,
        Object::Real(v) => v.round() as i64,
        _ => return Ok(0),
    };
    let norm = deg.rem_euclid(360);
    Ok(match norm {
        90 | 180 | 270 => norm,
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};

    #[test]
    fn page_lookup_limit_applies_per_key_and_keeps_the_failed_operation() {
        use crate::archive::ArchiveError;
        use crate::error::{ErrorCode, SessionError};

        let mut doc = Document::new();
        let mut id = doc.add_object(dictionary! { "Rotate" => 90 });
        for _ in 1..PAGE_TREE_DEPTH {
            id = doc.add_object(dictionary! { "Parent" => id });
        }
        assert_eq!(resolve_page_rotate(&doc, id).unwrap(), 90);
        let leaf = doc.add_object(dictionary! { "Parent" => id, "Resources" => Dictionary::new() });
        assert!(
            resolve_inherited_obj(&doc, leaf, b"Resources")
                .unwrap()
                .is_some()
        );
        let error = || resolve_page_rotate(&doc, leaf).unwrap_err();
        for (code, err) in [
            (ErrorCode::PdfImportFailed, SessionError::PdfImport(error())),
            (ErrorCode::ImposeFailed, SessionError::Impose(error())),
            (
                ErrorCode::ArchiveFailed,
                SessionError::Archive(ArchiveError::InvalidPdf(error())),
            ),
        ] {
            let detail = err.to_structured();
            assert_eq!(detail.code, code);
            assert_eq!(detail.reason, Some(ErrorReason::PdfPageTreeLimit));
            assert_eq!(detail.limit, Some(PAGE_TREE_DEPTH as u64));
            assert_eq!(detail.causes.last(), Some(&error().to_string()));
        }
    }

    #[test]
    fn sparse_object_numbers_cannot_redirect_missing_content_to_a_new_object()
    -> Result<(), ImposeError> {
        for highest in [PDF_RENUMBER_AT_ID - 1, PDF_RENUMBER_AT_ID] {
            let mut doc = Document::new();
            let root = doc.new_object_id();
            let ink = (highest, 0);
            let missing = (highest + 1, 0);
            let page = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => root,
                "Contents" => vec![Object::Reference(ink), missing.into(), Object::Reference((u32::MAX,0))],
            });
            doc.set_object(
                root,
                dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1},
            );
            let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
            doc.trailer.set("Root", catalog);
            doc.set_object(ink, Stream::new(Dictionary::new(), b"q Q".to_vec()));
            doc.max_id = highest;
            let existing = doc.objects.keys().copied().collect();
            let contents = PageContents::inspect(&doc, &[page]);
            assert_eq!(contents.damage[&1].page, Some(1));
            let pages = prepare_page_contents(&mut doc, vec![page], &existing, &contents)?;
            let streams = doc.get_page_contents(pages[0]);
            assert_eq!(streams.len(), 1);
            assert_eq!(doc.get_object(streams[0])?.as_stream()?.content, b"q Q");
            assert_eq!(streams[0] != ink, highest >= PDF_RENUMBER_AT_ID);
        }
        Ok(())
    }
}

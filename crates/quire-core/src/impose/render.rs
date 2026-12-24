#[cfg(test)]
use std::collections::VecDeque;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as IoWrite;

use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::{RangeViolation, SessionError};
use crate::model::{
    DEFAULT_PAPER_CALIPER_MM, DuplexMode, ImpositionFormat, ImpositionSpec, MarkTone,
    SewingMarkStyle, SewingMarksMode, SignaturePlan,
};
use crate::pdf::{
    ImposeError, LoadedPdf, SourceObjects, VisiblePage,
    annotations::collect_printable_annots,
    contents::{PageStreamBytes, page_stream_borrowed},
    load_pdf_for_imposition,
    preferences::PrintFile,
    reparent_catalog_in_overlay, resolve_page_resources_for_overlay,
};
#[cfg(test)]
use crate::policy::PAGE_TREE_DEPTH;

use super::fold::{SheetSide, sides_for_print};
use super::geometry::{MarkLine, SourceFit, compute_sheet_marks_mm};
use super::pdf_writer::{PdfOverlay, fast_compressed_stream};
use super::placement::PlacementGrid;
use super::plan::{checked_signature_plan, imposition_plan_structured_warnings};
use super::preflight::{
    PageSource, PlacementChecks, PrintGuides, TypesetInk, creep_limit_warning, print_guides,
};
use super::{MM_TO_PT, mark_warnings};

#[derive(serde::Serialize)]
pub struct ImposedResult {
    #[serde(skip_serializing)]
    pub pdf_bytes: Vec<u8>,
    pub plan: SignaturePlan,
    pub output_pdf_pages: usize,
    /// Placement scale factor (`1.0` = true 1:1 print; `< 1.0` shrunk, `> 1.0` enlarged under `fit`).
    pub scale_factor: f64,
    /// Actionable imposition warnings (e.g. non-1:1 scaling on US Letter or oversized trim).
    pub warnings: Vec<String>,
    /// Machine-readable structured counterpart to `warnings` emitted directly at the source.
    pub structured_warnings: Vec<StructuredWarning>,
}

fn ensure_pages_visible(warnings: &[StructuredWarning]) -> Result<(), SessionError> {
    for warning in warnings {
        if !warning.hidden_page_signatures().is_empty() {
            let location = warning
                .page
                .map_or_else(String::new, |p| format!("Page {p}. "));
            return Err(SessionError::Rejected {
                reason: crate::error::ErrorReason::PageHidden,
                message: format!("{location}{}", warning.message),
            });
        }
    }
    Ok(())
}

impl ImposedResult {
    /// The sheet preview is still useful for diagnosis. A final file must
    /// contain every selected source rectangle on the requested print pass.
    pub fn ensure_pages_visible(&self) -> Result<(), SessionError> {
        ensure_pages_visible(&self.structured_warnings)
    }

    pub(crate) fn push_structured_warning(&mut self, warning: StructuredWarning) {
        self.warnings.push(warning.message.clone());
        self.structured_warnings.push(warning);
    }
}

struct FormPage {
    xobj_id: ObjectId,
    source: VisiblePage,
}

/// Pure-Rust vector PDF imposer supporting Folio (2-up), Quarto (4-up), Octavo (8-up), and Sextodecimo (16-up).
///
/// Converts source pages into Form XObjects *in place* inside the loaded `lopdf::Document`
/// so fonts, images, and color spaces remain single shared PDF objects with minimal RAM overhead.
///
/// Stateless entry point without a volume: `creep_mode: auto` assumes `DEFAULT_PAPER_CALIPER_MM`.
pub fn impose_folio_pdf(
    source_pdf: &[u8],
    spec: &ImpositionSpec,
) -> Result<ImposedResult, ImposeError> {
    impose_pdf_with_options(source_pdf, spec, DEFAULT_PAPER_CALIPER_MM, None)
}

/// Pure-Rust vector PDF imposer with optional 1-based `signature_index` to export a single
/// signature while preserving exact global page numbers, creep, and stepped collation positions.
/// `paper_caliper_mm` is the volume's leaf thickness; it sets the creep when `creep_mode` is `auto`.
pub fn impose_pdf_with_options(
    source_pdf: &[u8],
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    spec.validate()
        .map_err(|e| ImposeError::InvalidOption(e.to_string()))?;
    let loaded = load_pdf_for_imposition(source_pdf)?;
    impose_owned_pdf_with_options(loaded, spec, paper_caliper_mm, signature_index)
}

/// Imposes a pre-loaded PDF (`load_pdf_for_imposition`) for all signatures or a single
/// 1-based `signature_index` using the zero-clone streaming 64-bit PDF writer.
pub fn impose_loaded_pdf_with_options(
    loaded: &LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    ImpositionJob::new(loaded, spec, paper_caliper_mm)?.render(signature_index)
}

/// Imposes a pre-loaded PDF directly into any `impl Write` (e.g., `BufWriter<File>` on native)
/// without cloning `loaded.doc` or buffering the full output PDF in RAM.
pub(crate) fn impose_loaded_pdf_to_writer<W: IoWrite>(
    loaded: &LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
    out: &mut W,
) -> Result<ImposedResult, ImposeError> {
    ImpositionJob::new(loaded, spec, paper_caliper_mm)?.render_to_writer(signature_index, out)
}

/// Imposes an owned pre-loaded PDF without cloning `loaded.doc`.
pub(crate) fn impose_owned_pdf_with_options(
    loaded: LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    ImpositionJob::new(&loaded, spec, paper_caliper_mm)?.render(signature_index)
}

/// Imposes a test print, whose `spec` the session rewrote for one sample sheet.
/// Its file records that it is a test print.
pub(crate) fn impose_test_print(
    loaded: &LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
) -> Result<ImposedResult, ImposeError> {
    let job = ImpositionJob {
        test_print: true,
        ..ImpositionJob::new(loaded, spec, paper_caliper_mm)?
    };
    job.render(None)
}

#[cfg(test)]
fn push_object_refs(
    obj: &Object,
    queue: &mut VecDeque<ObjectId>,
    annot_parents: &mut VecDeque<ObjectId>,
    depth: usize,
) {
    if depth > 64 {
        return;
    }
    match obj {
        Object::Reference(id) => queue.push_back(*id),
        Object::Array(items) => {
            for item in items {
                push_object_refs(item, queue, annot_parents, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            let is_annot = dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Annot")
                || (dict.get(b"Subtype").is_ok() && dict.get(b"Rect").is_ok());
            for (k, val) in dict.iter() {
                // Skip cross-page navigation links on annotations so a link on page 1 never
                // pulls unreferenced sibling pages into a single-signature subset, while keeping
                // `/AP` appearance streams intact for printable annotation flattening and routing
                // split widget `/Parent` refs to stripped field cloning.
                if is_annot {
                    if matches!(k.as_slice(), b"P" | b"Dest" | b"A" | b"AA" | b"Popup") {
                        continue;
                    }
                    if k.as_slice() == b"Parent" {
                        if let Object::Reference(parent_id) = val {
                            annot_parents.push_back(*parent_id);
                        }
                        continue;
                    }
                }
                push_object_refs(val, queue, annot_parents, depth + 1);
            }
        }
        Object::Stream(stream) => {
            for (_, val) in stream.dict.iter() {
                push_object_refs(val, queue, annot_parents, depth + 1);
            }
        }
        _ => {}
    }
}

/// Clones a split AcroForm widget's indirect `/Parent` chain as stripped field dictionaries
/// (omitting `/Kids`, `/P`, `/Pages`, `/Page`, and action/destination links so sibling widgets on
/// excluded pages are never pulled in) while retaining `/F` (including indirect `/F` refs) and
/// inheritable widget attributes needed for printing.
#[cfg(test)]
fn clone_annot_parent_chain(
    src: &Document,
    dst: &mut Document,
    start_id: ObjectId,
    visited: &mut HashSet<ObjectId>,
    queue: &mut VecDeque<ObjectId>,
    annot_parents: &mut VecDeque<ObjectId>,
) {
    let mut parent_cursor = Some(start_id);
    let mut hops = 0usize;
    while let Some(pid) = parent_cursor {
        hops += 1;
        if hops > 64 || visited.contains(&pid) {
            break;
        }
        let Ok(Object::Dictionary(pdict)) = src.get_object(pid) else {
            break;
        };
        if matches!(
            pdict.get(b"Type").and_then(Object::as_name).ok(),
            Some(b"Page" | b"Pages")
        ) {
            break;
        }
        visited.insert(pid);
        let next_parent = pdict.get(b"Parent").and_then(Object::as_reference).ok();
        let mut pstripped = pdict.clone();
        for drop_key in [
            b"Kids".as_slice(),
            b"P",
            b"Pages",
            b"Page",
            b"A",
            b"AA",
            b"Dest",
            b"Popup",
        ] {
            pstripped.remove(drop_key);
        }
        let next_is_page_tree = next_parent.is_some_and(|np| {
            matches!(
                src.get_object(np)
                    .ok()
                    .and_then(|o| o.as_dict().ok())
                    .and_then(|d| d.get(b"Type").ok())
                    .and_then(|o| o.as_name().ok()),
                Some(b"Page" | b"Pages")
            )
        });
        if hops >= 64 || next_is_page_tree {
            pstripped.remove(b"Parent");
            parent_cursor = None;
        } else {
            parent_cursor = next_parent;
        }
        for (k, v) in pstripped.iter() {
            if k != b"Parent" {
                push_object_refs(v, queue, annot_parents, 0);
            }
        }
        dst.objects.insert(pid, Object::Dictionary(pstripped));
    }
}

/// Clones only the catalog, trailer metadata, referenced pages, their inherited `/Parent`
/// dictionaries (without `/Kids`), and every indirect object reachable from them so single-
/// signature and partial-range exports do not duplicate every unreferenced image in a large PDF.
#[cfg(test)]
fn clone_doc_for_pages(src: &Document, keep_page_ids: &[ObjectId]) -> Document {
    let mut dst = Document::with_version(&src.version);
    dst.trailer = src.trailer.clone();
    dst.max_id = src.max_id;

    let mut visited: HashSet<ObjectId> = HashSet::with_capacity(keep_page_ids.len() * 8 + 16);
    let mut queue: VecDeque<ObjectId> = VecDeque::with_capacity(keep_page_ids.len() * 8 + 16);
    let mut annot_parents: VecDeque<ObjectId> = VecDeque::new();

    // Seed non-Root trailer references (e.g. /Info, /Encrypt).
    let root_id = src.trailer.get(b"Root").and_then(Object::as_reference).ok();
    for (key, val) in src.trailer.iter() {
        if key == b"Root" {
            continue;
        }
        push_object_refs(val, &mut queue, &mut annot_parents, 0);
    }

    // Seed Catalog without descending into un-imposed /Pages, /Outlines, /StructTreeRoot,
    // /Names -> /Dests, etc.
    if let Some(catalog_id) = root_id
        && let Ok(Object::Dictionary(cat)) = src.get_object(catalog_id)
    {
        let mut stripped = cat.clone();
        for drop_key in [
            b"Pages".as_slice(),
            b"Outlines",
            b"StructTreeRoot",
            b"PageLabels",
            b"Dests",
            b"OpenAction",
            b"AcroForm",
        ] {
            stripped.remove(drop_key);
        }
        let mut indirect_names_id: Option<ObjectId> = None;
        match stripped.get_mut(b"Names") {
            Ok(Object::Dictionary(names_dict)) => {
                names_dict.remove(b"Dests");
                if names_dict.is_empty() {
                    stripped.remove(b"Names");
                }
            }
            Ok(Object::Reference(id)) => {
                indirect_names_id = Some(*id);
            }
            _ => {}
        }
        if let Some(names_id) = indirect_names_id {
            if let Ok(Object::Dictionary(names_dict)) = src.get_object(names_id) {
                let mut stripped_names = names_dict.clone();
                stripped_names.remove(b"Dests");
                if stripped_names.is_empty() {
                    stripped.remove(b"Names");
                } else {
                    for (_, val) in stripped_names.iter() {
                        push_object_refs(val, &mut queue, &mut annot_parents, 0);
                    }
                    visited.insert(names_id);
                    dst.objects
                        .insert(names_id, Object::Dictionary(stripped_names));
                }
            } else {
                stripped.remove(b"Names");
            }
        }
        for (_, val) in stripped.iter() {
            push_object_refs(val, &mut queue, &mut annot_parents, 0);
        }
        visited.insert(catalog_id);
        dst.objects.insert(catalog_id, Object::Dictionary(stripped));
    }

    // Seed each kept /Page (retaining /Annots for printable annotation flattening while skipping
    // cross-page navigation links and cloning split widget /Parent chains stripped of /Kids and
    // page back-references) and its page-tree /Parent chain (without /Kids so sibling pages are
    // never pulled in, while inherited /Resources, /MediaBox, /CropBox, /Rotate stay).
    for &page_id in keep_page_ids {
        if let Ok(Object::Dictionary(page_dict)) = src.get_object(page_id) {
            let mut parent_cursor = page_dict.get(b"Parent").and_then(Object::as_reference).ok();
            let mut hops = 0usize;
            while let Some(pid) = parent_cursor {
                hops += 1;
                if hops >= PAGE_TREE_DEPTH || !visited.insert(pid) {
                    break;
                }
                if let Ok(Object::Dictionary(pdict)) = src.get_object(pid) {
                    parent_cursor = pdict.get(b"Parent").and_then(Object::as_reference).ok();
                    let mut pstripped = pdict.clone();
                    pstripped.remove(b"Kids");
                    for (k, v) in pstripped.iter() {
                        if k != b"Parent" {
                            push_object_refs(v, &mut queue, &mut annot_parents, 0);
                        }
                    }
                    dst.objects.insert(pid, Object::Dictionary(pstripped));
                } else {
                    break;
                }
            }

            if visited.insert(page_id) {
                let page_copy = page_dict.clone();
                for (k, v) in page_copy.iter() {
                    if k != b"Parent" {
                        push_object_refs(v, &mut queue, &mut annot_parents, 0);
                    }
                }
                dst.objects.insert(page_id, Object::Dictionary(page_copy));
            }
        }
    }

    loop {
        if let Some(pid) = annot_parents.pop_front() {
            clone_annot_parent_chain(
                src,
                &mut dst,
                pid,
                &mut visited,
                &mut queue,
                &mut annot_parents,
            );
            continue;
        }
        let Some(id) = queue.pop_front() else {
            break;
        };
        if !visited.insert(id) {
            continue;
        }
        if let Ok(obj) = src.get_object(id) {
            push_object_refs(obj, &mut queue, &mut annot_parents, 0);
            dst.objects.insert(id, obj.clone());
        }
    }

    dst
}

/// Validates `signature_index` (1-based) against the total number of planned signatures,
/// returning a structured [`RangeViolation`] when out of range.
pub(crate) fn validate_signature_index_range(
    num_sigs: usize,
    signature_index: Option<usize>,
) -> Result<(), RangeViolation> {
    if let Some(sig_1based) = signature_index
        && (sig_1based == 0 || sig_1based > num_sigs)
    {
        return Err(RangeViolation {
            field: "signature_index".into(),
            min: 1.0,
            max: num_sigs as f64,
            unit: None,
            got: sig_1based as f64,
        });
    }
    Ok(())
}

/// Validates `spec.page_range` and `signature_index` against a document's `total_pages` so
/// session-level callers return a typed [`SessionError::OutOfRange`] on upper-bound overflow.
pub(crate) fn check_impose_signature_index(
    total_pages: usize,
    spec: &ImpositionSpec,
    signature_index: Option<usize>,
) -> Result<(), SessionError> {
    let plan = checked_signature_plan(total_pages, spec)
        .map_err(|warning| ImposeError::InvalidOption(warning.message))?;
    let num_sigs = plan.sheets_per_sig.len().max(1);
    validate_signature_index_range(num_sigs, signature_index).map_err(SessionError::OutOfRange)
}

/// Selection, signature plan and cut safety stay fixed across a batch of reprints.
pub(crate) struct ImpositionJob<'a> {
    loaded: &'a LoadedPdf,
    source: PageSource<'a>,
    spec: &'a ImpositionSpec,
    paper_caliper_mm: f64,
    plan: SignaturePlan,
    plan_warnings: Vec<StructuredWarning>,
    guides: PrintGuides<'a>,
    test_print: bool,
}

impl<'a> ImpositionJob<'a> {
    pub(crate) fn new(
        loaded: &'a LoadedPdf,
        spec: &'a ImpositionSpec,
        paper_caliper_mm: f64,
    ) -> Result<Self, ImposeError> {
        spec.validate()
            .map_err(|e| ImposeError::InvalidOption(e.to_string()))?;

        let all_source_page_ids = &loaded.all_source_page_ids;
        let total_pages = all_source_page_ids.len();
        let plan = checked_signature_plan(total_pages, spec)
            .map_err(|warning| ImposeError::InvalidOption(warning.message))?;
        if plan.logical_pages == 0 {
            return Err(ImposeError::InvalidOption(
                "page_range selected 0 pages".into(),
            ));
        }

        let plan_warnings =
            imposition_plan_structured_warnings(total_pages, spec, &plan, &loaded.blank_pages);
        let source = PageSource {
            nominal: loaded
                .dominant_page_size_pt
                .map(|(w, h)| (w / MM_TO_PT, h / MM_TO_PT)),
            upright: false,
            margins: loaded.facing_margins_mm,
            ink: loaded.head_foot_clear_mm.map(|head_foot| TypesetInk {
                head_foot,
                art_pages: &loaded.edge_art_pages,
            }),
            sizes: &loaded.page_sizes_mm,
            blank_pages: &loaded.blank_pages,
        };
        let guides = print_guides(spec, paper_caliper_mm, &plan, source, None);
        Ok(Self {
            loaded,
            source,
            spec,
            paper_caliper_mm,
            plan,
            plan_warnings,
            guides,
            test_print: false,
        })
    }

    pub(crate) fn signature_count(&self) -> usize {
        self.plan.sheets_per_sig.len().max(1)
    }

    /// Streams each signature directly into a caller-provided writer (e.g. a `ZipWriter<File>` on
    /// disk) with zero per-signature output buffering in RAM.
    pub(crate) fn render_signatures_streaming(
        &self,
        mut write_member: impl FnMut(
            usize,
            Vec<StructuredWarning>,
            &dyn Fn(&mut dyn IoWrite) -> Result<(), ImposeError>,
        ) -> Result<(), SessionError>,
    ) -> Result<Vec<StructuredWarning>, SessionError> {
        let mut checks = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
        for signature in 1..=self.signature_count() {
            // Prepare overlay & placement checks before opening the ZIP entry so hidden-page
            // errors abort cleanly without writing a partial member.
            let prepared =
                prepare_sheets_overlay(self, SheetSelection::Signature(signature), &mut checks)?;
            if checks.has_hidden_pages() {
                ensure_pages_visible(&checks.warnings(self.spec))?;
            }
            let version = &self.loaded.doc.version;
            let write_pdf = |out: &mut dyn IoWrite| -> Result<(), ImposeError> {
                prepared
                    .overlay
                    .write_to(&prepared.trailer, version, &mut { out })
            };
            write_member(signature, prepared.page_warnings, &write_pdf)?;
        }
        Ok(self.delivery_warnings(None, &checks))
    }

    fn render(self, signature_index: Option<usize>) -> Result<ImposedResult, ImposeError> {
        let mut checks = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
        let selection = match signature_index {
            Some(sig) => SheetSelection::Signature(sig),
            None => SheetSelection::All,
        };
        let sheets = render_sheets_vec(&self, selection, &mut checks)?;
        let mut structured_warnings = self.delivery_warnings(signature_index, &checks);
        structured_warnings.extend(sheets.page_warnings);
        Ok(ImposedResult {
            pdf_bytes: sheets.pdf_bytes,
            plan: self.plan,
            output_pdf_pages: sheets.output_pdf_pages,
            scale_factor: checks.scale(),
            warnings: structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect(),
            structured_warnings,
        })
    }

    fn render_to_writer<W: IoWrite>(
        self,
        signature_index: Option<usize>,
        out: &mut W,
    ) -> Result<ImposedResult, ImposeError> {
        let mut checks = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
        let selection = match signature_index {
            Some(sig) => SheetSelection::Signature(sig),
            None => SheetSelection::All,
        };
        let prepared = prepare_sheets_overlay(&self, selection, &mut checks)?;
        prepared
            .overlay
            .write_to(&prepared.trailer, &self.loaded.doc.version, out)?;
        let mut structured_warnings = self.delivery_warnings(signature_index, &checks);
        structured_warnings.extend(prepared.page_warnings);
        Ok(ImposedResult {
            pdf_bytes: Vec::new(),
            plan: self.plan,
            output_pdf_pages: prepared.output_pdf_pages,
            scale_factor: checks.scale(),
            warnings: structured_warnings
                .iter()
                .map(|w| w.message.clone())
                .collect(),
            structured_warnings,
        })
    }

    fn delivery_warnings(
        &self,
        signature_index: Option<usize>,
        checks: &PlacementChecks,
    ) -> Vec<StructuredWarning> {
        let mut warnings: Vec<_> = self
            .plan_warnings
            .iter()
            .filter_map(|warning| {
                let Some(requested) = signature_index else {
                    return Some(warning.clone());
                };
                match &warning.detail {
                    Some(WarningDetail::EmptySignaturePass {
                        signature,
                        backs_only,
                        additional_signatures,
                    }) => (*signature == requested
                        || additional_signatures.binary_search(&requested).is_ok())
                    .then(|| {
                        StructuredWarning::from(WarningDetail::EmptySignaturePass {
                            signature: requested,
                            backs_only: *backs_only,
                            additional_signatures: Vec::new(),
                        })
                        .on_page(warning.page)
                    }),
                    Some(WarningDetail::BlankSignatureSelection { signatures }) => {
                        signatures.binary_search(&requested).is_ok().then(|| {
                            StructuredWarning::from(WarningDetail::BlankSignatureSelection {
                                signatures: vec![requested],
                            })
                        })
                    }
                    _ => Some(warning.clone()),
                }
            })
            .collect();
        if let Some(turn) = checks.orientation_warning(self.spec) {
            // The sheet setting changes every signature. A reprint must not
            // recommend a turn that would shrink a different part of the book.
            let safe = signature_index.is_none() || self.source.sizes.is_empty() || {
                let mut full = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
                print_guides(
                    self.spec,
                    self.paper_caliper_mm,
                    &self.plan,
                    self.source,
                    Some(&mut full),
                );
                full.orientation_warning(self.spec).is_some()
            };
            if safe {
                warnings.push(turn);
            }
        }
        warnings.extend(self.guides.warning.clone());
        warnings.extend(mark_warnings(
            &self.guides.spec,
            self.source.nominal,
            false,
            self.signature_count(),
            signature_index,
        ));
        warnings.extend(checks.warnings(self.spec));
        warnings.extend(creep_limit_warning(
            self.spec,
            self.paper_caliper_mm,
            self.plan.sheets_per_sig.iter().copied().max().unwrap_or(1),
        ));
        warnings.extend(checks.scaling_warning(self.spec, true));
        warnings
    }
}

#[derive(Clone, Copy)]
enum SheetSelection {
    All,
    Signature(usize),
}

struct RenderedSheets {
    pdf_bytes: Vec<u8>,
    output_pdf_pages: usize,
    page_warnings: Vec<StructuredWarning>,
}

struct PreparedOverlay<'a> {
    overlay: PdfOverlay<'a>,
    trailer: Dictionary,
    output_pdf_pages: usize,
    page_warnings: Vec<StructuredWarning>,
}

fn render_sheets_vec(
    job: &ImpositionJob<'_>,
    selection: SheetSelection,
    checks: &mut PlacementChecks,
) -> Result<RenderedSheets, ImposeError> {
    let prepared = prepare_sheets_overlay(job, selection, checks)?;
    let num_sigs = job.signature_count();
    let est_cap = match selection {
        SheetSelection::Signature(_) => (job.loaded.raw_len / num_sigs.max(1)).max(16_384),
        SheetSelection::All => job.loaded.raw_len + prepared.output_pdf_pages * 512,
    };
    let mut out = Vec::with_capacity(est_cap);
    prepared
        .overlay
        .write_to(&prepared.trailer, &job.loaded.doc.version, &mut out)?;
    Ok(RenderedSheets {
        pdf_bytes: out,
        output_pdf_pages: prepared.output_pdf_pages,
        page_warnings: prepared.page_warnings,
    })
}

fn prepare_sheets_overlay<'a>(
    job: &ImpositionJob<'a>,
    selection: SheetSelection,
    checks: &mut PlacementChecks,
) -> Result<PreparedOverlay<'a>, ImposeError> {
    let loaded = job.loaded;
    let spec = job.spec;
    let paper_caliper_mm = job.paper_caliper_mm;
    let all_source_page_ids = &loaded.all_source_page_ids;
    let plan = &job.plan;
    let num_sigs = job.signature_count();
    let signature_index = match selection {
        SheetSelection::Signature(sig) => Some(sig),
        SheetSelection::All => None,
    };
    validate_signature_index_range(num_sigs, signature_index)
        .map_err(|violation| ImposeError::InvalidOption(violation.to_string()))?;

    let sides = sides_for_print(plan, spec, signature_index);

    // 1. Identify unique source pages referenced by the selected sides.
    let referenced_src_indices: Vec<usize> = if plan.source_page_indices.is_some()
        || !matches!(selection, SheetSelection::All)
        || !spec.duplex_mode.prints_side(true)
        || !spec.duplex_mode.prints_side(false)
    {
        let mut needed = BTreeSet::new();
        for side in &sides {
            for cell in &side.cells {
                if let Some(logical_idx) = cell.page {
                    needed.insert(plan.source_page_index(logical_idx));
                }
            }
        }
        needed.into_iter().collect()
    } else {
        (0..plan.logical_pages).collect()
    };

    let is_subset = referenced_src_indices.len() < all_source_page_ids.len();
    let doc = &loaded.doc;
    let mut overlay = PdfOverlay::new(doc);
    let mut hoisted_parent_resources: HashMap<ObjectId, ObjectId> = HashMap::new();
    let mut page_warnings = loaded.document_damage.clone();
    let mut forms_by_source: BTreeMap<usize, FormPage> = BTreeMap::new();
    for src_idx in referenced_src_indices {
        if let std::collections::btree_map::Entry::Vacant(e) = forms_by_source.entry(src_idx) {
            let page_id = all_source_page_ids[src_idx];
            page_warnings.extend(loaded.page_warning(doc, page_id, src_idx + 1));
            e.insert(page_to_form_xobject_in_overlay(
                doc,
                &mut overlay,
                &mut hoisted_parent_resources,
                page_id,
                src_idx + 1,
                is_subset,
                &loaded.shared_resource_ids,
                &loaded.source_objects,
                &mut page_warnings,
            )?);
        }
    }

    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;
    let max_sheets_in_sig = plan.sheets_per_sig.iter().copied().max().unwrap_or(1);
    let grid = PlacementGrid::new(spec, paper_caliper_mm, max_sheets_in_sig);
    let cell_w = grid.cell_w * MM_TO_PT;
    let cell_h = grid.cell_h * MM_TO_PT;

    // 2. Create fresh root /Pages tree and attach new output sheet sides in overlay.
    let pages_root_id = overlay.new_object_id();
    let mut new_page_ids: Vec<ObjectId> = Vec::with_capacity(sides.len());

    let reference_mm = job.source.nominal;
    let (ref_placed_w, ref_placed_h) = SourceFit::new(spec, reference_mm, false).placed_mm();

    for side in &sides {
        let mut xobjects = Dictionary::new();
        let mut ops = String::with_capacity(512);

        let rotate_180 = spec.side_needs_180_rotation(side.is_back);
        let (off_x, off_y) = spec.side_offset_mm(side.is_back);
        let (off_x, off_y) = (off_x * MM_TO_PT, off_y * MM_TO_PT);

        // Each side's translation acts in its own upright reading frame
        // (+X right, +Y up when viewing that side upright).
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
            let Some((logical_idx, src_idx, turns)) = cell.print_source(plan, spec) else {
                continue;
            };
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

            let (width_pt, height_pt) = f.source.size_pt();
            let source_mm = (width_pt / MM_TO_PT, height_pt / MM_TO_PT);
            let placed = grid.place(cell, side.sheet_in_sig, Some(source_mm), false);
            checks.observe(spec, side, cell, logical_idx, src_idx, &placed, &job.source);

            let scale = placed.fit.scale;
            let w = placed.page_w * MM_TO_PT;
            let h = placed.page_h * MM_TO_PT;
            let px0 = placed.page_x * MM_TO_PT;
            let py0 = placed.page_y * MM_TO_PT;
            let clip_x = placed.clip_x * MM_TO_PT;
            let clip_y = placed.clip_y * MM_TO_PT;
            let [a, b, c, d, tx, ty] = placement_matrix(turns, scale * f.source.unit, w, h);
            // Decimal Display preserves nonzero coefficients at every scale; fixed precision can
            // round a large source's transform to zero.
            let _ = writeln!(
                ops,
                "q {clip_x:.4} {clip_y:.4} {cell_w:.4} {cell_h:.4} re W n {a} {b} {c} {d} {} {} cm /{xobj_name} Do Q",
                px0 + tx,
                py0 + ty
            );
        }

        // Vector print marks (fold ticks, trim corner ticks, spine bounds, stepped collation,
        // sewing stations) use the document's modal reference dimensions (`ref_placed_w/h`) so
        // mixed-page-size PDFs keep consistent marks across every sheet and signature.
        draw_print_marks(
            &mut ops,
            &job.guides.spec,
            side,
            num_sigs,
            ref_placed_w,
            ref_placed_h,
        );

        ops.push_str("Q\n");

        let content_stream = fast_compressed_stream(Dictionary::new(), ops.into_bytes());
        let content_id = overlay.add_object(Object::Stream(content_stream));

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

        let new_page_id = overlay.add_object(Object::Dictionary(page_dict));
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
    overlay.insert(pages_root_id, Object::Dictionary(pages_dict));

    let mut trailer = reparent_catalog_in_overlay(
        &mut overlay,
        doc,
        pages_root_id,
        crate::pdf::preferences::for_print(
            (spec.duplex_mode == DuplexMode::Duplex).then_some(spec.flip_edge),
            Some(spec.page_direction),
        ),
    )?;

    // Record settings keywords in `/Info /Keywords` via overlay without cloning `doc`.
    let keywords = crate::pdf::preferences::settings_keywords_object(
        spec,
        &PrintFile::Sheets {
            test_print: job.test_print,
            creep_mm: grid.total_creep,
            caliper_mm: paper_caliper_mm,
        },
    );
    let info_ref = trailer.get(b"Info").and_then(Object::as_reference).ok();
    if let Some(id) = info_ref
        && let Ok(existing_info) = doc.get_dictionary(id)
    {
        let mut info = existing_info.clone();
        info.set("Keywords", keywords);
        let new_info_id = overlay.add_object(Object::Dictionary(info));
        trailer.set("Info", Object::Reference(new_info_id));
    } else if let Ok(Object::Dictionary(info)) = trailer.get_mut(b"Info") {
        info.set("Keywords", keywords);
    } else {
        let mut info = Dictionary::new();
        info.set("Keywords", keywords);
        let new_info_id = overlay.add_object(Object::Dictionary(info));
        trailer.set("Info", Object::Reference(new_info_id));
    }

    Ok(PreparedOverlay {
        overlay,
        trailer,
        output_pdf_pages: new_page_ids.len(),
        page_warnings,
    })
}

/// Translation is in sheet points. The scale includes /UserUnit.
fn placement_matrix(turns: i8, scale: f64, placed_w: f64, placed_h: f64) -> [f64; 6] {
    match turns {
        1 => [0.0, -scale, scale, 0.0, 0.0, placed_h],
        -1 => [0.0, scale, -scale, 0.0, placed_w, 0.0],
        2 => [-scale, 0.0, 0.0, -scale, placed_w, placed_h],
        _ => [scale, 0.0, 0.0, scale, 0.0, 0.0],
    }
    .map(|v| if v == 0.0 { 0.0 } else { v })
}

fn draw_print_marks(
    ops: &mut String,
    spec: &ImpositionSpec,
    side: &SheetSide,
    num_sigs: usize,
    placed_w_mm: f64,
    placed_h_mm: f64,
) {
    let want_sewing = spec.sewing_marks.mode != SewingMarksMode::None;
    if !spec.fold_marks
        && !spec.trim_marks
        && !spec.collation_marks
        && !spec.spine_bounds_marks
        && !want_sewing
    {
        return;
    }

    let marks = compute_sheet_marks_mm(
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
            if spec.sewing_marks.style == SewingMarkStyle::Ring {
                // Four quarter arcs. Inset the stroke so the outer diameter matches the
                // geometry box, even when the surrounding fold guides are dashed.
                let cx = (b.x + b.w * 0.5) * MM_TO_PT;
                let cy = (b.y + b.h * 0.5) * MM_TO_PT;
                let stroke = 0.3;
                let r = (b.w * MM_TO_PT - stroke) * 0.5;
                let k = r * 4.0 / 3.0 * (std::f64::consts::SQRT_2 - 1.0);
                let _ = writeln!(ops, "q 1 0 0 1 {cx:.3} {cy:.3} cm {stroke} w {r:.3} 0 m");
                let _ = writeln!(ops, "{r:.3} {k:.3} {k:.3} {r:.3} 0 {r:.3} c");
                let _ = writeln!(ops, "-{k:.3} {r:.3} -{r:.3} {k:.3} -{r:.3} 0 c");
                let _ = writeln!(ops, "-{r:.3} -{k:.3} -{k:.3} -{r:.3} 0 -{r:.3} c");
                let _ = writeln!(ops, "{k:.3} -{r:.3} {r:.3} -{k:.3} {r:.3} 0 c s Q");
                continue;
            }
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
}

/// lopdf represents real numbers with f32. Preserve integer corners and
/// offsets as integers so adjacent coordinates remain distinct above 2^24.
fn pdf_coordinates<const N: usize>(values: [f64; N]) -> Object {
    Object::Array(
        values
            .into_iter()
            .map(|v| {
                if v.fract() == 0.0 && (v as i64) as f64 == v {
                    Object::Integer(v as i64)
                } else {
                    Object::Real(v as f32)
                }
            })
            .collect(),
    )
}

#[allow(clippy::too_many_arguments)]
fn page_to_form_xobject_in_overlay<'a>(
    doc: &'a Document,
    overlay: &mut PdfOverlay<'a>,
    hoisted_parent_resources: &mut HashMap<ObjectId, ObjectId>,
    page_id: ObjectId,
    page_num_1based: usize,
    is_subset: bool,
    shared_resource_ids: &HashSet<ObjectId>,
    objects: &SourceObjects,
    warnings: &mut Vec<StructuredWarning>,
) -> Result<FormPage, ImposeError> {
    let source = VisiblePage::resolve(doc, page_id)?;
    let resources = resolve_page_resources_for_overlay(
        doc,
        overlay,
        hoisted_parent_resources,
        page_id,
        is_subset,
        shared_resource_ids,
        objects,
    )?;
    let page_group = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Group").ok())
        .cloned();

    let [x0, y0, x1, y1] = source.bounds;
    let matrix = match source.rotation {
        90 => [0.0, -1.0, 1.0, 0.0, -y0, x1],
        180 => [-1.0, 0.0, 0.0, -1.0, x1, y1],
        270 => [0.0, 1.0, -1.0, 0.0, y1, -x0],
        _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
    };

    let form_stream = page_stream_borrowed(doc, page_id, page_num_1based, objects, warnings)?;

    let bbox_arr = pdf_coordinates(source.bounds);
    let is_identity = matrix == [1., 0., 0., 1., 0., 0.];

    let mut alloc = |obj: Object| overlay.add_object(obj);
    let printable_annots = collect_printable_annots(
        doc,
        &mut alloc,
        page_id,
        page_num_1based,
        source.rotation,
        &resources,
        objects,
        warnings,
    );

    let add_base_form = |overlay: &mut PdfOverlay<'a>,
                         form_stream: PageStreamBytes<'a>,
                         attach_matrix_and_group: bool|
     -> ObjectId {
        match form_stream {
            PageStreamBytes::Borrowed { mut dict, content } => {
                dict.set("Type", Object::Name(b"XObject".to_vec()));
                dict.set("Subtype", Object::Name(b"Form".to_vec()));
                dict.set("FormType", Object::Integer(1));
                dict.set("BBox", bbox_arr.clone());
                dict.set("Resources", resources.clone());
                dict.set("Length", Object::Integer(content.len() as i64));
                if attach_matrix_and_group {
                    if !is_identity {
                        dict.set("Matrix", pdf_coordinates(matrix));
                    }
                    if let Some(ref group) = page_group {
                        dict.set("Group", group.clone());
                    }
                }
                overlay.add_borrowed_stream(dict, content)
            }
            PageStreamBytes::Owned(mut st) => {
                st.dict.set("Type", Object::Name(b"XObject".to_vec()));
                st.dict.set("Subtype", Object::Name(b"Form".to_vec()));
                st.dict.set("FormType", Object::Integer(1));
                st.dict.set("BBox", bbox_arr.clone());
                st.dict.set("Resources", resources.clone());
                st.dict
                    .set("Length", Object::Integer(st.content.len() as i64));
                if attach_matrix_and_group {
                    if !is_identity {
                        st.dict.set("Matrix", pdf_coordinates(matrix));
                    }
                    if let Some(ref group) = page_group {
                        st.dict.set("Group", group.clone());
                    }
                }
                overlay.add_object(Object::Stream(st))
            }
        }
    };

    let xobj_id = if printable_annots.is_empty() {
        add_base_form(overlay, form_stream, true)
    } else {
        let base_id = add_base_form(overlay, form_stream, false);
        // Seed the wrapper Form's `/Resources` from the page's effective resources (matching
        // `pdf.rs` reading-sample flattening) so printable annotations with empty or partial own
        // `/Resources` still see enclosing page resources via fallback while preserving local
        // shadowing inside the appearance stream.
        let mut wrapper_res = overlay
            .dereference_dict(&resources)
            .cloned()
            .unwrap_or_default();
        let mut xobjs = wrapper_res
            .get(b"XObject")
            .ok()
            .and_then(|obj| overlay.dereference_dict(obj))
            .cloned()
            .unwrap_or_default();
        let base_name = if !xobjs.has(b"QBase") {
            "QBase".to_string()
        } else {
            let mut idx = 0usize;
            loop {
                let candidate = format!("QBase{idx}");
                if !xobjs.has(candidate.as_bytes()) {
                    break candidate;
                }
                idx += 1;
            }
        };
        xobjs.set(base_name.as_bytes(), Object::Reference(base_id));
        wrapper_res.set("XObject", Object::Dictionary(xobjs));
        let mut ops = format!("q /{base_name} Do Q\n");
        printable_annots.paint(doc, &mut wrapper_res, &mut ops)?;
        let mut wrapper = fast_compressed_stream(Dictionary::new(), ops.into_bytes());
        wrapper.dict.set("Type", Object::Name(b"XObject".to_vec()));
        wrapper.dict.set("Subtype", Object::Name(b"Form".to_vec()));
        wrapper.dict.set("FormType", Object::Integer(1));
        wrapper.dict.set("BBox", bbox_arr);
        if !is_identity {
            wrapper.dict.set("Matrix", pdf_coordinates(matrix));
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
        overlay.add_object(Object::Stream(wrapper))
    };

    Ok(FormPage { xobj_id, source })
}

#[cfg(test)]
mod tests {
    use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};

    use super::{clone_doc_for_pages, impose_loaded_pdf_with_options};
    use crate::model::{DEFAULT_PAPER_CALIPER_MM, ImpositionSpec};
    use crate::pdf::load_pdf_for_imposition;

    fn build_multipage_doc(
        page_count: usize,
    ) -> (Document, ObjectId, Vec<ObjectId>, Vec<ObjectId>) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut page_ids = Vec::with_capacity(page_count);
        let mut content_ids = Vec::with_capacity(page_count);
        for idx in 1..=page_count {
            let content_stream = Stream::new(
                Dictionary::new(),
                format!("q 0 0 0 rg 10 10 20 20 re f Q % PAGE_MARKER_{idx}\n").into_bytes(),
            );
            let content_id = doc.add_object(Object::Stream(content_stream));
            let page_id = doc.add_object(Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(pages_id),
                "MediaBox" => vec![0.into(), 0.into(), 420.into(), 595.into()],
                "Resources" => Dictionary::new(),
                "Contents" => Object::Reference(content_id),
            }));
            page_ids.push(page_id);
            content_ids.push(content_id);
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
                "Count" => page_ids.len() as i64,
            }),
        );
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        (doc, catalog_id, page_ids, content_ids)
    }

    fn doc_contains_stream_needle(doc: &Document, needle: &[u8]) -> bool {
        doc.objects.values().any(|obj| {
            if let Object::Stream(st) = obj {
                let raw = st
                    .decompressed_content()
                    .unwrap_or_else(|_| st.content.clone());
                raw.windows(needle.len()).any(|w| w == needle)
            } else {
                false
            }
        })
    }

    #[test]
    fn clone_doc_for_pages_preserves_split_acroform_widget_parent_flags_without_pulling_sibling_pages()
     {
        let (mut doc, _catalog_id, page_ids, content_ids) = build_multipage_doc(8);

        let ap_p1_ops = b"q 0.91 0.12 0.34 rg 0 0 80 20 re f Q\n";
        let ap_p2_ops = b"q 0.21 0.82 0.44 rg 0 0 80 20 re f Q\n";
        let ap_p5_ops = b"q 0.11 0.22 0.99 rg 0 0 80 20 re f Q\n";
        let ap_p6_ops = b"q 0.77 0.66 0.55 rg 0 0 80 20 re f Q\n";
        let make_ap = |doc: &mut Document, ops: &[u8]| {
            doc.add_object(Object::Stream(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Form",
                    "FormType" => 1,
                    "BBox" => vec![0.into(), 0.into(), 80.into(), 20.into()],
                },
                ops.to_vec(),
            )))
        };
        let ap_p1 = make_ap(&mut doc, ap_p1_ops);
        let ap_p2 = make_ap(&mut doc, ap_p2_ops);
        let ap_p5 = make_ap(&mut doc, ap_p5_ops);
        let ap_p6 = make_ap(&mut doc, ap_p6_ops);

        // Case 1: direct `/F 4` on parent field shared across kept page 1 and excluded page 5.
        let parent_direct_id = doc.new_object_id();
        let widget_p1_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "Rect" => vec![20.into(), 20.into(), 100.into(), 40.into()],
            "P" => Object::Reference(page_ids[0]),
            "Parent" => Object::Reference(parent_direct_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_p1) },
        }));
        let widget_p5_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Widget",
            "Rect" => vec![20.into(), 20.into(), 100.into(), 40.into()],
            "P" => Object::Reference(page_ids[4]),
            "Parent" => Object::Reference(parent_direct_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_p5) },
        }));
        doc.objects.insert(
            parent_direct_id,
            Object::Dictionary(dictionary! {
                "FT" => "Tx",
                "T" => Object::String(b"SharedDirect".to_vec(), StringFormat::Literal),
                "F" => 4,
                "P" => Object::Reference(page_ids[4]),
                "A" => dictionary! {
                    "S" => "GoTo",
                    "D" => Object::Array(vec![Object::Reference(page_ids[6]), Object::Name(b"Fit".to_vec())]),
                },
                "Kids" => Object::Array(vec![
                    Object::Reference(widget_p1_id),
                    Object::Reference(widget_p5_id),
                ]),
            }),
        );

        // Case 2: indirect `/F <ref>` on a 2-level grandparent field shared across kept page 2 and excluded page 6.
        let indirect_flag_id = doc.add_object(Object::Integer(4));
        let grandparent_id = doc.new_object_id();
        let mid_parent_id = doc.new_object_id();
        let widget_p2_id = doc.add_object(Object::Dictionary(dictionary! {
            "Subtype" => "Widget",
            "Rect" => vec![30.into(), 50.into(), 110.into(), 70.into()],
            "P" => Object::Reference(page_ids[1]),
            "Parent" => Object::Reference(mid_parent_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_p2) },
        }));
        let widget_p6_id = doc.add_object(Object::Dictionary(dictionary! {
            "Subtype" => "Widget",
            "Rect" => vec![30.into(), 50.into(), 110.into(), 70.into()],
            "P" => Object::Reference(page_ids[5]),
            "Parent" => Object::Reference(mid_parent_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_p6) },
        }));
        doc.objects.insert(
            grandparent_id,
            Object::Dictionary(dictionary! {
                "FT" => "Tx",
                "F" => Object::Reference(indirect_flag_id),
                "Kids" => Object::Array(vec![Object::Reference(mid_parent_id)]),
            }),
        );
        doc.objects.insert(
            mid_parent_id,
            Object::Dictionary(dictionary! {
                "T" => Object::String(b"SharedIndirect".to_vec(), StringFormat::Literal),
                "Parent" => Object::Reference(grandparent_id),
                "Kids" => Object::Array(vec![
                    Object::Reference(widget_p2_id),
                    Object::Reference(widget_p6_id),
                ]),
            }),
        );

        doc.get_dictionary_mut(page_ids[0]).unwrap().set(
            "Annots",
            Object::Array(vec![Object::Reference(widget_p1_id)]),
        );
        doc.get_dictionary_mut(page_ids[1]).unwrap().set(
            "Annots",
            Object::Array(vec![Object::Reference(widget_p2_id)]),
        );
        doc.get_dictionary_mut(page_ids[4]).unwrap().set(
            "Annots",
            Object::Array(vec![Object::Reference(widget_p5_id)]),
        );
        doc.get_dictionary_mut(page_ids[5]).unwrap().set(
            "Annots",
            Object::Array(vec![Object::Reference(widget_p6_id)]),
        );

        // Verify subset document invariants directly on `clone_doc_for_pages`.
        let subset = clone_doc_for_pages(&doc, &[page_ids[0], page_ids[1]]);
        assert!(subset.objects.contains_key(&parent_direct_id));
        assert!(subset.objects.contains_key(&mid_parent_id));
        assert!(subset.objects.contains_key(&grandparent_id));
        assert!(subset.objects.contains_key(&indirect_flag_id));
        let cloned_parent = subset.get_dictionary(parent_direct_id).unwrap();
        assert_eq!(
            cloned_parent.get(b"F").and_then(Object::as_i64).ok(),
            Some(4)
        );
        assert!(cloned_parent.get(b"Kids").is_err());
        assert!(cloned_parent.get(b"P").is_err());
        assert!(cloned_parent.get(b"A").is_err());
        let cloned_mid = subset.get_dictionary(mid_parent_id).unwrap();
        assert!(cloned_mid.get(b"Kids").is_err());
        for excluded_idx in 2..8 {
            assert!(
                !subset.objects.contains_key(&page_ids[excluded_idx]),
                "excluded page {} leaked into subset document",
                excluded_idx + 1
            );
            assert!(
                !subset.objects.contains_key(&content_ids[excluded_idx]),
                "excluded page {} content leaked into subset document",
                excluded_idx + 1
            );
        }
        assert!(!subset.objects.contains_key(&widget_p5_id));
        assert!(!subset.objects.contains_key(&widget_p6_id));
        assert!(!subset.objects.contains_key(&ap_p5));
        assert!(!subset.objects.contains_key(&ap_p6));

        // Verify end-to-end single-signature imposition flattens kept split widgets identically
        // to full-document imposition without dragging excluded signature widgets or pages in.
        let mut raw_pdf = Vec::new();
        doc.save_to(&mut raw_pdf).unwrap();
        let loaded = load_pdf_for_imposition(&raw_pdf).unwrap();
        let spec = ImpositionSpec {
            sheets_per_signature: 1,
            balance_signatures: false,
            ..ImpositionSpec::default()
        };
        let full =
            impose_loaded_pdf_with_options(&loaded, &spec, DEFAULT_PAPER_CALIPER_MM, None).unwrap();
        let sig1 =
            impose_loaded_pdf_with_options(&loaded, &spec, DEFAULT_PAPER_CALIPER_MM, Some(1))
                .unwrap();

        let full_doc = Document::load_mem(&full.pdf_bytes).unwrap();
        let sig1_doc = Document::load_mem(&sig1.pdf_bytes).unwrap();
        assert!(doc_contains_stream_needle(&full_doc, b"0.91 0.12 0.34 rg"));
        assert!(doc_contains_stream_needle(&full_doc, b"0.21 0.82 0.44 rg"));
        assert!(
            doc_contains_stream_needle(&sig1_doc, b"0.91 0.12 0.34 rg"),
            "single-signature imposition must preserve split widget with direct /Parent /F 4"
        );
        assert!(
            doc_contains_stream_needle(&sig1_doc, b"0.21 0.82 0.44 rg"),
            "single-signature imposition must preserve split widget with indirect multi-hop /Parent /F 4"
        );
        assert!(
            !doc_contains_stream_needle(&sig1_doc, b"0.11 0.22 0.99 rg"),
            "excluded signature 2 widget appearance must not appear in signature 1"
        );
        assert!(
            !doc_contains_stream_needle(&sig1_doc, b"0.77 0.66 0.55 rg"),
            "excluded signature 2 indirect widget appearance must not appear in signature 1"
        );
        assert!(
            !doc_contains_stream_needle(&sig1_doc, b"PAGE_MARKER_5"),
            "excluded signature 2 page content must not appear in signature 1"
        );
    }

    #[test]
    fn clone_doc_for_pages_strips_catalog_names_dests_inline_and_indirect() {
        for (indirect_names, with_sibling_entry) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let (mut doc, catalog_id, page_ids, content_ids) = build_multipage_doc(4);

            // Build a /Dests name tree referencing all 4 pages (as emitted by LaTeX/Typst/InDesign).
            let mut names_array = Vec::new();
            for (idx, &pid) in page_ids.iter().enumerate() {
                names_array.push(Object::String(
                    format!("sec-{}", idx + 1).into_bytes(),
                    StringFormat::Literal,
                ));
                names_array.push(Object::Array(vec![
                    Object::Reference(pid),
                    Object::Name(b"Fit".to_vec()),
                ]));
            }
            let dests_tree_id = doc.add_object(Object::Dictionary(dictionary! {
                "Names" => Object::Array(names_array),
            }));
            let embedded_tree_id = doc.add_object(Object::Dictionary(dictionary! {
                "Names" => Object::Array(Vec::new()),
            }));

            let mut names_dict = dictionary! {
                "Dests" => Object::Reference(dests_tree_id),
            };
            if with_sibling_entry {
                names_dict.set("EmbeddedFiles", Object::Reference(embedded_tree_id));
            }
            let indirect_names_id = if indirect_names {
                let id = doc.add_object(Object::Dictionary(names_dict));
                doc.get_dictionary_mut(catalog_id)
                    .unwrap()
                    .set("Names", Object::Reference(id));
                Some(id)
            } else {
                doc.get_dictionary_mut(catalog_id)
                    .unwrap()
                    .set("Names", Object::Dictionary(names_dict));
                None
            };

            let subset = clone_doc_for_pages(&doc, &[page_ids[0]]);
            assert!(subset.objects.contains_key(&page_ids[0]));
            assert!(subset.objects.contains_key(&content_ids[0]));
            assert!(
                !subset.objects.contains_key(&dests_tree_id),
                "dests tree must not be cloned (indirect={indirect_names}, sibling={with_sibling_entry})"
            );
            for excluded_idx in 1..4 {
                assert!(
                    !subset.objects.contains_key(&page_ids[excluded_idx]),
                    "unreferenced page {} leaked via /Names -> /Dests (indirect={indirect_names}, sibling={with_sibling_entry})",
                    excluded_idx + 1
                );
                assert!(
                    !subset.objects.contains_key(&content_ids[excluded_idx]),
                    "unreferenced page {} content leaked via /Names -> /Dests (indirect={indirect_names}, sibling={with_sibling_entry})",
                    excluded_idx + 1
                );
            }

            let subset_cat = subset.get_dictionary(catalog_id).unwrap();
            if with_sibling_entry {
                assert!(subset.objects.contains_key(&embedded_tree_id));
                match subset_cat.get(b"Names").unwrap() {
                    Object::Dictionary(d) => {
                        assert!(d.get(b"Dests").is_err());
                        assert!(d.get(b"EmbeddedFiles").is_ok());
                    }
                    Object::Reference(id) => {
                        let d = subset.get_dictionary(*id).unwrap();
                        assert!(d.get(b"Dests").is_err());
                        assert!(d.get(b"EmbeddedFiles").is_ok());
                    }
                    other => panic!("unexpected /Names entry: {other:?}"),
                }
            } else {
                assert!(
                    subset_cat.get(b"Names").is_err(),
                    "Catalog /Names must be dropped when /Dests was its sole entry (indirect={indirect_names})"
                );
                if let Some(names_id) = indirect_names_id {
                    assert!(!subset.objects.contains_key(&names_id));
                }
            }
        }
    }

    #[test]
    fn single_signature_prunes_shared_pages_resources() {
        // Construct a 16-page PDF where all 16 large image streams sit in ONE inherited
        // `/Pages /Resources /XObject` dictionary, and each page references only `/Im{i}`.
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut xobjects = Dictionary::new();
        let mut page_ids = Vec::with_capacity(16);
        for i in 1..=16usize {
            let img_payload = vec![i as u8; 8 * 1024];
            let img_id = doc.add_object(Object::Stream(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => 64,
                    "Height" => 42,
                    "ColorSpace" => "DeviceRGB",
                    "BitsPerComponent" => 8,
                },
                img_payload,
            )));
            xobjects.set(format!("Im{i}"), Object::Reference(img_id));
            let content_id = doc.add_object(Object::Stream(Stream::new(
                Dictionary::new(),
                format!("q 100 0 0 100 0 0 cm /Im{i} Do Q\n").into_bytes(),
            )));
            let page_id = doc.add_object(Object::Dictionary(dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(pages_id),
                "MediaBox" => vec![0.into(), 0.into(), 420.into(), 595.into()],
                "Contents" => Object::Reference(content_id),
            }));
            page_ids.push(page_id);
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
                "Count" => 16,
                "Resources" => dictionary! { "XObject" => Object::Dictionary(xobjects) },
            }),
        );
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut raw_pdf = Vec::new();
        doc.save_to(&mut raw_pdf).unwrap();
        let loaded = load_pdf_for_imposition(&raw_pdf).unwrap();
        let spec = ImpositionSpec {
            sheets_per_signature: 1, // 4 pages per signature -> 4 signatures
            balance_signatures: false,
            ..ImpositionSpec::default()
        };
        let sig1 =
            impose_loaded_pdf_with_options(&loaded, &spec, DEFAULT_PAPER_CALIPER_MM, Some(1))
                .unwrap();
        // Signature 1 holds 4 of 16 pages (~32 KiB of images), never all 16 (~128 KiB).
        assert!(
            sig1.pdf_bytes.len() < 64 * 1024,
            "shared /Pages /Resources must be pruned per signature, got {} bytes (source {} bytes)",
            sig1.pdf_bytes.len(),
            raw_pdf.len()
        );
        let parsed = Document::load_mem(&sig1.pdf_bytes).expect("valid signature 1 PDF");
        assert_eq!(parsed.get_pages().len(), 2);
    }

    #[test]
    fn imposed_annotation_wrapper_preserves_page_resources_for_partial_resource_appearances() {
        // Printable Stamp annotation declares empty `/Resources <<>>` and invokes page-level
        // `/Ink Do` alongside 16 unused images. Both full imposition and single-signature export
        // must keep `/Ink` reachable in the wrapper Form's enclosing `/Resources`.
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let ink_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 4,
                "Height" => 4,
                "ColorSpace" => "DeviceRGB",
                "BitsPerComponent" => 8,
            },
            vec![0xFF; 48],
        )));
        let mut xobjects = Dictionary::new();
        xobjects.set("Ink", Object::Reference(ink_id));
        for k in 0..16usize {
            let uid = doc.add_object(Object::Stream(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => 2,
                    "Height" => 2,
                    "ColorSpace" => "DeviceGray",
                    "BitsPerComponent" => 8,
                },
                vec![0x80; 600],
            )));
            xobjects.set(format!("Unused{k}"), Object::Reference(uid));
        }
        let ap_id = doc.add_object(Object::Stream(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => Dictionary::new(),
            },
            b"q 100 0 0 100 0 0 cm /Ink Do Q".to_vec(),
        )));
        let annot_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Stamp",
            "F" => 4,
            "Rect" => vec![20.into(), 20.into(), 120.into(), 120.into()],
            "AP" => dictionary! { "N" => Object::Reference(ap_id) },
        }));
        let content_id = doc.add_object(Object::Stream(Stream::new(
            Dictionary::new(),
            b"q Q".to_vec(),
        )));
        let mut page_ids = Vec::new();
        for idx in 0..8usize {
            let mut pdict = dictionary! {
                "Type" => "Page",
                "Parent" => Object::Reference(pages_id),
                "MediaBox" => vec![0.into(), 0.into(), 420.into(), 595.into()],
                "Contents" => Object::Reference(content_id),
            };
            if idx == 0 {
                pdict.set("Annots", vec![Object::Reference(annot_id)]);
            }
            page_ids.push(doc.add_object(Object::Dictionary(pdict)));
        }
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => Object::Array(page_ids.iter().copied().map(Object::Reference).collect()),
                "Count" => 8,
                "Resources" => dictionary! { "XObject" => Object::Dictionary(xobjects) },
            }),
        );
        let catalog_id = doc.add_object(Object::Dictionary(dictionary! {
            "Type" => "Catalog",
            "Pages" => Object::Reference(pages_id),
        }));
        doc.trailer.set("Root", Object::Reference(catalog_id));

        let mut raw_pdf = Vec::new();
        doc.save_to(&mut raw_pdf).unwrap();
        let loaded = load_pdf_for_imposition(&raw_pdf).unwrap();
        let spec = ImpositionSpec {
            sheets_per_signature: 1,
            balance_signatures: false,
            ..ImpositionSpec::default()
        };

        for sig in [None, Some(1)] {
            let out = impose_loaded_pdf_with_options(&loaded, &spec, DEFAULT_PAPER_CALIPER_MM, sig)
                .unwrap();
            let parsed = Document::load_mem(&out.pdf_bytes).expect("valid imposed PDF");
            let has_wrapper_with_ink = parsed.objects.values().any(|obj| {
                let Ok(st) = obj.as_stream() else {
                    return false;
                };
                let Ok(res) = st.dict.get(b"Resources") else {
                    return false;
                };
                let Ok((_, Object::Dictionary(res_dict))) = parsed.dereference(res) else {
                    return false;
                };
                let Ok(xobj) = res_dict.get(b"XObject") else {
                    return false;
                };
                let Ok((_, Object::Dictionary(xdict))) = parsed.dereference(xobj) else {
                    return false;
                };
                xdict.has(b"QBase") && xdict.has(b"QAnn0") && xdict.has(b"Ink")
            });
            assert!(
                has_wrapper_with_ink,
                "imposed wrapper Form must retain enclosing /Ink alongside /QBase and /QAnn0 (sig={sig:?})"
            );
        }
    }
}

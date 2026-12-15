use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::{RangeViolation, SessionError};
use crate::model::{
    DEFAULT_PAPER_CALIPER_MM, DuplexMode, ImpositionFormat, ImpositionSpec, MarkTone,
    SewingMarkStyle, SewingMarksMode, SignaturePlan,
};
use crate::pdf::{
    ImposeError, LoadedPdf, SourceObjects, VisiblePage, annotations::collect_printable_annots,
    clone_passthrough_stream, load_pdf_for_imposition, reparent_and_prune_catalog,
    resolve_inherited_obj,
};

use super::fold::{SheetSide, order_sides_for_output, planned_sides};
use super::geometry::{MarkLine, SourceFit, compute_sheet_marks_mm};
use super::placement::PlacementGrid;
use super::plan::{checked_signature_plan, imposition_plan_structured_warnings};
use super::preflight::{
    PageSource, PlacementChecks, PrintGuides, creep_limit_warning, print_guides,
};
use super::{MM_TO_PT, mark_warnings};

const MAX_PAGE_CONTENT_DECOMPRESS_BYTES: usize = 16 * 1024 * 1024;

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
/// 1-based `signature_index`.
pub fn impose_loaded_pdf_with_options(
    loaded: &LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    ImpositionJob::new(loaded, spec, paper_caliper_mm)?.render(None, signature_index)
}

/// Imposes an owned pre-loaded PDF without cloning `loaded.doc` when all pages are needed.
pub(crate) fn impose_owned_pdf_with_options(
    loaded: LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    let mut loaded = loaded;
    let doc = std::mem::take(&mut loaded.doc);
    ImpositionJob::new(&loaded, spec, paper_caliper_mm)?.render(Some(doc), signature_index)
}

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
                if hops > 64 || !visited.insert(pid) {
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
        })
    }

    pub(crate) fn signature_count(&self) -> usize {
        self.plan.sheets_per_sig.len().max(1)
    }

    /// A ZIP has one paper choice, cut and binding. Accumulate placement findings
    /// while streaming its members so a good fit in one cannot hide a poor fit in another.
    pub(crate) fn render_signatures(
        &self,
        mut write: impl FnMut(usize, Vec<u8>, Vec<StructuredWarning>) -> Result<(), SessionError>,
    ) -> Result<Vec<StructuredWarning>, SessionError> {
        let mut checks = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
        for signature in 1..=self.signature_count() {
            let sheets = render_sheets(self, None, Some(signature), &mut checks)?;
            if checks.has_hidden_pages() {
                ensure_pages_visible(&checks.warnings())?;
            }
            write(signature, sheets.pdf_bytes, sheets.page_warnings)?;
        }
        Ok(self.delivery_warnings(None, &checks))
    }

    fn render(
        self,
        owned_doc: Option<Document>,
        signature_index: Option<usize>,
    ) -> Result<ImposedResult, ImposeError> {
        let mut checks = PlacementChecks::new(&self.plan, self.paper_caliper_mm, self.source);
        let sheets = render_sheets(&self, owned_doc, signature_index, &mut checks)?;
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
                        StructuredWarning::empty_signature_pass(requested, *backs_only, Vec::new())
                            .on_page(warning.page)
                    }),
                    Some(WarningDetail::BlankSignatureSelection { signatures }) => signatures
                        .binary_search(&requested)
                        .is_ok()
                        .then(|| StructuredWarning::blank_signature_selection(vec![requested])),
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
        warnings.extend(checks.warnings());
        warnings.extend(creep_limit_warning(
            self.spec,
            self.paper_caliper_mm,
            self.plan.sheets_per_sig.iter().copied().max().unwrap_or(1),
        ));
        warnings.extend(checks.scaling_warning(self.spec, true));
        warnings
    }
}

struct RenderedSheets {
    pdf_bytes: Vec<u8>,
    output_pdf_pages: usize,
    page_warnings: Vec<StructuredWarning>,
}

fn render_sheets(
    job: &ImpositionJob<'_>,
    owned_doc: Option<Document>,
    signature_index: Option<usize>,
    checks: &mut PlacementChecks,
) -> Result<RenderedSheets, ImposeError> {
    let loaded = job.loaded;
    let spec = job.spec;
    let paper_caliper_mm = job.paper_caliper_mm;
    let all_source_page_ids = &loaded.all_source_page_ids;
    let plan = &job.plan;
    let num_sigs = job.signature_count();
    validate_signature_index_range(num_sigs, signature_index)
        .map_err(|violation| ImposeError::InvalidOption(violation.to_string()))?;

    let sheet_count =
        signature_index.map_or(plan.total_sheets, |index| plan.sheets_per_sig[index - 1]);
    let mut raw_sides = Vec::with_capacity(sheet_count * 2);
    raw_sides.extend(planned_sides(
        plan,
        spec.format,
        spec.page_direction,
        signature_index,
    ));
    let sides =
        order_sides_for_output(raw_sides, spec.duplex_mode, spec.reverse_manual_backs, None);

    // 1. Convert each unique referenced source /Page into a Form XObject in-place (preserving shared font/image refs).
    // When exporting a single signature, only convert the source pages that actually appear on its sheets.
    let referenced_src_indices: Vec<usize> = if plan.source_page_indices.is_some()
        || signature_index.is_some()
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

    let mut doc = if let Some(owned) = owned_doc {
        owned
    } else if referenced_src_indices.len() < all_source_page_ids.len() {
        let keep_page_ids: Vec<ObjectId> = referenced_src_indices
            .iter()
            .map(|&idx| all_source_page_ids[idx])
            .collect();
        clone_doc_for_pages(&loaded.doc, &keep_page_ids)
    } else {
        loaded.doc.clone()
    };
    let mut page_warnings: Vec<StructuredWarning> = Vec::new();
    if loaded.tail_damage.any() {
        page_warnings.push(StructuredWarning::source_pdf_damaged(
            None,
            None,
            format!(
                "source PDF appears damaged or truncated: {}; cross-reference table was reconstructed and trailing pages may be incomplete",
                loaded.tail_damage.label()
            ),
        ));
    }

    let mut forms_by_source: BTreeMap<usize, FormPage> = BTreeMap::new();
    for src_idx in referenced_src_indices {
        if let std::collections::btree_map::Entry::Vacant(e) = forms_by_source.entry(src_idx) {
            let page_id = all_source_page_ids[src_idx];
            if loaded.dangling_content_pages.contains(&src_idx) {
                page_warnings.push(StructuredWarning::source_pdf_damaged(
                    Some(src_idx + 1),
                    None,
                    format!(
                        "source PDF page {} referenced a missing content object and was rendered blank",
                        src_idx + 1
                    ),
                ));
            }
            e.insert(page_to_form_xobject(
                &mut doc,
                page_id,
                src_idx + 1,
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

    // 2. Create fresh root /Pages tree and attach new output sheet sides.
    let pages_root_id = doc.new_object_id();
    let mut new_page_ids: Vec<ObjectId> = Vec::with_capacity(sides.len());

    let back_rotate_180 = spec.back_needs_180_rotation();

    // Marks on every sheet (including blank sides, page_range subsets, and single-signature
    // exports) follow the document's modal page size computed once on `LoadedPdf`, matching
    // `inspect_pdf` and the Studio preview without rescanning pages per signature.
    let reference_mm = job.source.nominal;
    let (ref_placed_w, ref_placed_h) = SourceFit::new(spec, reference_mm, false).placed_mm();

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
            let src_idx = plan.source_page_index(logical_idx);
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
            let (width_pt, height_pt) = f.source.size_pt();
            let source_mm = (width_pt / MM_TO_PT, height_pt / MM_TO_PT);
            let placed = grid.place(cell, side.sheet_in_sig, Some(source_mm), false);
            checks.observe(spec, side, logical_idx, src_idx, &placed, &job.source);

            let scale = placed.fit.scale;
            let w = placed.page_w * MM_TO_PT;
            let h = placed.page_h * MM_TO_PT;
            let px0 = placed.page_x * MM_TO_PT;
            let py0 = placed.page_y * MM_TO_PT;
            let clip_x = placed.clip_x * MM_TO_PT;
            let clip_y = placed.clip_y * MM_TO_PT;
            let [a, b, c, d, tx, ty] =
                placement_matrix(turns, scale * f.source.unit, cell.rotate_180, w, h);
            // Decimal Display preserves nonzero coefficients at every scale.
            // Fixed precision can round a large source's transform to zero.
            let _ = writeln!(
                ops,
                "q {clip_x:.4} {clip_y:.4} {cell_w:.4} {cell_h:.4} re W n {a} {b} {c} {d} {} {} cm /{xobj_name} Do Q",
                px0 + tx,
                py0 + ty
            );
        }

        // Vector print marks (fold ticks, trim corner ticks, spine bounds, stepped collation, sewing stations).
        // Use reference placed dimensions (`ref_placed_w/h`) so mixed-page-size PDFs keep consistent marks.
        draw_print_marks(
            &mut ops,
            &job.guides.spec,
            side,
            num_sigs,
            ref_placed_w,
            ref_placed_h,
        );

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
        crate::pdf::preferences::for_print(
            (spec.duplex_mode == DuplexMode::Duplex).then_some(spec.flip_edge),
            Some(spec.page_direction),
        ),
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

    Ok(RenderedSheets {
        pdf_bytes: out,
        output_pdf_pages: new_page_ids.len(),
        page_warnings,
    })
}

/// Turn the source into its placed rectangle, then turn the head-to-head
/// cells by 180°. Translation is in sheet points, scale includes /UserUnit.
fn placement_matrix(
    turns: i8,
    scale: f64,
    rotate_180: bool,
    placed_w: f64,
    placed_h: f64,
) -> [f64; 6] {
    let scaled = match turns {
        1 => [0.0, -scale, scale, 0.0, 0.0, placed_h],
        -1 => [0.0, scale, -scale, 0.0, placed_w, 0.0],
        _ => [scale, 0.0, 0.0, scale, 0.0, 0.0],
    };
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

fn page_to_form_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    page_num_1based: usize,
    objects: &SourceObjects,
    warnings: &mut Vec<StructuredWarning>,
) -> Result<FormPage, ImposeError> {
    let original_object_ids = &objects.ids;
    let source = VisiblePage::resolve(doc, page_id)?;
    let resources = resolve_inherited_obj(doc, page_id, b"Resources")
        .unwrap_or_else(|| Object::Dictionary(Dictionary::new()));
    let page_group = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Group").ok())
        .cloned();

    // Keep the form and its origin in the source coordinate system. Folding
    // /UserUnit into an f32 translation loses entire pages at large origins.
    let [x0, y0, x1, y1] = source.bounds;
    let matrix = match source.rotation {
        90 => [0.0, -1.0, 1.0, 0.0, -y0, x1],
        180 => [-1.0, 0.0, 0.0, -1.0, x1, y1],
        270 => [0.0, 1.0, -1.0, 0.0, y1, -x0],
        _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
    };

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
                            return Err(ImposeError::TooLarge(format!(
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
                    warnings.push(StructuredWarning::source_pdf_undecodable_streams(
                        page_num_1based,
                        skipped_undecodable,
                    ));
                }
                let mut s = Stream::new(Dictionary::new(), merged);
                let _ = s.compress();
                s
            }
        }
        _ => Stream::new(Dictionary::new(), Vec::new()),
    };

    let bbox_arr = pdf_coordinates(source.bounds);
    let is_identity = matrix == [1., 0., 0., 1., 0., 0.];

    let printable_annots = collect_printable_annots(
        doc,
        page_id,
        page_num_1based,
        source.rotation,
        &resources,
        objects,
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
            form_stream.dict.set("Matrix", pdf_coordinates(matrix));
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
        let mut wrapper_res = Dictionary::new();
        wrapper_res.set("XObject", Object::Dictionary(xobjs));
        printable_annots.paint(doc, &mut wrapper_res, &mut ops)?;
        let mut wrapper = Stream::new(Dictionary::new(), ops.into_bytes());
        let _ = wrapper.compress();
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
        doc.add_object(Object::Stream(wrapper))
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
}

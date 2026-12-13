use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::diagnostics::StructuredWarning;
use crate::model::{
    DEFAULT_PAPER_CALIPER_MM, DuplexMode, FlipEdge, ImpositionFormat, ImpositionSpec, MarkTone,
    PageDirection, ScalingMode, SewingMarksMode, SignaturePlan,
};
use crate::pdf::{
    ImposeError, LoadedPdf, clone_passthrough_stream, load_pdf_for_imposition, parse_pdf_rect,
    reparent_and_prune_catalog, resolve_inherited_obj, resolve_int_obj, resolve_name_obj,
    resolve_page_rotate, resolve_page_user_unit, resolve_visible_box,
};

use super::MM_TO_PT;
use super::fold::{SheetSide, build_sheet_sides, cell_creep, order_sides_for_output};
use super::geometry::{
    MarkLine, cell_origin, compute_placement_scale, compute_sheet_marks_mm, effective_creep_mm,
    sheet_orientation_mismatch_structured_warning,
};
use super::plan::{
    imposition_plan_structured_warnings, parse_page_range, plan_signatures_for_spec,
};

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

impl ImposedResult {
    pub(crate) fn push_structured_warning(&mut self, warning: StructuredWarning) {
        self.warnings.push(warning.message.clone());
        self.structured_warnings.push(warning);
    }
}

struct FormPage {
    xobj_id: ObjectId,
    width_pt: f64,
    height_pt: f64,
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
    impose_pdf_impl(loaded, None, spec, paper_caliper_mm, signature_index)
}

/// Imposes an owned pre-loaded PDF without cloning `loaded.doc` when all pages are needed.
pub(crate) fn impose_owned_pdf_with_options(
    loaded: LoadedPdf,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    let LoadedPdf {
        doc,
        all_source_page_ids,
        raw_len,
        tail_damage,
        dangling_content_pages,
        sanitized_object_ids,
        dominant_page_size_pt,
    } = loaded;
    let meta = LoadedPdf {
        doc: Document::new(),
        all_source_page_ids,
        raw_len,
        tail_damage,
        dangling_content_pages,
        sanitized_object_ids,
        dominant_page_size_pt,
    };
    impose_pdf_impl(&meta, Some(doc), spec, paper_caliper_mm, signature_index)
}

fn push_object_refs(obj: &Object, queue: &mut VecDeque<ObjectId>, depth: usize) {
    if depth > 64 {
        return;
    }
    match obj {
        Object::Reference(id) => queue.push_back(*id),
        Object::Array(items) => {
            for item in items {
                push_object_refs(item, queue, depth + 1);
            }
        }
        Object::Dictionary(dict) => {
            let is_annot = dict.get(b"Type").and_then(Object::as_name).ok() == Some(b"Annot")
                || (dict.get(b"Subtype").is_ok() && dict.get(b"Rect").is_ok());
            for (k, val) in dict.iter() {
                // Skip cross-page navigation links on annotations so a link on page 1 never
                // pulls unreferenced sibling pages into a single-signature subset, while keeping
                // `/AP` appearance streams intact for printable annotation flattening.
                if is_annot && matches!(k.as_slice(), b"P" | b"Dest" | b"A" | b"Popup" | b"Parent")
                {
                    continue;
                }
                push_object_refs(val, queue, depth + 1);
            }
        }
        Object::Stream(stream) => {
            for (_, val) in stream.dict.iter() {
                push_object_refs(val, queue, depth + 1);
            }
        }
        _ => {}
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

    // Seed non-Root trailer references (e.g. /Info, /Encrypt).
    let root_id = src.trailer.get(b"Root").and_then(Object::as_reference).ok();
    for (key, val) in src.trailer.iter() {
        if key == b"Root" {
            continue;
        }
        push_object_refs(val, &mut queue, 0);
    }

    // Seed Catalog without descending into un-imposed /Pages, /Outlines, /StructTreeRoot, etc.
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
        for (_, val) in stripped.iter() {
            push_object_refs(val, &mut queue, 0);
        }
        visited.insert(catalog_id);
        dst.objects.insert(catalog_id, Object::Dictionary(stripped));
    }

    // Seed each kept /Page (without /Annots) and its /Parent chain (without /Kids so sibling
    // pages are never pulled in, while inherited /Resources, /MediaBox, /CropBox, /Rotate stay).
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
                            push_object_refs(v, &mut queue, 0);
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
                        push_object_refs(v, &mut queue, 0);
                    }
                }
                dst.objects.insert(page_id, Object::Dictionary(page_copy));
            }
        }
    }

    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        if let Ok(obj) = src.get_object(id) {
            push_object_refs(obj, &mut queue, 0);
            dst.objects.insert(id, obj.clone());
        }
    }

    dst
}

fn impose_pdf_impl(
    loaded: &LoadedPdf,
    owned_doc: Option<Document>,
    spec: &ImpositionSpec,
    paper_caliper_mm: f64,
    signature_index: Option<usize>,
) -> Result<ImposedResult, ImposeError> {
    spec.validate()
        .map_err(|e| ImposeError::InvalidOption(e.to_string()))?;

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
    let total_creep_pt = effective_creep_mm(spec, paper_caliper_mm, max_sheets_in_sig) * MM_TO_PT;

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
    let mut structured_warnings =
        imposition_plan_structured_warnings(all_source_page_ids.len(), spec);
    structured_warnings.extend(sheet_orientation_mismatch_structured_warning(
        spec,
        loaded
            .dominant_page_size_pt
            .map(|(w_pt, h_pt)| (w_pt / MM_TO_PT, h_pt / MM_TO_PT)),
        false,
    ));
    structured_warnings.extend(page_warnings);
    if spec.scaling_mode == ScalingMode::Original && final_scale < 0.999 {
        let (sw, sh) = scaled_src_dims.unwrap_or((0.0, 0.0));
        structured_warnings.push(StructuredWarning::pages_scaled_down_impose(
            sw,
            sh,
            avail_w_mm,
            avail_h_mm,
            spec.format,
            final_scale * 100.0,
        ));
    }
    if spec.trim_marks && !any_trim_marks_drawn {
        structured_warnings.push(StructuredWarning::trim_marks_suppressed());
    }
    if spec.collation_marks && num_sigs > 140 {
        structured_warnings.push(StructuredWarning::collation_marks_dense(num_sigs, 140));
    }
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    Ok(ImposedResult {
        pdf_bytes: out,
        plan,
        output_pdf_pages: new_page_ids.len(),
        scale_factor: (final_scale * 10_000.0).round() / 10_000.0,
        warnings,
        structured_warnings,
    })
}

pub(super) fn build_viewer_preferences(spec: &ImpositionSpec) -> Dictionary {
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
    warnings: &mut Vec<StructuredWarning>,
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
        warnings.push(StructuredWarning::source_pdf_unflattened_annotations(
            page_num_1based,
            missing_ap_count,
        ));
    }
    out
}

fn page_to_form_xobject(
    doc: &mut Document,
    page_id: ObjectId,
    page_num_1based: usize,
    original_object_ids: &HashSet<ObjectId>,
    warnings: &mut Vec<StructuredWarning>,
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

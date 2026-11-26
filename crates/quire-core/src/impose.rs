use std::collections::BTreeMap;
use std::fmt::Write as _;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::model::PageDirection;

const MM_TO_PT: f64 = 72.0 / 25.4;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ImposeError {
    #[error("failed to parse source PDF")]
    Pdf(#[from] lopdf::Error),
    #[error("invalid PDF structure: {0}")]
    InvalidStructure(String),
    #[error("source PDF contains no pages")]
    EmptyDocument,
    #[error("failed to serialize imposed PDF")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlipEdge {
    /// Landscape A4 standard duplex flip along the 210mm short edge (back side upright).
    ShortEdge,
    /// Duplex flip along the 297mm long edge (back side rotated 180°).
    LongEdge,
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

pub const MAX_FLYLEAVES: usize = 8;

/// Physical imposition specification (defaults to A4 duplex → A5 folio 16-page signatures).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImpositionSpec {
    pub sheet_width_mm: f64,
    pub sheet_height_mm: f64,
    pub sheets_per_signature: usize,
    pub balance_signatures: bool,
    pub flip_edge: FlipEdge,
    /// Total inward creep compensation (mm) from outermost sheet (0) to innermost sheet (`creep_mm`).
    pub creep_mm: f64,
    /// Back-side registration calibration offsets (mm).
    pub back_offset_x_mm: f64,
    pub back_offset_y_mm: f64,
    pub fold_marks: bool,
    pub trim_marks: bool,
    pub collation_marks: bool,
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
}

impl ImpositionSpec {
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
        Ok(())
    }
}

impl Default for ImpositionSpec {
    fn default() -> Self {
        Self {
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            sheets_per_signature: 4,
            balance_signatures: true,
            flip_edge: FlipEdge::ShortEdge,
            creep_mm: 0.0,
            back_offset_x_mm: 0.0,
            back_offset_y_mm: 0.0,
            fold_marks: true,
            trim_marks: true,
            collation_marks: true,
            page_direction: PageDirection::Ltr,
            blank_placement: BlankPlacement::AllAtBack,
            front_flyleaves: 0,
            back_flyleaves: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignaturePlan {
    pub logical_pages: usize,
    pub padded_pages: usize,
    pub blank_pages: usize,
    #[serde(default)]
    pub front_flyleaf_pages: usize,
    #[serde(default)]
    pub back_flyleaf_pages: usize,
    #[serde(default)]
    pub leading_blank_pages: usize,
    #[serde(default)]
    pub trailing_blank_pages: usize,
    pub total_sheets: usize,
    /// Number of folded sheets per signature (each sheet = 4 folio pages).
    pub sheets_per_sig: Vec<usize>,
}

pub const MAX_SHEETS_PER_SIGNATURE: usize = 64;

/// Computes folio signature layout with optional even balancing to avoid 1-sheet stub signatures.
pub fn plan_signatures(logical_pages: usize, target_sheets: usize, balance: bool) -> SignaturePlan {
    let spec = ImpositionSpec {
        sheets_per_signature: target_sheets,
        balance_signatures: balance,
        ..Default::default()
    };
    plan_signatures_for_spec(logical_pages, &spec)
}

/// Computes folio signature layout using full imposition settings (blank placement and flyleaves).
pub fn plan_signatures_for_spec(logical_pages: usize, spec: &ImpositionSpec) -> SignaturePlan {
    let target = spec.sheets_per_signature.clamp(1, MAX_SHEETS_PER_SIGNATURE);
    let front_flyleaf_pages = spec.front_flyleaves.min(MAX_FLYLEAVES) * 2;
    let back_flyleaf_pages = spec.back_flyleaves.min(MAX_FLYLEAVES) * 2;
    let placed_pages = front_flyleaf_pages + logical_pages + back_flyleaf_pages;
    let total_sheets = placed_pages.div_ceil(4).max(1);
    let padded_pages = total_sheets * 4;
    let blank_pages = padded_pages.saturating_sub(placed_pages);
    let leading_blank_pages = match spec.blank_placement {
        BlankPlacement::AllAtBack => 0,
        BlankPlacement::MoreInBack => blank_pages / 3,
        BlankPlacement::Split => blank_pages / 2,
        BlankPlacement::MoreInFront => (blank_pages * 2).div_ceil(3),
        BlankPlacement::AllAtFront => blank_pages,
    };
    let trailing_blank_pages = blank_pages.saturating_sub(leading_blank_pages);

    let sheets_per_sig = if !spec.balance_signatures {
        let mut v = Vec::new();
        let mut rem = total_sheets;
        while rem > 0 {
            let take = rem.min(target);
            v.push(take);
            rem -= take;
        }
        v
    } else {
        let num_sigs = total_sheets.div_ceil(target);
        let base = total_sheets / num_sigs;
        let extra = total_sheets % num_sigs;
        (0..num_sigs)
            .map(|i| base + usize::from(i < extra))
            .collect()
    };

    SignaturePlan {
        logical_pages,
        padded_pages,
        blank_pages,
        front_flyleaf_pages,
        back_flyleaf_pages,
        leading_blank_pages,
        trailing_blank_pages,
        total_sheets,
        sheets_per_sig,
    }
}

/// One physical duplex sheet side placing optional 0-indexed source pages on left/right halves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FolioSide {
    pub sig_index: usize,
    pub sheet_in_sig: usize,
    pub sheets_in_sig: usize,
    pub is_back: bool,
    pub left_page: Option<usize>,
    pub right_page: Option<usize>,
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

pub struct ImposedResult {
    pub pdf_bytes: Vec<u8>,
    pub plan: SignaturePlan,
    pub output_pdf_pages: usize,
    /// Placement scale factor (`1.0` = true 1:1 print; `< 1.0` means pages were shrunk to fit sheet).
    pub scale_factor: f64,
    /// Actionable imposition warnings (e.g. non-1:1 scaling on US Letter or oversized trim).
    pub warnings: Vec<String>,
}

struct FormPage {
    xobj_id: ObjectId,
    width_pt: f64,
    height_pt: f64,
}

/// Pure-Rust vector PDF folio imposer.
///
/// Converts source pages into Form XObjects *in place* inside the loaded `lopdf::Document`
/// so fonts, images, and color spaces remain single shared PDF objects with minimal RAM overhead.
pub fn impose_folio_pdf(
    source_pdf: &[u8],
    spec: &ImpositionSpec,
) -> Result<ImposedResult, ImposeError> {
    let mut doc = Document::load_mem(source_pdf)?;

    let page_map: BTreeMap<u32, ObjectId> = doc.get_pages();
    if page_map.is_empty() {
        return Err(ImposeError::EmptyDocument);
    }

    let source_page_ids: Vec<ObjectId> = page_map.into_values().collect();
    let logical_pages = source_page_ids.len();
    let plan = plan_signatures_for_spec(logical_pages, spec);
    let sides = build_folio_sides_with_direction(&plan, spec.page_direction);

    // 1. Convert each source /Page into a Form XObject in-place (preserving shared font/image refs).
    let mut forms: Vec<FormPage> = Vec::with_capacity(logical_pages);
    for page_id in &source_page_ids {
        forms.push(page_to_form_xobject(&mut doc, *page_id)?);
    }

    let sheet_w = spec.sheet_width_mm * MM_TO_PT;
    let sheet_h = spec.sheet_height_mm * MM_TO_PT;
    let fold_x = sheet_w * 0.5;
    let num_sigs = plan.sheets_per_sig.len().max(1);
    let max_sheets_in_sig = plan.sheets_per_sig.iter().copied().max().unwrap_or(1);
    let creep_step_pt = if max_sheets_in_sig > 1 {
        spec.creep_mm * MM_TO_PT / (max_sheets_in_sig - 1) as f64
    } else {
        0.0
    };

    let mut min_scale = 1.0f64;
    let mut scaled_src_dims: Option<(f64, f64)> = None;
    let mut any_trim_marks_drawn = false;

    // 2. Create fresh root /Pages tree and attach new duplex sheet sides.
    let pages_root_id = doc.new_object_id();
    let mut new_page_ids: Vec<ObjectId> = Vec::with_capacity(sides.len());

    for side in &sides {
        let mut xobjects = Dictionary::new();
        let mut ops = String::with_capacity(384);

        let creep_pt = creep_step_pt * side.sheet_in_sig as f64;

        // Back-side registration offset always acts in the back side's upright reading frame
        // (+X right, +Y up when viewing the BACK upright), identically for ShortEdge and LongEdge.
        let rotate_180 = side.is_back && spec.flip_edge == FlipEdge::LongEdge;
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

        let half_w = sheet_w * 0.5;
        let mut pair_w = half_w;
        let mut pair_h = sheet_h;

        if let Some(idx) = side.left_page {
            let f = &forms[idx];
            xobjects.set("PL", Object::Reference(f.xobj_id));
            let scale = compute_fit_scale(f.width_pt, f.height_pt, half_w, sheet_h);
            if scale < min_scale {
                min_scale = scale;
                scaled_src_dims = Some((f.width_pt / MM_TO_PT, f.height_pt / MM_TO_PT));
            }
            let w = f.width_pt * scale;
            let h = f.height_pt * scale;
            pair_w = w;
            pair_h = h;
            // Left half: clip strictly to [0, fold_x] so large creep never overprints across the fold.
            let tx = fold_x - w + creep_pt;
            let ty = (sheet_h - h) * 0.5;
            let _ = writeln!(
                ops,
                "q 0 0 {:.4} {:.4} re W n {:.6} 0 0 {:.6} {:.4} {:.4} cm /PL Do Q",
                fold_x, sheet_h, scale, scale, tx, ty
            );
        }

        if let Some(idx) = side.right_page {
            let f = &forms[idx];
            xobjects.set("PR", Object::Reference(f.xobj_id));
            let scale = compute_fit_scale(f.width_pt, f.height_pt, half_w, sheet_h);
            if scale < min_scale {
                min_scale = scale;
                scaled_src_dims = Some((f.width_pt / MM_TO_PT, f.height_pt / MM_TO_PT));
            }
            let w = f.width_pt * scale;
            let h = f.height_pt * scale;
            pair_w = w;
            pair_h = h;
            // Right half: clip strictly to [fold_x, sheet_w] so large creep never overprints across the fold.
            let tx = fold_x - creep_pt;
            let ty = (sheet_h - h) * 0.5;
            let _ = writeln!(
                ops,
                "q {:.4} 0 {:.4} {:.4} re W n {:.6} 0 0 {:.6} {:.4} {:.4} cm /PR Do Q",
                fold_x, half_w, sheet_h, scale, scale, tx, ty
            );
        }

        // Vector print marks (fold ticks, trim corner ticks, stepped spine collation marks).
        if draw_print_marks(
            &mut ops, spec, side, num_sigs, sheet_w, sheet_h, fold_x, pair_w, pair_h,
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

    // Update catalog to point to our new imposed page tree and drop stale un-imposed outlines/tags.
    let catalog_id = doc
        .trailer
        .get(b"Root")
        .and_then(Object::as_reference)
        .map_err(|e| ImposeError::InvalidStructure(format!("missing PDF catalog: {e}")))?;
    if let Ok(catalog) = doc.get_dictionary_mut(catalog_id) {
        catalog.set("Pages", Object::Reference(pages_root_id));
        catalog.set(
            "ViewerPreferences",
            Object::Dictionary(build_viewer_preferences(spec)),
        );
        catalog.remove(b"Outlines");
        catalog.remove(b"StructTreeRoot");
        catalog.remove(b"PageLabels");
        catalog.remove(b"Dests");
    }

    // Prune orphaned source /Page dictionaries while keeping every shared font, image, and Form XObject.
    doc.prune_objects();

    let mut out = Vec::with_capacity(source_pdf.len() + sides.len() * 512);
    doc.save_to(&mut out)?;

    let mut warnings = Vec::new();
    if min_scale < 0.999 {
        let (sw, sh) = scaled_src_dims.unwrap_or((0.0, 0.0));
        warnings.push(format!(
            "source pages ({sw:.1}×{sh:.1} mm) exceed half of sheet ({:.1}×{:.1} mm) and were scaled down to {:.2}%; adjust trim or sheet size for true 1:1 print",
            spec.sheet_width_mm * 0.5,
            spec.sheet_height_mm,
            min_scale * 100.0
        ));
    }
    if spec.trim_marks && !any_trim_marks_drawn {
        warnings.push(
            "trim_marks is enabled, but source pages fill the half-sheet with < 2.5 mm margin so corner trim marks were omitted (no trim allowance on full-bleed folio sheets)"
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
        scale_factor: (min_scale * 10_000.0).round() / 10_000.0,
        warnings,
    })
}

fn build_viewer_preferences(spec: &ImpositionSpec) -> Dictionary {
    let mut vp = Dictionary::new();
    vp.set("PrintScaling", Object::Name(b"None".to_vec()));
    let duplex_name = match spec.flip_edge {
        FlipEdge::ShortEdge => b"DuplexFlipShortEdge".to_vec(),
        FlipEdge::LongEdge => b"DuplexFlipLongEdge".to_vec(),
    };
    vp.set("Duplex", Object::Name(duplex_name));
    let dir_name = match spec.page_direction {
        PageDirection::Ltr => b"L2R".to_vec(),
        PageDirection::Rtl => b"R2L".to_vec(),
    };
    vp.set("Direction", Object::Name(dir_name));
    vp
}

/// Generates a 1-sheet (2-page: Front + Back) A4 duplex alignment calibration PDF.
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

    ops.push_str("q 0 0 0 RG 0 0 0 rg\n");

    if is_back {
        let off_x = spec.back_offset_x_mm * MM_TO_PT;
        let off_y = spec.back_offset_y_mm * MM_TO_PT;
        if spec.flip_edge == FlipEdge::LongEdge {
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
    // so when turned like a book page (short-edge), both overlap in the exact same physical corner.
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

    let flip_label = match spec.flip_edge {
        FlipEdge::ShortEdge => "SHORT-EDGE DUPLEX (landscape standard)",
        FlipEdge::LongEdge => "LONG-EDGE DUPLEX (back rotated 180 deg)",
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
        match spec.flip_edge {
            FlipEdge::ShortEdge => {
                "Print 1:1 Actual Size with SHORT-EDGE duplex. Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
            FlipEdge::LongEdge => {
                "Print 1:1 Actual Size with LONG-EDGE duplex (back pre-rotated 180 deg). Turn sheet horizontally like a book page: BACK must read upright & overlap the corner wedge. If BACK is upside down, switch flip_edge."
            }
        }
    };

    // Scale title & hint cleanly to fit narrow or portrait sheets (down to 100x100 mm) without clipping.
    let inner_w = (sheet_w - 2.0 * margin - 12.0 * MM_TO_PT).max(40.0);
    let title_fs = (inner_w / (side_title.len().max(1) as f64 * 0.56)).clamp(4.0, 9.5);
    let text_x = margin + 6.0 * MM_TO_PT;
    // Title sits cleanly below the corner flip-edge wedge (wedge spans y = sheet_h - margin - 3..11 mm).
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

fn compute_fit_scale(src_w: f64, src_h: f64, max_w: f64, max_h: f64) -> f64 {
    if src_w <= max_w + 0.5 && src_h <= max_h + 0.5 {
        1.0
    } else {
        (max_w / src_w).min(max_h / src_h)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_print_marks(
    ops: &mut String,
    spec: &ImpositionSpec,
    side: &FolioSide,
    num_sigs: usize,
    sheet_w: f64,
    sheet_h: f64,
    fold_x: f64,
    pair_w: f64,
    pair_h: f64,
) -> bool {
    if !spec.fold_marks && !spec.trim_marks && !spec.collation_marks {
        return false;
    }

    let mut drew_trim_marks = false;
    ops.push_str("q 0 0 0 RG 0 0 0 rg 0.25 w\n");

    if spec.fold_marks {
        // Place fold hairlines inside laser-printable margins (5.5..10.5 mm from sheet edges),
        // cleanly outside typical 4-5 mm printer dead zones and safely outside the text block.
        let inset = 5.5 * MM_TO_PT;
        let len = 5.0 * MM_TO_PT;
        let _ = writeln!(
            ops,
            "{:.3} {:.3} m {:.3} {:.3} l {:.3} {:.3} m {:.3} {:.3} l S",
            fold_x,
            inset,
            fold_x,
            inset + len,
            fold_x,
            sheet_h - inset - len,
            fold_x,
            sheet_h - inset
        );
    }

    if spec.trim_marks {
        // Emit crisp corner crop marks outside the spread whenever there is real trim margin
        // (>= 2.5 mm from physical sheet edge, e.g. A6 on A4 or trimmed folio), avoiding useless
        // unprintable 0.09 mm edge hairlines on full-bleed A5-on-A4 sheets.
        let left_x = (fold_x - pair_w).max(0.0);
        let right_x = (fold_x + pair_w).min(sheet_w);
        let bot_y = ((sheet_h - pair_h) * 0.5).max(0.0);
        let top_y = (bot_y + pair_h).min(sheet_h);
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

    // Stepped spine collation mark on the OUTSIDE fold of each signature's outermost sheet (s == 0, front).
    // Automatically scales bar height smoothly for 42+ signature books so neighboring bars never overlap.
    if spec.collation_marks && !side.is_back && side.sheet_in_sig == 0 {
        let mark_w = 1.4 * MM_TO_PT;
        let top_margin = 22.0 * MM_TO_PT;
        let bot_margin = 22.0 * MM_TO_PT;
        let total_span = (sheet_h - top_margin - bot_margin).max(8.0 * MM_TO_PT);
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
        let y_top = sheet_h - top_margin - (side.sig_index as f64) * step;
        let y_bot = (y_top - mark_h).max(bot_margin);
        let _ = writeln!(
            ops,
            "{:.3} {:.3} {:.3} {:.3} re f",
            fold_x - mark_w * 0.5,
            y_bot,
            mark_w,
            mark_h
        );
    }

    ops.push_str("Q\n");
    drew_trim_marks
}

fn page_to_form_xobject(doc: &mut Document, page_id: ObjectId) -> Result<FormPage, ImposeError> {
    let media_box = resolve_media_box(doc, page_id)?;
    let resources = resolve_inherited_obj(doc, page_id, b"Resources")
        .unwrap_or_else(|| Object::Dictionary(Dictionary::new()));

    let width_pt = (media_box[2] - media_box[0]).abs().max(1.0);
    let height_pt = (media_box[3] - media_box[1]).abs().max(1.0);

    let contents_obj = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Contents").ok())
        .cloned();

    // Fast path: single content stream reference -> reuse its compressed bytes verbatim!
    let mut form_stream = match contents_obj {
        Some(Object::Reference(stream_id)) => {
            if let Ok(Object::Stream(st)) = doc.get_object(stream_id) {
                let mut dict = Dictionary::new();
                if let Ok(f) = st.dict.get(b"Filter") {
                    dict.set("Filter", f.clone());
                }
                if let Ok(dp) = st.dict.get(b"DecodeParms") {
                    dict.set("DecodeParms", dp.clone());
                }
                Stream::new(dict, st.content.clone())
            } else {
                Stream::new(Dictionary::new(), Vec::new())
            }
        }
        Some(Object::Array(refs)) => {
            let mut merged = Vec::new();
            for item in refs {
                if let Ok(r) = item.as_reference()
                    && let Ok(Object::Stream(st)) = doc.get_object(r)
                {
                    let bytes = st
                        .decompressed_content()
                        .unwrap_or_else(|_| st.content.clone());
                    merged.extend_from_slice(&bytes);
                    merged.push(b'\n');
                }
            }
            let mut s = Stream::new(Dictionary::new(), merged);
            let _ = s.compress();
            s
        }
        Some(Object::Stream(st)) => st,
        _ => Stream::new(Dictionary::new(), Vec::new()),
    };

    form_stream
        .dict
        .set("Type", Object::Name(b"XObject".to_vec()));
    form_stream
        .dict
        .set("Subtype", Object::Name(b"Form".to_vec()));
    form_stream.dict.set("FormType", Object::Integer(1));
    form_stream.dict.set(
        "BBox",
        Object::Array(vec![
            Object::Real(media_box[0] as f32),
            Object::Real(media_box[1] as f32),
            Object::Real(media_box[2] as f32),
            Object::Real(media_box[3] as f32),
        ]),
    );
    form_stream.dict.set("Resources", resources);
    form_stream
        .dict
        .set("Length", Object::Integer(form_stream.content.len() as i64));

    let xobj_id = doc.add_object(Object::Stream(form_stream));
    Ok(FormPage {
        xobj_id,
        width_pt,
        height_pt,
    })
}

fn resolve_inherited_obj(doc: &Document, mut id: ObjectId, key: &[u8]) -> Option<Object> {
    for _ in 0..16 {
        let dict = doc.get_dictionary(id).ok()?;
        if let Ok(val) = dict.get(key) {
            return Some(val.clone());
        }
        id = dict.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn resolve_media_box(doc: &Document, page_id: ObjectId) -> Result<[f64; 4], ImposeError> {
    let obj = resolve_inherited_obj(doc, page_id, b"MediaBox")
        .ok_or_else(|| ImposeError::InvalidStructure("page missing MediaBox".into()))?;
    let arr = match obj {
        Object::Array(a) => a,
        Object::Reference(r) => doc.get_object(r).and_then(Object::as_array)?.clone(),
        _ => {
            return Err(ImposeError::InvalidStructure(
                "invalid MediaBox object".into(),
            ));
        }
    };
    if arr.len() != 4 {
        return Err(ImposeError::InvalidStructure(
            "MediaBox must have 4 elements".into(),
        ));
    }
    let mut out = [0.0; 4];
    for (i, item) in arr.iter().enumerate() {
        out[i] = match item {
            Object::Real(v) => f64::from(*v),
            Object::Integer(v) => *v as f64,
            _ => {
                return Err(ImposeError::InvalidStructure(
                    "non-numeric MediaBox value".into(),
                ));
            }
        };
    }
    Ok(out)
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
        assert_eq!(p.sheets_per_sig, vec![4, 3, 3, 3]);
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

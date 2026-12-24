//! Printable PDF annotations shared by reading samples and imposed sheets.
//! Keep appearance streams as vectors. Interactive links, actions and form
//! field hierarchies must never pull omitted pages back into a sample.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{
    ImposeError, SourceObjects, non_null_entry, parse_pdf_rect, pdf_number, resolve_int_obj,
    resolve_name_obj,
};
use crate::diagnostics::{StructuredWarning, WarningDetail};
use lopdf::{Dictionary, Document, Object, ObjectId};

#[derive(Default)]
pub(crate) struct Appearances(Vec<FlattenedAnnot>);

impl Appearances {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn paint(
        self,
        doc: &Document,
        resources: &mut Dictionary,
        ops: &mut String,
    ) -> Result<(), ImposeError> {
        let mut xobjects = resource_group(doc, resources, b"XObject")?;
        let mut properties = if self.0.iter().any(|ann| ann.layer.is_some()) {
            resource_group(doc, resources, b"Properties")?
        } else {
            Dictionary::new()
        };
        let mut next = 0;
        for ann in self.0 {
            let name = loop {
                let key = format!("QAnn{next}");
                next += 1;
                if !xobjects.has(key.as_bytes()) && !properties.has(key.as_bytes()) {
                    break key;
                }
            };
            // ISO 32000-1 §8.11.3.3. The layer belongs to this use of the
            // appearance. Another stamp can share the form under a different rule.
            let layered = ann.layer.is_some();
            if let Some(layer) = ann.layer {
                properties.set(name.as_bytes(), layer);
                let _ = writeln!(ops, "/OC /{name} BDC");
            }
            xobjects.set(name.as_bytes(), Object::Reference(ann.ap_id));
            let [a, b, c, d, e, f] = ann.ctm;
            let _ = writeln!(ops, "q {a} {b} {c} {d} {e} {f} cm /{name} Do Q");
            if layered {
                ops.push_str("EMC\n");
            }
        }
        resources.set("XObject", xobjects);
        if !properties.is_empty() {
            resources.set("Properties", properties);
        }
        Ok(())
    }
}

struct FlattenedAnnot {
    ap_id: ObjectId,
    ctm: [f64; 6],
    layer: Option<Object>,
}

fn appearance_transform(doc: &Document, form: &Dictionary) -> Option<[f64; 6]> {
    let mut matrix = [1., 0., 0., 1., 0., 0.];
    let Some(obj) = non_null_entry(doc, form, b"Matrix") else {
        return Some(matrix);
    };
    let entries = doc.dereference(obj).ok()?.1.as_array().ok()?;
    if entries.len() != matrix.len() {
        return None;
    }
    for (slot, value) in matrix.iter_mut().zip(entries) {
        *slot = pdf_number(doc.dereference(value).ok()?.1)?;
    }
    Some(matrix)
}

#[allow(clippy::too_many_arguments)]
fn placed_appearance(
    doc: &Document,
    alloc: &mut impl FnMut(Object) -> ObjectId,
    source: &Object,
    resources: &Object,
    rect: [f64; 4],
    counter_rotation: i64,
    layer: Option<&Object>,
    ids: &HashSet<ObjectId>,
) -> Option<FlattenedAnnot> {
    // An unreadable condition must never turn hidden ink into unconditional ink.
    if let Some(oc) = layer {
        let (id, dict) = doc.dereference(oc).ok()?;
        let kind = resolve_name_obj(doc, dict.as_dict().ok()?.get(b"Type").ok()?, ids)?;
        if id.is_some_and(|id| !ids.contains(&id)) || !matches!(kind, b"OCG" | b"OCMD") {
            return None;
        }
    }
    let (id, value) = doc.dereference(source).ok()?;
    let stream = value.as_stream().ok()?;
    let bbox = parse_pdf_rect(doc, stream.dict.get(b"BBox").ok()?, "Annot BBox").ok()?;
    let matrix = appearance_transform(doc, &stream.dict)?;
    let ctm = appearance_matrix(rect, bbox, matrix, counter_rotation)?;
    let has_resources = non_null_entry(doc, &stream.dict, b"Resources").is_some();
    let ap_id = if let Some(id) = id
        && stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
        && has_resources
    {
        id
    } else {
        let mut form = stream.clone();
        form.dict.set("Type", Object::Name(b"XObject".to_vec()));
        form.dict.set("Subtype", Object::Name(b"Form".to_vec()));
        form.dict.set("FormType", Object::Integer(1));
        if !has_resources {
            form.dict.set("Resources", resources.clone());
        }
        alloc(form.into())
    };
    Some(FlattenedAnnot {
        ap_id,
        ctm,
        layer: layer.cloned(),
    })
}

fn appearance_matrix(
    rect: [f64; 4],
    bbox: [f64; 4],
    ap_matrix: [f64; 6],
    counter_rotation: i64,
) -> Option<[f64; 6]> {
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
    if tw <= 0.0 || th <= 0.0 || !tw.is_finite() || !th.is_finite() {
        return None;
    }
    let sx = (rect[2] - rect[0]) / tw;
    let sy = (rect[3] - rect[1]) / th;
    // ISO 32000-1 §12.5.3. NoRotate fixes the upper-left corner of /Rect.
    // Undo only the PDF page's clockwise /Rotate. The binder's later turns
    // still move the whole page, including the flattened ink.
    let [left, bottom, _, top] = rect;
    let ctm = match counter_rotation {
        90 => [0., sx, -sy, 0., left + ty1 * sy, top - tx0 * sx],
        180 => [-sx, 0., 0., -sy, left + tx0 * sx, top + ty1 * sy],
        270 => [0., -sx, sy, 0., left - ty1 * sy, top + tx0 * sx],
        _ => [sx, 0., 0., sy, left - tx0 * sx, bottom - ty0 * sy],
    };
    ctm.iter().all(|v| v.is_finite()).then_some(ctm)
}

enum NormalAppearance {
    Off,
    Form(Object),
}

fn normal_appearance(
    doc: &Document,
    annot: &Dictionary,
    ids: &HashSet<ObjectId>,
) -> Option<NormalAppearance> {
    // Dangling input references must never bind to objects allocated during export.
    let resolve = |obj| {
        let (id, value) = doc.dereference(obj).ok()?;
        id.is_none_or(|id| ids.contains(&id)).then_some(value)
    };
    let ap = resolve(annot.get(b"AP").ok()?)?.as_dict().ok()?;
    let normal = ap.get(b"N").ok()?;
    match resolve(normal)? {
        Object::Stream(_) => Some(NormalAppearance::Form(normal.clone())),
        Object::Dictionary(states) => {
            // Stateful widgets without /AS default to /Off.
            let key = annot
                .get(b"AS")
                .ok()
                .and_then(|o| resolve_name_obj(doc, o, ids))
                .unwrap_or(b"Off");
            match states.get(key) {
                Ok(obj) if resolve(obj).is_some_and(|v| v.as_stream().is_ok()) => {
                    Some(NormalAppearance::Form(obj.clone()))
                }
                _ if key == b"Off" => Some(NormalAppearance::Off),
                _ => None,
            }
        }
        _ => None,
    }
}

// A split widget's flags and field type can live at different levels.
fn field_attribute<'a, T>(
    doc: &'a Document,
    mut field: &'a Dictionary,
    ids: &HashSet<ObjectId>,
    read: impl Fn(&Dictionary) -> Option<T>,
) -> Option<T> {
    let mut visited = HashSet::new();
    loop {
        if let Some(value) = read(field) {
            return Some(value);
        }
        let parent = field.get(b"Parent").ok()?.as_reference().ok()?;
        if visited.len() >= 64 || !visited.insert(parent) || !ids.contains(&parent) {
            return None;
        }
        field = doc.get_dictionary(parent).ok()?;
    }
}

/// Collects every printable annotation's normal `/AP /N` appearance stream on `page_id`
/// (including appearances that declare an empty or partial `/Resources` dictionary, since PDF
/// renderers fall back to enclosing page resources when a child dictionary omits a key) so
/// shared `/Resources` pruning scans their streams before building pruned page resources.
///
/// Returns `None` (triggering fail-open in the caller) if a printable annotation uses a direct
/// inline appearance stream without an `ObjectId` or references an object outside `objects.ids`.
pub(crate) fn collect_annot_ap_streams<'a>(
    doc: &'a Document,
    page_id: ObjectId,
    objects: &SourceObjects,
) -> Option<Vec<(Option<ObjectId>, &'a lopdf::Stream)>> {
    let ids = &objects.ids;
    let Some(annots_obj) = doc
        .get_dictionary(page_id)
        .ok()
        .and_then(|d| d.get(b"Annots").ok())
    else {
        return Some(Vec::new());
    };
    let annot_items = match annots_obj {
        Object::Array(items) => items.as_slice(),
        Object::Reference(r) if ids.contains(r) => {
            match doc.get_object(*r).and_then(Object::as_array) {
                Ok(items) => items.as_slice(),
                Err(_) => return None,
            }
        }
        _ => return None,
    };
    let mut ap_streams = Vec::new();
    for item in annot_items {
        let annot_dict = match item {
            Object::Dictionary(d) => d,
            Object::Reference(r) if ids.contains(r) => match doc.get_dictionary(*r) {
                Ok(d) => d,
                Err(_) => continue,
            },
            _ => continue,
        };
        let flags = field_attribute(doc, annot_dict, ids, |field| {
            resolve_int_obj(doc, field.get(b"F").ok()?, ids)
        })
        .unwrap_or(0);
        if (flags & 4) == 0 || (flags & 2) != 0 {
            continue;
        }
        if let Some(NormalAppearance::Form(form_obj)) = normal_appearance(doc, annot_dict, ids) {
            let Ok((Some(ap_id), _)) = doc.dereference(&form_obj) else {
                // Direct inline stream or dangling reference: fail open so pruning keeps `/Resources`.
                return None;
            };
            if !ids.contains(&ap_id) {
                return None;
            }
            let Ok(Object::Stream(st)) = doc.get_object(ap_id) else {
                return None;
            };
            ap_streams.push((Some(ap_id), st));
        }
    }
    Some(ap_streams)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_printable_annots(
    doc: &Document,
    alloc: &mut impl FnMut(Object) -> ObjectId,
    page_id: ObjectId,
    page_num_1based: usize,
    rotation: i64,
    page_resources: &Object,
    objects: &SourceObjects,
    warnings: &mut Vec<StructuredWarning>,
) -> Appearances {
    let original_object_ids = &objects.ids;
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
                Err(_) => return Appearances::default(),
            }
        }
        _ => return Appearances::default(),
    };

    let mut out = Vec::new();
    let mut missing_ap_count = 0usize;
    let mut variable_text_count = 0usize;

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

        let flags = field_attribute(doc, &annot_dict, original_object_ids, |field| {
            resolve_int_obj(doc, field.get(b"F").ok()?, original_object_ids)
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

        let optional = matches!(subtype, b"Link" | b"Popup" | b"TrapNet" | b"PrinterMark");
        let variable_text = objects.needs_appearances
            && subtype == b"Widget"
            && field_attribute(doc, &annot_dict, original_object_ids, |field| {
                let kind = resolve_name_obj(doc, field.get(b"FT").ok()?, original_object_ids)?;
                Some(matches!(kind, b"Tx" | b"Ch"))
            }) == Some(true);
        let rect = match annot_dict
            .get(b"Rect")
            .ok()
            .and_then(|o| parse_pdf_rect(doc, o, "Annot Rect").ok())
        {
            Some(r) if r[2] > r[0] && r[3] > r[1] => r,
            _ => continue,
        };

        match normal_appearance(doc, &annot_dict, original_object_ids) {
            Some(NormalAppearance::Off) => continue,
            Some(NormalAppearance::Form(form)) => {
                if let Some(appearance) = placed_appearance(
                    doc,
                    alloc,
                    &form,
                    page_resources,
                    rect,
                    if flags & 16 != 0 { rotation } else { 0 },
                    annot_dict.get(b"OC").ok(),
                    original_object_ids,
                ) {
                    // A saved appearance can predate the filled value. Keep the vector
                    // artwork, but never guess how a reader would rebuild variable text.
                    if variable_text {
                        variable_text_count += 1;
                    }
                    out.push(appearance);
                    continue;
                }
            }
            None => {}
        }
        if !optional {
            missing_ap_count += 1;
        }
    }

    if missing_ap_count > 0 {
        warnings.push(StructuredWarning::from(
            WarningDetail::SourcePdfUnflattenedAnnotations {
                page: page_num_1based,
                count: missing_ap_count,
            },
        ));
    }
    if variable_text_count > 0 {
        warnings.push(StructuredWarning::from(
            WarningDetail::SourcePdfFormAppearance {
                page: page_num_1based,
                count: variable_text_count,
            },
        ));
    }
    Appearances(out)
}

// Shared and inherited resource dictionaries belong to other pages too.
fn dictionary(doc: &Document, obj: &Object) -> Result<Dictionary, ImposeError> {
    let (_, value) = doc.dereference(obj)?;
    Ok(match value {
        Object::Null => Dictionary::new(),
        _ => value.as_dict()?.clone(),
    })
}

fn resource_group(
    doc: &Document,
    resources: &Dictionary,
    name: &[u8],
) -> Result<Dictionary, ImposeError> {
    match resources.get(name) {
        Ok(obj) => dictionary(doc, obj),
        Err(_) => Ok(Dictionary::new()),
    }
}

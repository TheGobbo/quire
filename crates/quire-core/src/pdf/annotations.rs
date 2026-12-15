//! Printable PDF annotations shared by reading samples and imposed sheets.
//! Keep appearance streams as vectors. Interactive links, actions and form
//! field hierarchies must never pull omitted pages back into a sample.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::{ImposeError, parse_pdf_rect, pdf_number, resolve_int_obj, resolve_name_obj};
use crate::diagnostics::StructuredWarning;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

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
    let Ok(obj) = form.get(b"Matrix") else {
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

fn placed_appearance(
    doc: &mut Document,
    source: &Object,
    resources: &Object,
    rect: [f64; 4],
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
    let bbox = parse_pdf_rect(doc, stream.dict.get(b"BBox").ok()?.clone(), "Annot BBox").ok()?;
    let matrix = appearance_transform(doc, &stream.dict)?;
    let ctm = appearance_matrix(rect, bbox, matrix)?;
    let ap_id = if let Some(id) = id
        && stream.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
        && stream.dict.has(b"Resources")
    {
        id
    } else {
        let mut form = stream.clone();
        form.dict.set("Type", Object::Name(b"XObject".to_vec()));
        form.dict.set("Subtype", Object::Name(b"Form".to_vec()));
        form.dict.set("FormType", Object::Integer(1));
        if !form.dict.has(b"Resources") {
            form.dict.set("Resources", resources.clone());
        }
        doc.add_object(form)
    };
    Some(FlattenedAnnot {
        ap_id,
        ctm,
        layer: layer.cloned(),
    })
}

fn appearance_matrix(rect: [f64; 4], bbox: [f64; 4], ap_matrix: [f64; 6]) -> Option<[f64; 6]> {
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
    let dx = rect[0] - tx0 * sx;
    let dy = rect[1] - ty0 * sy;
    if !sx.is_finite() || !sy.is_finite() || !dx.is_finite() || !dy.is_finite() {
        return None;
    }

    Some([sx, 0., 0., sy, dx, dy])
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

fn annotation_flags(
    doc: &Document,
    annot_dict: &Dictionary,
    original_object_ids: &HashSet<ObjectId>,
) -> i64 {
    // Resolve direct or indirect annotation flags (/F), falling back along the /Parent chain
    // for split AcroForm widgets.
    annot_dict
        .get(b"F")
        .ok()
        .and_then(|o| resolve_int_obj(doc, o, original_object_ids))
        .or_else(|| {
            let mut parent_cursor = annot_dict
                .get(b"Parent")
                .ok()
                .and_then(|o| o.as_reference().ok());
            let mut visited = HashSet::new();
            while let Some(pid) = parent_cursor {
                if visited.len() >= 64
                    || !visited.insert(pid)
                    || !original_object_ids.contains(&pid)
                {
                    break;
                }
                let Ok(pdict) = doc.get_dictionary(pid) else {
                    break;
                };
                if let Some(f) = pdict
                    .get(b"F")
                    .ok()
                    .and_then(|o| resolve_int_obj(doc, o, original_object_ids))
                {
                    return Some(f);
                }
                parent_cursor = pdict
                    .get(b"Parent")
                    .ok()
                    .and_then(|o| o.as_reference().ok());
            }
            None
        })
        .unwrap_or(0)
}

pub(crate) fn collect_printable_annots(
    doc: &mut Document,
    page_id: ObjectId,
    page_num_1based: usize,
    page_resources: &Object,
    original_object_ids: &HashSet<ObjectId>,
    warnings: &mut Vec<StructuredWarning>,
) -> Appearances {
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

        let flags = annotation_flags(doc, &annot_dict, original_object_ids);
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
        let rect = match annot_dict
            .get(b"Rect")
            .ok()
            .cloned()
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
                    &form,
                    page_resources,
                    rect,
                    annot_dict.get(b"OC").ok(),
                    original_object_ids,
                ) {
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
        warnings.push(StructuredWarning::source_pdf_unflattened_annotations(
            page_num_1based,
            missing_ap_count,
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

pub(super) fn flatten_sample(
    doc: &mut Document,
    page: ObjectId,
    number: usize,
    resources: Option<&Object>,
    ids: &HashSet<ObjectId>,
    warnings: &mut Vec<StructuredWarning>,
) -> Result<(), ImposeError> {
    let empty = Object::Dictionary(Dictionary::new());
    let resources = resources.unwrap_or(&empty);
    let annots = collect_printable_annots(doc, page, number, resources, ids, warnings);
    if annots.is_empty() {
        return Ok(());
    }

    let mut resources = dictionary(doc, resources)?;
    // Restore the initial transform and clip before drawing the annotations.
    // Stream boundaries do not reset the graphics state.
    let mut overlay = String::from("\nQ\n");
    annots.paint(doc, &mut resources, &mut overlay)?;

    let mut streams = vec![doc.add_object(Stream::new(Dictionary::new(), b"q\n".to_vec()))];
    streams.extend(doc.get_page_contents(page));
    streams.push(doc.add_object(Stream::new(Dictionary::new(), overlay.into_bytes())));
    let page = doc.get_dictionary_mut(page)?;
    page.set("Resources", resources);
    page.set(
        "Contents",
        Object::Array(streams.into_iter().map(Object::Reference).collect()),
    );
    Ok(())
}

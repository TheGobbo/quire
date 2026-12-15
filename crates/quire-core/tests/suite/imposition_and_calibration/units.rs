use super::{
    Document, ImpositionSpec, MM_TO_PT, Object, ScalingMode, impose_folio_pdf, page_placements,
    synthetic_pdf,
};
use quire_core::diagnostics::WarningDetail;
use quire_core::impose::inspect_pdf;

pub(super) fn page_boxes(
    media: [Object; 4],
    trim: Option<[Object; 4]>,
    unit: i64,
    turn: i64,
) -> Vec<u8> {
    let mut doc = Document::load_mem(&synthetic_pdf(8, 148., 210.)).unwrap();
    for pid in doc.get_pages().into_values() {
        let page = doc.get_dictionary_mut(pid).unwrap();
        page.set("MediaBox", Object::Array(media.to_vec()));
        if let Some(trim) = &trim {
            page.set("TrimBox", Object::Array(trim.to_vec()));
        }
        page.set("UserUnit", Object::Integer(unit));
        page.set("Rotate", Object::Integer(turn));
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn fitted_forms_retain_physical_width_at_large_scales_and_origins() {
    for (origin, span, unit) in [
        (0, 14_400, 75_000),
        (-100_000_000, 4, 100),
        (100_000_000, 4, 100),
    ] {
        for turn in [0, 90, 180, 270] {
            let rect = [origin, origin, origin + span, origin + span];
            let pdf = page_boxes(rect.map(Object::Integer), None, unit, turn);
            let spec = ImpositionSpec {
                scaling_mode: ScalingMode::Fit,
                ..Default::default()
            };
            let result = impose_folio_pdf(&pdf, &spec).unwrap();
            let target = 148.5 * MM_TO_PT;
            assert!((result.scale_factor * (unit * span) as f64 - target).abs() < 1e-5);
            let doc = Document::load_mem(&result.pdf_bytes).unwrap();
            let placements = page_placements(&doc, 1);
            assert_eq!(placements.len(), 2);
            for p in placements {
                let [a, b, c, d, _, _] = p.m;
                let side = (a * d - b * c).abs().sqrt() * span as f64;
                assert!((side - target).abs() < 1e-5, "{:?}", p.m);
            }
            let form_boxes = doc
                .objects
                .values()
                .filter_map(|o| o.as_stream().ok()?.dict.get(b"BBox").ok()?.as_array().ok())
                .collect::<Vec<_>>();
            assert!(!form_boxes.is_empty());
            for bbox in form_boxes {
                let corners = bbox.iter().map(|v| v.as_i64().unwrap()).collect::<Vec<_>>();
                assert_eq!(corners, rect);
            }
        }
    }
}

#[test]
fn narrow_trim_boxes_preserve_the_published_decimal_edges_before_creep_checks() {
    for (x0, x1, width, unit) in [
        (0., 0.75, 0.75, 40),
        (0., 0.25, 0.25, 120),
        (100_000., 100_000.02, 0.02, 1500),
        (-100_000.02, -100_000., 0.02, 1500),
    ] {
        for turn in [0, 90, 180, 270] {
            let height = 300. / unit as f32;
            let trim = if turn % 180 == 0 {
                [x0, 0., x1, height]
            } else {
                [0., x0, height, x1]
            };
            let media = [-110_000, -110_000, 110_000, 110_000].map(Object::Integer);
            let pdf = page_boxes(media, Some(trim.map(Object::Real)), unit, turn);
            let info = inspect_pdf(&pdf, None).unwrap().info;
            assert!((info.page_width_mm * MM_TO_PT - width * unit as f64).abs() < 1e-5);
            for (creep_mm, hidden) in [(10., false), (12., true)] {
                let spec = ImpositionSpec {
                    sheets_per_signature: 2,
                    creep_mm,
                    ..Default::default()
                };
                let result = impose_folio_pdf(&pdf, &spec).unwrap();
                let blocked = result.structured_warnings.iter().any(|w| matches!(&w.detail,
                    Some(WarningDetail::CreepClipsPage { hidden_signatures, .. }) if hidden_signatures == &[1]));
                assert_eq!(blocked, hidden, "{trim:?}, {turn}°, {creep_mm} mm");
            }
        }
    }
}

#[test]
fn a_tiny_positive_print_scale_is_never_reported_as_zero() {
    let pdf = page_boxes([0, 0, 14_400, 14_400].map(Object::Integer), None, 75_000, 0);
    let result = impose_folio_pdf(&pdf, &ImpositionSpec::default()).unwrap();
    let pct = result.scale_factor * 100.;
    assert!(pct > 0. && pct < 0.01);
    assert!(
        result
            .structured_warnings
            .iter()
            .any(|w| matches!(&w.detail,
        Some(WarningDetail::PagesScaledDown { scale_percent: Some(n), .. })
            if *n == pct && w.message.contains("<0.01%")))
    );
}

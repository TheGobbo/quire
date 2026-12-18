use super::{
    DuplexMode, FlipEdge, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec,
    SewingMarksMode, SewingMarksSpec, generate_calibration_sheet_pdf, impose_folio_pdf,
    preview_imposition, synthetic_pdf,
};
use lopdf::Document;
use lopdf::content::Content;
use quire_core::model::MM_TO_PT;

const FORMATS: [ImpositionFormat; 4] = [
    ImpositionFormat::Folio,
    ImpositionFormat::Quarto,
    ImpositionFormat::Octavo,
    ImpositionFormat::Sextodecimo,
];
const SHEETS: [(f64, f64); 3] = [(297.0, 210.0), (279.4, 215.9), (100.0, 100.0)];
const TOLERANCE_MM: f64 = 0.01;

#[test]
fn print_offset_defaults_to_zero_for_specs_saved_before_it_existed() {
    let mut json = serde_json::to_value(ImpositionSpec {
        back_offset_x_mm: 1.5,
        ..Default::default()
    })
    .expect("serialize");
    let fields = json.as_object_mut().unwrap();
    for key in ["print_offset_x_mm", "print_offset_y_mm"] {
        assert_eq!(fields.remove(key), Some(serde_json::json!(0.0)));
    }
    let old: ImpositionSpec = serde_json::from_value(json).expect("old spec loads");
    assert_eq!((old.print_offset_x_mm, old.print_offset_y_mm), (0.0, 0.0));
    assert_eq!(old.back_offset_x_mm, 1.5);
    assert_eq!(old.side_offset_mm(false), (0.0, 0.0));
    assert_eq!(old.side_offset_mm(true), (1.5, 0.0));
}

/// A home printer as a rigid map. The front pass lands `front` mm off in paper
/// coordinates. The back pass lands `back` mm off in its own feed coordinates,
/// which are the back PDF page's coordinates before the sheet is turned.
#[derive(Clone, Copy, Debug)]
struct Printer {
    front: (f64, f64),
    back: (f64, f64),
}

impl Printer {
    const EXACT: Self = Self {
        front: (0.0, 0.0),
        back: (0.0, 0.0),
    };

    /// Where a PDF point of one side lands on the paper, seen from the front, in mm.
    fn land(self, spec: &ImpositionSpec, is_back: bool, (x, y): (f64, f64)) -> (f64, f64) {
        let (x, y) = (x / MM_TO_PT, y / MM_TO_PT);
        if !is_back {
            return (x + self.front.0, y + self.front.1);
        }
        let (x, y) = (x + self.back.0, y + self.back.1);
        if spec.back_needs_180_rotation() {
            (x, spec.sheet_height_mm - y)
        } else {
            (spec.sheet_width_mm - x, y)
        }
    }

    /// The back offset the calibration sheet reads for this printer: the back's
    /// error relative to the front, in the back's upright reading frame. The
    /// book turn mirrors the front's X error.
    fn back_reading(self, spec: &ImpositionSpec) -> (f64, f64) {
        let turn = if spec.back_needs_180_rotation() {
            -1.0
        } else {
            1.0
        };
        (
            -self.front.0 - turn * self.back.0,
            self.front.1 - turn * self.back.1,
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Mark,
    Clip,
    Form,
}

/// One painted path, clip or form placement of a sheet side.
struct Path<P> {
    points: Vec<P>,
    kind: Kind,
}

/// Decode every path and form placement of each page, tracking `q`, `Q` and `cm`.
fn sheet_paths(pdf: &[u8]) -> Vec<Vec<Path<(f64, f64)>>> {
    let doc = Document::load_mem(pdf).expect("parse imposed pdf");
    doc.get_pages()
        .into_values()
        .map(|page_id| {
            let bytes = doc.get_page_content(page_id);
            let ops = Content::decode(&bytes).expect("decode").operations;
            let mut ctm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            let mut stack = Vec::new();
            let mut paths = Vec::new();
            let mut current: Vec<(f64, f64)> = Vec::new();
            for op in ops {
                let n: Vec<f64> = op
                    .operands
                    .iter()
                    .filter_map(|o| o.as_float().ok().map(f64::from))
                    .collect();
                let at = |m: &[f64; 6], x: f64, y: f64| {
                    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
                };
                match op.operator.as_str() {
                    "q" => stack.push(ctm),
                    "Q" => ctm = stack.pop().expect("balanced q"),
                    "cm" => {
                        let m = ctm;
                        ctm = [
                            n[0] * m[0] + n[1] * m[2],
                            n[0] * m[1] + n[1] * m[3],
                            n[2] * m[0] + n[3] * m[2],
                            n[2] * m[1] + n[3] * m[3],
                            n[4] * m[0] + n[5] * m[2] + m[4],
                            n[4] * m[1] + n[5] * m[3] + m[5],
                        ];
                    }
                    "m" | "l" => current.push(at(&ctm, n[0], n[1])),
                    "c" => {
                        for i in 0..3 {
                            current.push(at(&ctm, n[2 * i], n[2 * i + 1]));
                        }
                    }
                    "re" => {
                        let (x, y, w, h) = (n[0], n[1], n[2], n[3]);
                        for (px, py) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h)] {
                            current.push(at(&ctm, px, py));
                        }
                    }
                    "S" | "s" | "f" | "F" | "f*" | "B" | "b" | "n" => {
                        paths.push(Path {
                            points: std::mem::take(&mut current),
                            kind: if op.operator == "n" {
                                Kind::Clip
                            } else {
                                Kind::Mark
                            },
                        });
                    }
                    "Do" => paths.push(Path {
                        points: vec![at(&ctm, 0.0, 0.0), at(&ctm, 1.0, 0.0), at(&ctm, 0.0, 1.0)],
                        kind: Kind::Form,
                    }),
                    _ => {}
                }
            }
            paths
        })
        .collect()
}

/// Every path of the job as it lands on the paper, seen from the front, in mm.
fn landed(spec: &ImpositionSpec, printer: Printer, pages: usize) -> Vec<Vec<Path<(f64, f64)>>> {
    let (page_w, page_h) = page_size(spec);
    let pdf = synthetic_pdf(pages, page_w, page_h);
    let imposed = impose_folio_pdf(&pdf, spec).expect("impose");
    let sides = sheet_paths(&imposed.pdf_bytes);
    let count = sides.len();
    sides
        .into_iter()
        .enumerate()
        .map(|(i, paths)| {
            let is_back = match spec.duplex_mode {
                DuplexMode::ManualDuplex => i >= count / 2,
                _ => i % 2 == 1,
            };
            paths
                .into_iter()
                .map(|p| Path {
                    points: p
                        .points
                        .into_iter()
                        .map(|pt| printer.land(spec, is_back, pt))
                        .collect(),
                    kind: p.kind,
                })
                .collect()
        })
        .collect()
}

fn page_size(spec: &ImpositionSpec) -> (f64, f64) {
    let (cols, rows) = spec.format.grid_dims();
    (
        spec.sheet_width_mm / cols as f64 - 6.0,
        spec.sheet_height_mm / rows as f64 - 6.0,
    )
}

fn base_spec(
    format: ImpositionFormat,
    (w, h): (f64, f64),
    flip_edge: FlipEdge,
    duplex_mode: DuplexMode,
) -> ImpositionSpec {
    ImpositionSpec {
        sheet_width_mm: w,
        sheet_height_mm: h,
        format,
        sheets_per_signature: 2,
        flip_edge,
        duplex_mode,
        reverse_manual_backs: true,
        ..Default::default()
    }
}

fn printers() -> [Printer; 2] {
    [
        Printer {
            front: (1.5, -0.75),
            back: (-1.25, 2.0),
        },
        Printer {
            front: (-2.0, 1.25),
            back: (0.5, -1.5),
        },
    ]
}

fn every_job(mut check: impl FnMut(&ImpositionSpec, &str)) {
    for format in FORMATS {
        for sheet in SHEETS {
            for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
                for duplex_mode in [DuplexMode::Duplex, DuplexMode::ManualDuplex] {
                    let spec = base_spec(format, sheet, flip_edge, duplex_mode);
                    if spec.validate().is_err() {
                        continue;
                    }
                    let ctx = format!("{format:?} {sheet:?} {flip_edge:?} {duplex_mode:?}");
                    check(&spec, &ctx);
                }
            }
        }
    }
}

fn corrected(spec: &ImpositionSpec, printer: Printer) -> ImpositionSpec {
    let (back_x, back_y) = printer.back_reading(spec);
    ImpositionSpec {
        print_offset_x_mm: -printer.front.0,
        print_offset_y_mm: -printer.front.1,
        back_offset_x_mm: back_x,
        back_offset_y_mm: back_y,
        ..spec.clone()
    }
}

/// With the centre correction cancelling the front error and the back offset
/// set to the calibration reading, a shifted printer puts every page and mark
/// on both sides exactly where an exact printer puts the uncorrected job.
#[test]
fn print_correction_cancels_a_rigid_printer_shift_on_both_sides() {
    every_job(|spec, ctx| {
        let spec = ImpositionSpec {
            fold_marks: true,
            trim_marks: true,
            collation_marks: true,
            spine_bounds_marks: true,
            sewing_marks: SewingMarksSpec {
                mode: SewingMarksMode::AllFolios,
                ..Default::default()
            },
            ..spec.clone()
        };
        let pages = 2 * spec.format.pages_per_sheet();
        let ideal = landed(&spec, Printer::EXACT, pages);
        for printer in printers() {
            let fixed = corrected(&spec, printer);
            let got = landed(&fixed, printer, pages);
            assert_eq!(got.len(), ideal.len(), "{ctx}");
            for (side, (got, want)) in got.iter().zip(&ideal).enumerate() {
                assert_eq!(got.len(), want.len(), "{ctx} side {side}");
                let points = |paths: &[Path<(f64, f64)>]| -> Vec<(f64, f64)> {
                    paths.iter().flat_map(|p| p.points.clone()).collect()
                };
                for (g, w) in points(got).iter().zip(&points(want)) {
                    assert!(
                        (g.0 - w.0).abs() < TOLERANCE_MM && (g.1 - w.1).abs() < TOLERANCE_MM,
                        "{ctx} {printer:?} side {side}: landed at {g:?}, exact print at {w:?}"
                    );
                }
            }
        }
    });
}

/// Fold marks lie on the paper's folds, and sewing and spine-bound marks are
/// centred on a vertical fold, after the corrected job meets the shifted printer.
#[test]
fn corrected_fold_sewing_and_spine_marks_land_on_the_paper_folds() {
    every_job(|spec, ctx| {
        let pages = 2 * spec.format.pages_per_sheet();
        let (page_w, page_h) = page_size(spec);
        let geometry = preview_imposition(
            spec,
            &ImpositionPreviewQuery {
                logical_pages: Some(pages),
                source_page_w_mm: Some(page_w),
                source_page_h_mm: Some(page_h),
                ..Default::default()
            },
        )
        .expect("preview")
        .sheet;
        let on = |folds: &[f64], v: f64| folds.iter().any(|f| (f - v).abs() < TOLERANCE_MM);
        let marks_only = ImpositionSpec {
            collation_marks: false,
            ..spec.clone()
        };
        let configs: [(&str, ImpositionSpec); 4] = [
            (
                "fold",
                ImpositionSpec {
                    fold_marks: true,
                    ..marks_only.clone()
                },
            ),
            (
                "spine",
                ImpositionSpec {
                    spine_bounds_marks: true,
                    ..marks_only.clone()
                },
            ),
            (
                "sewing all folios",
                ImpositionSpec {
                    sewing_marks: SewingMarksSpec {
                        mode: SewingMarksMode::AllFolios,
                        ..Default::default()
                    },
                    ..marks_only.clone()
                },
            ),
            (
                "sewing centre",
                ImpositionSpec {
                    sewing_marks: SewingMarksSpec {
                        mode: SewingMarksMode::SignatureCenter,
                        ..Default::default()
                    },
                    ..marks_only.clone()
                },
            ),
        ];
        for (kind, config) in configs {
            for printer in printers() {
                let fixed = corrected(&config, printer);
                let mut seen = 0;
                for paths in landed(&fixed, printer, pages) {
                    let boxes: Vec<[f64; 4]> = paths
                        .iter()
                        .filter(|p| p.kind == Kind::Mark)
                        .map(|p| {
                            p.points.iter().fold(
                                [f64::MAX, f64::MAX, f64::MIN, f64::MIN],
                                |[x0, y0, x1, y1], &(x, y)| {
                                    [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
                                },
                            )
                        })
                        .collect();
                    seen += boxes.len();
                    if kind == "spine" {
                        // A split head tick leaves a gap around the fold; judge each row as one mark.
                        let mut rows: Vec<(f64, f64, f64)> = Vec::new();
                        for [x0, y0, x1, _] in &boxes {
                            match rows.iter_mut().find(|r| (r.0 - y0).abs() < TOLERANCE_MM) {
                                Some(r) => *r = (r.0, r.1.min(*x0), r.2.max(*x1)),
                                None => rows.push((*y0, *x0, *x1)),
                            }
                        }
                        for (y, x0, x1) in rows {
                            assert!(
                                on(&geometry.vertical_folds, (x0 + x1) * 0.5),
                                "{ctx} {kind} {printer:?}: tick at y {y} spans {x0}..{x1}"
                            );
                        }
                        continue;
                    }
                    for b @ [x0, y0, x1, y1] in boxes {
                        let ok = if kind == "fold" {
                            ((x1 - x0) < TOLERANCE_MM && on(&geometry.vertical_folds, x0))
                                || ((y1 - y0) < TOLERANCE_MM && on(&geometry.horizontal_folds, y0))
                        } else {
                            on(&geometry.vertical_folds, (x0 + x1) * 0.5)
                        };
                        assert!(ok, "{ctx} {kind} {printer:?}: mark {b:?} is off the folds");
                    }
                }
                if kind == "fold" {
                    assert!(seen > 0, "{ctx}: no fold marks printed");
                }
            }
        }
    });
}

/// A zero correction is the absence of a correction: the imposed job and the
/// calibration sheet keep every byte, including for a negative zero.
#[test]
fn zero_print_correction_keeps_imposed_and_calibration_pdfs_byte_identical() {
    let pdf = synthetic_pdf(8, 140.0, 200.0);
    for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
        for (back_x, back_y) in [(0.0, 0.0), (1.25, -0.5), (-0.0, -0.0)] {
            let mut json = serde_json::to_value(ImpositionSpec {
                flip_edge,
                back_offset_x_mm: back_x,
                back_offset_y_mm: back_y,
                fold_marks: true,
                ..Default::default()
            })
            .unwrap();
            let fields = json.as_object_mut().unwrap();
            fields.remove("print_offset_x_mm");
            fields.remove("print_offset_y_mm");
            let saved: ImpositionSpec = serde_json::from_value(json).unwrap();
            let imposed = impose_folio_pdf(&pdf, &saved).unwrap().pdf_bytes;
            let calibration = generate_calibration_sheet_pdf(&saved).unwrap();
            for zero in [0.0, -0.0] {
                let spec = ImpositionSpec {
                    print_offset_x_mm: zero,
                    print_offset_y_mm: zero,
                    ..saved.clone()
                };
                let ctx = format!("{flip_edge:?} back ({back_x}, {back_y}) centre {zero}");
                assert!(
                    imposed == impose_folio_pdf(&pdf, &spec).unwrap().pdf_bytes,
                    "{ctx}"
                );
                assert!(
                    calibration == generate_calibration_sheet_pdf(&spec).unwrap(),
                    "{ctx}"
                );
            }
        }
    }
}

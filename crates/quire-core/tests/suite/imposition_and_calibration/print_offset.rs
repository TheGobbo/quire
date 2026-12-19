use super::{
    DuplexMode, FlipEdge, ImpositionFormat, ImpositionPreviewQuery, ImpositionSpec,
    SewingMarksMode, SewingMarksSpec, generate_calibration_sheet_pdf, impose_folio_pdf,
    preview_imposition, synthetic_pdf,
};
use lopdf::Document;
use lopdf::content::Content;
use quire_core::diagnostics::{
    ClipSide, ImpositionShiftField, StructuredWarning, WarningCode, WarningDetail,
};
use quire_core::model::{
    AssetId, Block, ImagePlacement, ImageSpecPatch, Inline, LiteraryNode, MM_TO_PT, NodeId,
    NodeKind, PageArtworkFit, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, QuireSession};

use crate::common;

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

fn edge_warning(warnings: &[StructuredWarning]) -> Option<(ClipSide, bool, bool)> {
    let mut found = warnings.iter().filter_map(|w| match w.detail {
        Some(WarningDetail::BackPageClipped {
            side,
            horizontal,
            vertical,
            ..
        }) => Some((side, horizontal, vertical)),
        _ => None,
    });
    let first = found.next();
    assert!(found.next().is_none(), "one edge warning per job");
    first
}

/// An imported page may print to its edge, so any shift past the sheet edge
/// warns, naming each face it happens on. The preview traverses every page a
/// translated side moves, and agrees with the imposed PDF.
#[test]
fn imported_pages_warn_on_the_face_the_print_correction_pushes_past_the_edge() {
    let pdf = synthetic_pdf(4, 148.5, 210.0);
    let query = ImpositionPreviewQuery {
        logical_pages: Some(4),
        source_page_w_mm: Some(148.5),
        source_page_h_mm: Some(210.0),
        ..Default::default()
    };
    use ImpositionShiftField::{BackOffsetX, BackOffsetY, PrintOffsetX, PrintOffsetY};
    for (centre, back, expected, fields) in [
        ((0.0, 0.0), (0.0, 0.0), None, &[][..]),
        // The back undoes the front's X correction, so only the front moves.
        (
            (2.0, 0.0),
            (2.0, 0.0),
            Some((ClipSide::Front, true, false)),
            &[PrintOffsetX][..],
        ),
        (
            (-3.0, 0.0),
            (0.0, 0.0),
            Some((ClipSide::Both, true, false)),
            &[PrintOffsetX],
        ),
        (
            (0.0, 1.0),
            (0.0, -1.0),
            Some((ClipSide::Front, false, true)),
            &[PrintOffsetY],
        ),
        (
            (0.0, 0.0),
            (0.0, 1.5),
            Some((ClipSide::Back, false, true)),
            &[BackOffsetY],
        ),
        // The back moves by 2 + 3 = 5 mm: both fields push it.
        (
            (-3.0, 0.0),
            (2.0, 0.0),
            Some((ClipSide::Both, true, false)),
            &[PrintOffsetX, BackOffsetX],
        ),
        // The back moves by 2 - 3 = -1 mm: reducing Back X would widen its clip.
        (
            (3.0, 0.0),
            (2.0, 0.0),
            Some((ClipSide::Both, true, false)),
            &[PrintOffsetX],
        ),
    ] {
        let spec = ImpositionSpec {
            sheets_per_signature: 1,
            print_offset_x_mm: centre.0,
            print_offset_y_mm: centre.1,
            back_offset_x_mm: back.0,
            back_offset_y_mm: back.1,
            ..Default::default()
        };
        let preview = preview_imposition(&spec, &query).unwrap();
        let imposed = impose_folio_pdf(&pdf, &spec).unwrap();
        let ctx = format!("centre {centre:?} back {back:?}");
        for warnings in [&preview.structured_warnings, &imposed.structured_warnings] {
            let named = warnings.iter().find_map(|w| match &w.detail {
                Some(WarningDetail::BackPageClipped { fields, .. }) => Some(fields.as_slice()),
                _ => None,
            });
            assert_eq!(named.unwrap_or_default(), fields, "{ctx}");
            // Only the page box of an imported page is known, so a partial clip is a note.
            for clip in warnings
                .iter()
                .filter(|w| w.code == WarningCode::BackPageClipped)
            {
                assert!(clip.is_informational(), "{ctx}");
            }
        }
        assert_eq!(
            edge_warning(&preview.structured_warnings),
            expected,
            "{ctx}"
        );
        assert_eq!(
            edge_warning(&imposed.structured_warnings),
            expected,
            "{ctx}"
        );
    }
}

/// A shift that moves an imported page fully off the sheet hides it, which
/// counts even though the page's ink is unknown.
#[test]
fn an_imported_page_the_print_correction_hides_still_counts() {
    // Sixteen 25 mm cells on a 100 mm sheet. The back moves by 25 + 5 = 30 mm,
    // which clears its outer column.
    let pdf = synthetic_pdf(32, 25.0, 25.0);
    let spec = ImpositionSpec {
        format: ImpositionFormat::Sextodecimo,
        sheet_width_mm: 100.0,
        sheet_height_mm: 100.0,
        sheet_margin_mm: 0.0,
        sheets_per_signature: 1,
        print_offset_x_mm: -5.0,
        back_offset_x_mm: 25.0,
        ..Default::default()
    };
    let imposed = impose_folio_pdf(&pdf, &spec).unwrap();
    let clip = imposed
        .structured_warnings
        .iter()
        .find(|w| w.code == WarningCode::BackPageClipped)
        .unwrap();
    assert!(!clip.hidden_page_signatures().is_empty(), "{clip:?}");
    assert!(!clip.is_informational());
}

fn long_book(plate: bool) -> Work {
    let prose = (0..40)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Paragraph {i}: the tide came in over the flats while the lamps were lit."
            ))])
        })
        .collect::<Vec<_>>();
    let mut blocks = prose.clone();
    if plate {
        blocks.insert(
            20,
            Block::Image {
                asset_id: AssetId("plate.png".into()),
                alt: "Plate".into(),
                caption: None,
            },
        );
    }
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Harbour lights".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Low water".into(),
            blocks,
            children: vec![],
        }],
        ..Default::default()
    };
    if plate {
        work.assets.insert(
            "plate.png".to_string(),
            "image/png",
            common::make_png(600, 900),
        );
    }
    work
}

/// The edge warning of a compiled book after a print correction, as the
/// settings report it and as the imposed PDF reports it.
fn compiled_edge_warning(
    session: &mut QuireSession,
    centre: (f64, f64),
    back: (f64, f64),
) -> Option<(ClipSide, bool, bool, Option<usize>)> {
    session
        .set_imposition(
            1,
            ImpositionPatch {
                print_offset_x_mm: Some(centre.0),
                print_offset_y_mm: Some(centre.1),
                back_offset_x_mm: Some(back.0),
                back_offset_y_mm: Some(back.1),
                ..Default::default()
            },
        )
        .unwrap();
    let page = |warnings: &[StructuredWarning]| {
        edge_warning(warnings).map(|(side, h, v)| {
            let page = warnings
                .iter()
                .find(|w| matches!(w.detail, Some(WarningDetail::BackPageClipped { .. })))
                .and_then(|w| w.page);
            (side, h, v, page)
        })
    };
    let reported = page(&session.compiled_diagnostics(1).unwrap().structured_warnings);
    let imposed = page(&session.impose_volume(1).unwrap().structured_warnings);
    assert_eq!(reported, imposed, "centre {centre:?} back {back:?}");
    reported
}

/// A compiled page prints its running head and folio inside the margins, on
/// lines a set distance from the trim. A print correction warns exactly when
/// one of those lines, the text block, or artwork that bleeds to the trim
/// leaves the sheet.
#[test]
fn compiled_pages_warn_only_when_printed_ink_leaves_the_sheet() {
    let Some(mut session) = common::make_session(long_book(false), true) else {
        return;
    };
    assert!(
        session
            .compile_and_inspect(1)
            .unwrap()
            .edge_art_pages
            .is_empty()
    );
    // The default book fits A4 folded once, so each page fills the sheet.
    // Typst sets the running head's 8 pt line in the top 72% of the 16 mm
    // head margin, 0.28 em above the line box's foot, and an accented capital
    // reaches 0.91 em above that. The 8.5 pt folio sits below the top 32% of
    // the 18 mm foot margin.
    let head = 16.0 * 0.72 - 8.0 * (0.28 + 0.91) / MM_TO_PT;
    let foot = 18.0 * 0.68 - 8.5 / MM_TO_PT;
    // Spine-aligned pages leave any spare in the cell at the sheet edge,
    // beside the 14 mm outer margin.
    let outer = 14.0 + (297.0 / 2.0 - quire_core::model::bounds::TRIM_WIDTH_DEFAULT_MM);
    let mut warns =
        |centre, back| compiled_edge_warning(&mut session, centre, back).map(|w| (w.0, w.1, w.2));
    // No paper middle correction can push a head or folio off the sheet.
    for centre in [(1.0, 1.0), (-2.0, 2.0), (5.0, -5.0), (-5.0, 5.0)] {
        assert_eq!(warns(centre, (0.0, 0.0)), None, "centre {centre:?}");
    }
    let vertical = Some((ClipSide::Back, false, true));
    // A back offset of +10 mm moves the running heads past the top edge.
    assert_eq!(warns((0.0, 0.0), (0.0, 10.0)), vertical);
    assert_eq!(warns((0.0, 0.0), (0.0, head - 0.01)), None);
    assert_eq!(warns((0.0, 0.0), (0.0, head + 0.01)), vertical);
    assert_eq!(warns((0.0, 0.0), (0.0, -foot + 0.01)), None);
    assert_eq!(warns((0.0, 0.0), (0.0, -foot - 0.01)), vertical);
    // The back also moves by paper middle Y.
    assert_eq!(warns((0.0, 2.0), (0.0, head - 2.0 - 0.01)), None);
    assert_eq!(warns((0.0, 2.0), (0.0, head - 2.0 + 0.01)), vertical);
    let horizontal = Some((ClipSide::Back, true, false));
    assert_eq!(warns((0.0, 0.0), (outer - 0.01, 0.0)), None);
    assert_eq!(warns((0.0, 0.0), (outer + 0.01, 0.0)), horizontal);

    // A full-page plate bleeds to the trim, so any shift past its edge warns.
    let Some(mut session) = common::make_session(long_book(true), true) else {
        return;
    };
    // The same plate fitted inside the margins stays inside the text block.
    for (fit, bleeds) in [
        (PageArtworkFit::Margins, false),
        (PageArtworkFit::Cover, true),
    ] {
        session
            .configure_image(
                AssetId("plate.png".into()),
                ImageSpecPatch {
                    placement: Some(ImagePlacement::FullPagePlate),
                    plate_fit: Some(fit),
                    ..Default::default()
                },
            )
            .unwrap();
        let art = session.compile_and_inspect(1).unwrap().edge_art_pages;
        assert_eq!(!art.is_empty(), bleeds, "{fit:?}");
    }
    let art = session
        .compiled_diagnostics(1)
        .unwrap()
        .edge_art_pages
        .clone();
    let [plate] = art[..] else {
        panic!("one plate page, got {art:?}");
    };
    let warning = compiled_edge_warning(&mut session, (0.0, 1.0), (0.0, 0.0)).unwrap();
    assert_eq!((warning.2, warning.3), (true, Some(plate)));
    // The compile knows where its pages print, so a clip of that ink counts.
    let clip = session
        .compiled_diagnostics(1)
        .unwrap()
        .structured_warnings
        .iter()
        .find(|w| w.code == WarningCode::BackPageClipped)
        .cloned()
        .unwrap();
    assert!(!clip.is_informational());
    assert_eq!(
        compiled_edge_warning(&mut session, (0.0, 0.0), (0.0, 0.0)),
        None
    );
}

/// Marks near the edge clip on whichever face the correction moves outward.
#[test]
fn front_marks_warn_when_the_print_correction_moves_them_off_the_sheet() {
    let query = ImpositionPreviewQuery {
        logical_pages: Some(4),
        source_page_w_mm: Some(140.0),
        source_page_h_mm: Some(200.0),
        ..Default::default()
    };
    let marks = |centre_y: f64, back_y: f64| {
        let spec = ImpositionSpec {
            sheets_per_signature: 1,
            trim_marks: true,
            print_offset_y_mm: centre_y,
            back_offset_y_mm: back_y,
            ..Default::default()
        };
        preview_imposition(&spec, &query)
            .unwrap()
            .structured_warnings
            .iter()
            .find_map(|w| match w.detail {
                Some(WarningDetail::BackMarksClipped { side, trim, .. }) => Some((side, trim)),
                _ => None,
            })
    };
    assert_eq!(marks(0.0, 0.0), None);
    assert_eq!(marks(-1.0, 1.0), Some((ClipSide::Front, true)));
    assert_eq!(marks(0.0, -1.0), Some((ClipSide::Back, true)));
    assert_eq!(marks(-1.0, 0.0), Some((ClipSide::Both, true)));
}

/// The first `cm` of each imposed page: the side's turn and translation.
fn side_matrices(spec: &ImpositionSpec) -> Vec<[f64; 6]> {
    let (page_w, page_h) = page_size(spec);
    let imposed = impose_folio_pdf(&synthetic_pdf(4, page_w, page_h), spec).expect("impose");
    let doc = Document::load_mem(&imposed.pdf_bytes).expect("parse imposed pdf");
    doc.get_pages()
        .into_values()
        .map(|page_id| {
            let bytes = doc.get_page_content(page_id);
            let op = Content::decode(&bytes)
                .expect("decode")
                .operations
                .into_iter()
                .find(|op| op.operator == "cm")
                .expect("side matrix");
            let n: Vec<f64> = op
                .operands
                .iter()
                .map(|o| f64::from(o.as_float().unwrap()))
                .collect();
            n.try_into().unwrap()
        })
        .collect()
}

// Stored readings are kept on a sheet turn: the turn moves a printer's shift
// in an unknown direction, so nothing guesses a new value. Each side's matrix
// carries the stored correction on either sheet orientation.
#[test]
fn print_corrections_stay_as_stored_when_the_sheet_turns() {
    let (cx, cy, bx, by) = (1.5, -0.75, 2.25, -1.25);
    for flip_edge in [FlipEdge::ShortEdge, FlipEdge::LongEdge] {
        let landscape = ImpositionSpec {
            print_offset_x_mm: cx,
            print_offset_y_mm: cy,
            back_offset_x_mm: bx,
            back_offset_y_mm: by,
            ..base_spec(
                ImpositionFormat::Folio,
                (297.0, 210.0),
                flip_edge,
                DuplexMode::Duplex,
            )
        };
        let portrait = ImpositionSpec {
            sheet_width_mm: landscape.sheet_height_mm,
            sheet_height_mm: landscape.sheet_width_mm,
            ..landscape.clone()
        };
        for spec in [&landscape, &portrait] {
            let ctx = format!(
                "{flip_edge:?} {} x {}",
                spec.sheet_width_mm, spec.sheet_height_mm
            );
            // The book turn is about the vertical axis: a landscape sheet turns
            // over its short edge, a portrait one over its long edge. The other
            // flip edge reaches the printer upside down.
            let upright = spec.sheet_width_mm >= spec.sheet_height_mm;
            let turned = (flip_edge == FlipEdge::LongEdge) == upright;
            let (w, h) = (
                spec.sheet_width_mm * MM_TO_PT,
                spec.sheet_height_mm * MM_TO_PT,
            );
            let (ux, uy) = ((bx - cx) * MM_TO_PT, (by + cy) * MM_TO_PT);
            let front = [1.0, 0.0, 0.0, 1.0, cx * MM_TO_PT, cy * MM_TO_PT];
            let back = if turned {
                [-1.0, 0.0, 0.0, -1.0, w - ux, h - uy]
            } else {
                [1.0, 0.0, 0.0, 1.0, ux, uy]
            };
            let matrices = side_matrices(spec);
            assert_eq!(matrices.len(), 2, "{ctx}");
            for (got, want) in matrices.iter().zip([front, back]) {
                for (g, w) in got.iter().zip(want) {
                    assert!((g - w).abs() < 1e-3, "{ctx}: {got:?} != {want:?}");
                }
            }
        }
    }
}

/// The side and the front-only kinds a clipped-marks warning names, as
/// `(side, spine_bounds, collation)`.
fn clipped_front_marks(
    spec: &ImpositionSpec,
    query: &ImpositionPreviewQuery,
) -> Option<(ClipSide, bool, bool)> {
    preview_imposition(spec, query)
        .unwrap()
        .structured_warnings
        .iter()
        .find_map(|w| match w.detail {
            Some(WarningDetail::BackMarksClipped {
                side,
                spine_bounds,
                collation,
                ..
            }) => Some((side, spine_bounds, collation)),
            _ => None,
        })
}

/// Spine ticks and collation bars print only on the front. When the
/// correction moves them past the paper edge, the clipped-marks warning names them.
#[test]
fn front_only_marks_warn_when_the_print_correction_moves_them_off_the_sheet() {
    let spine = ImpositionSpec {
        spine_bounds_marks: true,
        collation_marks: false,
        sheet_margin_mm: 4.5,
        ..Default::default()
    };
    let query = ImpositionPreviewQuery {
        logical_pages: Some(4),
        ..Default::default()
    };
    let moved = |spec: &ImpositionSpec, y: f64| ImpositionSpec {
        print_offset_y_mm: y,
        ..spec.clone()
    };
    assert_eq!(clipped_front_marks(&spine, &query), None);
    assert_eq!(
        clipped_front_marks(&moved(&spine, -5.0), &query),
        Some((ClipSide::Front, true, false)),
        "spine tick"
    );

    // Five signatures step the bar down to 4 mm above the foot. The last
    // signature's bar sits lowest on the spine.
    let collation = ImpositionSpec {
        sheet_width_mm: 100.0,
        sheet_height_mm: 100.0,
        format: ImpositionFormat::Sextodecimo,
        sheets_per_signature: 1,
        ..Default::default()
    };
    let query = ImpositionPreviewQuery {
        logical_pages: Some(160),
        ..Default::default()
    };
    assert_eq!(clipped_front_marks(&collation, &query), None);
    assert_eq!(
        clipped_front_marks(&moved(&collation, -5.0), &query),
        Some((ClipSide::Front, false, true)),
        "collation bar"
    );
}

/// A chapter test print reads the same running-head and folio lines and the
/// same edge art as the whole book, so a correction that keeps the book's
/// ink on the sheet raises no edge warning on the chapter sample either.
#[test]
fn chapter_test_prints_warn_only_when_printed_ink_leaves_the_sheet() {
    use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs};
    type Warning = Option<(ClipSide, bool, bool)>;
    fn warns(session: &mut QuireSession, centre_y: f64, back_y: f64) -> (Warning, [Warning; 2]) {
        let book = compiled_edge_warning(session, (0.0, centre_y), (0.0, back_y));
        let sample = [None, Some(NodeId(1))].map(|node_id| {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    node_id,
                    page: 1,
                    imposed_sheet: true,
                }))
                .unwrap()
            else {
                panic!("missing test print")
            };
            edge_warning(&structured_warnings)
        });
        (book.map(|w| (w.0, w.1, w.2)), sample)
    }
    let Some(mut session) = common::make_session(long_book(false), true) else {
        return;
    };
    session.compile_and_inspect(1).unwrap();
    assert_eq!(warns(&mut session, 3.0, 0.0), (None, [None, None]));
    // A back offset that moves the running heads past the top edge warns on every print.
    let vertical = Some((ClipSide::Back, false, true));
    assert_eq!(
        warns(&mut session, 0.0, 10.0),
        (vertical, [vertical, vertical])
    );

    // A plate that bleeds to the trim warns on any shift past its edge, in
    // the book and in each sample that prints it.
    let Some(mut session) = common::make_session(long_book(true), true) else {
        return;
    };
    session
        .configure_image(
            AssetId("plate.png".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                ..Default::default()
            },
        )
        .unwrap();
    session.compile_and_inspect(1).unwrap();
    assert_eq!(warns(&mut session, 0.0, 0.0), (None, [None, None]));
    // Each sample's first sheet carries the plate, on the face its page lands on.
    let face = |side| Some((side, false, true));
    assert_eq!(
        warns(&mut session, 1.0, 0.0),
        (
            face(ClipSide::Back),
            [face(ClipSide::Front), face(ClipSide::Back)]
        )
    );
}

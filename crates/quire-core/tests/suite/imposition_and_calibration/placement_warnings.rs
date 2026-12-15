use super::{DuplexMode, ImpositionFormat, ScalingMode, synthetic_pdf, synthetic_pdf_with_sizes};
use quire_core::command::{CoreCommand, CoreOutput, ImposePdfArgs};
use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::session::{ImpositionPatch, QuireSession};

pub(super) fn zip_warnings(session: &mut QuireSession) -> Vec<StructuredWarning> {
    let CoreOutput::ImposedSignaturesZip {
        structured_warnings,
        ..
    } = session
        .execute(CoreCommand::ImposePdf(ImposePdfArgs {
            volume_id: 1,
            signature_index: None,
            all_signatures_zip: true,
        }))
        .unwrap()
    else {
        panic!("missing signature archive")
    };
    structured_warnings
}

fn whole_job(session: &mut QuireSession) -> Vec<StructuredWarning> {
    let full = session.impose_volume(1).unwrap().structured_warnings;
    assert_eq!(zip_warnings(session), full);
    full
}

#[test]
fn turning_the_sheet_must_help_both_the_whole_job_and_the_requested_reprint() {
    let recommends_turn = |warnings: &[StructuredWarning]| {
        warnings
            .iter()
            .any(|w| w.code == WarningCode::SheetOrientationMismatch)
    };
    // Turning helps the portrait first signature. A square second
    // signature gains nothing, a landscape one shrinks from 74.25% to 52.5%.
    for (second, whole, reprints) in [
        ((148., 210.), true, [true, true]),
        ((90., 90.), true, [true, false]),
        ((200., 105.), false, [false, false]),
    ] {
        let pdf = synthetic_pdf_with_sizes(16, |i| if i >= 8 { second } else { (148., 210.) });
        let mut session = QuireSession::new();
        session.import_pdf(Some("orientations.pdf"), pdf).unwrap();
        for mode in [ScalingMode::Original, ScalingMode::Fit] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        format: Some(ImpositionFormat::Quarto),
                        sheets_per_signature: Some(1),
                        scaling_mode: Some(mode),
                        ..Default::default()
                    },
                )
                .unwrap();
            let full = whole_job(&mut session);
            for warnings in [&settings.structured_warnings, &full] {
                assert_eq!(recommends_turn(warnings), whole);
                let reduced: Vec<_> = warnings
                    .iter()
                    .filter(|w| w.code == WarningCode::PagesScaledDown)
                    .filter_map(|w| w.page)
                    .collect();
                assert_eq!(
                    reduced,
                    (mode == ScalingMode::Original).then_some(1).as_slice()
                );
            }
            for (i, expected) in reprints.into_iter().enumerate() {
                let member = session.impose_volume_signature(1, Some(i + 1)).unwrap();
                assert_eq!(recommends_turn(&member.structured_warnings), expected);
            }
        }
    }
}

#[test]
fn the_archive_combines_clipped_axes_and_keeps_the_same_page_when_backs_reverse() {
    let pdf = synthetic_pdf_with_sizes(12, |i| match i + 1 {
        7 => (148.5, 160.),
        10 => (100., 210.),
        _ => (100., 160.),
    });
    let mut session = QuireSession::new();
    session.import_pdf(Some("clipped.pdf"), pdf).unwrap();
    let clipped = |warnings: &[StructuredWarning]| {
        warnings
            .iter()
            .filter_map(|w| match w.detail {
                Some(WarningDetail::BackPageClipped {
                    horizontal,
                    vertical,
                    ..
                }) => Some((w.page.unwrap(), horizontal, vertical)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for reverse in [false, true] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    sheets_per_signature: Some(1),
                    duplex_mode: Some(DuplexMode::ManualDuplex),
                    reverse_manual_backs: Some(reverse),
                    back_offset_x_mm: Some(6.),
                    back_offset_y_mm: Some(6.),
                    ..Default::default()
                },
            )
            .unwrap();
        let full = whole_job(&mut session);
        for warnings in [&settings.structured_warnings, &full] {
            assert_eq!(clipped(warnings), [(7, true, true)]);
        }
        for (index, expected) in [
            (1, None),
            (2, Some((7, true, false))),
            (3, Some((10, false, true))),
        ] {
            let single = session.impose_volume_signature(1, Some(index)).unwrap();
            assert_eq!(clipped(&single.structured_warnings), expected.as_slice());
        }
    }
}

#[test]
fn small_fold_losses_follow_the_occupied_page_and_printed_signature() {
    use super::CreepMode::{Auto, Manual};
    use super::PagePositioning::{Centered, SpineAligned};

    let mut session = QuireSession::new();
    session
        .import_pdf(Some("edges.pdf"), synthetic_pdf(12, 140., 185.))
        .unwrap();
    // A centred 140 mm page on landscape A4 has 4.25 mm of spare paper at the fold.
    for (position, mode, creep, dx, expected) in [
        (SpineAligned, Manual, 0., 9., None),
        (SpineAligned, Manual, 0.0003, 0., None),
        (SpineAligned, Manual, 0.0004, 0., Some("0.0004")),
        (SpineAligned, Manual, 0.004, 0., Some("0.004")),
        (SpineAligned, Manual, 0.005, 0., Some("0.01")),
        (SpineAligned, Manual, 0.4999, 0., Some("0.50")),
        (SpineAligned, Manual, 0.5, -9., Some("0.50")),
        (SpineAligned, Manual, 2., 0., Some("2.00")),
        (SpineAligned, Auto, 0., 0., Some("0.11")),
        (Centered, Manual, 4.25, 0., None),
        (Centered, Manual, 4.251, 0., Some("0.001")),
        (Centered, Manual, 4.75, 0., Some("0.50")),
    ] {
        let settings = session
            .set_imposition(
                1,
                ImpositionPatch {
                    custom_signatures: Some(Some(vec![1, 2])),
                    page_positioning: Some(position),
                    creep_mode: Some(mode),
                    creep_mm: Some(creep),
                    paper_caliper_mm: Some(0.105),
                    back_offset_x_mm: Some(dx),
                    ..Default::default()
                },
            )
            .unwrap();
        let check = |warnings: &[StructuredWarning], loss: Option<&str>| {
            let mut clipped = warnings
                .iter()
                .filter(|w| w.code == WarningCode::CreepClipsPage);
            let warning = clipped.next();
            assert_eq!(warning.and_then(|w| w.page), loss.map(|_| 7));
            assert_eq!(
                warning.and_then(|w| w.detail.as_ref()),
                loss.map(|mm| WarningDetail::CreepClipsPage {
                    loss_mm: mm.parse().unwrap(),
                    hidden_signatures: Vec::new(),
                })
                .as_ref()
            );
            if let (Some(w), Some(mm)) = (warning, loss) {
                assert!(!w.is_informational() && w.message.contains(&format!("{mm} mm")));
            }
            assert!(clipped.next().is_none());
            assert_eq!(
                warnings
                    .iter()
                    .any(|w| w.code == WarningCode::BackPageClipped),
                dx != 0.
            );
        };
        let preview = super::selected_geometry::preview(
            &mut session,
            &settings.imposition,
            Default::default(),
        );
        check(&settings.structured_warnings, expected);
        check(&preview.structured_warnings, expected);
        check(&whole_job(&mut session), expected);
        for (signature, loss) in [(1, None), (2, expected)] {
            let member = session.impose_volume_signature(1, Some(signature)).unwrap();
            member.ensure_pages_visible().unwrap();
            check(&member.structured_warnings, loss);
        }
    }
}

#[test]
fn the_archive_reports_the_largest_creep_loss_once_with_a_stable_tie_break() {
    let mut session = QuireSession::new();
    session
        .import_pdf(Some("nested.pdf"), synthetic_pdf(28, 148., 210.))
        .unwrap();
    for (schedule, page) in [(vec![1, 4, 2], 12), (vec![1, 3, 3], 10)] {
        for reverse in [false, true] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        custom_signatures: Some(Some(schedule.clone())),
                        duplex_mode: Some(DuplexMode::BacksOnly),
                        reverse_manual_backs: Some(reverse),
                        creep_mm: Some(12.),
                        ..Default::default()
                    },
                )
                .unwrap();
            let full = whole_job(&mut session);
            for warnings in [&settings.structured_warnings, &full] {
                let losses: Vec<_> = warnings
                    .iter()
                    .filter_map(|w| match w.detail {
                        Some(WarningDetail::CreepClipsPage { loss_mm, .. }) => {
                            Some((w.page.unwrap(), loss_mm))
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(losses, [(page, 12.)]);
            }
        }
    }
}

#[test]
fn completely_hidden_pages_are_ranked_by_the_width_actually_lost_in_any_feed_order() {
    for (widths, first) in [([12., 12.], 4), ([12., 8.], 4), ([8., 12.], 12)] {
        let pdf = synthetic_pdf_with_sizes(16, |i| (widths[i / 8], 38.));
        let mut session = QuireSession::new();
        session.import_pdf(Some("hidden.pdf"), pdf).unwrap();
        for reverse in [false, true] {
            let settings = session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        custom_signatures: Some(Some(vec![2, 2])),
                        duplex_mode: Some(DuplexMode::BacksOnly),
                        reverse_manual_backs: Some(reverse),
                        creep_mm: Some(15.),
                        ..Default::default()
                    },
                )
                .unwrap();
            let proof = session.impose_volume(1).unwrap();
            assert!(proof.ensure_pages_visible().is_err());
            assert!(session.export_all_signatures_zip(1).is_err());
            for warnings in [&settings.structured_warnings, &proof.structured_warnings] {
                let warning = warnings
                    .iter()
                    .find(|w| w.code == WarningCode::CreepClipsPage)
                    .unwrap();
                assert_eq!(warning.page, Some(first));
                assert_eq!(
                    warning.detail,
                    Some(WarningDetail::CreepClipsPage {
                        loss_mm: 12.,
                        hidden_signatures: vec![1, 2],
                    })
                );
            }
        }
    }
}

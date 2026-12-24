use std::io::Cursor;
use zip::ZipArchive;

use super::*;
use crate::archive::{EditCapacity, MAX_ARCHIVE_ENTRY_BYTES};
use crate::edit::{BlockAlignPatch, TextFormat};
use crate::error::ErrorReason;
use crate::model::{NodeKind, Work};

fn manifest_size(session: &mut QuireSession) -> i64 {
    let bytes = session.export_project_archive().unwrap();
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    zip.by_name("project.json").unwrap().size() as i64
}

fn illustrated_project() -> Project {
    let mut work = Work::default();
    work.metadata.title = "Illustrated".into();
    let id = work.assets.insert("plate.png", "image/png", vec![1, 2, 3]);
    let text = |s: &str| Inline::Text(s.to_owned());
    let chapter = |i| LiteraryNode {
        id: NodeId(i),
        kind: NodeKind::Chapter,
        title: format!("A's chapter {i}"),
        blocks: vec![
            Block::paragraph(vec![text("Peter's \"x\" x K k")]),
            Block::paragraph(vec![
                text("x"),
                Inline::LineBreak,
                Inline::Emphasis(vec![text("x")]),
            ]),
            Block::Preformatted {
                content: vec![text("x + x")],
                language: None,
            },
            Block::BlockQuote(vec![Block::Image {
                asset_id: id.clone(),
                alt: String::new(),
                caption: Some("Peter's x".into()),
            }]),
            Block::Table {
                headers: vec![vec![text("x")]],
                rows: vec![vec![vec![Inline::Footnote(vec![text("x")])]]],
            },
        ],
        children: vec![],
    };
    work.tree = vec![LiteraryNode {
        id: NodeId(3),
        kind: NodeKind::Part,
        title: "Peter's x".into(),
        blocks: vec![],
        children: vec![chapter(1), chapter(2)],
    }];
    let mut project = Project::from_work(work);
    project.volumes[0].subtitle_pattern = Some("{volume} {volume} {n}".into());
    project.refresh_book_subtitles().unwrap();
    project.image_overrides.insert(
        id,
        ImageSpec {
            caption_override: Some("Peter's x".into()),
            ..Default::default()
        },
    );
    project
}

fn session(project: &Project) -> QuireSession {
    let mut s = QuireSession::new();
    s.replace_project(project.clone(), AssetStore::default());
    s
}

/// Derive the threshold from a real archive, then move each limit to that
/// threshold and one byte below it without allocating a 256 MiB fixture.
fn check_boundary(
    project: &Project,
    preview: bool,
    edit: impl Fn(&mut QuireSession, bool) -> Result<(), SessionError>,
) {
    let mut s = session(project);
    let original = manifest_size(&mut s);
    let capacity = s.edit_archive_capacity().unwrap();
    let free = MAX_ARCHIVE_ENTRY_BYTES as i64 - original;
    assert!(capacity.after(free).is_ok());
    assert!(capacity.after(free + 1).is_err());
    edit(&mut s, false).unwrap();
    let changed = manifest_size(&mut s);
    let delta = changed - original;
    assert_ne!(delta, 0);

    for remaining in [delta.max(0), (delta - 1).max(0)] {
        for total in [false, true] {
            let mut s = session(project);
            let version = s.state_version();
            s.edit_capacity = std::sync::OnceLock::from(if total {
                EditCapacity::new(
                    original,
                    crate::policy::runtime_max_archive_total_bytes()
                        - (original + remaining) as usize,
                )
            } else {
                EditCapacity::new(MAX_ARCHIVE_ENTRY_BYTES as i64 - remaining, 0)
            });
            for dry in [true, false] {
                if dry && !preview {
                    continue;
                }
                let result = edit(&mut s, dry);
                if delta > remaining {
                    assert_eq!(
                        result.unwrap_err().reason(),
                        Some(ErrorReason::ArchiveSizeLimit)
                    );
                } else {
                    result.unwrap();
                }
                if dry || delta > remaining {
                    assert_eq!(s.state_version(), version);
                    assert_eq!(s.undo_depth(), 0);
                    assert_eq!(manifest_size(&mut s), original);
                } else {
                    assert_eq!(manifest_size(&mut s), changed);
                    s.undo().unwrap();
                    assert_eq!(manifest_size(&mut s), original);
                    s.redo().unwrap();
                    assert_eq!(manifest_size(&mut s), changed);
                }
            }
        }
    }
}

#[test]
fn bulk_edit_capacity_matches_export_across_text_shapes_and_caption_scopes() {
    let project = illustrated_project();
    for scope in [None, Some(&[NodeId(1)][..])] {
        check_boundary(&project, true, |s, dry| {
            s.apply_smart_typography(scope, dry).map(drop)
        });
        for (find, replacement, exact) in [
            ("x", "\n\t\\\"\u{1b}", true),
            ("x x", "x", true),
            ("k", "€", false),
            ("Peter's", "P", true),
        ] {
            check_boundary(&project, true, |s, dry| {
                s.replace_text(scope, find, replacement, exact, dry, true)
                    .map(drop)
            });
        }
    }
    let mut project = project;
    project.image_overrides.clear();
    check_boundary(&project, true, |s, dry| {
        s.apply_smart_typography(None, dry).map(drop)
    });
}

#[test]
fn chapter_split_capacity_matches_export_for_titles_renames_and_kept_blocks() {
    use crate::structure::SplitPoint;

    let mut project = illustrated_project();
    // Undo keeps the node ID high-water mark, so start it where a split moves it without
    // changing its width; the sizes compared are then the split's alone.
    project.work_mut().unwrap().next_node_id = Some(10);
    let kept = |index| SplitPoint {
        keep_block: true,
        ..SplitPoint::title(NodeId(1), index)
    };
    for points in [
        vec![SplitPoint::title(NodeId(1), 1)],
        vec![SplitPoint::title(NodeId(1), 0)],
        vec![kept(2)],
        vec![
            SplitPoint::title(NodeId(1), 0),
            kept(2),
            kept(4),
            SplitPoint::title(NodeId(2), 1),
        ],
    ] {
        check_boundary(&project, true, |s, dry| {
            let version = Some(s.state_version());
            if dry {
                s.preview_split_literary_at(&points, version).map(drop)
            } else {
                s.split_literary_at(&points, version).map(drop)
            }
        });
    }
}

#[test]
fn a_later_shrink_offsets_earlier_growth_in_a_single_edit() {
    let mut project = illustrated_project();
    let work = project.work_mut().unwrap();
    work.tree = work.tree.remove(0).children;
    work.tree[0].blocks = vec![Block::paragraph(vec![Inline::Text("it's".into())])];
    work.tree[1].blocks = vec![Block::paragraph(vec![Inline::Text(
        "a            b".into(),
    )])];
    project.volumes[0].subtitle_pattern = None;
    check_boundary(&project, true, |s, dry| {
        s.apply_smart_typography(None, dry).map(drop)
    });
}

#[test]
fn block_capacity_includes_escaped_text_markup_and_alignment() {
    let project = illustrated_project();
    for (format, value, align) in [
        (TextFormat::Plain, Some("\\\"".repeat(20)), None),
        (
            TextFormat::Markup,
            Some("<b>x</b><br/><i>y</i>".to_owned()),
            None,
        ),
        (TextFormat::Plain, None, Some(BlockAlignPatch::Center)),
        (TextFormat::Plain, Some(String::new()), None),
    ] {
        check_boundary(&project, false, |s, _| {
            s.edit_block_with(NodeId(1), 0, value.clone(), format, align)
                .map(drop)
        });
    }
}

/// Fill an unchanged field outside the undo snapshot so tests exercise the real
/// wire limit without holding extra full copies of the manuscript or an archive.
fn fill_manifest(s: &mut QuireSession) {
    let work = s.project_mut().unwrap().work_mut().unwrap();
    work.import_warnings.push(String::new());
    if work.structured_import_warnings.is_empty() {
        // Keep the fixture in current-format shape so reopening it does not trigger the
        // legacy warning backfill and double the 64 MiB padding string.
        work.structured_import_warnings
            .push(crate::diagnostics::StructuredWarning::general(String::new()));
    }
    let available = MAX_ARCHIVE_ENTRY_BYTES - manifest_size(s) as usize;
    *s.project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .last_mut()
        .unwrap() = "w".repeat(available);
    s.edit_capacity.take();
}

#[test]
fn rejected_edits_and_history_transitions_preserve_version_contents_ids_and_both_stacks() {
    let mut s = session(&illustrated_project());
    s.update_node(NodeId(1), Some("A".into()), None, None)
        .unwrap();
    s.update_node(NodeId(1), Some("A longer redo title".into()), None, None)
        .unwrap();
    s.undo().unwrap();
    let original = s.project().unwrap().clone();
    let version = s.state_version();
    let id = s
        .project()
        .unwrap()
        .image_overrides
        .keys()
        .next()
        .unwrap()
        .clone();
    fill_manifest(&mut s);
    let split = |n| crate::structure::PhysicalSplitSpec {
        title: format!("New book {n}"),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(n)],
        include_toc: None,
        toc: None,
    };
    for err in [
        s.preview_physical_splits(vec![split(1), split(2)], None)
            .unwrap_err(),
        s.set_physical_splits(vec![split(1), split(2)]).unwrap_err(),
        s.update_node(
            NodeId(3),
            Some("A much longer group title".into()),
            None,
            None,
        )
        .unwrap_err(),
        s.update_node(NodeId(1), None, None, Some(true))
            .unwrap_err(),
        s.group_literary(NodeKind::Part, "New group".into(), &[NodeId(1)])
            .unwrap_err(),
        s.undo().unwrap_err(),
        s.redo().unwrap_err(),
        s.configure_image(
            id.clone(),
            crate::model::ImageSpecPatch {
                caption_override: Some(Some("An expanded caption".into())),
                ..Default::default()
            },
        )
        .unwrap_err(),
    ] {
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    }
    assert_eq!(s.state_version(), version);
    assert_eq!((s.undo_depth(), s.redo_depth()), (1, 1));
    assert!(s.exclusions.ids.is_empty());
    let project = s.project().unwrap();
    assert_eq!(
        project.work().unwrap().next_node_id,
        original.work().unwrap().next_node_id
    );
    assert_eq!(
        serde_json::to_value(&project.work().unwrap().tree).unwrap(),
        serde_json::to_value(&original.work().unwrap().tree).unwrap()
    );
    assert_eq!(project.volumes, original.volumes);
    assert_eq!(project.image_overrides, original.image_overrides);
    assert!(s.edit_archive_capacity().unwrap().after(1).is_err());

    // Once space is available again the very same history steps must work.
    s.project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .clear();
    s.edit_capacity.take();
    s.redo().unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(
        s.project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .title,
        "A's chapter 1"
    );
}

fn bundled_font_bytes(face: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../web/public/fonts/LiberationSerif-{face}.ttf")),
    )
    .unwrap()
}

pub(super) fn alternate_font_bytes() -> Vec<u8> {
    let mut font = bundled_font_bytes("Regular");
    // A second family without depending on host fonts.
    for key in [
        b"Liberation Serif".to_vec(),
        "Liberation Serif"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect(),
    ] {
        while let Some(index) = font.windows(key.len()).position(|slice| slice == key) {
            font[index + usize::from(key[0] == 0)] = b'X';
        }
    }
    font
}

fn embedded_fallback_project() -> (Project, AssetStore) {
    let mut work = Work::default();
    work.metadata.title = "😀".into();
    work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "😀".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text("😀".into())])],
        children: Vec::new(),
    });
    let mut project = Project::from_work(work);
    let book = &mut project.volumes[0];
    book.toc.enabled = false;
    book.layout.chapter_label_mode = crate::model::ChapterLabelMode::None;
    book.layout.include_end_page = false;
    let mut fonts = AssetStore::default();
    fonts.insert("Dormant.ttf", "font/ttf", alternate_font_bytes());
    (project, fonts)
}

#[test]
fn font_uploads_check_the_whole_candidate_without_changing_the_book_or_history() {
    let regular = bundled_font_bytes("Regular");
    let bold = bundled_font_bytes("Bold");
    let project = illustrated_project();
    let mut s = session(&project);
    s.update_node(NodeId(1), Some("A".into()), None, None)
        .unwrap();
    s.undo().unwrap();
    let mut with_font = session(&project);
    with_font.add_user_font_bytes("z.ttf", regular.clone());
    let growth = (manifest_size(&mut with_font) - manifest_size(&mut s)) as usize;
    fill_manifest(&mut s);
    let padding = s
        .project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .last_mut()
        .unwrap();
    padding.truncate(padding.len() - growth);
    let version = s.state_version();
    let first = ("z.ttf", regular.as_slice());
    let second = ("b.ttf", bold.as_slice());
    for file in [first, second] {
        s.check_font_upload_capacity(&[], [file]).unwrap();
    }
    for batch in [[first, second], [second, first]] {
        let err = s.check_font_upload_capacity(&[], batch).unwrap_err();
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    }
    assert!(s.user_fonts.is_empty());
    assert_eq!(s.state_version(), version);
    assert_eq!((s.undo_depth(), s.redo_depth()), (0, 1));

    assert_eq!(s.add_user_font_bytes("z.ttf", regular.clone()), 1);
    let version = s.state_version();
    let key = s.archive_font_key();
    let rev = s.font_rev;
    // The alias that sorts first supplies the stored name, even for identical bytes.
    let err = s
        .check_font_upload_capacity(&[], [("a-long.ttf", regular.as_slice())])
        .unwrap_err();
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    s.check_font_upload_capacity(&[], [("zz-long.ttf", regular.as_slice())])
        .unwrap();
    s.check_font_upload_capacity(&["z.ttf".into()], [("Z.ttf", bold.as_slice())])
        .unwrap();
    s.check_font_upload_capacity(&[], [("unused.ttf", alternate_font_bytes().as_slice())])
        .unwrap();
    assert_eq!(s.archive_font_key(), key);
    assert_eq!(s.user_fonts.len(), 1);
    assert_eq!(s.state_version(), version);
    assert_eq!(s.font_rev, rev);
    assert_eq!((s.undo_depth(), s.redo_depth()), (0, 1));
    assert_eq!(manifest_size(&mut s), MAX_ARCHIVE_ENTRY_BYTES as i64);
    s.redo().unwrap();
    s.undo().unwrap();

    // Discarding the book copy would expose the longer alias. An ordinary
    // removal keeps the original rank-zero name and fits exactly.
    s.add_user_font_bytes("zz-long.ttf", regular.clone());
    let digest = font_bytes_digest(&bold);
    s.set_quarantined_font_digests(HashSet::from([digest.clone()]));
    let version = s.state_version();
    let key = s.archive_font_key();
    let err = s
        .check_font_library_change(&["z.ttf".into()], [], &[font_bytes_digest(&regular)], &[])
        .unwrap_err();
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    let names = ["z.ttf".to_string()];
    let files = [
        ("z.ttf".into(), regular.clone()),
        ("zz-long.ttf".into(), regular.clone()),
    ];
    for disk in [None, Some(files.as_slice())] {
        s.prepare_font_removal(&names, Some(version), disk).unwrap();
        assert!(s.archive_fonts.is_empty());
        assert_eq!(s.user_fonts.len(), 2);
        assert_eq!(s.archive_font_key(), key);
        assert_eq!(s.state_version(), version);
    }
    s.check_font_upload_capacity(&[], [second]).unwrap();
    let err = s
        .check_font_library_change(&[], [second], &[], std::slice::from_ref(&digest))
        .unwrap_err();
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    assert!(s.is_font_quarantined(&digest));
    assert_eq!(s.state_version(), version);
    assert_eq!(s.archive_font_key(), key);
    let plan = s.prepare_font_removal(&names, Some(version), None).unwrap();
    s.apply_font_removal(plan);
    assert_eq!(s.archive_font_key(), key);
    assert_eq!(key[0].0, "z.ttf");
    let retained = s.archive_fonts.values().next().unwrap();
    assert_eq!(
        retained.bytes.as_ptr(),
        s.user_fonts["zz-long.ttf"].bytes.as_ptr()
    );
    assert_eq!(
        retained.bytes.as_ptr(),
        retained.parsed.fonts()[0].data().as_ptr()
    );
    assert_eq!(manifest_size(&mut s), MAX_ARCHIVE_ENTRY_BYTES as i64);
}

#[test]
fn releasing_an_occupied_font_name_checks_its_escaped_size_before_removal() {
    let mut s = session(&illustrated_project());
    let regular = bundled_font_bytes("Regular");
    let digest = font_bytes_digest(&regular);
    let original = "~sys-A.ttf";
    let alias = "Älias.ttf";
    assert_eq!(original.len(), alias.len());
    let files = [
        (original.to_owned(), alternate_font_bytes()),
        (alias.to_owned(), regular.clone()),
    ];
    let names = [original.to_owned()];
    s.add_user_font_bytes(original, regular.clone());
    s.add_user_font_bytes(alias, regular.clone());
    let plan = s.prepare_font_removal(&names, None, None).unwrap();
    s.apply_font_removal(plan);
    s.add_user_font_bytes(original, files[0].1.clone());
    let key = vec![(alias.to_owned(), digest.clone())];
    assert_eq!(s.archive_font_key(), key);
    fill_manifest(&mut s);
    let version = s.state_version();
    for disk in [None, Some(files.as_slice())] {
        let error = s
            .prepare_font_removal(&names, Some(version), disk)
            .err()
            .unwrap();
        assert_eq!(error.reason(), Some(ErrorReason::ArchiveSizeLimit));
        assert_eq!(s.archive_font_key(), key);
        assert_eq!(s.user_fonts.len(), 2);
        assert_eq!(s.archive_fonts.len(), 1);
        assert_eq!(s.state_version(), version);
    }
    let padding = s
        .project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .last_mut()
        .unwrap();
    padding.pop();
    s.edit_capacity.take();
    s.prepare_font_removal(&names, Some(version), Some(&files))
        .unwrap();
    let plan = s.prepare_font_removal(&names, Some(version), None).unwrap();
    s.apply_font_removal(plan);
    check_saved_fonts(&mut s, &[("~sys~-A.ttf".into(), digest)]);
    assert_eq!(manifest_size(&mut s), MAX_ARCHIVE_ENTRY_BYTES as i64);
}

#[test]
fn retaining_a_library_fallback_checks_the_exact_live_manifest_before_publication() {
    let project = illustrated_project();
    let bytes = alternate_font_bytes();
    let files = [("Extra.ttf".to_owned(), bytes.clone())];
    let names = [files[0].0.clone()];
    let mut s = session(&project);
    let mut with_font = session(&project);
    with_font.add_user_font_bytes(&names[0], bytes.clone());
    let growth = manifest_size(&mut with_font) - manifest_size(&mut s);
    assert!(growth > 0);
    fill_manifest(&mut s);
    s.add_user_font_bytes(&names[0], bytes);
    let version = s.state_version();
    let key = s.archive_font_key();
    assert_eq!(key.len(), 1);
    let packed = s.export_project_archive_with_report().unwrap();
    assert!(packed.structured_warnings.iter().any(|warning| matches!(
        warning.detail,
        Some(crate::diagnostics::WarningDetail::FallbackFontsNotEmbedded)
    )));
    for candidate in [
        s.prepare_font_removal(&names, Some(version), None),
        s.prepare_font_removal(&names, Some(version), Some(&files)),
        s.prepare_file_removal(&names, &[]),
        s.prepare_font_reload(&[], &[], &[]),
    ] {
        let err = candidate.err().unwrap();
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
        assert!(s.archive_fonts.is_empty());
        assert_eq!(s.user_fonts.len(), 1);
        assert_eq!(s.archive_font_key(), key);
        assert_eq!(s.state_version(), version);
    }
    let padding = s
        .project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .last_mut()
        .unwrap();
    padding.truncate(padding.len() - growth as usize);
    s.edit_capacity.take();
    let plan = s.prepare_font_removal(&names, Some(version), None).unwrap();
    s.apply_font_removal(plan);
    assert_eq!(s.archive_font_key(), key);
    assert_eq!(manifest_size(&mut s), MAX_ARCHIVE_ENTRY_BYTES as i64);
}

#[test]
fn an_overfull_history_fallback_preserves_both_branches_and_can_be_retried() {
    let (project, _) = embedded_fallback_project();
    let mut s = session(&project);
    let name = "Extra.ttf";
    s.add_user_font_bytes(name, alternate_font_bytes());
    for text in ["A", "😀", "B"] {
        s.edit_block(NodeId(1), 0, text.to_string()).unwrap();
    }
    s.undo().unwrap();
    assert!(s.archive_font_key().is_empty());
    fill_manifest(&mut s);
    let plan = s.prepare_font_removal(&[name.into()], None, None).unwrap();
    s.apply_font_removal(plan);
    let version = s.state_version();
    let id = s.project().unwrap().work().unwrap().next_node_id;
    for undo in [true, false] {
        let err = if undo {
            s.undo().unwrap_err()
        } else {
            s.redo().unwrap_err()
        };
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
        assert_eq!(s.state_version(), version);
        assert_eq!((s.undo_depth(), s.redo_depth()), (2, 1));
        assert_eq!(s.project().unwrap().work().unwrap().next_node_id, id);
        assert!(s.archive_font_key().is_empty());
    }
    // Loading the bundled face frees both revisions from needing the extra file.
    s.add_font_bytes(bundled_font_bytes("Regular"));
    s.undo().unwrap();
    s.redo().unwrap();
    s.redo().unwrap();
    assert_eq!((s.undo_depth(), s.redo_depth()), (3, 0));
}

#[test]
fn runtime_archive_policy_is_monotonic_and_fits_max_source_pdf_with_manifest() {
    let runtime_total = crate::policy::runtime_max_archive_total_bytes();
    let max_pdf = crate::policy::runtime_max_source_pdf_bytes();
    assert!(
        runtime_total >= max_pdf + MAX_ARCHIVE_ENTRY_BYTES,
        "runtime archive total ({runtime_total}) must fit max source PDF ({max_pdf}) + manifest ({MAX_ARCHIVE_ENTRY_BYTES})"
    );
    // Monotonicity across the former 256 MiB threshold: increasing binaries must never increase
    // remaining edit headroom.
    let under_256 = EditCapacity::new(2 * 1024 * 1024, 255 * 1024 * 1024);
    let over_256 = EditCapacity::new(2 * 1024 * 1024, 257 * 1024 * 1024);
    assert!(
        under_256.after(1).is_ok() || over_256.after(1).is_err(),
        "255 MiB binary project must not reject an edit that a 257 MiB project accepts"
    );
}

#[test]
fn fallback_font_bytes_use_the_total_budget_without_forcing_a_preview_snapshot() {
    let (project, fonts) = embedded_fallback_project();
    let mut s = QuireSession::new();
    s.replace_project(project, fonts);
    let entry = MAX_ARCHIVE_ENTRY_BYTES as i64;
    let total = crate::policy::runtime_max_archive_total_bytes();
    let mut counts = Vec::new();
    // The renamed Liberation Serif face exceeds 384 KiB. Even with collision
    // suffixes its metadata fits in 1 KiB. Only the archive needs the binary.
    for capacity in [
        EditCapacity::new(entry - 1024, 0),
        EditCapacity::new(entry - 1, 0),
        EditCapacity::new(0, total - 1024),
    ] {
        s.edit_capacity = capacity.into();
        let snapshots = std::cell::Cell::new(0);
        let preview = s
            .checked_text_edit(
                true,
                &mut None,
                |s| {
                    snapshots.set(snapshots.get() + 1);
                    s.capture_scoped_text_snapshot("replace_text", None, false, None)
                },
                |_, preview, _| Ok((preview, false)),
            )
            .unwrap();
        counts.push((snapshots.get(), preview));
    }
    assert_eq!(counts, [(0, true), (1, false), (1, false)]);
    assert_eq!((s.undo_depth(), s.redo_depth()), (0, 0));
}

#[test]
fn activating_an_embedded_fallback_counts_even_when_the_new_text_is_shorter() {
    let (project, fonts) = embedded_fallback_project();
    let mut s = QuireSession::new();
    s.replace_project(project, fonts);
    assert!(s.archive_font_key().is_empty());
    s.edit_block_with(NodeId(1), 0, Some("A".into()), TextFormat::Plain, None)
        .unwrap();
    assert_eq!(s.archive_font_key().len(), 1);
    s.undo().unwrap();
    fill_manifest(&mut s);
    let version = s.state_version();
    for dry in [true, false] {
        let err = s
            .replace_text(None, "😀", "A", true, dry, false)
            .unwrap_err();
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    }
    let err = s
        .edit_block_with(NodeId(1), 0, Some("A".into()), TextFormat::Plain, None)
        .unwrap_err();
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    // A conservative upper bound alone must never reject a safe edit.
    let report = s.replace_text(None, "😀", "🙂", true, true, false).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.replacements, 1);
    assert_eq!(s.state_version(), version);
    assert_eq!((s.undo_depth(), s.redo_depth()), (0, 1));
    assert!(s.archive_font_key().is_empty());
    let report = s
        .replace_text(None, "😀", "🙂", true, false, false)
        .unwrap();
    assert_eq!(report.replacements, 1);
    assert_eq!((s.undo_depth(), s.redo_depth()), (1, 0));
}

#[test]
fn book_settings_and_repeated_previews_use_the_same_archive_delta_as_export() {
    let project = illustrated_project();
    for patch in [
        TypographyPatch {
            title: Some("A larger title with \"quotes\"".into()),
            ..Default::default()
        },
        TypographyPatch {
            title: Some("A".into()),
            ..Default::default()
        },
        TypographyPatch {
            margin_outer_mm: Some(14.3456),
            ..Default::default()
        },
    ] {
        check_boundary(&project, true, |s, dry| {
            if dry {
                s.preview_typography_impact(1, patch.clone(), None)
                    .map(drop)
            } else {
                s.set_typography(1, patch.clone()).map(drop)
            }
        });
    }
    check_boundary(&project, false, |s, _| {
        s.set_imposition(
            1,
            ImpositionPatch {
                back_offset_x_mm: Some(1.234567),
                ..Default::default()
            },
        )
        .map(drop)
    });

    let mut s = session(&project);
    for margin in [14.5, 14.0, 14.454, 14.8] {
        let patch = TypographyPatch {
            margin_outer_mm: Some(margin),
            ..Default::default()
        };
        for _ in 0..2 {
            s.preview_typography_impact(1, patch.clone(), None).unwrap();
        }
        s.set_typography(1, patch).unwrap();
        let cached = *s.edit_capacity.get().expect("committed capacity is cached");
        let available = MAX_ARCHIVE_ENTRY_BYTES as i64 - manifest_size(&mut s);
        assert!(cached.after(available).is_ok());
        assert!(cached.after(available + 1).is_err());
    }
}

fn image_data(size: usize) -> Vec<u8> {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}"><circle cx="8" cy="8" r="6"/></svg>"#).into_bytes()
}

fn batch_project() -> Project {
    let mut work = Work::default();
    let mut blocks = Vec::new();
    for name in ["plate-a.svg", "plate-b.svg"] {
        let id = work.assets.insert(name, "image/svg+xml", image_data(32));
        blocks.push(Block::Image {
            asset_id: id,
            alt: String::new(),
            caption: None,
        });
    }
    work.tree.push(LiteraryNode {
        id: NodeId(1),
        title: "Plates".into(),
        kind: NodeKind::Chapter,
        blocks,
        children: Vec::new(),
    });
    Project::from_work(work)
}

fn stage_images(s: &mut QuireSession) -> crate::images::AssetBatchStageReport {
    use crate::images::{AssetBatchPayload, StagedBatchFileInput};
    let files: Vec<_> = s
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .map(|diag| StagedBatchFileInput {
            filename: diag.export_name.unwrap(),
            bytes: image_data(256),
            mime: None,
            declared_size_bytes: None,
        })
        .collect();
    let count = files.len();
    let stage = s
        .stage_book_asset_batch(AssetBatchPayload::Files(files), Some(1))
        .unwrap();
    assert_eq!(stage.matched_count, count);
    stage
}

fn uncompressed_bytes(s: &mut QuireSession) -> i64 {
    let bytes = s.export_project_archive().unwrap();
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| zip.by_index(i).unwrap().size() as i64)
        .sum()
}

#[test]
fn selection_impact_matches_export_for_first_repeated_and_legacy_replacements() {
    let a = AssetId("plate-a.svg".into());
    let b = AssetId("plate-b.svg".into());
    for history in 0..3 {
        let mut project = batch_project();
        let work = project.work_mut().unwrap();
        if history > 0 {
            work.replaced_asset_ids.insert(a.clone());
        }
        if history == 2 {
            work.replaced_asset_source_hashes
                .insert(a.clone(), "a".repeat(64));
        }
        for selection in [
            None,
            Some(vec![a.clone()]),
            Some(vec![b.clone(), b.clone()]),
            Some(vec![b.clone(), a.clone()]),
        ] {
            let mut s = session(&project);
            let before = uncompressed_bytes(&mut s);
            let review = s.review_version;
            let stage = stage_images(&mut s);
            let id = &stage.batch_id;
            let selected = selection.as_deref();
            let version = Some(stage.state_version);
            let preview = s.preview_book_asset_batch(id, selected, version).unwrap();
            assert_eq!(preview.over_limit_bytes, 0);
            assert_eq!(s.state_version(), stage.state_version);
            assert_eq!(s.undo_depth(), 0);
            assert_eq!(uncompressed_bytes(&mut s), before);
            let applied = s.apply_book_asset_batch(id, selected, version).unwrap();
            assert!(applied.state_version > stage.state_version);
            assert_eq!(s.review_version, review);
            let after = uncompressed_bytes(&mut s);
            assert_eq!(preview.projected_delta_bytes, after - before);
            if applied.replaced_count == 2 {
                assert_eq!(stage.projected_delta_bytes, preview.projected_delta_bytes);
            }
            s.undo().unwrap();
            assert_eq!(uncompressed_bytes(&mut s), before);
            s.redo().unwrap();
            assert_eq!(uncompressed_bytes(&mut s), after);
        }
    }
}

#[test]
fn asset_overflow_preserves_staged_bytes_for_a_smaller_selection() {
    let mut project = batch_project();
    let a = AssetId("plate-a.svg".into());
    let b = AssetId("plate-b.svg".into());
    project
        .work_mut()
        .unwrap()
        .replaced_asset_ids
        .insert(a.clone());
    let mut s = session(&project);
    let version = s.state_version();
    let before = uncompressed_bytes(&mut s);
    let remaining = image_data(256).len() - image_data(32).len();
    for entry in [true, false] {
        s.edit_capacity = if entry {
            EditCapacity::new(MAX_ARCHIVE_ENTRY_BYTES as i64, 0)
        } else {
            EditCapacity::new(
                0,
                crate::policy::runtime_max_archive_total_bytes() - remaining,
            )
        }
        .into();
        let stage = stage_images(&mut s);
        let id = &stage.batch_id;
        assert!(stage.over_limit_bytes > 0);
        let preview = s.preview_book_asset_batch(id, None, Some(version)).unwrap();
        assert_eq!(preview.over_limit_bytes, stage.over_limit_bytes);
        for err in [
            s.apply_book_asset_batch(id, None, Some(version))
                .unwrap_err(),
            s.replace_book_asset(&b, "image/svg+xml", image_data(256))
                .unwrap_err(),
        ] {
            assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
        }
        assert_eq!(s.state_version(), version);
        assert_eq!(s.undo_depth(), 0);
        assert_eq!(uncompressed_bytes(&mut s), before);
        let selected = Some(std::slice::from_ref(&a));
        let preview = s
            .preview_book_asset_batch(id, selected, Some(version))
            .unwrap();
        assert_eq!(preview.over_limit_bytes, 0);
        if !entry {
            s.apply_book_asset_batch(id, selected, Some(version))
                .unwrap();
            assert_eq!(uncompressed_bytes(&mut s), before + remaining as i64);
        }
    }
}

#[test]
fn craft_upload_checks_canonical_format_and_new_references_before_installation() {
    let mut project = illustrated_project();
    let mut png = Vec::new();
    image::RgbaImage::from_fn(16, 16, |x, y| image::Rgba([x as u8, y as u8, 0, 255]))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let id = project
        .custom_assets
        .insert("orn", "image/png", png.clone());
    project.volumes[0].layout.scene_break_asset = Some(id.clone());
    let svg = image_data(32);
    assert!(svg.len() < png.len());
    let mut s = session(&project);
    let version = s.state_version();
    let old = manifest_size(&mut s);
    let growth = "image/svg+xml".len() as i64 - "image/png".len() as i64;
    s.edit_capacity = EditCapacity::new(MAX_ARCHIVE_ENTRY_BYTES as i64 - growth + 1, 0).into();
    for err in [
        s.check_craft_upload_capacity(&id, "image/svg+xml", svg.len())
            .unwrap_err(),
        s.add_custom_asset("orn", "image/png", svg.clone())
            .unwrap_err(),
    ] {
        assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    }
    // Adding a custom file under the ID of a book illustration also creates a manifest entry.
    assert!(!s.ensure_custom_asset("plate.png", "image/svg+xml", svg.clone()));
    assert_eq!(s.state_version(), version);
    assert_eq!(
        s.project().unwrap().custom_assets.get(&id).unwrap().bytes,
        png
    );
    assert_eq!(manifest_size(&mut s), old);

    s.edit_capacity = EditCapacity::new(MAX_ARCHIVE_ENTRY_BYTES as i64 - growth, 0).into();
    s.check_craft_upload_capacity(&id, "image/svg+xml", svg.len())
        .unwrap();
    s.add_custom_asset("orn", "image/png", svg.clone()).unwrap();
    assert_eq!(manifest_size(&mut s), old + growth);
    s.edit_capacity = EditCapacity::new(MAX_ARCHIVE_ENTRY_BYTES as i64, 0).into();
    assert!(s.ensure_custom_asset("unused", "image/svg+xml", svg));
    assert_eq!(manifest_size(&mut s), old + growth);
}

#[test]
fn a_repaired_scene_asset_changes_the_required_archive_fonts() {
    let (mut project, fonts) = embedded_fallback_project();
    let work = project.work_mut().unwrap();
    let id = work
        .assets
        .insert("scene.svg", "image/svg+xml", vec![1, 2, 3]);
    work.tree[0].blocks.push(Block::SceneBreak);
    project.volumes[0].layout.scene_break_asset = Some(id);
    project.volumes[0].layout.scene_break_glyph = "A".into();
    let mut s = QuireSession::new();
    s.replace_project(project, fonts);
    assert_eq!(s.archive_font_key().len(), 1);
    let before = uncompressed_bytes(&mut s);
    let stage = stage_images(&mut s);
    let preview = s
        .preview_book_asset_batch(&stage.batch_id, None, None)
        .unwrap();
    s.apply_book_asset_batch(&stage.batch_id, None, None)
        .unwrap();
    assert!(s.archive_font_key().is_empty());
    let delta = uncompressed_bytes(&mut s) - before;
    assert_eq!(stage.projected_delta_bytes, delta);
    assert_eq!(preview.projected_delta_bytes, delta);
    assert_eq!(
        s.edit_archive_capacity().unwrap().archive_left,
        s.measure_archive_capacity().unwrap().archive_left
    );
}

#[test]
fn replacement_diagnostics_keep_staged_order_and_measure_fresh_bytes_in_the_printing_book() {
    use crate::images::{AssetBatchPayload, StagedBatchFileInput};
    let mut project = batch_project();
    let work = project.work_mut().unwrap();
    let cover = work
        .assets
        .insert("cover.svg", "image/svg+xml", image_data(64));
    work.assets.cover = Some(cover.clone());
    work.tree[0].blocks.reverse();
    work.tree.insert(
        0,
        LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "First".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("A".into())])],
            children: Vec::new(),
        },
    );
    let mut second = project.volumes[0].clone();
    second.id = 2;
    second.layout.trim_width_mm += 20.0;
    project.volumes[0].node_ids = vec![NodeId(2)];
    project.volumes.push(second);
    let mut s = session(&project);
    let mut png = Vec::new();
    image::RgbaImage::new(32, 48)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let ids = [
        AssetId("plate-b.svg".into()),
        AssetId("plate-a.svg".into()),
        cover,
    ];
    let files = ids
        .iter()
        .rev()
        .map(|id| StagedBatchFileInput {
            filename: id.0.clone(),
            bytes: png.clone(),
            mime: None,
            declared_size_bytes: None,
        })
        .collect();
    let stage = s
        .stage_book_asset_batch(AssetBatchPayload::Files(files), Some(2))
        .unwrap();
    let result = s
        .apply_book_asset_batch(&stage.batch_id, None, None)
        .unwrap();
    assert_eq!(result.replaced_asset_ids, ids);
    let gallery = s.inspect_images(2).unwrap();
    assert_eq!(gallery.len(), 2);
    for (diag, id) in result.diagnostics.iter().zip(&ids) {
        assert_eq!(diag.asset_id, *id);
        assert_eq!((diag.width_px, diag.height_px), (Some(32), Some(48)));
        assert!(diag.export_name.as_ref().unwrap().ends_with(".png"));
        if id == &ids[2] {
            assert!(diag.used_in_node_ids.is_empty());
            assert!(!gallery.iter().any(|item| item.asset_id == *id));
        } else {
            let fresh = gallery.iter().find(|d| d.asset_id == *id).unwrap();
            let direct = s.replace_book_asset(id, "image/png", png.clone()).unwrap();
            assert_eq!(
                serde_json::to_vec(diag).unwrap(),
                serde_json::to_vec(fresh).unwrap()
            );
            assert_eq!(
                serde_json::to_vec(diag).unwrap(),
                serde_json::to_vec(&direct).unwrap()
            );
        }
    }
}

fn check_saved_fonts(session: &mut QuireSession, expected: &[(String, String)]) {
    assert_eq!(session.archive_font_key(), expected);
    let archive = session.export_project_archive().unwrap();
    let mut fresh = QuireSession::new();
    fresh.load_project_archive(&archive).unwrap();
    assert_eq!(fresh.archive_fonts.len(), expected.len());
    assert_eq!(fresh.archive_font_key(), expected);
}

#[test]
fn a_retained_font_travels_as_a_fallback_until_the_default_can_render_the_book() {
    let mut project = illustrated_project();
    let default_family = project.volumes[0].layout.font_family.clone();
    project.volumes[0].layout.font_family = "Xiberation Serif".into();
    let mut s = session(&project);
    let bytes = alternate_font_bytes();
    let digest = font_bytes_digest(&bytes);
    let name = "Retained.ttf";
    assert!(s.add_user_font_bytes(name, bytes) > 0);
    let removal = s.prepare_font_removal(&[name.into()], None, None).unwrap();
    s.apply_font_removal(removal);
    s.set_typography(
        1,
        TypographyPatch {
            font_family: Some(default_family),
            ..Default::default()
        },
    )
    .unwrap();
    check_saved_fonts(&mut s, &[(name.into(), digest)]);
    assert!(s.add_font_bytes(bundled_font_bytes("Regular")) > 0);
    check_saved_fonts(&mut s, &[]);
}

#[test]
fn removing_a_library_face_preserves_live_and_historical_typography_until_project_replacement() {
    let project = illustrated_project();
    let default_family = &project.volumes[0].layout.font_family;
    let bundled = bundled_font_bytes("Regular");
    let bytes = alternate_font_bytes();
    let name = "Legacy.ttf";
    let digest = font_bytes_digest(&bytes);
    let family = "Xiberation Serif";
    let choose = |session: &mut QuireSession, family: &str| {
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_family: Some(family.to_owned()),
                    ..Default::default()
                },
            )
            .unwrap();
    };
    let selected = [(name.to_string(), digest)];
    for position in ["live", "undo", "redo", "unused"] {
        let mut s = session(&project);
        assert!(s.add_font_bytes(bundled.clone()) > 0);
        let baseline = s.font_families();
        assert!(s.add_user_font_bytes(name, bytes.clone()) > 0);
        if position != "unused" {
            choose(&mut s, family);
        }
        match position {
            "undo" => choose(&mut s, default_family),
            "redo" => {
                s.undo().unwrap();
            }
            _ => {}
        }
        let version = s.state_version();
        let key = s.archive_font_key();
        let depth = (s.undo_depth(), s.redo_depth());
        let removal = s
            .prepare_font_removal(&[name.into()], Some(version), None)
            .unwrap();
        assert_eq!(s.state_version(), version);
        assert!(s.archive_fonts.is_empty());
        assert_eq!(s.archive_font_key(), key);
        s.apply_font_removal(removal);
        assert!(s.user_fonts.is_empty());
        assert_eq!(s.archive_font_key(), key);
        assert_eq!((s.undo_depth(), s.redo_depth()), depth);
        assert_eq!(s.archive_fonts.is_empty(), position == "unused");
        if position == "live" {
            check_saved_fonts(&mut s, &selected);
            choose(&mut s, default_family);
        }
        check_saved_fonts(&mut s, &[]);
        match position {
            "live" | "undo" => {
                s.undo().unwrap();
            }
            "redo" => {
                s.redo().unwrap();
            }
            _ => continue,
        }
        assert_eq!(s.get_volume_settings(1).unwrap().layout.font_family, family);
        check_saved_fonts(&mut s, &selected);
        s.replace_project(project.clone(), AssetStore::default());
        assert_eq!(s.font_families(), baseline);
    }
}

#[test]
fn repeated_font_replacements_keep_only_distinct_uncovered_book_faces() {
    let mut s = session(&illustrated_project());
    s.set_typography(
        1,
        TypographyPatch {
            font_family: Some("Xiberation Serif".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let bytes = alternate_font_bytes();
    for (index, name) in ["A.ttf", "B.ttf", "A.ttf", "C.ttf"].iter().enumerate() {
        let mut variant = bytes.clone();
        variant.extend((index as u32 % 2).to_be_bytes());
        let names = [name.to_string(), "Z.ttf".to_string()];
        for alias in &names {
            assert!(s.add_user_font_bytes(alias, variant.clone()) > 0);
        }
        let before = s.archive_font_key();
        assert_eq!(
            before,
            vec![(name.to_string(), font_bytes_digest(&variant))]
        );
        let plan = s.prepare_font_removal(&names, None, None).unwrap();
        assert_eq!(s.archive_font_key(), before);
        s.apply_font_removal(plan);
        assert_eq!(s.archive_font_key(), before);
        assert_eq!(s.archive_fonts.len(), 1);
    }
}

#[test]
fn a_quarantined_book_fallback_stays_portable_until_explicitly_removed() {
    for reopen in [false, true] {
        let mut s = session(&illustrated_project());
        let name = "Extra.ttf".to_owned();
        let bytes = alternate_font_bytes();
        let digest = font_bytes_digest(&bytes);
        s.add_user_font_bytes(&name, bytes);
        let plan = s
            .prepare_font_removal(std::slice::from_ref(&name), None, None)
            .unwrap();
        s.apply_font_removal(plan);
        if reopen {
            let archive = s.export_project_archive().unwrap();
            s.load_project_archive(&archive).unwrap();
        }
        let key = vec![(name, digest.clone())];
        check_saved_fonts(&mut s, &key);
        s.set_quarantined_font_digests(HashSet::from([digest.clone()]));
        assert!(s.font_families().is_empty());
        assert!(s.referenced_active_font_refs(Some(1), &[]).is_empty());
        check_saved_fonts(&mut s, &key);
        s.set_quarantined_font_digests(HashSet::new());
        assert!(!s.font_families().is_empty());
        check_saved_fonts(&mut s, &key);
        s.set_quarantined_font_digests(HashSet::from([digest.clone()]));
        assert!(s.remove_archive_font_by_digest(&digest));
        check_saved_fonts(&mut s, &[]);
    }
}

#[test]
fn typst_exports_exclude_disabled_bytes_without_stripping_active_variants_or_book_copies() {
    use crate::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use std::io::Read;

    let mut s = session(&illustrated_project());
    let entries =
        ["Regular", "Bold"].map(|style| (format!("{style}.ttf"), bundled_font_bytes(style)));
    for (name, bytes) in &entries {
        s.add_user_font_bytes(name, bytes.clone());
    }
    let original = s.export_project_archive().unwrap();
    let saved = s.archive_font_key();
    assert_eq!(saved.len(), 2);
    let args = ExportManuscriptArgs::new(ExportManuscriptFormat::TypstBundle);
    for reopen in [false, true] {
        if reopen {
            s.load_project_archive(&original).unwrap();
        }
        for disabled in [Some(0), Some(1), None] {
            let blocked = disabled.map(|i| font_bytes_digest(&entries[i].1));
            s.set_quarantined_font_digests(blocked.clone().into_iter().collect());
            let exported = s.export_manuscript(&args).unwrap();
            let mut zip = ZipArchive::new(Cursor::new(exported.bytes)).unwrap();
            let mut included = HashSet::new();
            for i in 0..zip.len() {
                let mut bytes = Vec::new();
                zip.by_index(i).unwrap().read_to_end(&mut bytes).unwrap();
                included.insert(font_bytes_digest(&bytes));
            }
            for (_, digest) in &saved {
                assert_eq!(included.contains(digest), Some(digest) != blocked.as_ref());
            }
            if reopen {
                check_saved_fonts(&mut s, &saved);
            }
        }
    }
}

#[test]
fn candidate_admission_uses_candidate_font_aliases_not_outgoing_book_aliases() {
    let font_bytes = bundled_font_bytes("Regular");
    let short_name = "a.ttf";
    let long_name = "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz.ttf";
    assert_eq!(long_name.len() - short_name.len(), 54);

    // 1. Build a candidate .quire with NO embedded fonts and measure its exact archive budget
    //    when paired with the library's long alias.
    let mut base_project = illustrated_project();
    base_project.work_mut().unwrap().metadata.title = "Incoming".into();
    let mut builder = session(&base_project);
    let candidate_no_fonts_archive = builder.export_project_archive().unwrap();

    let mut measure_long = QuireSession::new();
    measure_long.add_user_font_bytes(long_name, font_bytes.clone());
    measure_long
        .load_project_archive(&candidate_no_fonts_archive)
        .unwrap();
    let cap_long = measure_long.edit_archive_capacity().unwrap();
    let exact_long_total =
        (crate::policy::runtime_max_archive_total_bytes() as i64 - cap_long.archive_left) as usize;

    // Open an outgoing book whose embedded font carries the shorter alias `a.ttf`, while the
    // session library carries the identical bytes under `long_name`. Switching to the candidate
    // (which has no embedded fonts) MUST price the candidate with `long_name`, never `a.ttf`.
    let mut outgoing = QuireSession::new();
    let mut outgoing_proj = illustrated_project();
    outgoing_proj.work_mut().unwrap().metadata.title = "Outgoing".into();
    outgoing.add_user_font_bytes(short_name, font_bytes.clone());
    outgoing.replace_project(outgoing_proj, AssetStore::default());
    let outgoing_archive = outgoing.export_project_archive().unwrap();

    let mut switch_reject = QuireSession::new();
    switch_reject.add_user_font_bytes(long_name, font_bytes.clone());
    switch_reject
        .load_project_archive(&outgoing_archive)
        .unwrap();
    switch_reject.archive_total_limit_bytes = exact_long_total - 1;
    let err = switch_reject
        .load_project_archive(&candidate_no_fonts_archive)
        .expect_err("candidate 1 byte over limit under its own long alias must be rejected");
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    assert_eq!(
        switch_reject.inspect_structure(0, 10).unwrap().title,
        "Outgoing"
    );

    let mut switch_accept = QuireSession::new();
    switch_accept.add_user_font_bytes(long_name, font_bytes.clone());
    switch_accept
        .load_project_archive(&outgoing_archive)
        .unwrap();
    switch_accept.archive_total_limit_bytes = exact_long_total;
    switch_accept
        .load_project_archive(&candidate_no_fonts_archive)
        .expect("exact-fit candidate under its own long alias must be admitted");
    switch_accept
        .export_project_archive()
        .expect("every admitted candidate must export immediately");

    // 2. Reverse direction: a freshly exported .quire with embedded `a.ttf` MUST reopen at its
    //    exact-fit budget even when the fresh session's library stores the same bytes under the
    //    54-byte-longer alias `long_name`.
    let mut measure_short = QuireSession::new();
    measure_short
        .load_project_archive(&outgoing_archive)
        .unwrap();
    let cap_short = measure_short.edit_archive_capacity().unwrap();
    let exact_short_total =
        (crate::policy::runtime_max_archive_total_bytes() as i64 - cap_short.archive_left) as usize;
    assert_eq!(exact_long_total - exact_short_total, 54);

    let mut reopen_fit = QuireSession::new();
    reopen_fit.add_user_font_bytes(long_name, font_bytes.clone());
    reopen_fit.archive_total_limit_bytes = exact_short_total;
    reopen_fit
        .load_project_archive(&outgoing_archive)
        .expect("embedded shorter alias must be preserved during fresh-session admission");
    reopen_fit
        .export_project_archive()
        .expect("reopened exact-fit embedded-alias archive must export immediately");

    let mut reopen_over = QuireSession::new();
    reopen_over.add_user_font_bytes(long_name, font_bytes);
    reopen_over.archive_total_limit_bytes = exact_short_total - 1;
    let err = reopen_over
        .load_project_archive(&outgoing_archive)
        .expect_err("1 byte below embedded-alias exact fit must be rejected");
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
}

#[test]
fn candidate_admission_enforces_manifest_entry_cap_with_active_library_fonts() {
    let make_proj = |pad_len: usize| {
        let mut work = Work::default();
        work.metadata.title = "Near Cap Manifest".into();
        work.assets.insert("tiny.png", "image/png", vec![0u8; 4096]);
        work.tree = vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("a".repeat(pad_len))])],
            children: vec![],
        }];
        Project::from_work(work)
    };

    let base_proj = make_proj(0);
    let mut base_session = session(&base_proj);
    let base_manifest = manifest_size(&mut base_session) as usize;
    let exact_minus_one_pad = MAX_ARCHIVE_ENTRY_BYTES - 1 - base_manifest;

    let mut near_cap_session = session(&make_proj(exact_minus_one_pad));
    assert_eq!(
        manifest_size(&mut near_cap_session) as usize,
        MAX_ARCHIVE_ENTRY_BYTES - 1
    );
    let near_cap_archive = near_cap_session.export_project_archive().unwrap();

    // Without library fonts, the 67,108,863-byte manifest opens and exports cleanly.
    let mut clean_session = QuireSession::new();
    clean_session
        .load_project_archive(&near_cap_archive)
        .expect("64 MiB - 1 manifest without library fonts must open");
    clean_session
        .export_project_archive()
        .expect("64 MiB - 1 manifest without library fonts must export");

    // With an active library font in the configured family, adding `custom_fonts` metadata
    // pushes `project.json` past 64 MiB even though total archive bytes stay tiny (~400 KiB).
    // Admission must reject it up front instead of opening an unexportable project.
    let mut font_session = QuireSession::new();
    font_session.add_user_font_bytes("LiberationSerif-Regular.ttf", bundled_font_bytes("Regular"));
    let err = font_session
        .load_project_archive(&near_cap_archive)
        .expect_err("library font pushing manifest past 64 MiB must be rejected at admission");
    assert_eq!(err.reason(), Some(ErrorReason::ArchiveSizeLimit));
    assert!(font_session.project().is_err());
}

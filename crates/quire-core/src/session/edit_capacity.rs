use std::io::Cursor;
use zip::ZipArchive;

use super::*;
use crate::archive::{EditCapacity, MAX_ARCHIVE_ENTRY_BYTES, MAX_ARCHIVE_TOTAL_BYTES};
use crate::edit::{BlockAlignPatch, TextFormat};
use crate::error::ErrorReason;
use crate::model::Work;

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
                    MAX_ARCHIVE_TOTAL_BYTES - (original + remaining) as usize,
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
    s.project_mut()
        .unwrap()
        .work_mut()
        .unwrap()
        .import_warnings
        .push(String::new());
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

pub(super) fn alternate_font_bytes() -> Vec<u8> {
    let mut font = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .unwrap();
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

#[test]
fn activating_an_embedded_fallback_counts_even_when_the_new_text_is_shorter() {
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

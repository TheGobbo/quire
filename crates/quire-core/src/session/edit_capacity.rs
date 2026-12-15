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
            s.edit_capacity = Some(if total {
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

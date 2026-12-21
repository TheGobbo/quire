//! Invariants of chapter-boundary edits (merge, split, block deletion) and their history.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::error::{ErrorCode, ErrorReason};
use crate::model::{NodeKind, Work};
use crate::structure::SplitPoint;
use crate::testkit::{SeededRng, run_seeded};

const PLATE: &str = "plate.png";

/// A block's identity in these fixtures: every original paragraph, image, and level-3 heading
/// carries text no other block has. Merges synthesize level-2 headings, which never match.
fn identity(block: &Block) -> Option<String> {
    match block {
        Block::Paragraph { .. } => Some(format!("p:{}", block.plain_text())),
        Block::Image { alt, .. } => Some(format!("i:{alt}")),
        Block::Heading { level: 3, .. } => Some(format!("h:{}", block.plain_text())),
        _ => None,
    }
}

fn text(s: String) -> Vec<Inline> {
    vec![Inline::Text(s)]
}

/// Six chapters of headings, prose, and plates, with a seeded subset of blocks tagged
/// keep-with-next and every plate occurrence carrying its own caption override.
fn tagged_project(rng: &mut SeededRng) -> (Project, BTreeSet<String>) {
    let mut work = Work::default();
    work.metadata.title = "Boundaries".into();
    let plate = work.assets.insert(PLATE, "image/png", vec![1, 2, 3]);
    let mut serial = 0;
    let mut next = |prefix: &str| {
        serial += 1;
        format!("{prefix}{serial}")
    };
    for id in 1..=6u32 {
        let mut blocks = Vec::new();
        for _ in 0..(3 + rng.range(6)) {
            match rng.range(4) {
                0 => blocks.push(Block::heading(3, text(next("Heading ")))),
                1 => blocks.push(Block::Image {
                    asset_id: plate.clone(),
                    alt: next("plate "),
                    caption: None,
                }),
                _ => blocks.push(Block::paragraph(text(next("prose ")))),
            }
        }
        work.tree.push(LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: format!("Chapter {id}"),
            blocks,
            children: Vec::new(),
        });
    }
    work.next_node_id = Some(7);
    let mut project = Project::from_work(work);
    let mut tagged = BTreeSet::new();
    let mut kwn: BTreeMap<NodeId, BTreeSet<usize>> = BTreeMap::new();
    let mut captions = BTreeMap::new();
    for node in &project.work().unwrap().tree {
        for (index, block) in node.blocks.iter().enumerate() {
            if let Block::Image { alt, .. } = block {
                captions.insert(ImageSpec::occurrence_key(node.id, index), alt.clone());
            }
            if rng.bool_pct(50) {
                kwn.entry(node.id).or_default().insert(index);
                tagged.insert(identity(block).unwrap());
            }
        }
    }
    project.volumes[0].layout.keep_with_next_blocks = kwn;
    project.image_overrides.insert(
        AssetId(PLATE.into()),
        ImageSpec {
            occurrence_caption_overrides: captions,
            ..Default::default()
        },
    );
    (project, tagged)
}

fn session_for(project: Project) -> QuireSession {
    let mut session = QuireSession::new();
    session.replace_project(project, AssetStore::default());
    session
}

/// Every positional key names a block whose identity it tagged, and every surviving tagged
/// block is still tagged.
fn assert_tags_follow_blocks(session: &QuireSession, tagged: &BTreeSet<String>, step: &str) {
    let project = session.project().unwrap();
    let node_map = project.work().unwrap().node_map();
    let block_at = |id: &NodeId, index: usize| {
        node_map
            .get(id)
            .and_then(|n| n.blocks.get(index))
            .unwrap_or_else(|| panic!("{step}: key ({}, {index}) names no block", id.0))
    };
    let mut kept = BTreeSet::new();
    for (id, indices) in &project.volumes[0].layout.keep_with_next_blocks {
        for &index in indices {
            let found = identity(block_at(id, index))
                .unwrap_or_else(|| panic!("{step}: tag moved onto a synthesized block"));
            assert!(tagged.contains(&found), "{step}: tag moved onto {found}");
            kept.insert(found);
        }
    }
    let surviving: BTreeSet<String> = node_map
        .values()
        .flat_map(|n| n.blocks.iter().filter_map(identity))
        .filter(|id| tagged.contains(id))
        .collect();
    assert_eq!(kept, surviving, "{step}: tags lost or duplicated");

    let captions = &project.image_overrides[&AssetId(PLATE.into())].occurrence_caption_overrides;
    let mut captioned = BTreeSet::new();
    for (key, alt) in captions {
        let (id, path) = ImageSpec::parse_occurrence_key(key).unwrap();
        match block_at(&id, path[0]) {
            Block::Image { alt: found, .. } => assert_eq!(found, alt, "{step}: caption moved"),
            other => panic!("{step}: caption {key} names {other:?}"),
        }
        captioned.insert(alt.clone());
    }
    let plates: BTreeSet<String> = node_map
        .values()
        .flat_map(|n| &n.blocks)
        .filter_map(|b| match b {
            Block::Image { alt, .. } => Some(alt.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(captioned, plates, "{step}: plate captions lost");
}

/// Everything an undo or redo must restore exactly. Undo keeps the node ID high-water mark, so
/// `with_high_water: false` leaves it out to compare against the state before an edit.
fn state_with(session: &QuireSession, with_high_water: bool) -> String {
    let project = session.project().unwrap();
    let mut work = serde_json::to_value(project.work().unwrap()).unwrap();
    if !with_high_water {
        work.as_object_mut().unwrap().remove("next_node_id");
    }
    format!(
        "{work}|{}|{}|{:?}|{:?}",
        serde_json::to_string(&project.volumes).unwrap(),
        serde_json::to_string(&project.image_overrides).unwrap(),
        session.exclusions.ids,
        session.exclusions.anchors,
    )
}

fn state(session: &QuireSession) -> String {
    state_with(session, true)
}

fn random_edit(session: &mut QuireSession, rng: &mut SeededRng) -> Option<String> {
    let tree = &session.project().unwrap().work().unwrap().tree;
    let node = rng.choose(tree);
    let (id, len) = (node.id, node.blocks.len());
    match rng.range(3) {
        0 => {
            let mut at = (0..len)
                .filter(|&i| crate::structure::split_point_availability(node, i).can_split)
                .collect::<Vec<_>>();
            rng.shuffle(&mut at);
            at.truncate(1 + rng.range(3));
            let mut points: Vec<SplitPoint> = at
                .iter()
                .map(|&index| SplitPoint {
                    node_id: id,
                    block_index: index,
                    keep_block: index > 0 && rng.bool_pct(30),
                })
                .collect();
            if points.is_empty() {
                return None;
            }
            points.sort_by_key(|p| p.block_index);
            let version = session.state_version;
            session.split_literary_at(&points, Some(version)).ok()?;
            Some(format!("split {} at {points:?}", id.0))
        }
        1 => {
            session.merge_literary_with_previous(id).ok()?;
            Some(format!("merge {}", id.0))
        }
        _ if len > 0 => {
            let mut indices: Vec<usize> = (0..len).collect();
            rng.shuffle(&mut indices);
            indices.truncate(1 + rng.range(len.min(3)));
            session.delete_blocks(id, &indices).ok()?;
            Some(format!("delete {:?} from {}", indices, id.0))
        }
        _ => None,
    }
}

#[test]
fn positional_settings_follow_their_blocks_through_merges_splits_deletes_and_history() {
    run_seeded("chapter_boundary_relocation", 24, |_, rng| {
        let (project, tagged) = tagged_project(rng);
        let mut session = session_for(project);
        assert_tags_follow_blocks(&session, &tagged, "fixture");
        for _ in 0..40 {
            let before = state_with(&session, false);
            let Some(step) = random_edit(&mut session, rng) else {
                continue;
            };
            assert_tags_follow_blocks(&session, &tagged, &step);
            let after = state(&session);
            session.undo().unwrap();
            let undone = state(&session);
            session.redo().unwrap();
            assert_eq!(state(&session), after, "{step}: redo differs");
            session.undo().unwrap();
            assert_eq!(state(&session), undone, "{step}: second undo differs");
            assert_eq!(state_with(&session, false), before, "{step}: undo differs");
            assert_tags_follow_blocks(&session, &tagged, &format!("undo {step}"));
            session.redo().unwrap();
        }
    });
}

#[test]
fn splitting_a_long_chapter_keeps_boundary_sized_history_without_evicting_steps() {
    const HEADINGS: usize = 3_000;
    let prose = "word ".repeat(200);
    let mut blocks = Vec::with_capacity(HEADINGS * 2);
    for i in 0..HEADINGS {
        blocks.push(Block::heading(2, text(format!("Section {i}"))));
        blocks.push(Block::paragraph(text(format!("{i} {prose}"))));
    }
    let node = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Everything".into(),
        blocks,
        children: Vec::new(),
    };
    let book_bytes = estimate_node_bytes(&node);
    assert!(
        book_bytes * MAX_UNDO_DEPTH > MAX_UNDO_TEXT_BYTES,
        "a whole-book copy per step would overflow the history text budget"
    );
    let mut work = Work::default();
    work.tree.push(node);
    let mut session = session_for(Project::from_work(work));

    for step in 0..MAX_UNDO_DEPTH {
        let heading = 2 * (HEADINGS - 1 - step);
        session
            .split_literary_at(&[SplitPoint::title(NodeId(1), heading)], None)
            .unwrap();
    }
    assert_eq!(session.undo_stack.len(), MAX_UNDO_DEPTH);
    let history: usize = session
        .undo_stack
        .iter()
        .map(|e| estimate_tree_snapshot_bytes(&e.snap.tree))
        .sum();
    assert!(
        history < MAX_UNDO_DEPTH * 1024,
        "history keeps {history} bytes of text for {MAX_UNDO_DEPTH} splits"
    );
    for _ in 0..MAX_UNDO_DEPTH {
        session.undo().unwrap();
    }
    let tree = &session.project().unwrap().work().unwrap().tree;
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].blocks.len(), HEADINGS * 2);
}

/// Each leaf's title, then each block's text, in reading order and trimmed as titles are.
/// Scene breaks hold no text.
fn reading_text(work: &Work) -> Vec<String> {
    let mut out = Vec::new();
    for node in work.reading_order_nodes() {
        out.push(node.title.clone());
        for block in &node.blocks {
            if !matches!(block, Block::SceneBreak) {
                out.push(block.plain_text().trim().to_string());
            }
        }
    }
    out.retain(|t| !t.is_empty());
    out
}

fn scene_project(rng: &mut SeededRng) -> Work {
    let mut work = Work::default();
    let mut serial = 0;
    for id in 1..=4u32 {
        let mut blocks = Vec::new();
        for _ in 0..(2 + rng.range(10)) {
            serial += 1;
            blocks.push(match rng.range(5) {
                0 => Block::heading(2, text(format!("Heading {serial}"))),
                1 => Block::SceneBreak,
                2 => Block::paragraph(text(format!("Short {serial}"))),
                _ => Block::paragraph(text(format!("prose {serial} {}", "word ".repeat(30)))),
            });
        }
        work.tree.push(LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: if rng.bool_pct(50) {
                format!("Chapter {id}")
            } else {
                String::new()
            },
            blocks,
            children: Vec::new(),
        });
    }
    work.next_node_id = Some(5);
    work
}

#[test]
fn split_points_conserve_text_never_leave_an_empty_chapter_and_validate_before_changing() {
    run_seeded("split_points_conserve_text", 64, |_, rng| {
        let mut session = session_for(Project::from_work(scene_project(rng)));
        for _ in 0..12 {
            let work = session.project().unwrap().work().unwrap();
            let mut points = Vec::new();
            for node in work.reading_order_nodes() {
                for index in 0..node.blocks.len() {
                    if rng.bool_pct(25) {
                        points.push(SplitPoint {
                            node_id: node.id,
                            block_index: index,
                            keep_block: rng.bool_pct(25),
                        });
                    }
                }
            }
            if points.is_empty() {
                continue;
            }
            rng.shuffle(&mut points);
            let old_titles: BTreeMap<NodeId, String> = work
                .reading_order_nodes()
                .into_iter()
                .map(|n| (n.id, n.title.clone()))
                .collect();
            let mut expected = reading_text(work);
            let before = state_with(&session, false);
            let depth = session.undo_stack.len();
            let version = session.state_version;
            let Ok(rep) = session.split_literary_at(&points, Some(version)) else {
                assert_eq!(
                    state_with(&session, false),
                    before,
                    "a refused split changed the book"
                );
                assert_eq!(session.undo_stack.len(), depth);
                assert_eq!(session.state_version, version);
                continue;
            };
            let step = format!("{points:?}");
            assert_eq!(
                session.undo_stack.len(),
                depth + 1,
                "{step}: one undo entry"
            );
            assert_eq!(rep.nodes_created, rep.created_node_ids.len());
            assert_eq!(rep.nodes_retitled, rep.retitled_node_ids.len());
            assert_eq!(rep.state_version, session.state_version);
            let work = session.project().unwrap().work().unwrap();
            for node in work.reading_order_nodes() {
                assert!(
                    !node.blocks.is_empty(),
                    "{step}: node {} is empty",
                    node.id.0
                );
            }
            // A retitled chapter's old title is the one text a split replaces.
            for id in &rep.retitled_node_ids {
                let old = &old_titles[id];
                if let Some(pos) = expected.iter().position(|t| t == old) {
                    expected.remove(pos);
                }
            }
            assert_eq!(reading_text(work), expected, "{step}: text not conserved");

            let after = state(&session);
            session.undo().unwrap();
            assert_eq!(state_with(&session, false), before, "{step}: undo");
            session.redo().unwrap();
            assert_eq!(state(&session), after, "{step}: redo");
        }
    });
}

fn serial_chapter(sections: usize, prose_words: usize) -> Work {
    let prose = "word ".repeat(prose_words);
    let mut blocks = Vec::with_capacity(sections * 2);
    for i in 0..sections {
        blocks.push(Block::heading(2, text(format!("Section {i}"))));
        blocks.push(Block::paragraph(text(format!("{i} {prose}"))));
    }
    let mut work = Work::default();
    work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Everything".into(),
        blocks,
        children: Vec::new(),
    });
    work
}

#[test]
fn three_thousand_points_split_in_one_pass_with_one_boundary_sized_undo_entry() {
    const SECTIONS: usize = 3_000;
    let work = serial_chapter(SECTIONS, 200);
    let mut session = session_for(Project::from_work(work));
    let before = state_with(&session, false);
    let points: Vec<SplitPoint> = (0..SECTIONS)
        .map(|i| SplitPoint::title(NodeId(1), 2 * i))
        .collect();
    let version = session.state_version;
    let rep = session.split_literary_at(&points, Some(version)).unwrap();
    assert_eq!((rep.nodes_created, rep.nodes_retitled), (SECTIONS - 1, 1));
    assert_eq!(rep.first_affected_node_id, NodeId(1));
    let tree = &session.project().unwrap().work().unwrap().tree;
    assert_eq!(tree.len(), SECTIONS);
    assert!(tree.iter().all(|n| n.blocks.len() == 1));
    assert_eq!(
        tree[SECTIONS - 1].title,
        format!("Section {}", SECTIONS - 1)
    );
    assert_eq!(session.undo_stack.len(), 1);
    let history = estimate_tree_snapshot_bytes(&session.undo_stack[0].snap.tree);
    // About 1 KiB of prose per section stays out of history; each boundary keeps its heading.
    assert!(
        history < SECTIONS * 512,
        "the undo entry keeps {history} bytes for {SECTIONS} boundaries"
    );
    let after = state(&session);
    session.undo().unwrap();
    assert_eq!(state_with(&session, false), before);
    session.redo().unwrap();
    assert_eq!(state(&session), after);
}

#[test]
fn a_multi_point_split_and_its_dry_run_need_the_current_state_version() {
    let mut session = session_for(Project::from_work(serial_chapter(4, 3)));
    let before = state(&session);
    let points = [
        SplitPoint::title(NodeId(1), 2),
        SplitPoint::title(NodeId(1), 4),
    ];
    let current = session.state_version;
    for dry_run in [true, false] {
        let mut split = |points: &[SplitPoint], version| {
            if dry_run {
                session.preview_split_literary_at(points, version)
            } else {
                session.split_literary_at(points, version)
            }
        };
        let missing = split(&points, None).unwrap_err();
        assert!(
            matches!(missing, SessionError::InvalidInput(_)),
            "{missing:?}"
        );
        let stale = split(&points, Some(current + 1)).unwrap_err();
        assert!(
            matches!(stale, SessionError::StalePreview { .. }),
            "{stale:?}"
        );
        let repeated = split(&[points[0], points[0]], Some(current)).unwrap_err();
        assert_eq!(
            repeated.reason(),
            Some(ErrorReason::SplitPointRepeated),
            "{repeated:?}"
        );
    }
    assert_eq!(state(&session), before);
    assert_eq!(session.state_version, current);
    assert!(session.undo_stack.is_empty());
    session.split_literary_at(&points, Some(current)).unwrap();
}

#[test]
fn split_refusals_name_their_cause_and_the_point_but_not_internal_ids() {
    let mut work = serial_chapter(0, 0);
    work.tree[0].blocks = vec![
        Block::paragraph(text("Opening".into())),
        Block::heading(2, text("Two".into())),
        Block::heading(2, text("Three".into())),
        Block::list(false, vec![text("item".into())]),
        Block::paragraph(text("T".repeat(crate::policy::MAX_TITLE_CHARS + 1))),
        Block::paragraph(text("Close".into())),
    ];
    work.tree.push(LiteraryNode {
        id: NodeId(2),
        kind: NodeKind::Part,
        title: "Part".into(),
        blocks: Vec::new(),
        children: vec![LiteraryNode {
            id: NodeId(3),
            kind: NodeKind::Chapter,
            title: "Inside".into(),
            blocks: vec![Block::paragraph(text("x".into()))],
            children: Vec::new(),
        }],
    });
    let session = session_for(Project::from_work(work));
    let version = Some(session.state_version);
    let keep = |block_index| SplitPoint {
        keep_block: true,
        ..SplitPoint::title(NodeId(1), block_index)
    };
    let cases = [
        // Two adjacent headings leave the first new chapter without a block.
        (
            vec![
                SplitPoint::title(NodeId(1), 2),
                SplitPoint::title(NodeId(1), 1),
            ],
            ErrorReason::SplitEmptyChapter,
            None,
        ),
        (vec![keep(0)], ErrorReason::SplitAtChapterStart, None),
        (
            vec![SplitPoint::title(NodeId(1), 4)],
            ErrorReason::SplitTitleTooLong,
            Some(crate::policy::MAX_TITLE_CHARS as u64),
        ),
        (
            vec![SplitPoint::title(NodeId(1), 3)],
            ErrorReason::SplitNotBoundary,
            None,
        ),
        (
            vec![SplitPoint::title(NodeId(1), 9)],
            ErrorReason::SplitBlockOutOfRange,
            None,
        ),
        (
            vec![SplitPoint::title(NodeId(2), 0)],
            ErrorReason::SplitNotChapter,
            None,
        ),
    ];
    for (points, reason, limit) in cases {
        let error = session
            .preview_split_literary_at(&points, version)
            .unwrap_err();
        let wire = error.to_structured();
        assert_eq!(wire.code, ErrorCode::InvalidInput, "{points:?}");
        assert_eq!(wire.reason, Some(reason), "{points:?}");
        assert_eq!(wire.limit, limit, "{points:?}");
        let last = points.len() - 1;
        assert!(
            wire.message.starts_with(&format!("split point {last}: ")),
            "{}",
            wire.message
        );
        assert!(!wire.message.contains("node"), "{}", wire.message);
    }

    // The regular expression engine's account of a bad pattern travels as the cause.
    let args = crate::structure::FindChapterBreaksArgs {
        scope_node_ids: None,
        rule: crate::structure::ChapterBreakRule::Regex {
            pattern: "(unclosed".into(),
            case_sensitive: false,
        },
        max_chars: None,
        include_headings: None,
    };
    let wire = session
        .find_chapter_breaks(&args)
        .unwrap_err()
        .to_structured();
    assert_eq!(wire.reason, Some(ErrorReason::InvalidPattern));
    let [cause] = wire.causes.as_slice() else {
        panic!("one cause: {wire:?}");
    };
    assert!(cause.contains("unclosed group"), "{cause}");
    assert_eq!(
        wire.message,
        format!("pattern is not a valid regular expression: {cause}")
    );
}

fn paragraphs(words: usize) -> Vec<Block> {
    (0..words / 100)
        .map(|i| Block::paragraph(text(format!("{i} {}", "word ".repeat(99)))))
        .collect()
}

fn single_chapter_hint(blocks: Vec<Block>) -> (QuireSession, bool) {
    titled_chapter_hint("Pamphlet", blocks)
}

fn titled_chapter_hint(title: &str, blocks: Vec<Block>) -> (QuireSession, bool) {
    let mut work = Work::default();
    work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: title.into(),
        blocks,
        children: Vec::new(),
    });
    let session = session_for(Project::from_work(work));
    let hint = session
        .inspect_structure(0, 50)
        .unwrap()
        .single_chapter_split_hint;
    (session, hint)
}

#[test]
fn a_single_long_or_labelled_chapter_is_hinted_for_splitting_and_a_short_story_is_not() {
    assert!(!single_chapter_hint(paragraphs(2_000)).1, "a short story");
    assert!(single_chapter_hint(paragraphs(10_000)).1, "a long chapter");

    let mut labelled = vec![Block::paragraph(text("Chapter 1".into()))];
    labelled.extend(paragraphs(1_000));
    labelled.push(Block::paragraph(text("Chapter 2".into())));
    labelled.extend(paragraphs(1_000));
    let label_at = labelled.len() - 11;
    let (mut session, hint) = single_chapter_hint(labelled);
    assert!(hint, "a short pamphlet with chapter labels");
    session
        .split_literary_at(&[SplitPoint::title(NodeId(1), label_at)], None)
        .unwrap();
    assert!(
        !session
            .inspect_structure(0, 50)
            .unwrap()
            .single_chapter_split_hint,
        "two chapters are no longer one"
    );

    // The first label may be the chapter's title, so one label in the text is the second.
    let mut second = paragraphs(1_000);
    second.push(Block::paragraph(text("Chapter 2".into())));
    second.extend(paragraphs(1_000));
    assert!(
        titled_chapter_hint("Chapter 1", second).1,
        "a titled first chapter"
    );
    // Two labels with nothing between them cannot both open a chapter.
    let mut adjacent = paragraphs(1_000);
    adjacent.push(Block::paragraph(text("Chapter 2".into())));
    adjacent.push(Block::paragraph(text("Chapter 3".into())));
    adjacent.extend(paragraphs(1_000));
    assert!(!single_chapter_hint(adjacent).1, "back-to-back labels");
}

#[test]
fn chapter_break_reports_carry_the_state_version_a_split_checks() {
    let mut session = session_for(Project::from_work(serial_chapter(3, 5)));
    let args = crate::structure::FindChapterBreaksArgs {
        scope_node_ids: None,
        rule: crate::structure::ChapterBreakRule::Headings { levels: vec![2] },
        max_chars: None,
        include_headings: None,
    };
    let report = session.find_chapter_breaks(&args).unwrap();
    assert_eq!(report.state_version, session.state_version);
    assert_eq!(report.total_candidates, 3);
    let points: Vec<SplitPoint> = report
        .candidates
        .iter()
        .filter(|c| c.unavailable.is_none())
        .map(|c| SplitPoint::title(c.node_id, c.block_index))
        .collect();
    let rep = session
        .split_literary_at(&points, Some(report.state_version))
        .unwrap();
    assert_eq!(rep.chapters.len(), 3);
    for (fact, candidate) in rep.chapters.iter().zip(&report.candidates) {
        assert_eq!(fact.title, candidate.title);
        assert_eq!(fact.words, candidate.resulting_words);
    }
    let stale = session
        .split_literary_at(&points, Some(report.state_version))
        .unwrap_err();
    assert!(matches!(stale, SessionError::StalePreview { .. }));

    // A heading's note opens the chapter the heading names, so the candidate counts its words
    // and previews its text, as the split and its dry run do.
    let mut work = serial_chapter(0, 0);
    work.tree[0].blocks = vec![
        Block::paragraph(text("Opening words here".into())),
        Block::heading(
            2,
            vec![
                Inline::Text("Chapter 2".into()),
                Inline::Footnote(text("A note of five words".into())),
            ],
        ),
        Block::paragraph(text("alpha beta".into())),
        Block::heading(2, text("Chapter 3".into())),
        Block::paragraph(text("gamma".into())),
    ];
    let mut session = session_for(Project::from_work(work));
    let report = session.find_chapter_breaks(&args).unwrap();
    let points: Vec<SplitPoint> = report
        .candidates
        .iter()
        .map(|c| SplitPoint::title(c.node_id, c.block_index))
        .collect();
    let words: Vec<usize> = report
        .candidates
        .iter()
        .map(|c| c.resulting_words)
        .collect();
    assert_eq!(words, [7, 1]);
    assert_eq!(report.candidates[0].preview_snippet, "A note of five words");
    let preview = session
        .preview_split_literary_at(&points, Some(report.state_version))
        .unwrap();
    let rep = session
        .split_literary_at(&points, Some(report.state_version))
        .unwrap();
    assert_eq!(preview.chapters, rep.chapters);
    let split_words: Vec<usize> = rep.chapters[1..].iter().map(|c| c.words).collect();
    assert_eq!(split_words, words);
}

mod repairs {
    use super::*;
    use crate::command::{
        CoreCommand, CoreOutput, JoinParagraphArgs, MoveDirection, MoveFigureArgs,
        SplitParagraphArgs,
    };
    use crate::model::TextAlign;
    use MoveDirection::{Down, Up};

    const ID: NodeId = NodeId(1);

    fn fixture() -> QuireSession {
        let mut work = serial_chapter(1, 1);
        let asset_id = work.assets.insert(PLATE, "image/png", vec![1, 2, 3]);
        work.tree[0].blocks = vec![
            Block::aligned_paragraph(
                vec![
                    Inline::Ruby {
                        base: "月光".into(),
                        annotation: "げっこう".into(),
                    },
                    Inline::Strong(vec![Inline::Emphasis(text("𐐀bc  def".into()))]),
                    Inline::Footnote(text("A note".into())),
                ],
                Some(TextAlign::Center),
            ),
            Block::Image {
                asset_id: asset_id.clone(),
                alt: "Art".into(),
                caption: None,
            },
            Block::paragraph(text("Last".into())),
        ];
        let mut p = Project::from_work(work);
        p.volumes[0]
            .layout
            .keep_with_next_blocks
            .insert(ID, BTreeSet::from([0, 1]));
        p.image_overrides
            .entry(asset_id)
            .or_default()
            .occurrence_caption_overrides
            .insert(ImageSpec::occurrence_key(ID, 1), "Plate".into());
        session_for(p)
    }

    fn positions(s: &QuireSession, kept: &[usize], image: usize) {
        let p = s.project().unwrap();
        assert_eq!(
            p.volumes[0].layout.keep_with_next_blocks[&ID],
            kept.iter().copied().collect()
        );
        assert_eq!(
            p.image_overrides[&AssetId(PLATE.into())].occurrence_caption_overrides,
            BTreeMap::from([(ImageSpec::occurrence_key(ID, image), "Plate".into())])
        );
        let view = s.read_chapter(ID, image, 1).unwrap();
        let figure = &view.blocks[0];
        assert_eq!(figure.kind, "image");
        assert_eq!(figure.can_move_figure_up, image > 0);
        assert_eq!(figure.can_move_figure_down, image + 1 < view.total_blocks);
        assert!(!figure.can_join_previous_paragraph);
    }

    fn split(index: usize, offset: usize) -> CoreCommand {
        CoreCommand::SplitParagraph(SplitParagraphArgs {
            node_id: ID,
            block_index: index,
            char_offset: offset,
            expected_state_version: None,
        })
    }
    fn join(index: usize) -> CoreCommand {
        CoreCommand::JoinParagraph(JoinParagraphArgs {
            node_id: ID,
            block_index: index,
            expected_state_version: None,
        })
    }
    fn slide(index: usize, direction: MoveDirection) -> CoreCommand {
        CoreCommand::MoveFigure(MoveFigureArgs {
            node_id: ID,
            block_index: index,
            direction,
            expected_state_version: None,
        })
    }

    fn apply(s: &mut QuireSession, cmd: CoreCommand, target: usize) {
        let before = state(s);
        let depth = s.undo_depth();
        let version = s.state_version();
        let mut stale = cmd.clone();
        *match &mut stale {
            CoreCommand::SplitParagraph(a) => &mut a.expected_state_version,
            CoreCommand::JoinParagraph(a) => &mut a.expected_state_version,
            CoreCommand::MoveFigure(a) => &mut a.expected_state_version,
            _ => unreachable!(),
        } = Some(version + 1);
        assert!(matches!(
            s.execute(stale),
            Err(SessionError::StalePreview { .. })
        ));
        assert_eq!(state(s), before);
        assert!(
            matches!(s.execute(cmd), Ok(CoreOutput::BlockRepaired(r)) if r.block_index == target && r.state_version == s.state_version())
        );
        assert_eq!(s.undo_depth(), depth + 1);
        let after = state(s);
        s.undo().unwrap();
        assert_eq!(state(s), before);
        s.redo().unwrap();
        assert_eq!(state(s), after);
    }

    fn refused(s: &mut QuireSession, cmd: CoreCommand, reason: ErrorReason) {
        let before = (state(s), s.undo_depth(), s.state_version());
        let err = s.execute(cmd).err().unwrap();
        assert_eq!(err.to_structured().reason, Some(reason));
        assert_eq!((state(s), s.undo_depth(), s.state_version()), before);
    }

    #[test]
    fn split_and_join_preserve_nested_runs_annotations_alignment_and_positions() {
        let mut s = fixture();
        for (index, offset) in [(0, 0), (0, 1), (0, 13), (0, usize::MAX), (1, 1), (4, 2)] {
            refused(
                &mut s,
                split(index, offset),
                ErrorReason::InvalidParagraphSplit,
            );
        }
        for index in [0, 1, 2, usize::MAX] {
            refused(&mut s, join(index), ErrorReason::InvalidParagraphJoin);
        }
        apply(&mut s, split(0, 6), 1);
        positions(&s, &[1, 2], 2);
        let view = s.read_chapter(ID, 0, 4).unwrap();
        assert_eq!(view.total_blocks, 4);
        assert_eq!(view.blocks[0].text, "月光𐐀bc");
        assert_eq!(view.blocks[1].text, "def [A note]");
        assert!(view.blocks[1].can_join_previous_paragraph);
        assert!(
            view.blocks[..2]
                .iter()
                .all(|b| b.align == Some(TextAlign::Center))
        );
        apply(&mut s, join(1), 0);
        positions(&s, &[0, 1], 1);
        let blocks = &s.project().unwrap().work().unwrap().tree[0].blocks;
        let Block::Paragraph { content, .. } = &blocks[0] else {
            panic!()
        };
        assert!(matches!(&content[0], Inline::Ruby { annotation, .. } if annotation == "げっこう"));
        for (i, value) in [(1, "𐐀bc"), (3, "def")] {
            assert_eq!(
                content[i],
                Inline::Strong(vec![Inline::Emphasis(text(value.into()))])
            );
        }
        assert_eq!(content[4], Inline::Footnote(text("A note".into())));
        assert_eq!(blocks[0].plain_text(), "月光𐐀bc def [A note]");
    }

    #[test]
    fn image_can_only_swap_with_a_neighbor_and_takes_its_tags_with_it() {
        let mut s = fixture();
        for i in [0, 2, usize::MAX] {
            refused(&mut s, slide(i, Up), ErrorReason::InvalidFigureMove);
        }
        apply(&mut s, slide(1, Down), 2);
        positions(&s, &[0, 2], 2);
        refused(&mut s, slide(2, Down), ErrorReason::InvalidFigureMove);
        apply(&mut s, slide(2, Up), 1);
        positions(&s, &[0, 1], 1);
        apply(&mut s, slide(1, Up), 0);
        positions(&s, &[0, 1], 0);
        refused(&mut s, slide(0, Up), ErrorReason::InvalidFigureMove);
    }

    #[test]
    fn join_inherits_only_the_right_keep() {
        for kept in [0, 1] {
            let mut s = fixture();
            apply(&mut s, split(0, 6), 1);
            s.project_mut().unwrap().volumes[0]
                .layout
                .keep_with_next_blocks
                .insert(ID, BTreeSet::from([kept, 2]));
            apply(&mut s, join(1), 0);
            positions(&s, if kept == 1 { &[0, 1] } else { &[1] }, 1);
        }
    }

    #[test]
    fn join_checks_the_normalized_markup_size_before_committing() {
        use crate::edit::MAX_MARKUP_BYTES;
        let mut work = serial_chapter(1, 1);
        work.tree[0].blocks = vec![
            Block::paragraph(vec![Inline::Strong(text("a".repeat(MAX_MARKUP_BYTES / 2)))]),
            Block::paragraph(text("b".repeat(MAX_MARKUP_BYTES / 2 - 1))),
        ];
        let mut s = session_for(Project::from_work(work));
        refused(&mut s, join(1), ErrorReason::InvalidInlineMarkup);
    }

    #[test]
    fn repairs_distinguish_missing_nodes_from_invalid_blocks() {
        let mut s = fixture();
        let before = state(&s);
        for mut cmd in [split(0, 6), join(1), slide(1, Up)] {
            *match &mut cmd {
                CoreCommand::SplitParagraph(a) => &mut a.node_id,
                CoreCommand::JoinParagraph(a) => &mut a.node_id,
                CoreCommand::MoveFigure(a) => &mut a.node_id,
                _ => unreachable!(),
            } = NodeId(99);
            assert!(matches!(
                s.execute(cmd),
                Err(SessionError::NodeNotFound(99))
            ));
            assert_eq!(state(&s), before);
        }
    }

    fn captions(s: &QuireSession) -> BTreeMap<String, (Option<String>, Option<String>, bool)> {
        let project = s.project().unwrap();
        let blocks = &project.work().unwrap().tree[0].blocks;
        blocks
            .iter()
            .enumerate()
            .filter_map(|(index, b)| {
                let Block::Image { asset_id, alt, .. } = b else {
                    return None;
                };
                let source = crate::model::image_source_caption(blocks, index);
                let (printed, consumed) =
                    project.image_overrides[asset_id].printed_caption_at(ID, &[], blocks, index);
                Some((
                    alt.clone(),
                    (
                        source.map(|c| c.plain_text()),
                        printed.map(|c| c.plain_text()),
                        consumed,
                    ),
                ))
            })
            .collect()
    }

    #[test]
    fn moving_a_figure_preserves_every_source_and_printed_caption_and_positional_key() {
        // A/B share an asset, a/b are their paired captions, P/Q are ordinary prose.
        // Moving any one of them must preserve the identity of every tagged block.
        for (order, from, dir, to, expected) in [
            ("AaP", 0, Down, 1, "PAa"),
            ("PAa", 1, Up, 0, "AaP"),
            ("AaBb", 0, Down, 2, "BbAa"),
            ("AaBb", 2, Up, 0, "BbAa"),
            ("ABb", 0, Down, 2, "BbA"),
            ("AaB", 2, Up, 0, "BAa"),
            ("PAaBbQ", 3, Up, 1, "PBbAaQ"),
        ] {
            for masked in [false, true] {
                let mut work = serial_chapter(1, 1);
                let asset_id = work.assets.insert(PLATE, "image/png", vec![1, 2, 3]);
                let block = |c: char| match c {
                    'A' | 'B' => Block::Image {
                        asset_id: asset_id.clone(),
                        alt: c.into(),
                        caption: None,
                    },
                    'a' | 'b' => Block::paragraph(text(format!(
                        "Fig. {}. Plate",
                        if c == 'a' { 1 } else { 2 }
                    ))),
                    _ => Block::paragraph(text(c.into())),
                };
                work.tree[0].blocks = order.chars().map(block).collect();
                let mut p = Project::from_work(work);
                let spec = p.image_overrides.entry(asset_id.clone()).or_default();
                if masked {
                    for (i, c) in order.match_indices(['A', 'B']) {
                        spec.occurrence_caption_overrides
                            .insert(ImageSpec::occurrence_key(ID, i), format!("Override {c}"));
                    }
                }
                for (kept, c) in order.char_indices() {
                    p.volumes[0]
                        .layout
                        .keep_with_next_blocks
                        .insert(ID, BTreeSet::from([kept]));
                    let mut s = session_for(p.clone());
                    let before = captions(&s);
                    let view = s.read_chapter(ID, 0, order.len()).unwrap();
                    for (i, _) in order.match_indices(['a', 'b']) {
                        assert!(before[&order[i - 1..i]].2);
                        assert!(!view.blocks[i].can_join_previous_paragraph);
                        assert_eq!(view.blocks[i - 1].can_move_figure_up, i > 1);
                        assert_eq!(view.blocks[i - 1].can_move_figure_down, i + 1 < order.len());
                        if order[i + 1..].starts_with('P') {
                            assert!(!view.blocks[i + 1].can_join_previous_paragraph);
                            refused(&mut s, join(i + 1), ErrorReason::InvalidParagraphJoin);
                        }
                        if i + 1 == order.len() {
                            refused(&mut s, slide(i - 1, Down), ErrorReason::InvalidFigureMove);
                        }
                    }
                    apply(&mut s, slide(from, dir), to);
                    let after = s.project().unwrap();
                    assert_eq!(
                        after.work().unwrap().tree[0].blocks,
                        expected.chars().map(block).collect::<Vec<_>>()
                    );
                    assert_eq!(
                        after.volumes[0].layout.keep_with_next_blocks[&ID],
                        BTreeSet::from([expected.find(c).unwrap()])
                    );
                    assert_eq!(captions(&s), before);
                }
            }
        }
    }

    #[test]
    fn a_move_cannot_create_a_pair_from_an_independent_paragraph() {
        let mut s = fixture();
        let blocks = &mut s.project_mut().unwrap().work_mut().unwrap().tree[0].blocks;
        blocks.push(Block::paragraph(text("Fig. 3. Standalone".into())));
        assert!(!s.read_chapter(ID, 1, 1).unwrap().blocks[0].can_move_figure_down);
        refused(&mut s, slide(1, Down), ErrorReason::InvalidFigureMove);
    }

    #[test]
    fn joins_respect_existing_spaces_and_cjk() {
        for (a, b, result) in [
            ("One", "Two", "One Two"),
            ("One ", "Two", "One Two"),
            ("One", " Two", "One Two"),
            ("一", "二", "一二"),
            ("One", "二", "One二"),
            ("한", "Two", "한 Two"),
            ("했다.", "그는", "했다. 그는"),
            ("exam-", "ple", "exam-ple"),
            ("Á-", "gua", "Á-gua"),
            ("3-", "day", "3- day"),
        ] {
            let mut work = serial_chapter(1, 1);
            work.tree[0].blocks = vec![
                Block::paragraph(text(a.into())),
                Block::paragraph(text(b.into())),
            ];
            let mut s = session_for(Project::from_work(work));
            apply(&mut s, join(1), 0);
            assert_eq!(s.read_chapter(ID, 0, 1).unwrap().blocks[0].text, result);
        }
    }
}

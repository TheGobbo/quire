//! Invariants of chapter-boundary edits (merge, split, block deletion) and their history.

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::model::{NodeKind, Work};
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
            let at = (0..len)
                .filter(|&i| crate::structure::split_node_at_heading_availability(node, i).0)
                .collect::<Vec<_>>();
            let &index = at.get(rng.range(at.len().max(1)))?;
            session.split_literary_at_heading(id, index).ok()?;
            Some(format!("split {} at {index}", id.0))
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
            .split_literary_at_heading(NodeId(1), heading)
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

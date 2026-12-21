//! The chapters a chapter read shows above and below it, and the seams between them.

use quire_core::edit::{ChapterNeighbor, ChapterSeamKind};
use quire_core::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata};
use quire_core::session::{NodeSummary, QuireSession};
use quire_core::structure::PhysicalSplitSpec;

use crate::common;

fn para(text: &str) -> Block {
    Block::paragraph(vec![Inline::Text(text.into())])
}

fn chapter(id: u32, title: &str, blocks: Vec<Block>) -> LiteraryNode {
    LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: title.into(),
        blocks,
        children: Vec::new(),
    }
}

fn part(id: u32, title: &str, children: Vec<LiteraryNode>) -> LiteraryNode {
    LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: title.into(),
        blocks: Vec::new(),
        children,
    }
}

fn long_prose(prefix: &str) -> String {
    (1..=80)
        .map(|i| format!("{prefix}{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn book(title: &str, ids: &[u32]) -> PhysicalSplitSpec {
    PhysicalSplitSpec {
        title: title.into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: None,
        toc: None,
    }
}

/// Reading order 1, [Part A: 2, 3], [Part B: 4, 5], 6, 7. Book 1 prints 1, Part A, and 4; Book 2
/// prints 5 and 6; chapter 7 is left out. So 1|2 and 3|4 cross a part, 4|5 crosses a book inside
/// one part, 5|6 leaves a part inside one book, and 6|7 runs into a left-out chapter.
fn two_book_saga() -> QuireSession {
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Seams".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let plate = work
        .assets
        .insert("plate.png", "image/png", common::make_png(4, 4));
    let bare_plate = || Block::Image {
        asset_id: plate.clone(),
        alt: String::new(),
        caption: None,
    };
    work.tree = vec![
        chapter(1, "Prologue", vec![para("It began   in\nthe rain.")]),
        part(
            10,
            "Part A",
            vec![
                chapter(2, "Arrival", vec![para("Short and whole.")]),
                chapter(
                    3,
                    "Crossing",
                    vec![
                        para("Opening line."),
                        para(&long_prose("tail")),
                        Block::SceneBreak,
                        bare_plate(),
                    ],
                ),
            ],
        ),
        part(
            11,
            "Part B",
            vec![
                chapter(4, "Harbor", vec![bare_plate(), para(&long_prose("head"))]),
                chapter(5, "", vec![para("An untitled middle.")]),
            ],
        ),
        chapter(6, "Epilogue", vec![para("The end.")]),
        chapter(7, "Plates", vec![bare_plate(), Block::SceneBreak]),
    ];
    work.next_node_id = Some(12);
    let mut session = common::make_session(work, false).unwrap();
    session
        .set_physical_splits(vec![book("Book 1", &[1, 10, 4]), book("Book 2", &[5, 6])])
        .expect("split into two physical books");
    session
}

const LEAVES: [u32; 7] = [1, 2, 3, 4, 5, 6, 7];

fn neighbors(
    session: &QuireSession,
    id: u32,
) -> (Option<ChapterNeighbor>, Option<ChapterNeighbor>) {
    let view = session.read_chapter(NodeId(id), 0, 50).unwrap();
    (view.prev_neighbor, view.next_neighbor)
}

fn seam_after(session: &QuireSession, id: u32) -> ChapterSeamKind {
    neighbors(session, id)
        .1
        .expect("has a next chapter")
        .seam_kind
}

#[test]
fn introductions_are_read_before_children_but_cannot_merge() {
    let mut intro = part(8, "Part", vec![chapter(3, "First", vec![para("Body")])]);
    intro.blocks.push(para("Introduction"));
    let session = common::make_session(
        Work {
            tree: vec![chapter(1, "Before", vec![para("Before")]), intro],
            next_node_id: Some(9),
            ..Default::default()
        },
        false,
    )
    .unwrap();
    for (i, id) in [1, 8, 3].into_iter().enumerate() {
        let view = session.read_chapter(NodeId(id), 0, 1).unwrap();
        assert_eq!(view.chapter_position, Some(i + 1));
        assert_eq!(view.total_chapters, Some(3));
        assert_eq!(view.is_container, id == 8);
        assert!(!view.prev_neighbor.is_some_and(|n| n.can_merge_up));
        let preview = session
            .read_chapter_with(NodeId(id), 0, 1, Default::default())
            .unwrap();
        assert!(preview.chapter_position.is_none() && preview.total_chapters.is_none());
        assert!(preview.prev_neighbor.is_none() && preview.next_neighbor.is_none());
    }
    assert_eq!(neighbors(&session, 1).1.unwrap().node_id, NodeId(8));
    assert_eq!(neighbors(&session, 8).1.unwrap().node_id, NodeId(3));
    assert_eq!(
        neighbors(&session, 3).0.unwrap().excerpt.as_deref(),
        Some("Introduction")
    );
}

#[test]
fn neighbors_follow_leaf_reading_order_and_stop_at_the_ends() {
    let session = two_book_saga();
    for (i, &id) in LEAVES.iter().enumerate() {
        let (prev, next) = neighbors(&session, id);
        assert_eq!(
            prev.map(|n| n.node_id.0),
            i.checked_sub(1).map(|p| LEAVES[p]),
            "previous of {id}"
        );
        assert_eq!(
            next.map(|n| n.node_id.0),
            LEAVES.get(i + 1).copied(),
            "next of {id}"
        );
    }
    for container in [10, 11] {
        assert!(matches!(neighbors(&session, container), (None, None)));
    }
}

#[test]
fn seam_kind_names_the_widest_boundary_between_two_chapters() {
    let session = two_book_saga();
    let expected = [
        (1, ChapterSeamKind::Part),
        (2, ChapterSeamKind::Chapter),
        (3, ChapterSeamKind::Part),
        (4, ChapterSeamKind::Book),
        (5, ChapterSeamKind::Part),
        (6, ChapterSeamKind::Chapter),
    ];
    for (id, kind) in expected {
        assert_eq!(seam_after(&session, id), kind, "seam after {id}");
        let after = neighbors(&session, id).1.unwrap().node_id;
        let before = neighbors(&session, after.0).0.unwrap();
        assert_eq!(before.node_id.0, id);
        assert_eq!(
            before.seam_kind, kind,
            "the seam reads the same from both sides"
        );
    }
}

fn flatten(nodes: &[NodeSummary], out: &mut Vec<(u32, bool)>) {
    for node in nodes {
        out.push((node.id.0, node.can_merge_with_previous));
        flatten(&node.children, out);
    }
}

#[test]
fn can_merge_up_matches_can_merge_with_previous_for_every_chapter() {
    let mut session = two_book_saga();
    let check = |session: &QuireSession| {
        let mut summaries = Vec::new();
        flatten(
            &session.inspect_structure(0, 100).unwrap().tree,
            &mut summaries,
        );
        for (id, can_merge) in summaries {
            let view = session.read_chapter(NodeId(id), 0, 1).unwrap();
            let merge_up = view.prev_neighbor.as_ref().is_some_and(|n| n.can_merge_up);
            assert_eq!(merge_up, can_merge, "node {id}");
            assert!(!view.next_neighbor.is_some_and(|n| n.can_merge_up));
        }
    };
    check(&session);
    assert!(neighbors(&session, 3).0.unwrap().can_merge_up);
    assert!(
        !neighbors(&session, 4).0.unwrap().can_merge_up,
        "across a part"
    );
    assert!(
        !neighbors(&session, 5).0.unwrap().can_merge_up,
        "across a book"
    );
    assert!(
        !neighbors(&session, 7).0.unwrap().can_merge_up,
        "into a left-out chapter"
    );

    // Leaving chapter 6 out too puts it beside left-out chapter 7, which can then merge onto it.
    session
        .update_node(NodeId(6), None, None, Some(true))
        .expect("exclude chapter 6");
    check(&session);
    assert!(neighbors(&session, 7).0.unwrap().can_merge_up);
}

#[test]
fn excerpts_carry_the_text_nearest_the_seam() {
    let session = two_book_saga();
    let excerpt = |n: Option<ChapterNeighbor>| n.unwrap().excerpt;

    assert_eq!(
        excerpt(neighbors(&session, 2).0).as_deref(),
        Some("It began in the rain."),
        "short text comes back whole with whitespace collapsed"
    );

    // Chapter 3 ends in a scene break and an uncaptioned plate, so its tail is the long paragraph.
    let tail = excerpt(neighbors(&session, 4).0).unwrap();
    let tail_body = tail
        .strip_prefix('…')
        .expect("a cut tail opens with an ellipsis");
    assert!(tail_body.ends_with("tail80"));
    assert!(
        tail_body.starts_with("tail"),
        "starts on a whole word: {tail}"
    );

    // Chapter 4 opens on an uncaptioned plate, so its head is the long paragraph.
    let head = excerpt(neighbors(&session, 3).1).unwrap();
    let head_body = head
        .strip_suffix('…')
        .expect("a cut head closes with an ellipsis");
    assert!(head_body.starts_with("head1 head2"));
    let last_word = head_body.rsplit(' ').next().unwrap();
    assert!(
        last_word
            .strip_prefix("head")
            .unwrap()
            .parse::<u32>()
            .is_ok(),
        "ends on a whole word: {head}"
    );
    for cut in [&tail, &head] {
        assert!(cut.chars().count() < long_prose("head").chars().count());
    }

    assert_eq!(excerpt(neighbors(&session, 6).1), None, "no text block");
}

#[test]
fn untitled_neighbor_carries_the_display_title_its_own_read_shows() {
    let session = two_book_saga();
    let own = session.read_chapter(NodeId(5), 0, 1).unwrap().display_title;
    assert!(own.is_some());
    for neighbor in [neighbors(&session, 4).1, neighbors(&session, 6).0] {
        let neighbor = neighbor.unwrap();
        assert_eq!(neighbor.node_id, NodeId(5));
        assert_eq!(neighbor.display_title, own);
    }
    assert_eq!(neighbors(&session, 2).0.unwrap().display_title, None);
}

mod common;

use quire_core::edit::{
    ReplaceOptions, SampleWindow, SmartRule, SmartTypographyOptions, detect_boilerplate,
};
use quire_core::error::SessionError;
use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
};

fn sample_cleanup_work() -> Work {
    Work {
        metadata: WorkMetadata {
            title: "Cleanup Suite".into(),
            authors: vec!["Editor".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part I -- \"Beginnings\"".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1 -- \"Measurements\"".into(),
                    blocks: vec![
                        Block::paragraph(vec![Inline::Text(
                            "The plank measured 12\" long and 5' tall in the '90s -- ''truly'' rock 'n' roll...".into(),
                        )]),
                        Block::paragraph(vec![Inline::Text(
                            "Duplicate boilerplate line to delete.".into(),
                        )]),
                        Block::paragraph(vec![Inline::Text(
                            "Second boilerplate line to delete.".into(),
                        )]),
                        Block::paragraph(vec![Inline::Text(
                            "İstanbul and Straße met at café.".into(),
                        )]),
                    ],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2 -- \"Untouched\"".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Straight \"quotes\" outside scoped replace.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    }
}

#[test]
fn smart_typography_dry_run_idempotency_and_container_scope() {
    let mut session = common::make_session(sample_cleanup_work(), false).unwrap();

    // Dry-run scoped to container NodeId(10) previews all descendant nodes without mutating.
    let dry = session
        .apply_smart_typography(Some(&[NodeId(10)]), true)
        .expect("dry-run smart typography");
    assert!(dry.dry_run);
    assert!(dry.titles_modified >= 2);
    assert!(dry.blocks_modified >= 2);
    assert!(!dry.samples.is_empty());
    assert!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .title
            .contains("--"),
        "dry_run must not mutate titles"
    );

    // Real run applies smart typography cleanly across container descendants.
    let applied = session
        .apply_smart_typography(Some(&[NodeId(10)]), false)
        .expect("apply smart typography");
    assert!(!applied.dry_run);

    let ch1 = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .find_node(NodeId(1))
        .unwrap();
    let Block::Paragraph {
        content: inlines, ..
    } = &ch1.blocks[0]
    else {
        panic!("expected paragraph");
    };
    let rendered: String = inlines
        .iter()
        .map(|i| match i {
            Inline::Text(t) => t.as_str(),
            _ => "",
        })
        .collect();
    assert!(
        rendered.contains("12″"),
        "expected double-prime for inches: {rendered}"
    );
    assert!(
        rendered.contains("5′"),
        "expected prime for feet: {rendered}"
    );
    assert!(
        rendered.contains("’90s"),
        "expected right apostrophe for elision: {rendered}"
    );
    assert!(
        rendered.contains("“truly”"),
        "expected doubled apostrophes converted to curly quotes: {rendered}"
    );
    assert!(
        rendered.contains("’n’"),
        "expected rock ’n’ roll apostrophes: {rendered}"
    );
    assert!(rendered.contains('—'), "expected em-dash: {rendered}");
    assert!(rendered.contains('…'), "expected ellipsis: {rendered}");

    // Strict idempotency: running a second time changes nothing.
    let second = session
        .apply_smart_typography(Some(&[NodeId(10)]), false)
        .expect("second pass");
    assert_eq!(second.titles_modified, 0);
    assert_eq!(second.blocks_modified, 0);
}

fn many_chapter_work(chapters: u32, paragraphs: usize) -> Work {
    Work {
        tree: (1..=chapters)
            .map(|c| LiteraryNode {
                id: NodeId(c),
                kind: NodeKind::Chapter,
                title: format!("Chapter {c}"),
                blocks: (0..paragraphs)
                    .map(|p| {
                        Block::paragraph(vec![Inline::Text(format!(
                            "Para {p} -- \"one\" and 'two'... then the theme of the day."
                        ))])
                    })
                    .collect(),
                children: Vec::new(),
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn smart_typography_reports_rules_nodes_and_pages_samples_by_chapter() {
    let mut session = common::make_session(many_chapter_work(30, 25), false).unwrap();

    // Defaults keep today's shape: the first 20 samples of the book.
    let all = session.apply_smart_typography(None, true).unwrap();
    assert_eq!(all.blocks_modified, 750);
    // Per paragraph: one dash, two double quotes, two single quotes, one ellipsis.
    assert_eq!(all.substitutions, 750 * 6);
    assert_eq!(all.by_rule.get(&SmartRule::Dashes), Some(&750));
    assert_eq!(all.by_rule.get(&SmartRule::DoubleQuotes), Some(&1500));
    assert_eq!(all.by_rule.get(&SmartRule::SingleQuotes), Some(&1500));
    assert_eq!(all.by_rule.get(&SmartRule::Ellipsis), Some(&750));
    assert_eq!(all.by_rule.values().sum::<usize>(), all.substitutions);
    assert_eq!(all.by_node.len(), 30);
    assert!(all.by_node.windows(2).all(|w| w[0].node_id < w[1].node_id));
    assert!(
        all.by_node
            .iter()
            .all(|n| n.blocks == 25 && n.substitutions == 150)
    );
    assert_eq!(all.samples.len(), 20);
    assert_eq!(all.samples_total, 750);
    let first = &all.samples[0];
    assert_eq!(first.count, 6);
    assert_eq!(
        first.rules,
        vec![
            SmartRule::Ellipsis,
            SmartRule::Dashes,
            SmartRule::DoubleQuotes,
            SmartRule::SingleQuotes
        ]
    );
    assert_eq!(
        first.segments.iter().filter(|s| s.after.is_some()).count(),
        6
    );

    // A late chapter's second page.
    let page = session
        .apply_smart_typography_with(
            None,
            true,
            &SmartTypographyOptions {
                rules: None,
                samples: SampleWindow {
                    node_id: Some(NodeId(29)),
                    offset: 20,
                    limit: 20,
                },
            },
        )
        .unwrap();
    assert_eq!(page.samples_total, 25);
    assert_eq!(page.samples.len(), 5);
    assert!(page.samples.iter().all(|s| s.node_id == NodeId(29)));
    assert_eq!(page.samples[0].block_index, Some(20));

    // A rules filter counts and applies only those rules; the rest follow in a second pass.
    let dashes_only = SmartTypographyOptions {
        rules: Some(vec![SmartRule::Dashes]),
        ..Default::default()
    };
    let dry = session
        .apply_smart_typography_with(Some(&[NodeId(3)]), true, &dashes_only)
        .unwrap();
    assert_eq!(dry.substitutions, 25);
    assert_eq!(dry.by_rule.len(), 1);
    assert_eq!(dry.samples[0].rules, vec![SmartRule::Dashes]);
    session
        .apply_smart_typography_with(Some(&[NodeId(3)]), false, &dashes_only)
        .unwrap();
    let text = session.read_chapter(NodeId(3), 0, 1).unwrap().blocks[0]
        .text
        .clone();
    assert_eq!(
        text,
        "Para 0 — \"one\" and 'two'... then the theme of the day."
    );
    let rest = session
        .apply_smart_typography(Some(&[NodeId(3)]), true)
        .unwrap();
    assert_eq!(rest.substitutions, 25 * 5);
    assert!(!rest.by_rule.contains_key(&SmartRule::Dashes));
    session
        .apply_smart_typography(Some(&[NodeId(3)]), false)
        .unwrap();
    let text = session.read_chapter(NodeId(3), 0, 1).unwrap().blocks[0]
        .text
        .clone();
    let fresh = session.read_chapter(NodeId(4), 0, 1).unwrap().blocks[0]
        .text
        .clone();
    assert_eq!(text, quire_core::edit::smarten_text(&fresh));
}

#[test]
fn replace_reports_per_node_counts_whole_words_and_pages() {
    let mut session = common::make_session(many_chapter_work(30, 25), false).unwrap();
    let opts = |whole_word: bool, samples: SampleWindow| ReplaceOptions {
        case_sensitive: true,
        include_titles: false,
        whole_word,
        samples,
    };

    let sub = session
        .replace_text_with(
            None,
            "the",
            "a",
            &opts(false, SampleWindow::default()),
            true,
        )
        .unwrap();
    // "then", "the", "theme", "the" in every paragraph.
    assert_eq!(sub.replacements, 750 * 4);
    assert_eq!(sub.by_node.len(), 30);
    assert!(sub.by_node.iter().all(|n| n.count == 100));
    assert_eq!(sub.samples[0].count, 4);

    let window = SampleWindow {
        node_id: Some(NodeId(30)),
        offset: 0,
        limit: 10,
    };
    let whole = session
        .replace_text_with(None, "the", "a", &opts(true, window), true)
        .unwrap();
    assert_eq!(whole.replacements, 750 * 2);
    assert_eq!(whole.samples_total, 25);
    assert_eq!(whole.samples.len(), 10);
    assert!(
        whole
            .samples
            .iter()
            .all(|s| s.node_id == NodeId(30) && s.count == 2)
    );
    assert_eq!(
        whole.samples[0].after,
        "Para 0 -- \"one\" and 'two'... then a theme of a day."
    );

    session
        .replace_text_with(Some(&[NodeId(30)]), "the", "a", &opts(true, window), false)
        .unwrap();
    assert_eq!(
        session.read_chapter(NodeId(30), 0, 1).unwrap().blocks[0].text,
        "Para 0 -- \"one\" and 'two'... then a theme of a day."
    );
}

#[test]
fn replace_text_dry_run_titles_unicode_boundaries_and_undo() {
    let mut session = common::make_session(sample_cleanup_work(), false).unwrap();
    assert_eq!(session.undo_depth(), 0);
    assert!(matches!(session.undo(), Err(SessionError::NothingToUndo)));

    // Dry-run replace across container with include_titles=true reports matches without mutating.
    let dry = session
        .replace_text(Some(&[NodeId(10)]), "Chapter", "Lesson", true, true, true)
        .expect("dry-run replace");
    assert!(dry.dry_run);
    assert_eq!(dry.replacements, 2);
    assert!(!dry.samples.is_empty());
    assert!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .title
            .starts_with("Chapter"),
        "dry_run replace must not mutate"
    );

    // Apply replace with include_titles=true, then verify undo reverts it cleanly.
    let real = session
        .replace_text(Some(&[NodeId(10)]), "Chapter", "Lesson", true, false, true)
        .expect("real replace");
    assert_eq!(real.replacements, 2);
    assert!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .title
            .starts_with("Lesson")
    );
    assert_eq!(session.undo_depth(), 1);

    // Case-insensitive replace over length-changing Unicode ('İ' -> "i\u{307}") never panics.
    let uni = session
        .replace_text(
            Some(&[NodeId(1)]),
            "İSTANBUL",
            "Byzantium",
            false,
            false,
            false,
        )
        .expect("unicode case-insensitive replace");
    assert_eq!(uni.replacements, 1);

    // Multi-block atomic delete_blocks rejects duplicates, and removes [2, 1] in one undo step.
    assert!(
        session.delete_blocks(NodeId(1), &[1, 1]).is_err(),
        "duplicate block indices must be rejected"
    );
    let deleted = session
        .delete_blocks(NodeId(1), &[2, 1])
        .expect("delete_blocks");
    assert_eq!(deleted, 2);
    assert_eq!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .blocks
            .len(),
        2
    );

    // Undo restores deleted blocks, and redo re-applies cleanly!
    session.undo().expect("undo delete_blocks");
    assert_eq!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .blocks
            .len(),
        4
    );
    assert_eq!(session.redo_depth(), 1);
    session.redo().expect("redo delete_blocks");
    assert_eq!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .blocks
            .len(),
        2
    );
    assert!(matches!(session.redo(), Err(SessionError::NothingToRedo)));

    session.undo().expect("undo delete_blocks again");
    session.undo().expect("undo unicode replace");
    session.undo().expect("undo title replace");
    assert!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .find_node(NodeId(1))
            .unwrap()
            .title
            .starts_with("Chapter")
    );
    assert_eq!(session.undo_depth(), 0);
}

#[test]
fn boilerplate_detection_preserves_editorial_matter_and_plates() {
    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Edition".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Copyright".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Copyright © 2026 All rights reserved.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::FrontMatter,
                title: "Preface".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "The author explains the origin of this chronicle in careful detail. "
                        .repeat(15),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::FrontMatter,
                title: "Frontispiece".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("plate1".into()),
                    alt: "Map of the realm".into(),
                    caption: None,
                }],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(4),
                kind: NodeKind::Chapter,
                title: "Chapter 1: Opening".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "It was a bright cold day in April. ".repeat(20),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(5),
                kind: NodeKind::BackMatter,
                title: "Glossary".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Folio — a sheet folded once to produce four pages. ".repeat(12),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(6),
                kind: NodeKind::BackMatter,
                title: "Project Gutenberg License".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "THE FULL PROJECT GUTENBERG LICENSE please read this before you distribute."
                        .into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::FrontMatter,
                title: "5854904957307894163_26672-cover".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("cover".into()),
                    alt: "Cover".into(),
                    caption: None,
                }],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(8),
                kind: NodeKind::BackMatter,
                title: "Image Wrapper: plate01".into(),
                blocks: vec![Block::Image {
                    asset_id: AssetId("plate01".into()),
                    alt: String::new(),
                    caption: None,
                }],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(9),
                kind: NodeKind::BackMatter,
                title: "Transcriber's Note".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Minor typographical errors were corrected by the transcriber.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let default_ids = work.default_book_node_ids();
    assert!(
        !default_ids.contains(&NodeId(1)),
        "copyright wrapper excluded by default"
    );
    assert!(
        default_ids.contains(&NodeId(2)),
        "Preface must be preserved"
    );
    assert!(
        default_ids.contains(&NodeId(3)),
        "Image-only Frontispiece plate must be preserved"
    );
    assert!(
        default_ids.contains(&NodeId(4)),
        "Chapter 1 must be preserved"
    );
    assert!(
        default_ids.contains(&NodeId(5)),
        "Glossary must be preserved"
    );
    assert!(
        !default_ids.contains(&NodeId(6)),
        "Gutenberg license excluded by default"
    );
    assert!(
        !default_ids.contains(&NodeId(7)),
        "cover wrapper (*-cover) must be excluded by default"
    );
    assert!(
        !default_ids.contains(&NodeId(8)),
        "auxiliary lightbox image wrapper must be excluded by default"
    );
    assert!(
        !default_ids.contains(&NodeId(9)),
        "Transcriber's Note must be excluded by default"
    );

    let candidates = detect_boilerplate(&work);
    let flagged_ids: Vec<NodeId> = candidates.iter().map(|c| c.node_id).collect();
    assert!(flagged_ids.contains(&NodeId(1)));
    assert!(flagged_ids.contains(&NodeId(6)));
    assert!(flagged_ids.contains(&NodeId(7)));
    assert!(flagged_ids.contains(&NodeId(8)));
    assert!(flagged_ids.contains(&NodeId(9)));
    assert!(
        !flagged_ids.contains(&NodeId(3)),
        "real Frontispiece plate must not be flagged as boilerplate"
    );
    assert!(
        !flagged_ids.contains(&NodeId(4)),
        "story chapter must not be flagged"
    );
    assert!(
        !flagged_ids.contains(&NodeId(5)),
        "Glossary must not be flagged"
    );

    // Smart typography handles closing quote after trailing space ("2. " -> “2. ”).
    assert_eq!(quire_core::edit::smarten_text("\"2. \""), "“2. ”");
}

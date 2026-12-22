use crate::common;

use quire_core::command::CoreOutput;
use quire_core::edit::{
    ReplaceOptions, ReplaceReport, SampleWindow, SmartRule, SmartTypographyOptions,
    detect_boilerplate,
};
use quire_core::error::{ErrorCode, ErrorReason, SessionError};
use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
};
use quire_core::session::QuireSession;
use serde_json::json;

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
                    ..Default::default()
                },
                ..Default::default()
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
        caption_placements: false,
        own_only: false,
        case_sensitive: true,
        include_titles: false,
        whole_word,
        regex: false,
        samples,
        skip: None,
        only: None,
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
        ..Default::default()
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

/// A pattern is one more option of the same command: reviewed first, applied as one undo step,
/// and refused with a typed reason that leaves the book and its history alone.
#[test]
fn a_pattern_replace_is_reviewed_applied_and_undone_like_a_literal_one() {
    let mut session = common::make_session(sample_cleanup_work(), false).unwrap();
    let replace = |session: &mut QuireSession,
                   find: &str,
                   replace: &str,
                   dry_run: bool|
     -> Result<ReplaceReport, SessionError> {
        let command = json!({ "edit_text": { "replace": {
            "scope_node_ids": [10], "find": find, "replace": replace, "dry_run": dry_run,
            "options": { "case_sensitive": true, "include_titles": true, "regex": true },
        } } });
        match session.execute(serde_json::from_value(command).unwrap())? {
            CoreOutput::TextReplaced(report) => Ok(report),
            _ => panic!("edit_text replace returns its report"),
        }
    };
    let titles = |session: &QuireSession| -> Vec<String> {
        let work = session.project().unwrap().work().unwrap();
        let nodes = work.reading_order_nodes();
        nodes.iter().map(|n| n.title.clone()).collect()
    };
    let before = titles(&session);
    let (find, swap) = (r#"^Chapter (\d+) -- "(\w+)"$"#, "$2 ($1)");

    let dry = replace(&mut session, find, swap, true).unwrap();
    assert_eq!((dry.replacements, dry.dry_run), (2, true));
    let shown: Vec<_> = dry.samples.iter().map(|s| s.after.clone()).collect();
    assert_eq!(shown, ["Measurements (1)", "Untouched (2)"]);
    assert_eq!(
        (titles(&session), session.undo_depth()),
        (before.clone(), 0)
    );

    let version = session.state_version();
    let done = replace(&mut session, find, swap, false).unwrap();
    assert_eq!(done.replacements, 2);
    assert_eq!(done.state_version, version + 1);
    let after = titles(&session);
    assert_eq!(after, ["Measurements (1)", "Untouched (2)"]);
    session.undo().unwrap();
    assert_eq!((titles(&session), session.undo_depth()), (before, 0));
    session.redo().unwrap();
    assert_eq!(titles(&session), after);

    // Equal texts are no edit only when both are literal.
    let version = session.state_version();
    assert_eq!(
        replace(&mut session, "c.f", "c.f", false)
            .unwrap()
            .replacements,
        1
    );
    assert_eq!(session.state_version(), version + 1);

    let (version, depth) = (session.state_version(), session.undo_depth());
    for (find, reason, limit) in [
        ("Chapter (", ErrorReason::InvalidPattern, None),
        (
            r"(?:\w{100}){100}",
            ErrorReason::PatternTooComplex,
            Some(quire_core::policy::MAX_REGEX_COMPILED_BYTES as u64),
        ),
    ] {
        for dry_run in [true, false] {
            let wire = replace(&mut session, find, "", dry_run)
                .unwrap_err()
                .to_structured();
            assert_eq!(wire.code, ErrorCode::InvalidInput, "{find}");
            assert_eq!((wire.reason, wire.limit), (Some(reason), limit), "{find}");
            assert!(!wire.message.contains('\n'), "{}", wire.message);
            assert_eq!(wire.causes.is_empty(), limit.is_some(), "{wire:?}");
        }
    }
    assert_eq!(
        (session.state_version(), session.undo_depth()),
        (version, depth)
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

    // The undo label names one block or many by the count actually deleted.
    session
        .delete_blocks(NodeId(1), &[1])
        .expect("delete one block");
    assert_eq!(
        session.undo().expect("undo single delete").reverted_action,
        "delete_block"
    );
    assert_eq!(
        session
            .undo()
            .expect("undo delete_blocks again")
            .reverted_action,
        "delete_blocks"
    );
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

#[test]
fn short_intentional_front_matter_preserved_and_plain_newlines_rejected() {
    use quire_core::edit::{TextFormat, edit_block_text, edit_block_text_with};

    let mut work = Work {
        metadata: WorkMetadata {
            title: "Short Front Matter".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Dedication".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "For Alice, who read every draft.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::FrontMatter,
                title: "Epigraph".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Patience makes the spine lie flat.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::FrontMatter,
                title: "About This Book".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "A short note on this edition.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(4),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "First line of prose.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let default_ids = work.default_book_node_ids();
    assert_eq!(
        default_ids,
        vec![NodeId(1), NodeId(2), NodeId(3), NodeId(4)],
        "short Dedication, Epigraph, and About This Book must not be auto-excluded"
    );
    assert!(
        detect_boilerplate(&work).is_empty(),
        "intentional short front matter must not be flagged as boilerplate"
    );

    // Raw newlines in Plain mode are rejected with guidance to Markup `<br/>`.
    let lf_err = edit_block_text(&mut work, NodeId(4), 0, "Line one\nLine two".into())
        .expect_err("LF must be refused in plain text edits");
    assert!(lf_err.contains("<br/>"), "unexpected error: {lf_err}");
    let cr_err = edit_block_text(&mut work, NodeId(4), 0, "Line one\rLine two".into())
        .expect_err("CR must be refused in plain text edits");
    assert!(cr_err.contains("<br/>"), "unexpected error: {cr_err}");

    // Explicit `<br/>` in Markup mode succeeds and preserves `Inline::LineBreak`.
    let res = edit_block_text_with(
        &mut work,
        NodeId(4),
        0,
        Some("Line one<br/>Line two".into()),
        TextFormat::Markup,
        None,
    )
    .expect("markup <br/> succeeds");
    assert!(res.changed);
    assert!(matches!(
        &work.tree[3].blocks[0],
        Block::Paragraph { content, .. } if content.contains(&Inline::LineBreak)
    ));
}

#[test]
fn caption_override_parity_in_replace_smart_typography_and_masked_edit_warning() {
    let fig_a = AssetId("fig-a.png".into());
    let fig_hidden = AssetId("fig-hidden.png".into());
    let fig_paired = AssetId("fig-paired.png".into());
    let mut assets = AssetStore::default();
    assets.insert("fig-a.png", "image/png", vec![1, 2, 3]);
    assets.insert("fig-hidden.png", "image/png", vec![4, 5, 6]);
    assets.insert("fig-paired.png", "image/png", vec![7, 8, 9]);

    let work = Work {
        metadata: WorkMetadata {
            title: "Caption Test".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: fig_a.clone(),
                        alt: "Alt".into(),
                        caption: Some("Original \"colour\" caption".into()),
                    },
                    Block::Image {
                        asset_id: fig_hidden.clone(),
                        alt: String::new(),
                        caption: Some("Hidden \"colour\" caption".into()),
                    },
                    Block::Image {
                        asset_id: fig_paired.clone(),
                        alt: String::new(),
                        caption: None,
                    },
                    Block::paragraph(vec![Inline::Text(
                        "Fig. 1. Original paired caption.".into(),
                    )]),
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![
                    // Repeated image reference must not be double-edited in `caption_override`.
                    Block::Image {
                        asset_id: fig_a.clone(),
                        alt: "Alt".into(),
                        caption: Some("Original \"colour\" caption".into()),
                    },
                ],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };

    let mut session = common::make_session(work, false).unwrap();

    session
        .configure_image(
            fig_a.clone(),
            quire_core::model::ImageSpecPatch {
                caption_override: Some(Some("Override \"colour\" -- plate...".into())),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .configure_image(
            fig_hidden.clone(),
            quire_core::model::ImageSpecPatch {
                caption_override: Some(Some(String::new())),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .configure_image(
            fig_paired.clone(),
            quire_core::model::ImageSpecPatch {
                caption_override: Some(Some("Custom override caption".into())),
                ..Default::default()
            },
        )
        .unwrap();

    // 1. replace_text edits active caption_override once (skipping masked source caption, blank
    //    override, and duplicate asset occurrence), supports dry-run and undo, and rejects
    //    oversized override replacements atomically.
    let dry = session
        .replace_text(None, "colour", "color", true, true, false)
        .unwrap();
    assert_eq!(dry.replacements, 1, "only active override once: {dry:?}");
    assert_eq!(dry.samples.len(), 1);
    assert!(dry.samples[0].after.contains("Override \"color\""));
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override \"colour\" -- plate...")
    );

    // Dry-run AND apply both reject oversized caption_override replacements and name the image.
    let too_long = "x".repeat(520);
    let dry_err = session
        .replace_text(None, "colour", &too_long, true, true, false)
        .expect_err("dry-run must also reject oversized caption_override replacement");
    assert!(
        dry_err.to_string().contains("fig-a.png"),
        "error should name asset: {dry_err}"
    );
    let apply_err = session
        .replace_text(None, "colour", &too_long, true, false, false)
        .expect_err("oversized caption_override replacement must be rejected atomically");
    assert!(
        apply_err.to_string().contains("fig-a.png"),
        "error should name asset: {apply_err}"
    );
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override \"colour\" -- plate...")
    );

    // Masked paired "Fig. 1." paragraph is skipped symmetrically by replace_text and smarten.
    let masked_paired_rep = session
        .replace_text(
            None,
            "Original paired",
            "SHOULD NOT MATCH",
            true,
            false,
            false,
        )
        .unwrap();
    assert_eq!(
        masked_paired_rep.replacements, 0,
        "masked paired Fig. N paragraph must be skipped symmetrically with masked Block::Image.caption"
    );

    let real = session
        .replace_text(None, "colour", "color", true, false, false)
        .unwrap();
    assert_eq!(real.replacements, 1);
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override \"color\" -- plate...")
    );
    session.undo().unwrap();
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override \"colour\" -- plate...")
    );

    // 2. apply_smart_typography curls quotes, dashes, and ellipsis inside active caption_override
    //    once, stays idempotent, and supports undo.
    let smart_dry = session.apply_smart_typography(None, true).unwrap();
    assert_eq!(smart_dry.blocks_modified, 1);
    assert!(smart_dry.substitutions >= 4);

    let smart_real = session.apply_smart_typography(None, false).unwrap();
    assert_eq!(smart_real.blocks_modified, 1);
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override “colour” — plate…")
    );
    let smart_again = session.apply_smart_typography(None, true).unwrap();
    assert_eq!(smart_again.substitutions, 0, "must be idempotent");
    session.undo().unwrap();
    assert_eq!(
        session.project().unwrap().image_overrides[&fig_a]
            .caption_override
            .as_deref(),
        Some("Override \"colour\" -- plate...")
    );

    // 3. edit_block emits an explicit warning when editing a Block::Image source caption OR a
    //    paired "Fig. N" paragraph masked by an active caption_override, stays silent on no-ops
    //    and un-pairing edits, and warns when an edit turns a paragraph into a masked Fig. N.
    let img_noop = session
        .edit_block(NodeId(1), 0, "Original \"colour\" caption".into())
        .unwrap();
    assert!(!img_noop.changed);
    assert!(
        img_noop.warnings.is_empty(),
        "no-op image caption edit must not emit masked warning: {:?}",
        img_noop.warnings
    );

    let img_edit = session
        .edit_block(NodeId(1), 0, "Updated source caption".into())
        .unwrap();
    assert!(img_edit.changed);
    assert!(
        img_edit
            .warnings
            .iter()
            .any(|w| w.message.contains("caption_override") && w.message.contains("fig-a.png")),
        "expected masking warning for Block::Image edit, got {:?}",
        img_edit.warnings
    );

    let unpair_edit = session
        .edit_block(
            NodeId(1),
            3,
            "Ordinary prose no longer paired as a caption.".into(),
        )
        .unwrap();
    assert!(unpair_edit.changed);
    assert!(
        unpair_edit.warnings.is_empty(),
        "un-pairing edit must not emit false masking warning: {:?}",
        unpair_edit.warnings
    );

    let repair_edit = session
        .edit_block(NodeId(1), 3, "Fig. 1. Re-paired masked caption.".into())
        .unwrap();
    assert!(repair_edit.changed);
    assert!(
        repair_edit
            .warnings
            .iter()
            .any(|w| w.message.contains("caption_override") && w.message.contains("fig-paired.png")),
        "editing a paragraph into a masked Fig. N caption must warn, got {:?}",
        repair_edit.warnings
    );

    // 4. is_short_figure_caption accepts classical plate/supplementary labels while
    //    rejecting prose like "Figure 8 knots are tied by sailors.", and hiding an image skips
    //    its own caption and paired caption symmetrically in replace_text, smarten, and edit_block.
    for caption in [
        "PLATE IV.\u{2014}The Scriptorium.",
        "Plate A",
        "Plate C",
        "Plate IIa",
        "Figure A-1",
        "Figure S1",
        "Figure S1: Supplementary map",
        "Figure 3 (above)",
        "Figure 3 (above): Apparatus",
        "Figure 3 (a) The cross section",
        "Figure 3(a): The valve open",
        "Figure 3(a)",
        "Fig. 1. The Castle",
        "Illus. Frontispiece",
        "Figure 2 Portrait of the Author",
        "Figure 1.2 A typical arrangement of the hull.",
        "Fig 1 The castle at sunset.",
        "Plate IV Frontispiece",
        "Plate IV The Scriptorium.",
        "Figure 3 Cross Section",
        "Figure 3: Professor Jones drew from memory.",
        "Figure 3. I have already described it.",
        "Figure\u{00A0}1. Non-breaking space caption",
        "Plate\u{202F}IV. Narrow no-break space",
        "Figs. 1-2. Two standing presses",
        "Figs. 1 and 2. Standing and lying presses",
        "Plates I & II",
        "Illustrations 3–4: Sewing frames",
        "Abb. 1. Die Buchdruckerpresse",
        "Illus. Frontispiece",
        "Pl. 3. Gothic bindings",
        "Taf. II",
        "Abbildung Nr. 2: Fadenheftung",
        "Abbildung Nr 2: Fadenheftung",
        "Abbildung 2 Die Presse",
        "Figure No 4. The press",
        "Ill. 12. The standing press",
        "Lám. 5. Encuadernación",
        "Planche III. Reliure ancienne",
        "Fig. n° 4. Presse à percussion",
        "Lámina 5. Encuadernación",
        "Ilustración 6: El taller",
        "Figura 7 — Prensa de madeira",
        "Prancha II",
        "Figure 3（above）: Apparatus",
        "Figure 3（a）：The valve open",
        "Plate One. Frontispiece",
        "Figure Twenty-Two: Binding Diagram",
        "図1. 活版印刷機",
        "図（2）製本の工程",
        "図一：扉絵",
        "挿絵 3. 装丁",
        // Italian article `Il` passes under neutral/Italian figure labels.
        "Fig. 2 Il Duomo",
        "Figura 7 Il Duomo di Firenze",
        "Tav. 4 Il torchio",
        "Illustrazione 3 Il frontespizio",
        // Chapter:figure colons on full labels and name-initial captions without cross-language false positives.
        "Fig. 3:2 The press",
        "Plate 12:4 Sewing frame",
        "Plate 12 Ella Fitzgerald at the Apollo",
        "Fig. 4 Et in Arcadia Ego",
        "Plate 4 Mas d'Azil cave",
    ] {
        assert!(
            quire_core::model::is_short_figure_caption(caption),
            "expected caption match for {caption:?}"
        );
    }
    for prose in [
        "Plate armour was already obsolete by the seventeenth century.",
        "Figure 8 knots are tied by sailors.",
        "Figure 1 shows the results clearly.",
        "Fig. 3 shows the apparatus clearly.",
        "Figure 7, however, shows the results.",
        "Figure 3 (above) shows the apparatus used in the trial.",
        "Figure 3 (above), however, shows the results.",
        "Figure 3(above) shows the apparatus used in the trial.",
        "Figure 3(see note) shows the results.",
        "Figure 3（above） shows the apparatus used in the trial.",
        "Figures 1 and 2 show the process clearly.",
        "Figure 1–2 shows the two stages.",
        "Figure one out quickly before dusk.",
        "Plate one side with gold leaf.",
        "Abb. 1 zeigt die Presse deutlich.",
        "Ill. Central Railroad",
        "Figure ii\u{212A} shows the Kelvin sign.",
        "Est. Frontispiece",
        "Pl. Gothic Bindings",
        // Abbreviations that double as ordinary words need a numeral right after them.
        "Ill.",
        "Est.",
        "Il.",
        "Pl.",
        "Taf.",
        "Il... ne savait pas quoi dire.",
        "Ill... she whispered, and fell silent.",
        "Est... no, nada.",
        // Bible verses, founding years, postal codes, and street addresses are not figure numbers.
        "Est. 4:14 For if you remain silent\u{2026}",
        "Lam. 3:22 The steadfast love of the Lord never ceases.",
        "Pl. 3:16 For God so loved the world.",
        "Est. 1920",
        "Ill. 60601",
        "Pl. 12, Paris",
        // Prose after the number, in the label's own language, and `No` as a plain word.
        "Abbildung 2 Wir sehen hier die Presse.",
        "Figura 3 Se muestra la prensa.",
        "Planche 4 Nous voyons la presse.",
        "Planche 4 Il montre la presse.",
        "Pl. 4 Il montre la presse.",
        "Figure No One Knows",
        "Figura 1 muestra los resultados.",
        "図1は印刷機を示す。",
        "Plate did not crack under heat.",
        "Plate a dish for the guest.",
        "Figure 2 I have already described in the last chapter.",
        "Plate 3 I engraved myself.",
        "Figure 2 He examined under a lens.",
        // Ellipsis after a label word is dialogue prose, never a caption delimiter.
        "Fig... he muttered, reaching for the fruit.",
        "Fig. ... he muttered, reaching for the fruit.",
        "Fig. . . he muttered, reaching for the fruit.",
        "Fig. \u{2026} he muttered, reaching for the fruit.",
        "Figure ... he muttered.",
    ] {
        assert!(
            !quire_core::model::is_short_figure_caption(prose),
            "expected prose rejection for {prose:?}"
        );
    }

    // Hide fig-paired (clearing its caption_override first): hiding an image leaves a
    // heuristically paired paragraph untouched (editable via replace_text, Smart Typography, and
    // edit_block without a hidden-image warning), while hiding an image's OWN caption or
    // caption_override skips it in replace_text and Smart Typography and warns on direct edit_block.
    session
        .configure_image(
            fig_paired.clone(),
            quire_core::model::ImageSpecPatch {
                placement: Some(quire_core::model::ImagePlacement::Hidden),
                caption_override: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let paired_after_hide_rep = session
        .replace_text(None, "Re-paired", "Still prose", true, false, false)
        .unwrap();
    assert_eq!(
        paired_after_hide_rep.replacements, 1,
        "hiding an image must leave a heuristically paired prose paragraph editable by replace_text"
    );
    let paired_after_hide_edit = session
        .edit_block(NodeId(1), 3, "Fig. 3. Still prose".into())
        .unwrap();
    assert!(
        paired_after_hide_edit.warnings.is_empty(),
        "editing a paragraph after a hidden image must not emit a hidden-image warning: {:?}",
        paired_after_hide_edit.warnings
    );
    let paired_after_hide_smarten = session
        .edit_block(NodeId(1), 3, "Fig. 3. \"Quoted\" prose".into())
        .unwrap();
    assert!(paired_after_hide_smarten.warnings.is_empty());
    let paired_smart_dry = session.apply_smart_typography(None, true).unwrap();
    assert!(
        paired_smart_dry.substitutions >= 1,
        "Smart Typography must still process prose after a hidden image"
    );

    // Hide fig_a (which has its own Block::Image caption AND an active caption_override):
    // replace_text and Smart Typography must skip both, while direct edit_block still warns.
    session
        .configure_image(
            fig_a.clone(),
            quire_core::model::ImageSpecPatch {
                placement: Some(quire_core::model::ImagePlacement::Hidden),
                caption_override: Some(Some("Hidden \"override\" token".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let hidden_ov_rep = session
        .replace_text(None, "override", "CHANGED", true, false, false)
        .unwrap();
    assert_eq!(
        hidden_ov_rep.replacements, 0,
        "replace_text must skip caption_override on a hidden image"
    );
    session
        .configure_image(
            fig_a.clone(),
            quire_core::model::ImageSpecPatch {
                caption_override: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let hidden_own_edit = session
        .edit_block(NodeId(1), 0, "Hidden \"own\" source token".into())
        .unwrap();
    assert!(
        hidden_own_edit
            .warnings
            .iter()
            .any(|w| w.message.contains("hidden image") && w.message.contains("fig-a.png")),
        "editing a hidden image's own Block::Image caption must warn: {:?}",
        hidden_own_edit.warnings
    );
    let hidden_own_rep = session
        .replace_text(None, "source token", "CHANGED", true, false, false)
        .unwrap();
    assert_eq!(
        hidden_own_rep.replacements, 0,
        "replace_text must skip a hidden image's own Block::Image caption"
    );
    let hidden_own_smart = session.apply_smart_typography(None, false).unwrap();
    assert!(
        !hidden_own_smart
            .samples
            .iter()
            .any(|s| s.before.contains("Hidden \"own\"") || s.after.contains("source token")),
        "Smart Typography must skip a hidden image's own caption: {:?}",
        hidden_own_smart.samples
    );

    // Unhide fig_a and verify replace_text length-checks source Block::Image captions
    // atomically on BOTH dry-run (`dry_run: true`) and apply (`dry_run: false`) without mutating
    // earlier paragraphs, and names the image asset ID in the error.
    session
        .configure_image(
            fig_a.clone(),
            quire_core::model::ImageSpecPatch {
                placement: Some(quire_core::model::ImagePlacement::Inline),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .edit_block(NodeId(1), 0, "expandme caption".into())
        .unwrap();
    session
        .edit_block(NodeId(1), 3, "expandme paragraph".into())
        .unwrap();
    let long_replacement = "x".repeat(quire_core::model::MAX_IMAGE_CAPTION_CHARS + 10);
    let dry_err = session
        .replace_text(None, "expandme", &long_replacement, true, true, false)
        .expect_err("dry-run replace_text must reject source image caption exceeding max length");
    assert!(
        dry_err.to_string().contains("exceeds maximum length")
            && dry_err.to_string().contains("fig-a.png"),
        "unexpected dry-run length error: {dry_err}"
    );
    let apply_err = session
        .replace_text(None, "expandme", &long_replacement, true, false, false)
        .expect_err("apply replace_text must reject source image caption exceeding max length");
    assert!(
        apply_err.to_string().contains("exceeds maximum length")
            && apply_err.to_string().contains("fig-a.png"),
        "unexpected apply length error: {apply_err}"
    );
    let view_after_reject = session.read_chapter(NodeId(1), 0, 10).unwrap();
    assert_eq!(
        view_after_reject.blocks[3].text, "expandme paragraph",
        "rejected replace_text must leave earlier/later paragraphs untouched"
    );

    // Already-imported captions longer than 500 characters must still allow
    // non-lengthening replacements (including Find-bar dry-runs with empty replacement and
    // shortening edits), while rejecting any replacement that lengthens them further.
    let mut long_assets = AssetStore::default();
    let long_fig = long_assets.insert("long-cap.png", "image/png", common::make_png(120, 80));
    let long_imported_caption = format!(
        "{} colour.",
        "w".repeat(quire_core::model::MAX_IMAGE_CAPTION_CHARS + 40)
    );
    let long_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Long Captions".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Prose colour mention.".into())]),
                Block::Image {
                    asset_id: long_fig,
                    alt: String::new(),
                    caption: Some(long_imported_caption),
                },
            ],
            children: Vec::new(),
        }],
        assets: long_assets,
        ..Default::default()
    };
    let mut long_session = common::make_session(long_work, false).unwrap();
    let find_dry = long_session
        .replace_text(None, "colour", "", true, true, false)
        .expect(
            "Find-bar dry-run with empty replacement must succeed on over-500 imported caption",
        );
    assert_eq!(find_dry.replacements, 2);
    let shorten_dry = long_session
        .replace_text(None, "colour", "color", true, true, false)
        .expect("shortening dry-run must succeed on over-500 imported caption");
    assert_eq!(shorten_dry.replacements, 2);
    let shorten_apply = long_session
        .replace_text(None, "colour", "color", true, false, false)
        .expect("shortening apply must succeed on over-500 imported caption");
    assert_eq!(shorten_apply.replacements, 2);
    let equal_len = long_session
        .replace_text(None, "color", "shade", true, false, false)
        .expect("equal-length apply must succeed on over-500 imported caption");
    assert_eq!(equal_len.replacements, 2);
    let lengthen_dry_err = long_session
        .replace_text(None, "shade", "deepest shade", true, true, false)
        .expect_err("lengthening dry-run on over-500 imported caption must be rejected");
    assert!(
        lengthen_dry_err.to_string().contains("long-cap.png")
            && lengthen_dry_err
                .to_string()
                .contains("exceeds maximum length"),
        "unexpected lengthening dry-run error: {lengthen_dry_err}"
    );
    let lengthen_apply_err = long_session
        .replace_text(None, "shade", "deepest shade", true, false, false)
        .expect_err("lengthening apply on over-500 imported caption must be rejected");
    assert!(lengthen_apply_err.to_string().contains("long-cap.png"));
    assert_eq!(
        long_session.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
        "Prose shade mention.",
        "rejected lengthening replace_text must leave prose paragraph intact"
    );
}

#[test]
fn outline_invariants_and_markdown_export_roundtrip() {
    use quire_core::export::markdown::export_markdown;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::importer::{Importer, MarkdownImporter, StructurePolicy};
    use quire_core::model::Project;
    use quire_core::testkit::run_seeded;

    #[derive(Clone, Debug)]
    enum SynItem {
        Heading {
            level: u8,
            title: String,
            pandoc_attr: Option<String>,
        },
        Para(String),
    }

    fn render_md(items: &[SynItem]) -> String {
        let mut out = String::new();
        for item in items {
            match item {
                SynItem::Heading {
                    level,
                    title,
                    pandoc_attr,
                } => {
                    for _ in 0..*level {
                        out.push('#');
                    }
                    if !title.is_empty() {
                        out.push(' ');
                        out.push_str(title);
                    }
                    if let Some(attr) = pandoc_attr {
                        out.push(' ');
                        out.push_str(attr);
                    }
                    out.push_str("\n\n");
                }
                SynItem::Para(text) => {
                    out.push_str(text);
                    out.push_str("\n\n");
                }
            }
        }
        out
    }

    fn collect_prose_tokens(nodes: &[LiteraryNode], out: &mut Vec<String>) {
        for n in nodes {
            for b in &n.blocks {
                if let Block::Paragraph { .. } = b {
                    out.push(b.plain_text());
                }
            }
            collect_prose_tokens(&n.children, out);
        }
    }

    fn assert_tree_invariants(work: &Work, expected_prose: &[String]) {
        work.validate().expect("imported work must pass validation");

        // 1. Zero prose loss: every paragraph token appears in exact source order.
        let mut actual_prose = Vec::new();
        collect_prose_tokens(&work.tree, &mut actual_prose);
        assert_eq!(
            actual_prose, expected_prose,
            "prose must be conserved verbatim in order: tree={:#?}",
            work.tree
        );

        // 2. Zero phantom leaf nodes (both empty-titled and empty-bodied), zero raw Pandoc attrs.
        fn walk(nodes: &[LiteraryNode], resolved: &std::collections::HashMap<NodeId, String>) {
            for n in nodes {
                if n.children.is_empty() {
                    assert!(
                        !(n.title.trim().is_empty() && n.blocks.is_empty()),
                        "phantom empty-title empty-body leaf: {n:?}"
                    );
                }
                assert!(
                    !n.title.contains("{#") && !n.title.contains("{."),
                    "raw Pandoc attribute leaked into node title: {:?}",
                    n.title
                );
                assert!(
                    !resolved[&n.id].trim().is_empty(),
                    "every node must have a non-empty resolved display title: {n:?}"
                );
                for b in &n.blocks {
                    if let Block::Heading { .. } = b {
                        let txt = b.plain_text();
                        assert!(
                            !txt.trim().is_empty(),
                            "empty subheading leaked into chapter blocks: {n:?}"
                        );
                        assert!(
                            !txt.contains("{#") && !txt.contains("{."),
                            "raw Pandoc attribute leaked into subheading: {txt:?}"
                        );
                    }
                }
                walk(&n.children, resolved);
            }
        }
        let resolved = work.resolved_titles();
        walk(&work.tree, &resolved);

        // 3. StructureDecision counts match the emitted tree.
        let dec = work
            .structure_decision
            .as_ref()
            .expect("Markdown import must attach StructureDecision");
        let (mut parts, mut chapters, mut untitled_parts, mut untitled_chapters) = (0, 0, 0, 0);
        fn count_nodes(
            nodes: &[LiteraryNode],
            parts: &mut usize,
            chapters: &mut usize,
            up: &mut usize,
            uc: &mut usize,
        ) {
            for n in nodes {
                if n.children.is_empty() {
                    *chapters += 1;
                    *uc += usize::from(n.title.trim().is_empty());
                } else {
                    *parts += 1;
                    *up += usize::from(n.title.trim().is_empty());
                    count_nodes(&n.children, parts, chapters, up, uc);
                }
            }
        }
        count_nodes(
            &work.tree,
            &mut parts,
            &mut chapters,
            &mut untitled_parts,
            &mut untitled_chapters,
        );
        assert_eq!(dec.part_count, parts, "part_count mismatch");
        assert_eq!(dec.chapter_count, chapters, "chapter_count mismatch");
        assert_eq!(
            dec.untitled_parts, untitled_parts,
            "untitled_parts mismatch"
        );
        assert_eq!(
            dec.untitled_chapters, untitled_chapters,
            "untitled_chapters mismatch"
        );
    }

    fn tree_shape(nodes: &[LiteraryNode]) -> Vec<(NodeKind, String, Vec<String>, Vec<usize>)> {
        let mut out = Vec::new();
        fn walk(
            nodes: &[LiteraryNode],
            depth: usize,
            out: &mut Vec<(NodeKind, String, Vec<String>, Vec<usize>)>,
        ) {
            for n in nodes {
                let paras: Vec<String> = n
                    .blocks
                    .iter()
                    .filter_map(|b| match b {
                        Block::Paragraph { .. } => Some(b.plain_text()),
                        _ => None,
                    })
                    .collect();
                out.push((
                    n.kind,
                    n.title.clone(),
                    paras,
                    vec![depth, n.children.len()],
                ));
                walk(&n.children, depth + 1, out);
            }
        }
        walk(nodes, 0, &mut out);
        out
    }

    // 1. Exhaustive small outlines over levels 1..=2, titled/empty, and body presence.
    let small_cases: &[&[SynItem]] = &[
        // Empty subheadings below titled chapters stay dropped and counted, never phantom leaves.
        &[
            SynItem::Heading {
                level: 1,
                title: "Chapter One".into(),
                pandoc_attr: None,
            },
            SynItem::Heading {
                level: 2,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Para("Body alpha.".into()),
            SynItem::Heading {
                level: 1,
                title: "Chapter Two".into(),
                pandoc_attr: None,
            },
            SynItem::Heading {
                level: 2,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Para("Body beta.".into()),
        ],
        // Mixed titled front-matter + untitled chapters never collapse into the titled node.
        &[
            SynItem::Heading {
                level: 1,
                title: "Prologue".into(),
                pandoc_attr: None,
            },
            SynItem::Para("Opening prose.".into()),
            SynItem::Heading {
                level: 1,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Para("First untitled prose.".into()),
            SynItem::Heading {
                level: 1,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Para("Second untitled prose.".into()),
            SynItem::Heading {
                level: 1,
                title: "Colophon".into(),
                pandoc_attr: Some("{#colophon .unnumbered}".into()),
            },
            SynItem::Para("Printed in small caps.".into()),
        ],
        // Untitled Parts with titled chapters count untitled_parts and round-trip cleanly.
        &[
            SynItem::Heading {
                level: 1,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Heading {
                level: 2,
                title: "Dawn".into(),
                pandoc_attr: Some("{#dawn data-part=\"One\"}".into()),
            },
            SynItem::Para("Morning light.".into()),
            SynItem::Heading {
                level: 1,
                title: String::new(),
                pandoc_attr: None,
            },
            SynItem::Heading {
                level: 2,
                title: "Dusk".into(),
                pandoc_attr: None,
            },
            SynItem::Para("Evening light.".into()),
        ],
    ];
    for case in small_cases {
        let md = render_md(case);
        let expected_prose: Vec<String> = case
            .iter()
            .filter_map(|it| match it {
                SynItem::Para(p) => Some(p.clone()),
                SynItem::Heading { .. } => None,
            })
            .collect();
        let work = MarkdownImporter
            .import_with_policy(md.as_bytes(), StructurePolicy::Auto)
            .expect("small outline import");
        assert_tree_invariants(&work, &expected_prose);

        let mut export_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown);
        export_args.include_excluded = true;
        let exported = export_markdown(&Project::from_work(work.clone()), &export_args)
            .expect("export small outline");
        let reimported = MarkdownImporter
            .import_with_policy(&exported.bytes, StructurePolicy::Auto)
            .expect("reimport small outline");
        assert_eq!(tree_shape(&work.tree), tree_shape(&reimported.tree));
    }

    // 2. Seeded randomized outline generator covering levels 1..=3, titled/empty headings,
    //    front/back-matter names, Pandoc attrs, all explicit policies, and Markdown round-trips.
    const TITLES: &[&str] = &[
        "", "", "Prologue", "Preface", "Colophon", "Epilogue", "Alpha", "Beta", "Gamma", "Delta",
    ];
    const ATTRS: &[Option<&str>] = &[
        None,
        None,
        None,
        Some("{#sec .unnumbered}"),
        Some("{.chapter data-note=\"part one\"}"),
    ];
    const POLICIES: &[StructurePolicy] = &[
        StructurePolicy::Auto,
        StructurePolicy::H1PartsH2Chapters,
        StructurePolicy::H1Chapters,
        StructurePolicy::H2Chapters,
        StructurePolicy::SingleChapter,
    ];

    run_seeded("outline_invariants_and_md_roundtrip", 120, |seed, rng| {
        let len = 3 + rng.range(12);
        let mut items = Vec::with_capacity(len + 1);
        let mut expected_prose = Vec::new();
        let mut para_seq = 0usize;
        for _ in 0..len {
            if rng.bool_pct(55) {
                let level = (1 + rng.range(3)) as u8;
                let title = (*rng.choose(TITLES)).to_string();
                let pandoc_attr = rng.choose(ATTRS).map(str::to_string);
                items.push(SynItem::Heading {
                    level,
                    title,
                    pandoc_attr,
                });
            } else {
                para_seq += 1;
                let text = format!("Token_{seed:x}_{para_seq}.");
                expected_prose.push(text.clone());
                items.push(SynItem::Para(text));
            }
        }
        // Guarantee at least one readable paragraph so the document is non-empty.
        if expected_prose.is_empty() {
            let text = format!("Tail_{seed:x}.");
            expected_prose.push(text.clone());
            items.push(SynItem::Para(text));
        }

        let md = render_md(&items);
        let policy = *rng.choose(POLICIES);
        let work = MarkdownImporter
            .import_with_policy(md.as_bytes(), policy)
            .expect("generated markdown must import cleanly");
        assert_tree_invariants(&work, &expected_prose);
        let dec = work.structure_decision.as_ref().unwrap();
        assert_eq!(dec.policy, policy);

        // Chapter-level heading conservation law: when splitting at level L without consuming a
        // leading H1 title, every non-empty-section chapter heading yields a chapter boundary.
        if policy == StructurePolicy::H1Chapters && dec.chapter_level == Some(1) {
            let h1_count = items
                .iter()
                .filter(|it| matches!(it, SynItem::Heading { level: 1, .. }))
                .count();
            let preamble_extra =
                usize::from(dec.preamble != quire_core::importer::PreambleDecision::None);
            assert_eq!(
                dec.chapter_count + dec.dropped_empty_sections,
                h1_count + preamble_extra,
                "H1 chapter heading conservation violated: items={items:?}, dec={dec:?}"
            );
        }
        if policy == StructurePolicy::SingleChapter {
            assert_eq!(work.tree.len(), 1);
            assert!(work.tree[0].children.is_empty());
        }

        // Lossless Markdown export -> re-import preserves tree shape and prose.
        let mut export_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown);
        export_args.include_excluded = true;
        let exported = export_markdown(&Project::from_work(work.clone()), &export_args)
            .expect("export generated work to markdown");
        let reimported = MarkdownImporter
            .import_with_policy(&exported.bytes, StructurePolicy::Auto)
            .expect("reimport exported markdown");
        assert_eq!(
            tree_shape(&work.tree),
            tree_shape(&reimported.tree),
            "markdown export round-trip altered tree shape for seed 0x{seed:x}"
        );
    });
}

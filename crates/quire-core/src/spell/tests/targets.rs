use super::*;
use crate::edit::{ChangeOccurrence, ReplaceOptions};
use crate::spell::review::SegmentScanOptions;

fn occurrences(
    session: &QuireSession,
    key: &str,
    offset: usize,
    limit: usize,
) -> crate::spell::WordOccurrencesReport {
    session
        .list_word_occurrences(
            None,
            key,
            WordReviewReason::SourceMarker,
            SegmentScanOptions {
                include_artifacts: true,
                include_source_markers: true,
                include_unknown_words: true,
            },
            offset,
            limit,
        )
        .unwrap()
}

#[test]
fn review_addresses_keep_the_editors_ordinals_across_unreviewed_matches() {
    for prefix in 0..=3 {
        let unrelated = "pgdp-based ".repeat(prefix);
        let mut session = session_with_work(sample_work(vec![
            ("Contents", vec![para("pgdp and PGDP")]),
            (
                "An edition",
                vec![Block::BlockQuote(vec![
                    Block::Preformatted {
                        content: vec![Inline::Text("pgdp".into())],
                        language: None,
                    },
                    Block::Paragraph {
                        content: vec![
                            Inline::Text(format!("🪶 {unrelated}pg")),
                            Inline::Emphasis(vec![Inline::Text("dp".into())]),
                            Inline::Footnote(vec![Inline::Text("pgdp’s PGDP".into())]),
                            Inline::Text(" pgdp.".into()),
                        ],
                        align: None,
                    },
                ])],
            ),
        ]));
        session
            .execute(CoreCommand::SetNodesExcluded(
                crate::command::SetNodesExcludedArgs {
                    node_ids: vec![NodeId(1)],
                    excluded: true,
                    expected_state_version: None,
                },
            ))
            .unwrap();
        let page = occurrences(&session, "pgdp", 0, 3);
        assert_eq!(page.total, 3);
        assert!(!page.whole_word_replaceable);
        let ordinals: Vec<_> = page.items.iter().map(|item| item.change_ordinal).collect();
        assert_eq!(
            ordinals,
            [Some(prefix + 1), Some(prefix + 3), Some(prefix + 4)]
        );
        for i in 0..page.total {
            assert_eq!(occurrences(&session, "pgdp", i, 1).items, page.items[i..=i]);
        }

        // A single replacement must change the note, even when other matches precede it.
        let before = session.project().unwrap().work().unwrap().tree.clone();
        let options = ReplaceOptions {
            case_sensitive: false,
            include_titles: true,
            whole_word: true,
            regex: false,
            samples: Default::default(),
            caption_placements: false,
            own_only: false,
            only: Some(vec![ChangeOccurrence {
                node_id: page.items[1].node_id,
                block_index: page.items[1].block_index,
                ordinal: page.items[1].change_ordinal.unwrap(),
            }]),
            skip: None,
        };
        for (opts, count, expected) in [
            (
                options.clone(),
                1,
                format!("pgdp\n🪶 {unrelated}pgdp [pgdp’s proof] pgdp."),
            ),
            (
                ReplaceOptions {
                    only: None,
                    skip: Some(page.replacement_skip.clone()),
                    ..options
                },
                3,
                format!("pgdp\n🪶 {unrelated}proof [pgdp’s proof] proof."),
            ),
        ] {
            let version = occurrences(&session, "pgdp", 0, 1).state_version;
            let replace = |s: &mut QuireSession, dry_run| {
                s.replace_text_with_version(
                    None,
                    &page.word,
                    "proof",
                    &opts,
                    dry_run,
                    Some(version),
                )
            };
            for dry_run in [true, false] {
                let report = replace(&mut session, dry_run).unwrap();
                assert_eq!((report.matches, report.replacements), (count, count));
            }
            let nodes = &session.project().unwrap().work().unwrap().tree;
            assert_eq!(nodes[0].blocks, before[0].blocks);
            assert_eq!(nodes[1].blocks[0].plain_text(), expected);
            assert!(matches!(
                replace(&mut session, false),
                Err(SessionError::StalePreview { .. })
            ));
            session.undo().unwrap();
            assert_eq!(
                session.project().unwrap().work().unwrap().tree[1].blocks,
                before[1].blocks
            );
        }
    }
}

#[test]
fn literal_inspection_cannot_make_a_merged_spelling_editable() {
    let session = session_with_work(sample_work(vec![(
        "A",
        vec![para("etext e\u{ad}text etext _etext_ e\u{ad}text.")],
    )]));
    let page = occurrences(&session, "etext", 0, 5);
    assert!(!page.whole_word_replaceable);
    assert!(page.replacement_skip.is_empty());
    let targets: Vec<_> = page
        .items
        .iter()
        .map(|i| (i.change_ordinal, i.inspect_ordinal))
        .collect();
    assert_eq!(
        targets,
        [
            (Some(0), None),
            (None, Some(0)),
            (Some(1), None),
            (None, Some(2)),
            (None, Some(1)),
        ]
    );
}

#[test]
fn an_oversized_exclusion_list_is_never_partially_sent() {
    let extra = crate::policy::MAX_REVIEW_REPLACEMENT_SKIPS + 1;
    let text = "pgdp-based ".repeat(extra) + "pgdp pgdp";
    let session = session_with_work(sample_work(vec![("A", vec![para(&text)])]));
    let page = occurrences(&session, "pgdp", 0, 2);
    assert_eq!(page.total, 2);
    assert!(!page.whole_word_replaceable);
    assert!(page.replacement_skip.is_empty());
    assert_eq!(page.items[0].change_ordinal, Some(extra));
    assert_eq!(page.items[1].change_ordinal, Some(extra + 1));
}

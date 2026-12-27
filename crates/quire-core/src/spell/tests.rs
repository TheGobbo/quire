use std::io::{Cursor, Write};

use crate::archive::export_project_archive;
use crate::command::{AcceptWordsArgs, CoreCommand, CoreOutput, ListWordOccurrencesArgs};
use crate::error::SessionError;
use crate::impose::{ImpositionSpec, generate_calibration_sheet_pdf};
use crate::model::{Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata};
use crate::session::QuireSession;
use crate::spell::{
    WordReviewCategory, WordReviewOptions, WordReviewReason, admit_and_parse_dictionary,
    decode_hunspell_pair, extract_dictionary_from_zip, infer_language_tag_from_stem,
    validate_dictionary_id,
};

const MINI_EN_AFF: &str = "\
SET UTF-8
TRY esianrtolcdugmphbyfvkwz
SFX S Y 1
SFX S 0 s .
";

const MINI_EN_DIC: &str = "\
19
book/S
chapter/S
paragraph/S
ghost/S
century
moon
lit
blood
stained
don't
the
and
of
love
it
in
was
etext
hello
";

fn sample_work(chapters: Vec<(&str, Vec<Block>)>) -> Work {
    let mut tree = Vec::new();
    let mut next_id = 1u32;
    for (title, blocks) in chapters {
        tree.push(LiteraryNode {
            id: NodeId(next_id),
            kind: NodeKind::Chapter,
            title: title.to_string(),
            blocks,
            children: Vec::new(),
        });
        next_id += 1;
    }
    Work {
        metadata: WorkMetadata {
            title: "Sample Book".into(),
            authors: vec!["Author".into()],
            language: Some("en-US".into()),
            ..Default::default()
        },
        tree,
        next_node_id: Some(next_id),
        ..Default::default()
    }
}

fn session_with_work(work: Work) -> QuireSession {
    let bytes = export_project_archive(&Project::from_work(work)).unwrap();
    let mut session = QuireSession::new();
    session.load_project_archive(&bytes).unwrap();
    session
}

fn para(text: &str) -> Block {
    Block::Paragraph {
        content: vec![Inline::Text(text.to_string())],
        align: None,
    }
}

#[test]
fn legacy_iso8859_1_bom_and_crlf_dictionaries_decode_to_utf8_and_check_accented_words() {
    let aff_latin1 = b"SET ISO8859-1\r\nTRY aeio\r\n";
    // "a\xE7\xE3o" = "ação", "\xFCber" = "über", "espa\xF1ol" = "español" in ISO-8859-1
    let mut dic_latin1 = b"3\r\na".to_vec();
    dic_latin1.extend_from_slice(&[0xE7, 0xE3, b'o', b'\r', b'\n']);
    dic_latin1.extend_from_slice(&[0xFC, b'b', b'e', b'r', b'\r', b'\n']);
    dic_latin1.extend_from_slice(&[b'e', b's', b'p', b'a', 0xF1, b'o', b'l', b'\r', b'\n']);

    let (enc, aff_utf8, dic_utf8) = decode_hunspell_pair(aff_latin1, &dic_latin1).unwrap();
    assert_eq!(enc, "ISO8859-1");
    assert!(aff_utf8.starts_with("SET UTF-8\n"));
    assert!(!aff_utf8.contains('\r') && !dic_utf8.contains('\r'));
    assert!(dic_utf8.contains("ação") && dic_utf8.contains("über") && dic_utf8.contains("español"));

    let (loaded, files) = admit_and_parse_dictionary(
        aff_latin1,
        &dic_latin1,
        "latin1-test",
        "Latin-1 Test",
        Some("pt-BR"),
        None,
        None,
    )
    .unwrap();
    assert!(loaded.check("ação"));
    assert!(loaded.check("über"));
    assert!(loaded.check("español"));
    assert!(!loaded.check("acao"));
    // Stored UTF-8 bytes reload directly as UTF-8.
    let (reloaded, _) = admit_and_parse_dictionary(
        &files.aff_utf8,
        &files.dic_utf8,
        "latin1-test",
        "Latin-1 Test",
        Some("pt-BR"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(reloaded.info.encoding, "UTF-8");
    assert!(reloaded.check("ação"));

    // UTF-8 BOM is accepted cleanly.
    let mut bom_aff = vec![0xEF, 0xBB, 0xBF];
    bom_aff.extend_from_slice(MINI_EN_AFF.as_bytes());
    let mut bom_dic = vec![0xEF, 0xBB, 0xBF];
    bom_dic.extend_from_slice(MINI_EN_DIC.as_bytes());
    let (bom_loaded, _) = admit_and_parse_dictionary(
        &bom_aff,
        &bom_dic,
        "en-us-bom",
        "English BOM",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();
    assert!(bom_loaded.check("books"));

    // Unsupported encodings return a clear error.
    let err = decode_hunspell_pair(b"SET BOGUS-9999\n", b"1\nhello\n").unwrap_err();
    assert!(err.to_string().contains("BOGUS-9999"), "{err}");
}

#[test]
fn oxt_zip_extraction_ignores_hyphenation_and_thesaurus_and_rejects_traversal() {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("../evil.aff", opts).unwrap();
        zw.write_all(b"evil").unwrap();
        zw.start_file("dictionaries/hyph_en_US.dic", opts).unwrap();
        zw.write_all(b"UTF-8\n").unwrap();
        zw.start_file("dictionaries/th_en_US_v2.dat", opts).unwrap();
        zw.write_all(b"UTF-8\n").unwrap();
        zw.start_file("dictionaries/en_US.aff", opts).unwrap();
        zw.write_all(MINI_EN_AFF.as_bytes()).unwrap();
        zw.start_file("dictionaries/en_US.dic", opts).unwrap();
        zw.write_all(MINI_EN_DIC.as_bytes()).unwrap();
        zw.start_file("LICENSE", opts).unwrap();
        zw.write_all(b"SCOWL BSD License").unwrap();
        zw.finish().unwrap();
    }
    let extracted = extract_dictionary_from_zip(buf.get_ref(), None).unwrap();
    assert_eq!(extracted.stem, "en_US");
    assert_eq!(extracted.language_hint.as_deref(), Some("en-US"));
    assert_eq!(extracted.license_text.as_deref(), Some("SCOWL BSD License"));
    assert_eq!(extracted.available_stems, vec!["en_US"]);

    assert_eq!(infer_language_tag_from_stem("pt_BR"), Some("pt-BR".into()));
    assert_eq!(
        infer_language_tag_from_stem("de_DE_frami"),
        Some("de-DE".into())
    );
    assert!(validate_dictionary_id("CON").is_err());
    assert!(validate_dictionary_id("../bad").is_err());
    assert_eq!(validate_dictionary_id("en-US").unwrap(), "en-us");
}

#[test]
fn review_words_catches_artifacts_and_source_markers_without_dictionary_and_skips_code() {
    let work = sample_work(vec![(
        "Chapter I",
        vec![
            para(
                "This etext has l0ve and 1t in a para- graph, plus pre- and post- edits, \
                 20mm margins, 1st edition, A4 paper, H2O, and https://www.gutenberg.org/123.",
            ),
            Block::Preformatted {
                content: vec![Inline::Text("let etext = l0ve + 1t;".into())],
                language: Some("rust".into()),
            },
            para("Normal prose stays quiet."),
        ],
    )]);

    let session = session_with_work(work);

    // Works with ZERO dictionary loaded!
    let report = session
        .review_words(&WordReviewOptions::default())
        .expect("review without dict");
    assert!(report.dictionary_id.is_none());
    assert_eq!(report.skipped_code_blocks, 1);

    let reasons: Vec<(&str, WordReviewReason)> = report
        .groups
        .iter()
        .map(|g| (g.word.as_str(), g.reason))
        .collect();
    assert!(
        reasons.contains(&("l0ve", WordReviewReason::MixedDigit)),
        "{reasons:?}"
    );
    assert!(
        reasons.contains(&("1t", WordReviewReason::MixedDigit)),
        "{reasons:?}"
    );
    assert!(
        reasons.contains(&("para- graph", WordReviewReason::BrokenHyphen)),
        "{reasons:?}"
    );
    assert!(
        reasons.contains(&("etext", WordReviewReason::SourceMarker)),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|(w, r)| w.contains("gutenberg.org") && *r == WordReviewReason::SourceMarker),
        "{reasons:?}"
    );
    // Allowlisted codes & suspended hyphens must NOT be flagged.
    for safe in ["20mm", "1st", "A4", "H2O", "pre- and"] {
        assert!(
            !report.groups.iter().any(|g| g.word.contains(safe)),
            "false positive on {safe}: {reasons:?}"
        );
    }
}

#[test]
fn review_words_with_hunspell_ranks_typos_above_names_accepts_once_and_roundtrips_archive() {
    let mut blocks = vec![para(
        "The moon-lit GHOST don\u{2019}t fear Chapter XIV, yet teh ghoste read this etext in a para- graph.",
    )];
    // Repeat a proper noun 12 times so it groups into one row (`Cthulhu · 12`).
    for _ in 0..12 {
        blocks.push(para("Cthulhu waited in the book."));
    }
    let work = sample_work(vec![("Chapter One", blocks)]);

    let (dict, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-US",
        "English (US)",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();

    let mut session = session_with_work(work);
    session.set_active_dictionary(dict);

    let report = session
        .review_words(&WordReviewOptions::default())
        .expect("review with dict");
    assert_eq!(report.dictionary_id.as_deref(), Some("en-us"));

    // `etext` is in MINI_EN_DIC, yet STILL caught as a SourceMarker!
    assert!(
        report
            .groups
            .iter()
            .any(|g| g.word == "etext" && g.reason == WordReviewReason::SourceMarker)
    );
    // `para- graph` suggests "paragraph" automatically because "paragraph" is in MINI_EN_DIC.
    let broken = report
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::BrokenHyphen)
        .expect("broken hyphen");
    assert_eq!(broken.suggestions, vec!["paragraph"]);

    // `moon-lit`, `GHOST`, `don’t`, `XIV` are NOT flagged!
    for valid in ["moon-lit", "GHOST", "don\u{2019}t", "XIV", "books"] {
        assert!(
            !report.groups.iter().any(|g| g.word == valid),
            "unexpected flag on {valid}: {:?}",
            report.groups
        );
    }

    // `Cthulhu` grouped into 1 row with count 12, ranked AFTER low-frequency lowercase typos (`teh`, `ghoste`).
    let idx_teh = report
        .groups
        .iter()
        .position(|g| g.word == "teh")
        .expect("teh");
    let idx_cthulhu = report
        .groups
        .iter()
        .position(|g| g.word == "Cthulhu" && g.count == 12)
        .expect("Cthulhu x12");
    assert!(
        idx_teh < idx_cthulhu,
        "low-freq typo should rank before proper noun"
    );
    assert_eq!(
        report.groups[idx_cthulhu].category,
        WordReviewCategory::UnknownWord
    );

    // List occurrences of Cthulhu via CoreCommand.
    let occ = match session
        .execute(CoreCommand::ListWordOccurrences(ListWordOccurrencesArgs {
            scope_node_ids: None,
            key: "Cthulhu".into(),
            reason: WordReviewReason::UnknownWord,
            include_artifacts: true,
            include_source_markers: true,
            include_unknown_words: true,
            offset: 0,
            limit: 5,
        }))
        .unwrap()
    {
        CoreOutput::WordOccurrences(r) => r,
        _ => panic!("expected WordOccurrences"),
    };
    assert_eq!(occ.total, 12);
    assert_eq!(occ.items.len(), 5);
    assert!(occ.has_more);

    // Accept Cthulhu in one call; all 12 occurrences vanish and survive `.quire` archive round-trip!
    let accepted = match session
        .execute(CoreCommand::AcceptWords(AcceptWordsArgs {
            words: vec!["Cthulhu".into()],
            expected_state_version: Some(report.state_version),
        }))
        .unwrap()
    {
        CoreOutput::AcceptedWords(r) => r,
        _ => panic!("expected AcceptedWords"),
    };
    assert_eq!(accepted.words, vec!["Cthulhu"]);

    let after = session.review_words(&WordReviewOptions::default()).unwrap();
    assert!(!after.groups.iter().any(|g| g.word == "Cthulhu"));
    assert_eq!(after.accepted_count, 1);

    // Export `.quire` archive and reload into a fresh session -> accepted_words survives!
    let archive_bytes = session.export_project_archive().unwrap();
    let mut restored = QuireSession::new();
    restored.load_project_archive(&archive_bytes).unwrap();
    assert_eq!(
        restored.list_accepted_words().unwrap().words,
        vec!["Cthulhu"]
    );

    // Undo restores Cthulhu back into the review list!
    session.undo().unwrap();
    assert!(session.list_accepted_words().unwrap().words.is_empty());
    let undone = session.review_words(&WordReviewOptions::default()).unwrap();
    assert!(
        undone
            .groups
            .iter()
            .any(|g| g.word == "Cthulhu" && g.count == 12)
    );
}

#[test]
fn list_accepted_words_filtered_shares_core_canonical_matching_and_keeps_total() {
    let work = sample_work(vec![(
        "Ch",
        vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
    )]);
    let mut session = session_with_work(work);
    session
        .accept_words(
            &[
                "l0ve".into(),
                "caf\u{00e9}".into(),
                "don\u{2019}t".into(),
                "Other".into(),
            ],
            None,
        )
        .unwrap();

    // Soft hyphen, decomposed acute accent, and straight vs curly apostrophe all match cleanly
    // while `total` stays the full unfiltered book count (4).
    let soft = session
        .list_accepted_words_filtered(Some("l0\u{00ad}ve"))
        .unwrap();
    assert_eq!(soft.words, vec!["l0ve"]);
    assert_eq!(soft.total, 4);

    let decomposed = session
        .list_accepted_words_filtered(Some("CAFE\u{0301}"))
        .unwrap();
    assert_eq!(decomposed.words, vec!["caf\u{00e9}"]);
    assert_eq!(decomposed.total, 4);

    let apos = session.list_accepted_words_filtered(Some("don't")).unwrap();
    assert_eq!(apos.words, vec!["don\u{2019}t"]);
    assert_eq!(apos.total, 4);
}

#[test]
fn review_words_rejects_pre_typeset_pdf_sources() {
    let pdf = generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    let mut session = QuireSession::new();
    session.import_pdf(Some("scan.pdf"), pdf).unwrap();
    assert!(matches!(
        session.review_words(&WordReviewOptions::default()),
        Err(SessionError::UnsupportedForPdf(_))
    ));
    assert!(matches!(
        session.list_accepted_words(),
        Err(SessionError::UnsupportedForPdf(_))
    ));
    assert!(matches!(
        session.accept_words(&["word".into()], None),
        Err(SessionError::UnsupportedForPdf(_))
    ));
    assert!(matches!(
        session.remove_accepted_words(&["word".into()], None),
        Err(SessionError::UnsupportedForPdf(_))
    ));
}

#[test]
fn hosted_starter_dictionary_packs_match_manifest_sha256_and_parse_cleanly() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/public/dictionaries");
    let manifest_raw = std::fs::read_to_string(dir.join("manifest.json")).expect("manifest.json");
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).expect("valid json");
    let entries = manifest["dictionaries"]
        .as_array()
        .expect("dictionaries array");
    assert_eq!(entries.len(), 6);

    for entry in entries {
        let id = entry["id"].as_str().unwrap();
        let name = entry["name"].as_str().unwrap();
        let lang = entry["language"].as_str().unwrap();
        let file = entry["file"].as_str().unwrap();
        let expected_bytes = entry["bytes"].as_u64().unwrap() as usize;
        let expected_sha = entry["sha256"].as_str().unwrap();
        let bytes = std::fs::read(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(bytes.len(), expected_bytes, "{id} byte size");
        assert_eq!(
            crate::sha256::sha256_hex(&bytes),
            expected_sha,
            "{id} sha256"
        );

        let (loaded, _files, stems) = crate::spell::admit_and_parse_dictionary_archive(
            &bytes,
            Some(id),
            Some(name),
            Some(lang),
            entry["source"].as_str().map(str::to_string),
            entry["license"].as_str().map(str::to_string),
            None,
        )
        .unwrap_or_else(|e| panic!("{id} failed to load: {e}"));
        assert_eq!(loaded.info.id, id);
        assert_eq!(loaded.info.language.as_deref(), Some(lang));
        assert!(!stems.is_empty());

        // Spot-check real vocabulary and typo detection in each starter pack.
        let (good, bad) = match id {
            "en-us" => ("color", "colour"),
            "en-gb" => ("colour", "color"),
            "pt-br" => ("encadernação", "encadernacao"),
            "es" => ("encuadernación", "espanol"),
            "fr" => ("l'homme", "francais"),
            "de-de" => ("Buchbinderei", "Buchbindrei"),
            other => panic!("unexpected starter pack {other}"),
        };
        assert!(loaded.check(good), "{id} should accept {good}");
        assert!(!loaded.check(bad), "{id} should reject {bad}");
    }

    // Verify Cloudflare Pages `_headers` keeps `/dictionaries/manifest.json` and `/dictionaries/packs/*`
    // completely non-overlapping (so browsers never receive duplicate `Access-Control-Allow-Origin`).
    let headers = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/public/_headers"),
    )
    .expect("_headers");
    assert!(headers.contains("/dictionaries/manifest.json"));
    assert!(headers.contains("/dictionaries/packs/*"));
    assert!(
        !headers.contains("/dictionaries/*"),
        "overlapping /dictionaries/* rule would duplicate CORS headers on manifest.json"
    );

    // Verify root and web MPL-2.0 third-party license notices exist and stay byte-identical.
    let root_notice = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../THIRD_PARTY_LICENSES.txt"),
    )
    .expect("root THIRD_PARTY_LICENSES.txt");
    let web_notice = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/THIRD_PARTY_LICENSES.txt"),
    )
    .expect("web THIRD_PARTY_LICENSES.txt");
    assert_eq!(root_notice, web_notice);
    assert!(root_notice.contains("spellbook"));
    assert!(root_notice.contains("MPL-2.0"));
}

#[test]
fn accepted_word_edits_bump_revision_and_stay_order_independent() {
    let work_a = sample_work(vec![("Ch 1", vec![para("CTHULHU met Cthulhu.")])]);
    let work_b = sample_work(vec![("Ch 1", vec![para("Cthulhu met CTHULHU.")])]);
    let (dict_a, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-US",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();
    let (dict_b, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-us",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();

    let mut sa = session_with_work(work_a);
    sa.set_active_dictionary(dict_a);
    let mut sb = session_with_work(work_b);
    sb.set_active_dictionary(dict_b);

    let ra = sa.review_words(&WordReviewOptions::default()).unwrap();
    let rb = sb.review_words(&WordReviewOptions::default()).unwrap();
    let ga = ra
        .groups
        .iter()
        .find(|g| g.key == "cthulhu")
        .expect("cthulhu in A");
    let gb = rb
        .groups
        .iter()
        .find(|g| g.key == "cthulhu")
        .expect("cthulhu in B");
    assert_eq!(ga.key, gb.key);
    assert_eq!(
        ga.word, gb.word,
        "display spelling must not depend on encounter order"
    );

    let v0 = ra.state_version;
    let acc = sa
        .accept_words(std::slice::from_ref(&ga.key), Some(v0))
        .unwrap();
    assert!(
        acc.state_version > v0,
        "accept_words must bump state_version"
    );
    // Stale `UndoAt(v0)` must now fail because state_version advanced!
    let stale_err = match sa.execute(CoreCommand::UndoAt(v0)) {
        Err(e) => e,
        Ok(_) => panic!("expected StalePreview on UndoAt(v0)"),
    };
    assert!(
        matches!(stale_err, SessionError::StalePreview { .. }),
        "expected StalePreview on UndoAt(v0), got: {stale_err:?}"
    );
    // Both CTHULHU and Cthulhu vanish regardless of encounter order!
    let after_a = sa.review_words(&WordReviewOptions::default()).unwrap();
    assert!(!after_a.groups.iter().any(|g| g.key == "cthulhu"));
}

#[test]
fn whole_word_replaceable_matches_editor_boundaries_and_occurrences_match_group_counts() {
    use crate::model::{AssetId, Block, ImageSpec, Inline};
    use crate::spell::review::SegmentScanOptions;

    let mut work = sample_work(vec![(
        "Ch 1",
        vec![
            // Underscore-wrapped token -> whole_word ReplaceText finds 0 matches!
            para("_etext_"),
            // Hyphenated & apostrophe variants -> whole_word ReplaceText finds 3 matches, review finds 1!
            para("pgdp pgdp-based pgdp\u{2019}s"),
            // Plain clean typo -> whole_word ReplaceText matches exact count (2).
            para("typoo and typoo"),
            // Two list items both starting at offset 0 with `l0ve`!
            Block::List {
                ordered: false,
                start: None,
                list_style: None,
                items: vec![
                    vec![Inline::Text("l0ve first item".into())],
                    vec![Inline::Text("l0ve second item".into())],
                ],
            },
            // Footnote boundary must not glue surrounding words together!
            Block::Paragraph {
                content: vec![
                    Inline::Text("book".into()),
                    Inline::Footnote(vec![Inline::Text("note".into())]),
                    Inline::Text("ghost".into()),
                ],
                align: None,
            },
            // Ordinal hyphenated word + soft-hyphenated source marker!
            para("A 21st-century book with e\u{00AD}text inside."),
            // Broken hyphen sharing a source-marker word (`kindle kindle- book`).
            para("kindle kindle- book"),
            // Image with source caption `transcriber` that will be overridden to `l0ve`!
            Block::Image {
                asset_id: AssetId("fig1".into()),
                alt: String::new(),
                caption: Some("transcriber".into()),
            },
        ],
    )]);
    work.assets.items.insert(
        AssetId("fig1".into()),
        crate::model::Asset::new("image/png", vec![1, 2, 3]),
    );

    let (dict, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-us",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();
    let mut session = session_with_work(work);
    session.set_active_dictionary(dict);
    // Override image caption from `transcriber` to `ebook` so review reads the effective caption!
    session
        .project_mut_preserving_work()
        .unwrap()
        .image_overrides
        .insert(
            AssetId("fig1".into()),
            ImageSpec {
                caption_override: Some("ebook".into()),
                ..Default::default()
            },
        );

    let opts = WordReviewOptions::default();
    let report = session.review_words(&opts).unwrap();

    // `_etext_` and `e\u{00AD}text` -> neither is safely whole-word replaceable.
    let etext = report
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("etext");
    assert_eq!(
        etext.count, 2,
        "both _etext_ and soft-hyphenated e-text must be caught"
    );
    assert!(!etext.whole_word_replaceable);

    // `pgdp` alongside `pgdp-based` & `pgdp’s` -> whole-word ReplaceText over-matches -> false!
    let pgdp = report
        .groups
        .iter()
        .find(|g| g.key == "pgdp")
        .expect("pgdp");
    assert_eq!(pgdp.count, 1);
    assert!(!pgdp.whole_word_replaceable);

    // `typoo` appears cleanly twice -> whole-word ReplaceText matches exact 2 -> true!
    let typoo = report
        .groups
        .iter()
        .find(|g| g.key == "typoo")
        .expect("typoo");
    assert_eq!(typoo.count, 2);
    assert!(typoo.whole_word_replaceable);

    // `21st-century` is NOT flagged as MixedDigit; footnote boundary does not glue `bookghost`!
    assert!(!report.groups.iter().any(|g| g.key.contains("21st")));
    assert!(!report.groups.iter().any(|g| g.key == "bookghost"));

    // Effective image caption: `ebook` is found, superseded source `transcriber` is NOT!
    assert!(report.groups.iter().any(|g| g.key == "ebook"));
    assert!(!report.groups.iter().any(|g| g.key == "transcriber"));

    // Occurrence listing matches grouped count for EVERY group (including dual list items `l0ve`
    // and `kindle` beside `kindle- book`)!
    let scan_opts = SegmentScanOptions {
        include_artifacts: opts.include_artifacts,
        include_source_markers: opts.include_source_markers,
        include_unknown_words: opts.include_unknown_words,
    };
    for group in &report.groups {
        let occ = session
            .list_word_occurrences(None, &group.key, group.reason, scan_opts, 0, 100)
            .unwrap();
        assert_eq!(
            occ.total, group.count,
            "occurrence total diverged from group count for {:?} '{}'",
            group.reason, group.key
        );
    }
}

#[test]
fn review_words_scales_linearly_on_dense_artifact_paragraph_with_bounded_snippets() {
    let mut big = String::with_capacity(400_000);
    for i in 0..40_000 {
        use std::fmt::Write;
        let _ = write!(&mut big, "ocr{i} ");
    }
    let work = sample_work(vec![("Giant", vec![para(&big)])]);
    let session = session_with_work(work);

    let start = std::time::Instant::now();
    let report = session
        .review_words(&WordReviewOptions {
            limit: 1,
            ..Default::default()
        })
        .unwrap();
    let elapsed = start.elapsed();
    assert_eq!(report.total_groups, 40_000);
    assert_eq!(report.groups.len(), 1);
    assert!(report.has_more);
    assert!(report.groups[0].sample.before.chars().count() <= 45);
    assert!(report.groups[0].sample.after.chars().count() <= 45);
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "40k-token dense paragraph scan should stay strictly linear, took {elapsed:?}"
    );
}

#[test]
fn legacy_cr_only_non_ascii_flags_and_thai_multistems_and_zip_preflight() {
    use std::io::Write as _;

    // 1. CR-only `.aff` with leading comment + two distinct ISO8859-1 non-ASCII single-byte flags
    //    (0xE0 = 'à', 0xE1 = 'á') must NOT collapse onto 0xC3 in spellbook!
    let mut aff_cr = Vec::new();
    aff_cr.extend_from_slice(b"# classic Mac CR-only comment\rSET ISO8859-1\rSFX ");
    aff_cr.push(0xE0);
    aff_cr.extend_from_slice(b" Y 1\rSFX ");
    aff_cr.push(0xE0);
    aff_cr.extend_from_slice(b" 0 s .\rSFX ");
    aff_cr.push(0xE1);
    aff_cr.extend_from_slice(b" Y 1\rSFX ");
    aff_cr.push(0xE1);
    aff_cr.extend_from_slice(b" 0 ed .\r");

    let mut dic_cr = Vec::new();
    dic_cr.extend_from_slice(b"1\rwalk/");
    dic_cr.push(0xE0);
    dic_cr.push(b'\r');

    let (loaded, _) = admit_and_parse_dictionary(
        &aff_cr,
        &dic_cr,
        "en-legacy",
        "Legacy Flags",
        Some("en"),
        None,
        None,
    )
    .expect("CR-only non-ASCII short flags must load cleanly");
    assert!(loaded.check("walks"), "flag 0xE0 ('s') must apply");
    assert!(
        !loaded.check("walked"),
        "flag 0xE1 ('ed') must NOT collide with flag 0xE0"
    );

    // 2. Non-ASCII legacy FLAG long is cleanly rejected instead of silently corrupting flags.
    let mut aff_long = b"SET ISO8859-1\nFLAG long\nSFX ".to_vec();
    aff_long.extend_from_slice(&[0xE0, 0xE1]);
    aff_long.extend_from_slice(b" Y 1\nSFX ");
    aff_long.extend_from_slice(&[0xE0, 0xE1]);
    aff_long.extend_from_slice(b" 0 s .\n");
    let dic_long = b"1\nwalk\n";
    let err = admit_and_parse_dictionary(
        &aff_long, dic_long, "bad-long", "Bad Long", None, None, None,
    )
    .err()
    .expect("non-ASCII legacy FLAG long must be rejected");
    assert!(err.to_string().contains("FLAG long"), "{err}");

    // 3. `th_TH.aff` + `th_TH.dic` (Thai) is NOT dropped as a thesaurus, and `en/index.*` +
    //    `fr/index.*` retain distinct selectable stems!
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("th_TH.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("th_TH.dic", opts).unwrap();
        zw.write_all(b"1\nsawasdee\n").unwrap();
        zw.start_file("en/index.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("en/index.dic", opts).unwrap();
        zw.write_all(b"1\nhello\n").unwrap();
        zw.start_file("fr/index.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("fr/index.dic", opts).unwrap();
        zw.write_all(b"1\nbonjour\n").unwrap();
        zw.finish().unwrap();
    }
    let (th_dict, _, stems) = crate::spell::admit_and_parse_dictionary_archive(
        &buf,
        None,
        None,
        None,
        None,
        None,
        Some("th_TH"),
    )
    .expect("th_TH Thai dictionary must load");
    assert!(th_dict.check("sawasdee"));
    assert!(stems.contains(&"en/index".to_string()), "{stems:?}");
    assert!(stems.contains(&"fr/index".to_string()), "{stems:?}");
    let (fr_dict, _, _) = crate::spell::admit_and_parse_dictionary_archive(
        &buf,
        None,
        None,
        None,
        None,
        None,
        Some("fr/index"),
    )
    .expect("fr/index must be individually selectable");
    assert!(fr_dict.check("bonjour"));
    assert_eq!(fr_dict.info.language.as_deref(), Some("fr"));

    // 4. Oversized metadata (70 KiB source/license) is rejected at admission time.
    let huge_source = "x".repeat(70 * 1024);
    assert!(
        admit_and_parse_dictionary(
            b"SET UTF-8\n",
            b"1\nhello\n",
            "meta-test",
            "Meta Test",
            None,
            Some(huge_source),
            None,
        )
        .is_err()
    );

    // 5. ZIP with >256 entries is rejected by central-directory preflight before ZipArchive allocation.
    let mut many_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut many_zip));
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..260 {
            zw.start_file(format!("f{i}.txt"), opts).unwrap();
            zw.write_all(b"a").unwrap();
        }
        zw.finish().unwrap();
    }
    let many_err = crate::spell::admit_and_parse_dictionary_archive(
        &many_zip, None, None, None, None, None, None,
    )
    .err()
    .expect("260 entries must be rejected before ZipArchive construction");
    assert!(
        many_err.to_string().contains("too many entries"),
        "{many_err}"
    );
}

#[test]
fn canonical_key_idempotence_paired_caption_skip_af_budget_long_af_and_stem_disambiguation() {
    use crate::model::{AssetId, Block, ImageSpec, Inline};
    use crate::spell::canonical_word_key;
    use crate::spell::review::SegmentScanOptions;
    use std::io::Write as _;

    // 1. `canonical_word_key` is idempotent on combining-mark case folds like `J\u{030C}0x` -> `ǰ0x`,
    //    and returned keys always round-trip cleanly into `list_word_occurrences` and `accept_words`.
    for sample in [
        "J\u{030C}0x",
        "j\u{030C}0x",
        "\u{01F0}0x",
        "I\u{0307}",
        "e\u{00AD}text",
        "don\u{2019}t",
        "ΌΔΟΣ",
        "όδος",
    ] {
        let once = canonical_word_key(sample);
        let twice = canonical_word_key(&once);
        assert_eq!(
            once, twice,
            "canonical_word_key not idempotent for {sample:?}"
        );
    }

    let j_work = sample_work(vec![("Ch 1", vec![para("Found J\u{030C}0x here.")])]);
    let mut j_session = session_with_work(j_work);
    let j_rep = j_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    let j_grp = j_rep
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::MixedDigit)
        .expect("J+caron+0x group");
    let j_occ = j_session
        .list_word_occurrences(
            None,
            &j_grp.key,
            j_grp.reason,
            SegmentScanOptions {
                include_artifacts: true,
                include_source_markers: true,
                include_unknown_words: true,
            },
            0,
            10,
        )
        .unwrap();
    assert_eq!(
        j_occ.total, 1,
        "returned canonical key must round-trip into occurrences"
    );
    j_session
        .accept_words(std::slice::from_ref(&j_grp.key), Some(j_rep.state_version))
        .unwrap();
    let j_after = j_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    assert!(
        j_after.groups.is_empty(),
        "accepting returned canonical key must dismiss original occurrence"
    );

    // 2. Suppressed paired caption paragraph (`Fig. 1. pgdp`) + preformatted `pgdp`:
    //    - Top-level and BlockQuote suppressed paired captions are skipped by Review Words (matching ReplaceText).
    //    - A real prose `etext` alongside a preformatted `etext` MUST have `whole_word_replaceable == false`.
    let mut cap_work = sample_work(vec![(
        "Ch 1",
        vec![
            Block::Image {
                asset_id: AssetId("map1".into()),
                alt: String::new(),
                caption: None,
            },
            para("Fig. 1. pgdp"),
            Block::BlockQuote(vec![
                Block::Image {
                    asset_id: AssetId("map2".into()),
                    alt: String::new(),
                    caption: None,
                },
                para("Fig. 2. pgdp"),
            ]),
            para("Visible etext in prose."),
            Block::Preformatted {
                content: vec![Inline::Text("let x = pgdp + etext;".into())],
                language: None,
            },
        ],
    )]);
    cap_work.assets.items.insert(
        AssetId("map1".into()),
        crate::model::Asset::new("image/png", vec![1, 2, 3]),
    );
    cap_work.assets.items.insert(
        AssetId("map2".into()),
        crate::model::Asset::new("image/png", vec![4, 5, 6]),
    );
    let mut cap_session = session_with_work(cap_work);
    {
        let overrides = &mut cap_session
            .project_mut_preserving_work()
            .unwrap()
            .image_overrides;
        overrides.insert(
            AssetId("map1".into()),
            ImageSpec {
                caption_override: Some("Map".into()),
                ..Default::default()
            },
        );
        overrides.insert(
            AssetId("map2".into()),
            ImageSpec {
                caption_override: Some("Plan".into()),
                ..Default::default()
            },
        );
    }
    let cap_rep = cap_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    assert!(
        !cap_rep.groups.iter().any(|g| g.key == "pgdp"),
        "suppressed paired captions (top-level and blockquote) must be skipped: {:?}",
        cap_rep.groups
    );
    let etext_grp = cap_rep
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("prose etext");
    assert!(
        !etext_grp.whole_word_replaceable,
        "prose match alongside preformatted code match must never claim whole_word_replaceable"
    );

    // 3. Huge 300 KiB URL stays bounded in key, word, and matched snippet and round-trips occurrences.
    let giant_url = format!("https://example.org/{}", "a".repeat(300_000));
    let url_work = sample_work(vec![("Ch 1", vec![para(&format!("See {giant_url} now."))])]);
    let url_session = session_with_work(url_work);
    let url_rep = url_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    let url_grp = url_rep
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::SourceMarker)
        .expect("bounded URL group");
    assert!(url_grp.key.len() <= crate::policy::MAX_WORD_REVIEW_TOKEN_BYTES);
    assert!(url_grp.sample.matched.chars().count() <= 130);
    let url_occ = url_session
        .list_word_occurrences(
            None,
            &url_grp.key,
            url_grp.reason,
            SegmentScanOptions {
                include_artifacts: true,
                include_source_markers: true,
                include_unknown_words: true,
            },
            0,
            10,
        )
        .unwrap();
    assert_eq!(url_occ.total, 1);

    // 4. Hunspell `FLAG UTF-8` + `AF` alias expansion bomb on multi-word stems (`two words0/1`)
    //    is rejected BEFORE `spellbook::Dictionary::new` allocates gigabytes.
    let mut bomb_aff = String::from("SET UTF-8\nFLAG UTF-8\nAF 1\nAF ");
    for i in 0u32..4096 {
        let ch = char::from_u32(0x4E00 + i).unwrap();
        bomb_aff.push(ch);
    }
    bomb_aff.push('\n');
    let mut bomb_dic = String::from("4000\n");
    for i in 0..4000 {
        use std::fmt::Write as _;
        let _ = writeln!(&mut bomb_dic, "two words{i}/1");
    }
    let bomb_err = admit_and_parse_dictionary(
        bomb_aff.as_bytes(),
        bomb_dic.as_bytes(),
        "af-bomb",
        "AF Bomb",
        None,
        None,
        None,
    )
    .err()
    .expect(
        "UTF-8 AF multi-word expansion exceeding MAX_DICTIONARY_EXPANDED_FLAGS must be rejected",
    );
    assert!(
        bomb_err.to_string().contains("flag memory budget"),
        "{bomb_err}"
    );

    // 5. Legacy Latin-1 `FLAG long` with non-ASCII `AF` alias OR multi-word `ice cream/àá` is rejected.
    let mut bad_af = b"SET ISO8859-1\nFLAG long\nAF 1\nAF ".to_vec();
    bad_af.extend_from_slice(&[0xE0, b'A', b'B', 0xE1, b'\n']);
    assert!(
        admit_and_parse_dictionary(
            &bad_af,
            b"1\nwalk/1\n",
            "bad-af-long",
            "Bad AF",
            None,
            None,
            None,
        )
        .is_err()
    );
    let mut bad_multi = b"1\nice cream/".to_vec();
    bad_multi.extend_from_slice(&[0xE0, 0xE1, b'\n']);
    assert!(
        admit_and_parse_dictionary(
            b"SET ISO8859-1\nFLAG long\n",
            &bad_multi,
            "bad-multi-long",
            "Bad Multi Long",
            None,
            None,
            None,
        )
        .is_err()
    );

    // 6. UTF-8 stem slicing safety (`abcdefghijklé.*` where byte 13 falls inside `é`) +
    //    nested `dictionaries/en/index.*` vs `dictionaries/dictionaries/en/index.*` selection!
    let mut utf8_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut utf8_zip));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("abcdefghijklé.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("abcdefghijklé.dic", opts).unwrap();
        zw.write_all(b"1\nhello\n").unwrap();
        zw.finish().unwrap();
    }
    let (utf8_dict, _, _) = crate::spell::admit_and_parse_dictionary_archive(
        &utf8_zip, None, None, None, None, None, None,
    )
    .expect("12-ASCII + multibyte stem must never panic on prefix check");
    assert!(utf8_dict.check("hello"));

    let mut nested_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut nested_zip));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("dictionaries/en/index.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("dictionaries/en/index.dic", opts).unwrap();
        zw.write_all(b"1\nalpha\n").unwrap();
        zw.start_file("dictionaries/dictionaries/en/index.aff", opts)
            .unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("dictionaries/dictionaries/en/index.dic", opts)
            .unwrap();
        zw.write_all(b"1\nbeta\n").unwrap();
        zw.finish().unwrap();
    }
    let (d1, _, stems) = crate::spell::admit_and_parse_dictionary_archive(
        &nested_zip,
        None,
        None,
        None,
        None,
        None,
        Some("en/index"),
    )
    .unwrap();
    assert!(stems.contains(&"en/index".to_string()), "{stems:?}");
    assert!(
        stems.contains(&"dictionaries/en/index".to_string()),
        "{stems:?}"
    );
    assert!(d1.check("alpha") && !d1.check("beta"));
    let (d2, _, _) = crate::spell::admit_and_parse_dictionary_archive(
        &nested_zip,
        None,
        None,
        None,
        None,
        None,
        Some("dictionaries/en/index"),
    )
    .unwrap();
    assert!(
        d2.check("beta") && !d2.check("alpha"),
        "selecting advertised nested 'dictionaries/en/index' must not double-strip to 'en/index'"
    );

    // 7. Trailing fake EOCD claiming entries=1, cd_size=0 in a 257-entry ZIP comment cannot bypass preflight.
    let mut spoof_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut spoof_zip));
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..257 {
            zw.start_file(format!("e{i}.txt"), opts).unwrap();
            zw.write_all(b"x").unwrap();
        }
        let mut fake_eocd = [0u8; 22];
        fake_eocd[0..4].copy_from_slice(b"PK\x05\x06");
        fake_eocd[8..10].copy_from_slice(&1u16.to_le_bytes()); // entries_on_disk = 1
        fake_eocd[10..12].copy_from_slice(&1u16.to_le_bytes()); // total_entries = 1
        // cd_size = 0, cd_offset = 0 -> rejected because total_entries > 0 requires cd_size >= 46!
        zw.set_raw_comment(fake_eocd.to_vec().into()).unwrap();
        zw.finish().unwrap();
    }
    let spoof_err = crate::spell::admit_and_parse_dictionary_archive(
        &spoof_zip, None, None, None, None, None, None,
    )
    .err()
    .expect("257-entry ZIP with fake entries=1/cd_size=0 trailing EOCD must still be rejected");
    assert!(
        spoof_err.to_string().contains("too many entries"),
        "{spoof_err}"
    );

    // 8. Case-expanding URL (`https://` + 124 * `İ`), bounded chapter title, matched snippet <= 128 chars,
    //    auto-excluded Gutenberg license chapter, and excluded shared-caption `whole_word_replaceable == false`.
    let expanding_url = format!("https://{}", "\u{0130}".repeat(124));
    let long_title = "T".repeat(10_000);
    let mut edge_work = sample_work(vec![
        (
            "Chapter A",
            vec![Block::Image {
                asset_id: AssetId("shared_img".into()),
                alt: String::new(),
                caption: None,
            }],
        ),
        (
            &long_title,
            vec![
                Block::Image {
                    asset_id: AssetId("shared_img".into()),
                    alt: String::new(),
                    caption: None,
                },
                para(&format!(
                    "Visit {expanding_url} and {}- bc.",
                    "a".repeat(200)
                )),
            ],
        ),
        (
            "Project Gutenberg License",
            vec![para("This pgdp license is boilerplate.")],
        ),
    ]);
    edge_work.assets.items.insert(
        AssetId("shared_img".into()),
        crate::model::Asset::new("image/png", vec![9, 8, 7]),
    );
    let mut edge_session = session_with_work(edge_work);
    edge_session
        .project_mut_preserving_work()
        .unwrap()
        .image_overrides
        .insert(
            AssetId("shared_img".into()),
            ImageSpec {
                caption_override: Some("etext".into()),
                ..Default::default()
            },
        );
    // Explicitly exclude Chapter A (NodeId(1)), leaving Chapter B (NodeId(2)) printed.
    edge_session
        .execute(CoreCommand::SetNodesExcluded(
            crate::command::SetNodesExcludedArgs {
                node_ids: vec![NodeId(1)],
                excluded: true,
                expected_state_version: None,
            },
        ))
        .unwrap();

    let edge_rep = edge_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    // Auto-excluded "Project Gutenberg License" chapter must not produce `pgdp` in unscoped review!
    assert!(
        !edge_rep.groups.iter().any(|g| g.key == "pgdp"),
        "auto-excluded boilerplate must be omitted from default whole-book review: {:?}",
        edge_rep.groups
    );
    // `etext` appears in Chapter B, but unscoped ReplaceText would hit excluded Chapter A -> false!
    let shared_etext = edge_rep
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("etext in Chapter B");
    assert!(
        !shared_etext.whole_word_replaceable,
        "excluded shared-caption placement must make unscoped whole_word_replaceable false"
    );
    assert!(
        shared_etext.sample.chapter_title.len() <= crate::policy::MAX_COUNTED_TITLE_BYTES,
        "chapter_title in sample must be bounded"
    );
    // Case-expanding `İ` URL key is strictly <= 256 bytes AFTER lowercasing and round-trips!
    let exp_url_grp = edge_rep
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::SourceMarker && g.key.starts_with("https://"))
        .expect("expanding URL group");
    assert!(exp_url_grp.key.len() <= crate::policy::MAX_WORD_REVIEW_TOKEN_BYTES);
    assert!(exp_url_grp.sample.matched.chars().count() <= 128);
    assert!(
        !exp_url_grp.acceptable,
        "URLs exceeding MAX_ACCEPTED_WORD_BYTES must report acceptable == false"
    );
    assert!(
        shared_etext.acceptable,
        "normal flagged words within MAX_ACCEPTED_WORD_BYTES must report acceptable == true"
    );

    // Pair upload with empty id derives canonical slug id and infers BCP-47 language from name.
    let (derived_en, _) = admit_and_parse_dictionary(
        b"SET UTF-8\n",
        b"1\nhello\n",
        "",
        "en_US (1)",
        None,
        None,
        None,
    )
    .expect("pair upload with spaces/parens in filename must derive canonical id");
    assert_eq!(derived_en.info.id, "en-us-1");
    assert_eq!(derived_en.info.language.as_deref(), Some("en-US"));
    let (derived_plain_en, _) =
        admit_and_parse_dictionary(b"SET UTF-8\n", b"1\nhello\n", "", "en_US", None, None, None)
            .expect("plain en_US pair upload derives en-us and language en-US");
    assert_eq!(derived_plain_en.info.id, "en-us");
    assert_eq!(derived_plain_en.info.language.as_deref(), Some("en-US"));
    let (derived_custom, _) = admit_and_parse_dictionary(
        b"SET UTF-8\n",
        b"1\nola\n",
        "",
        "Portugu\u{00ea}s Livro",
        None,
        None,
        None,
    )
    .expect("pair upload with accented display name must derive ASCII slug id");
    assert!(!derived_custom.info.id.is_empty());
    let exp_occ = edge_session
        .list_word_occurrences(
            None,
            &exp_url_grp.key,
            exp_url_grp.reason,
            SegmentScanOptions {
                include_artifacts: true,
                include_source_markers: true,
                include_unknown_words: true,
            },
            0,
            10,
        )
        .unwrap();
    assert_eq!(exp_occ.total, 1);
    assert!(exp_occ.items[0].chapter_title.len() <= crate::policy::MAX_COUNTED_TITLE_BYTES);
    assert!(exp_occ.items[0].matched.chars().count() <= 128);
    // Repeated scope IDs deduplicate cleanly without amplification.
    let rep_scope = edge_session
        .review_words(&WordReviewOptions {
            scope_node_ids: Some(vec![NodeId(2); 500]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rep_scope.total_groups, edge_rep.total_groups);

    // 9. Reversed shared-caption order (Chapter A included, Chapter B excluded) STILL reports
    //    `whole_word_replaceable == false` for unscoped review!
    edge_session
        .execute(CoreCommand::SetNodesExcluded(
            crate::command::SetNodesExcludedArgs {
                node_ids: vec![NodeId(1)],
                excluded: false,
                expected_state_version: None,
            },
        ))
        .unwrap();
    edge_session
        .execute(CoreCommand::SetNodesExcluded(
            crate::command::SetNodesExcludedArgs {
                node_ids: vec![NodeId(2)],
                excluded: true,
                expected_state_version: None,
            },
        ))
        .unwrap();
    let rev_rep = edge_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    let rev_etext = rev_rep
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("etext in Chapter A");
    assert!(
        !rev_etext.whole_word_replaceable,
        "shared caption present in excluded Chapter B must make unscoped whole_word_replaceable false"
    );

    // 10. Empty container Part in `volumes[0].node_ids = [1]` expands to printed child Chapter 2!
    let mut part_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: Vec::new(),
            children: vec![LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![para("Found pgdp inside a child chapter.")],
                children: Vec::new(),
            }],
        }],
        ..Default::default()
    };
    part_work.next_node_id = Some(3);
    let mut part_proj = Project::from_work(part_work);
    part_proj.volumes[0].node_ids = vec![NodeId(1)];
    let part_archive = crate::archive::export_project_archive(&part_proj).unwrap();
    let mut part_session = QuireSession::new();
    part_session.load_project_archive(&part_archive).unwrap();
    let part_rep = part_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    assert!(
        part_rep.groups.iter().any(|g| g.key == "pgdp"),
        "unscoped review must expand empty container node IDs into printed descendants: {:?}",
        part_rep.groups
    );

    // 11. Leading tab indentation on multi-word `AF` alias bomb + second `AF` block + 1 MiB spaces O(N)!
    let mut tab_bomb_aff = String::from("SET UTF-8\nFLAG UTF-8\nAF 1\nAF A\nAF 1\nAF ");
    for i in 0u32..4096 {
        tab_bomb_aff.push(char::from_u32(0x4E00 + i).unwrap());
    }
    tab_bomb_aff.push('\n');
    let mut tab_bomb_dic = String::from("4000\n");
    for i in 0..4000 {
        use std::fmt::Write as _;
        let _ = writeln!(&mut tab_bomb_dic, "\ttwo words{i}/2");
    }
    assert!(
        admit_and_parse_dictionary(
            tab_bomb_aff.as_bytes(),
            tab_bomb_dic.as_bytes(),
            "tab-af-bomb",
            "Tab AF Bomb",
            None,
            None,
            None,
        )
        .is_err(),
        "leading-tab entries referencing second AF table must be caught by flag budget"
    );

    // Leading tab on legacy Latin-1 `FLAG long` multi-word entry must also be rejected!
    let mut tab_multi = b"1\n\tice cream/".to_vec();
    tab_multi.extend_from_slice(&[0xE0, 0xE1, b'\n']);
    assert!(
        admit_and_parse_dictionary(
            b"SET ISO8859-1\nFLAG long\n",
            &tab_multi,
            "tab-multi-long",
            "Tab Multi Long",
            None,
            None,
            None,
        )
        .is_err()
    );

    // 12. Fast-path `word/ 1` alias fan-out + last `FLAG` directive override + sub-64KiB
    //     quadratic whitespace DoS guard + `ice \tcream/àá` tab termination + untrimmed stems.
    let mut space_after_slash_dic = String::from("4000\n");
    for i in 0..4000 {
        use std::fmt::Write as _;
        let _ = writeln!(&mut space_after_slash_dic, "word{i}/ 2");
    }
    let sas_err = admit_and_parse_dictionary(
        tab_bomb_aff.as_bytes(),
        space_after_slash_dic.as_bytes(),
        "space-after-slash-bomb",
        "Space After Slash Bomb",
        None,
        None,
        None,
    )
    .err()
    .expect("fast-path `word/ 2` must still resolve AF alias 2 in budget check");
    assert!(
        sas_err.to_string().contains("flag memory budget"),
        "{sas_err}"
    );

    let second_flag_aff = format!("SET UTF-8\nFLAG num\n{tab_bomb_aff}");
    let sf_err = admit_and_parse_dictionary(
        second_flag_aff.as_bytes(),
        space_after_slash_dic.as_bytes(),
        "second-flag-bomb",
        "Second Flag Bomb",
        None,
        None,
        None,
    )
    .err()
    .expect("second FLAG UTF-8 directive overriding FLAG num must enable AF alias budgeting");
    assert!(
        sf_err.to_string().contains("flag memory budget"),
        "{sf_err}"
    );

    // Lowercase `flag num` is ignored by `spellbook`'s exact-case AFF_PARSERS, so Quire MUST NOT
    // switch accounting to numeric mode and undercount the preceding FLAG UTF-8 AF bomb!
    let lower_flag_aff = format!("{tab_bomb_aff}flag num\n");
    let lf_err = admit_and_parse_dictionary(
        lower_flag_aff.as_bytes(),
        space_after_slash_dic.as_bytes(),
        "lower-flag-bomb",
        "Lower Flag Bomb",
        None,
        None,
        None,
    )
    .err()
    .expect("lowercase `flag num` must be ignored identically to spellbook");
    assert!(
        lf_err.to_string().contains("flag memory budget"),
        "{lf_err}"
    );

    // `#` comment lines in `.dic` (even > 65,535 bytes or filled with spaces) are skipped by
    // `spellbook` and MUST NOT consume entry-length or whitespace budgets.
    let huge_comment_dic = format!(
        "1\n#{}\n# {}\nhello\n",
        "a".repeat(70_000),
        " ".repeat(70_000)
    );
    let (comment_dict, _) = admit_and_parse_dictionary(
        b"SET UTF-8\n",
        huge_comment_dic.as_bytes(),
        "comment-dic",
        "Comment Dic",
        None,
        None,
        None,
    )
    .expect("oversized `#` comment lines in .dic must be skipped identically to spellbook");
    assert!(comment_dict.check("hello"));

    // Sequential legacy mode: Latin-1 `FLAG UTF-8` + `AF é` + later `FLAG long` + `cat/1` is valid
    // because `AF é` was decoded under `FLAG UTF-8`, while `SFX AB 0 s\/àá .` under `FLAG long`
    // splits at the first `/` in `spellbook` and MUST be rejected.
    let mut seq_legacy_aff = b"SET ISO8859-1\nFLAG UTF-8\nAF 1\nAF ".to_vec();
    seq_legacy_aff.push(0xE9); // 'é' in ISO-8859-1, parsed under FLAG UTF-8
    seq_legacy_aff.extend_from_slice(b"\nFLAG long\n");
    let (seq_dict, _) = admit_and_parse_dictionary(
        &seq_legacy_aff,
        b"1\ncat/1\n",
        "seq-legacy",
        "Seq Legacy",
        None,
        None,
        None,
    )
    .expect("AF defined under FLAG UTF-8 before switching to FLAG long must succeed");
    assert!(seq_dict.check("cat"));

    let mut escaped_sfx_aff = b"SET ISO8859-1\nFLAG long\nSFX AB Y 1\nSFX AB 0 s\\/".to_vec();
    escaped_sfx_aff.extend_from_slice(&[0xE0, 0xE1]);
    escaped_sfx_aff.extend_from_slice(b" .\n");
    assert!(
        admit_and_parse_dictionary(
            &escaped_sfx_aff,
            b"1\nwalk/AB\n",
            "escaped-sfx-long",
            "Escaped SFX Long",
            None,
            None,
            None,
        )
        .is_err(),
        "SFX continuation with `\\/` splits at first `/` in spellbook and must fail legacy FLAG long check"
    );

    // Sub-65,535-byte line with 65,000 internal spaces would trigger quadratic lookahead inside
    // `spellbook` if not blocked first; must fail in well under 1 second.
    let quad_dic = format!("1\nhello{}world\n", " ".repeat(65_000));
    let t0 = std::time::Instant::now();
    let quad_err = admit_and_parse_dictionary(
        b"SET UTF-8\n",
        quad_dic.as_bytes(),
        "quad-spaces",
        "Quad Spaces",
        None,
        None,
        None,
    )
    .err()
    .expect("sub-65535-byte quadratic internal whitespace run must be rejected");
    assert!(
        quad_err
            .to_string()
            .contains("excessive internal whitespace"),
        "{quad_err}"
    );
    assert!(
        t0.elapsed().as_secs_f64() < 1.0,
        "quadratic whitespace rejection must be O(N), took {:?}",
        t0.elapsed()
    );

    // Multi-line 4,000-space quadratic payload and alternating ASCII space + NBSP must also fail fast.
    let mut multi_quad_dic = String::from("10\n");
    for _ in 0..10 {
        multi_quad_dic.push_str("hello");
        multi_quad_dic.push_str(&" ".repeat(4_000));
        multi_quad_dic.push_str("world\n");
    }
    assert!(
        admit_and_parse_dictionary(
            b"SET UTF-8\n",
            multi_quad_dic.as_bytes(),
            "multi-quad",
            "Multi Quad",
            None,
            None,
            None,
        )
        .is_err()
    );
    let alt_ws_dic = format!("1\nhello{}world\n", " \u{00A0}".repeat(15_000));
    assert!(
        admit_and_parse_dictionary(
            b"SET UTF-8\n",
            alt_ws_dic.as_bytes(),
            "alt-ws",
            "Alt WS",
            None,
            None,
            None,
        )
        .is_err()
    );

    // Tab after space terminates the `.dic` entry in `spellbook`, so trailing Latin-1 bytes after
    // `\t` are NOT flags and must NOT trigger false legacy `FLAG long` rejection.
    let mut tab_after_space = b"1\nice \tcream/".to_vec();
    tab_after_space.extend_from_slice(&[0xE0, 0xE1, b'\n']);
    let (tas_dict, _) = admit_and_parse_dictionary(
        b"SET ISO8859-1\nFLAG long\n",
        &tab_after_space,
        "tab-after-space",
        "Tab After Space",
        None,
        None,
        None,
    )
    .expect("space followed by tab terminates entry identically to spellbook");
    assert!(tas_dict.check("ice "));

    // Advertised stems differing only by trailing whitespace (`en` vs `en `) round-trip cleanly.
    let mut ws_stem_zip = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut ws_stem_zip));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("en.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("en.dic", opts).unwrap();
        zw.write_all(b"1\nalpha\n").unwrap();
        zw.start_file("en .aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("en .dic", opts).unwrap();
        zw.write_all(b"1\nbeta\n").unwrap();
        zw.finish().unwrap();
    }
    let (plain_en, _, ws_stems) = crate::spell::admit_and_parse_dictionary_archive(
        &ws_stem_zip,
        None,
        None,
        None,
        None,
        None,
        Some("en"),
    )
    .unwrap();
    assert!(ws_stems.contains(&"en".to_string()) && ws_stems.contains(&"en ".to_string()));
    assert!(plain_en.check("alpha") && !plain_en.check("beta"));
    let (spaced_en, _, _) = crate::spell::admit_and_parse_dictionary_archive(
        &ws_stem_zip,
        None,
        None,
        None,
        None,
        None,
        Some("en "),
    )
    .unwrap();
    assert!(spaced_en.check("beta") && !spaced_en.check("alpha"));

    // 13. Explicit multi-node scope `[A, B]` where B is excluded and shares a caption override
    //     with A MUST report `whole_word_replaceable == false`, while single-chapter `[A]` reports `true`.
    let multi_scope_rep = edge_session
        .review_words(&WordReviewOptions {
            scope_node_ids: Some(vec![NodeId(1), NodeId(2)]),
            ..Default::default()
        })
        .unwrap();
    let multi_etext = multi_scope_rep
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("etext in Chapter A under explicit [A, B]");
    assert!(
        !multi_etext.whole_word_replaceable,
        "explicit multi-node scope [A, B] containing excluded shared-caption Chapter B must report false"
    );
    let single_scope_rep = edge_session
        .review_words(&WordReviewOptions {
            scope_node_ids: Some(vec![NodeId(1)]),
            ..Default::default()
        })
        .unwrap();
    let single_etext = single_scope_rep
        .groups
        .iter()
        .find(|g| g.key == "etext")
        .expect("etext in Chapter A under single-chapter [A]");
    assert!(
        single_etext.whole_word_replaceable,
        "single-chapter scope [A] splits shared caption safely without mutating excluded B"
    );

    // 14. 3,000 included chapters with distinct shared `ImageSpec` captions sharing one flagged
    //     word must complete in strictly O(N) time (precomputed unreviewed caption set).
    let mut big_tree = Vec::with_capacity(3_000);
    let mut big_assets = std::collections::BTreeMap::new();
    let mut big_overrides = std::collections::BTreeMap::new();
    for i in 0..3_000usize {
        let aid = AssetId(format!("img_{i}"));
        big_assets.insert(aid.clone(), crate::model::Asset::new("image/png", vec![1]));
        big_overrides.insert(
            aid.clone(),
            ImageSpec {
                caption_override: Some("etext".into()),
                ..Default::default()
            },
        );
        big_tree.push(LiteraryNode {
            id: NodeId((i + 1) as u32),
            kind: NodeKind::Chapter,
            title: format!("Chapter {}", i + 1),
            blocks: vec![Block::Image {
                asset_id: aid,
                alt: String::new(),
                caption: None,
            }],
            children: Vec::new(),
        });
    }
    let mut big_work = Work {
        tree: big_tree,
        next_node_id: Some(3_001),
        ..Default::default()
    };
    big_work.assets.items = big_assets;
    let mut big_session = session_with_work(big_work);
    big_session
        .project_mut_preserving_work()
        .unwrap()
        .image_overrides = big_overrides;
    let t_big = std::time::Instant::now();
    let big_rep = big_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    assert_eq!(big_rep.total_occurrences, 3_000);
    assert!(big_rep.groups[0].whole_word_replaceable);
    assert!(
        t_big.elapsed().as_secs_f64() < 3.0,
        "3,000-chapter shared-caption review must stay linear O(N), took {:?}",
        t_big.elapsed()
    );
}

#[test]
fn broken_hyphen_inline_ordinals_footnote_reading_order_and_cache_parity() {
    use crate::edit::{ChangeOccurrence, ReplaceOptions, SampleWindow};
    use crate::model::{AssetId, Block, ImageSpec, Inline};
    use crate::spell::review::SegmentScanOptions;

    let (dict, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-us",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();

    // Chapter 1:
    // - Clean broken hyphen (`para- graph`) -> `whole_word_replaceable == true` + inline fixable.
    // - Paragraph with inline footnote + nested footnote sharing the same typo `typoo`
    //   so reading order is: [0] host "First typoo", [1] outer note "note typoo",
    //   [2] nested note "inner typoo", [3] host "tail typoo".
    // - Shared caption image placed here first (so Chapter 2's blockquote skips its duplicate).
    // Chapter 2:
    // - BlockQuote starting with duplicate shared-caption image followed by prose `ghoste`,
    //   verifying `seg_slot` snippet extraction stays invariant across handled_overrides.
    // - Broken hyphen collision (`sub-para- graph` alongside `para- graph`) tested separately.
    let mut work = sample_work(vec![
        (
            "Chapter One",
            vec![
                para("A clean para- graph waits here."),
                Block::Paragraph {
                    content: vec![
                        Inline::Text("First typoo before".into()),
                        Inline::Footnote(vec![
                            Inline::Text("note typoo ".into()),
                            Inline::Footnote(vec![Inline::Text("inner typoo".into())]),
                            Inline::Text(" end".into()),
                        ]),
                        Inline::Text(" tail typoo done.".into()),
                    ],
                    align: None,
                },
                Block::Image {
                    asset_id: AssetId("shared".into()),
                    alt: String::new(),
                    caption: None,
                },
            ],
        ),
        (
            "Chapter Two",
            vec![Block::BlockQuote(vec![
                Block::Image {
                    asset_id: AssetId("shared".into()),
                    alt: String::new(),
                    caption: None,
                },
                para("Only ghoste sits after the duplicate image."),
            ])],
        ),
    ]);
    work.assets.items.insert(
        AssetId("shared".into()),
        crate::model::Asset::new("image/png", vec![1, 2, 3]),
    );

    let mut session = session_with_work(work);
    session.set_active_dictionary(dict);
    session
        .project_mut_preserving_work()
        .unwrap()
        .image_overrides
        .insert(
            AssetId("shared".into()),
            ImageSpec {
                caption_override: Some("Shared caption".into()),
                ..Default::default()
            },
        );

    // 1. Deferred group list keeps BrokenHyphen auto-suggestion (`paragraph`), omits eager Hunspell
    //    suggestions and eager `whole_word_replaceable`.
    let deferred = session
        .review_words(&WordReviewOptions {
            defer_group_details: true,
            ..Default::default()
        })
        .unwrap();
    let bh = deferred
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::BrokenHyphen)
        .expect("broken hyphen group");
    assert_eq!(bh.word, "para- graph");
    assert_eq!(bh.suggestions, vec!["paragraph"]);
    assert!(!bh.whole_word_replaceable);

    let typoo_deferred = deferred
        .groups
        .iter()
        .find(|g| g.key == "typoo")
        .expect("typoo deferred");
    assert!(typoo_deferred.suggestions.is_empty());
    assert!(!typoo_deferred.whole_word_replaceable);

    // 2. `list_word_occurrences` hits the session snapshot cache and resolves authoritative
    //    `suggestions`, `whole_word_replaceable`, and reading-order `change_ordinal`.
    let scan_opts = SegmentScanOptions {
        include_artifacts: true,
        include_source_markers: true,
        include_unknown_words: true,
    };
    let bh_occ = session
        .list_word_occurrences(None, &bh.key, bh.reason, scan_opts, 0, 25)
        .unwrap();
    assert_eq!(bh_occ.word, "para- graph");
    assert_eq!(bh_occ.suggestions, vec!["paragraph"]);
    assert!(bh_occ.whole_word_replaceable);
    assert!(bh_occ.acceptable);
    assert_eq!(bh_occ.items.len(), 1);
    assert_eq!(bh_occ.items[0].change_ordinal, Some(0));

    let typoo_occ = session
        .list_word_occurrences(
            None,
            "typoo",
            WordReviewReason::UnknownWord,
            scan_opts,
            0,
            25,
        )
        .unwrap();
    assert!(typoo_occ.whole_word_replaceable);
    assert_eq!(typoo_occ.total, 4);
    // Verify true reading order across host + outer footnote + nested footnote + trailing host!
    assert_eq!(
        typoo_occ
            .items
            .iter()
            .map(|i| i.change_ordinal)
            .collect::<Vec<_>>(),
        vec![Some(0), Some(1), Some(2), Some(3)]
    );
    assert!(typoo_occ.items[0].before.contains("First "));
    assert!(typoo_occ.items[1].before.contains("note "));
    assert!(typoo_occ.items[2].before.contains("inner "));
    assert!(typoo_occ.items[3].before.contains("tail "));

    // 3. Verify BlockQuote snippet extraction after skipped duplicate shared image (`ghoste`)
    //    matches both from cold scan and from warm cache!
    let ghoste_occ = session
        .list_word_occurrences(
            None,
            "ghoste",
            WordReviewReason::UnknownWord,
            scan_opts,
            0,
            25,
        )
        .unwrap();
    assert_eq!(ghoste_occ.items.len(), 1);
    assert!(
        ghoste_occ.items[0].before.contains("Only ")
            && ghoste_occ.items[0].after.contains(" sits after"),
        "blockquote slot shifted: {:?}",
        ghoste_occ.items[0]
    );

    // 4. Scope permutation `[2, 1]` vs `[1, 2]` returns identical cached reports.
    let perm_a = session
        .review_words(&WordReviewOptions {
            scope_node_ids: Some(vec![NodeId(2), NodeId(1)]),
            ..Default::default()
        })
        .unwrap();
    let perm_b = session
        .review_words(&WordReviewOptions {
            scope_node_ids: Some(vec![NodeId(1), NodeId(2)]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(perm_a, perm_b);

    // 5. Replacing ONLY occurrence #2 (nested footnote `inner typoo`) via its returned
    //    `ChangeOccurrence` replaces ONLY that nested footnote occurrence and leaves #0, #1, #3 intact!
    let target = &typoo_occ.items[2];
    let occ = ChangeOccurrence {
        node_id: target.node_id,
        block_index: target.block_index,
        ordinal: target.change_ordinal.expect("change_ordinal"),
    };
    let rep = session
        .replace_text_with_version(
            None,
            &typoo_occ.word,
            "typo",
            &ReplaceOptions {
                case_sensitive: false,
                whole_word: true,
                regex: false,
                include_titles: true,
                samples: SampleWindow {
                    limit: 0,
                    ..Default::default()
                },
                caption_placements: false,
                own_only: false,
                skip: None,
                only: Some(vec![occ]),
            },
            false,
            Some(typoo_occ.state_version),
        )
        .unwrap();
    assert_eq!(rep.replacements, 1);

    // After edit (new state_version), cache invalidates automatically and remaining 3 occurrences
    // are `First`, `note`, and `tail` (nested `inner` is gone!).
    let after_typoo = session
        .list_word_occurrences(
            None,
            "typoo",
            WordReviewReason::UnknownWord,
            scan_opts,
            0,
            25,
        )
        .unwrap();
    assert_eq!(after_typoo.total, 3);
    assert!(after_typoo.items[0].before.contains("First "));
    assert!(after_typoo.items[1].before.contains("note "));
    assert!(after_typoo.items[2].before.contains("tail "));

    // 6. Replace the BrokenHyphen `para- graph` -> `paragraph` via its `change_ordinal`!
    let bh_after = session
        .list_word_occurrences(
            None,
            "para- graph",
            WordReviewReason::BrokenHyphen,
            scan_opts,
            0,
            25,
        )
        .unwrap();
    let bh_occ_item = &bh_after.items[0];
    let bh_rep = session
        .replace_text_with_version(
            None,
            &bh_after.word,
            &bh_after.suggestions[0],
            &ReplaceOptions {
                case_sensitive: false,
                whole_word: true,
                regex: false,
                include_titles: true,
                samples: SampleWindow {
                    limit: 0,
                    ..Default::default()
                },
                caption_placements: false,
                own_only: false,
                skip: None,
                only: Some(vec![ChangeOccurrence {
                    node_id: bh_occ_item.node_id,
                    block_index: bh_occ_item.block_index,
                    ordinal: bh_occ_item.change_ordinal.unwrap(),
                }]),
            },
            false,
            Some(bh_after.state_version),
        )
        .unwrap();
    assert_eq!(bh_rep.replacements, 1);
    let post_fix = session.review_words(&WordReviewOptions::default()).unwrap();
    assert!(
        !post_fix
            .groups
            .iter()
            .any(|g| g.reason == WordReviewReason::BrokenHyphen),
        "para- graph should be gone after inline replacement"
    );

    // 7. Negative guard: BrokenHyphen colliding with `sub-para- graph` MUST remain
    //    `whole_word_replaceable == false` because whole-word search over-matches `sub-para- graph`!
    let collide_work = sample_work(vec![(
        "Ch 1",
        vec![para("A para- graph next to sub-para- graph.")],
    )]);
    let collide_session = session_with_work(collide_work);
    let collide_rep = collide_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    let collide_bh = collide_rep
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::BrokenHyphen)
        .expect("para- graph");
    assert_eq!(collide_bh.count, 1);
    assert!(
        !collide_bh.whole_word_replaceable,
        "BrokenHyphen colliding with sub-para- graph must not certify whole_word_replaceable"
    );

    // 8. In-place `on_words_accepted` cache update matches a fresh uncached scan bit-for-bit
    //    for both regular spellings (fast path) and broken-hyphen spellings (`"- "` fallback).
    let (dict2, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-us",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();
    let cache_work = sample_work(vec![(
        "Ch 1",
        vec![para(
            "A ghoste and typoo with etext and para- graph and moon- light.",
        )],
    )]);
    let mut cached_session = session_with_work(cache_work.clone());
    cached_session.set_active_dictionary(dict2);
    // Warm the snapshot cache + one group's detail entry.
    let _ = cached_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    // Accept a regular unknown word (`ghoste`) -> fast-updates snapshot in-place.
    let ver1 = cached_session.state_version();
    cached_session
        .accept_words(&["ghoste".into()], Some(ver1))
        .unwrap();
    let cached_after_word = cached_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    // Compare against a fresh cold session on the exact same live state and dictionary:
    let (dict3, _) = admit_and_parse_dictionary(
        MINI_EN_AFF.as_bytes(),
        MINI_EN_DIC.as_bytes(),
        "en-us",
        "English",
        Some("en-US"),
        None,
        None,
    )
    .unwrap();
    let mut cold_session = session_with_work(cache_work);
    cold_session.set_active_dictionary(dict3);
    let cold_ver = cold_session.state_version();
    cold_session
        .accept_words(&["ghoste".into()], Some(cold_ver))
        .unwrap();
    let cold_after_word = cold_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    assert_eq!(cached_after_word.groups, cold_after_word.groups);
    assert_eq!(
        cached_after_word.total_occurrences,
        cold_after_word.total_occurrences
    );
    assert_eq!(
        cached_after_word.artifact_groups,
        cold_after_word.artifact_groups
    );
    assert_eq!(
        cached_after_word.unknown_groups,
        cold_after_word.unknown_groups
    );
    assert_eq!(
        cached_after_word.total_words_scanned,
        cold_after_word.total_words_scanned
    );
    // Accepting a broken hyphen (`para- graph`) containing `"- "` falls back to a full rescan
    // so broken-hyphen masking stays exact.
    let ver2 = cached_session.state_version();
    cached_session
        .accept_words(&["para- graph".into()], Some(ver2))
        .unwrap();
    let ver2_cold = cold_session.state_version();
    cold_session
        .accept_words(&["para- graph".into()], Some(ver2_cold))
        .unwrap();
    assert_eq!(
        cached_session
            .review_words(&WordReviewOptions::default())
            .unwrap()
            .groups,
        cold_session
            .review_words(&WordReviewOptions::default())
            .unwrap()
            .groups
    );

    // 9. No-op `clear_active_dictionary()` when no dictionary is active must preserve the cached
    //    snapshot (matching Local Native repeated scan-only requests).
    let mut noop_clear = session_with_work(sample_work(vec![("Ch 1", vec![para("A l0ve typo.")])]));
    let _ = noop_clear
        .review_words(&WordReviewOptions {
            include_unknown_words: false,
            defer_group_details: true,
            ..Default::default()
        })
        .unwrap();
    assert!(noop_clear.lock_word_review_cache().has_snapshot());
    noop_clear.clear_active_dictionary();
    assert!(
        noop_clear.lock_word_review_cache().has_snapshot(),
        "no-op clear_active_dictionary must not evict cached scan-only snapshot"
    );

    // 10. Encounter-order-independent `BrokenHyphen` suggestion matches `word` casing (so an early
    //     ALL-CAPS heading `PARA- GRAPH` never overrides lowercase `paragraph` for lowercase body hits),
    //     and a footnote after trailing whitespace (`para- [fn]graph`) never fabricates a BrokenHyphen.
    let casing_work = sample_work(vec![(
        "Ch 1",
        vec![
            para("PARA- GRAPH starts here."),
            para("Then para- graph and para- graph follow."),
            Block::Paragraph {
                content: vec![
                    Inline::Text("para- ".into()),
                    Inline::Footnote(vec![Inline::Text("note".into())]),
                    Inline::Text("graph".into()),
                ],
                align: None,
            },
        ],
    )]);
    let casing_session = session_with_work(casing_work);
    let casing_rep = casing_session
        .review_words(&WordReviewOptions::default())
        .unwrap();
    let bh_casing = casing_rep
        .groups
        .iter()
        .find(|g| g.reason == WordReviewReason::BrokenHyphen)
        .expect("broken hyphen");
    assert_eq!(bh_casing.word, "para- graph");
    assert_eq!(bh_casing.suggestions, vec!["paragraph"]);
    assert_eq!(
        bh_casing.count, 3,
        "footnote after trailing whitespace must not bridge into a fourth BrokenHyphen"
    );

    // 11. `has_shared_caption` is true when a group touches a shared `caption_override` and false
    //     for ordinary prose-only groups.
    let mut shared_cap_work = sample_work(vec![
        (
            "Ch 1",
            vec![Block::Image {
                asset_id: AssetId("fig_shared".into()),
                alt: String::new(),
                caption: None,
            }],
        ),
        (
            "Ch 2",
            vec![Block::BlockQuote(vec![
                Block::Image {
                    asset_id: AssetId("fig_shared".into()),
                    alt: String::new(),
                    caption: None,
                },
                para("A l0ve story and a 1t prose hit."),
            ])],
        ),
    ]);
    shared_cap_work.assets.items.insert(
        AssetId("fig_shared".into()),
        crate::model::Asset::new("image/png", vec![1, 2]),
    );
    let mut shared_cap_session = session_with_work(shared_cap_work);
    shared_cap_session
        .project_mut_preserving_work()
        .unwrap()
        .image_overrides
        .insert(
            AssetId("fig_shared".into()),
            ImageSpec {
                caption_override: Some("The l0ve caption".into()),
                ..Default::default()
            },
        );
    let occ_shared = shared_cap_session
        .list_word_occurrences(None, "l0ve", WordReviewReason::MixedDigit, scan_opts, 0, 25)
        .unwrap();
    assert!(occ_shared.whole_word_replaceable);
    assert!(occ_shared.has_shared_caption);
    let occ_plain = shared_cap_session
        .list_word_occurrences(None, "1t", WordReviewReason::MixedDigit, scan_opts, 0, 25)
        .unwrap();
    assert!(occ_plain.whole_word_replaceable);
    assert!(!occ_plain.has_shared_caption);

    // The caption is shared with an excluded chapter. The adjacent prose still has a
    // verified address, even when the editor counts the earlier placement instead.
    shared_cap_session
        .execute(CoreCommand::SetNodesExcluded(
            crate::command::SetNodesExcludedArgs {
                node_ids: vec![NodeId(1)],
                excluded: true,
                expected_state_version: None,
            },
        ))
        .unwrap();
    let mixed = shared_cap_session
        .list_word_occurrences(None, "l0ve", WordReviewReason::MixedDigit, scan_opts, 0, 25)
        .unwrap();
    assert!(!mixed.whole_word_replaceable);
    assert!(mixed.replacement_skip.is_empty());
    assert_eq!(mixed.items[0].change_ordinal, None);
    assert_eq!(mixed.items[0].inspect_ordinal, Some(0));
    assert_eq!(mixed.items[1].change_ordinal, Some(0));
}

mod targets;

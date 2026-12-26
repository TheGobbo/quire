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
18
book/S
chapter/S
paragraph/S
ghost/S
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
    assert_eq!(validate_dictionary_id("en-US").unwrap(), "en-US");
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
    assert_eq!(report.dictionary_id.as_deref(), Some("en-US"));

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
fn review_words_rejects_pre_typeset_pdf_sources() {
    let pdf = generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    let mut session = QuireSession::new();
    session.import_pdf(Some("scan.pdf"), pdf).unwrap();
    let err = session
        .review_words(&WordReviewOptions::default())
        .unwrap_err();
    assert!(matches!(err, SessionError::UnsupportedForPdf(_)));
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
            "en-US" => ("color", "colour"),
            "en-GB" => ("colour", "color"),
            "pt-BR" => ("encadernação", "encadernacao"),
            "es" => ("encuadernación", "espanol"),
            "fr" => ("l'homme", "francais"),
            "de-DE" => ("Buchbinderei", "Buchbindrei"),
            other => panic!("unexpected starter pack {other}"),
        };
        assert!(loaded.check(good), "{id} should accept {good}");
        assert!(!loaded.check(bad), "{id} should reject {bad}");
    }
}

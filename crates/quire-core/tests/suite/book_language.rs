//! The language a book is set in: the manuscript's own, or the one its binder chose.

use std::collections::BTreeSet;

use quire_core::archive::export_project_archive;
use quire_core::error::SessionError;
use quire_core::export::{
    ApplyPresetArgs, ExportManuscriptArgs, ExportManuscriptFormat, ExportPresetArgs, ExportScope,
};
use quire_core::model::{
    Block, Inline, LiteraryNode, NodeId, NodeKind, Project, ProjectSource, Work, WorkMetadata,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::structure::{PhysicalSplitSpec, set_physical_splits_with_pattern};
use quire_core::typeset::{
    compile_document_with_library, generate_typst_source, project_needs_cjk_fonts,
    typography_patch_needs_cjk_fonts,
};

use typst::utils::LazyHash;
use typst::{Library, LibraryExt};

use crate::common;

const WORD: &str = "provavelmente";

fn leaf(id: u32, title: &str, text: &str) -> LiteraryNode {
    LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: title.into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(text.into())])],
        children: Vec::new(),
    }
}

/// Two untitled parts of one untitled chapter each, bound as two books.
fn two_books(language: Option<&str>, pattern: Option<&str>) -> QuireSession {
    let part = |id, text| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: String::new(),
        blocks: Vec::new(),
        children: vec![leaf(id + 1, "", text)],
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Contos".into(),
            language: language.map(String::from),
            ..Default::default()
        },
        tree: vec![part(1, "He said \"yes\"."), part(3, "She said \"no\".")],
        ..Default::default()
    };
    let specs = [2, 4].map(|id| PhysicalSplitSpec {
        title: "Contos".into(),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(id)],
        include_toc: Some(true),
        toc: None,
    });
    let mut project = Project::from_work(work);
    set_physical_splits_with_pattern(&mut project, specs.to_vec(), pattern).unwrap();
    let mut session = QuireSession::new();
    session
        .load_project_archive(&export_project_archive(&project).unwrap())
        .unwrap();
    session
}

fn set_language(
    session: &mut QuireSession,
    volume_id: u32,
    language: Option<&str>,
) -> Result<(), SessionError> {
    session
        .set_typography(
            volume_id,
            TypographyPatch {
                language: Some(language.map(String::from)),
                ..Default::default()
            },
        )
        .map(drop)
}

fn book_source(session: &QuireSession, volume_id: u32) -> String {
    let project = session.project().unwrap();
    let work = project.work().unwrap();
    let book = project.volume(volume_id).unwrap();
    let node = work.find_node(book.node_ids[0]).unwrap();
    generate_typst_source(
        work,
        book,
        &[node],
        &Default::default(),
        &Default::default(),
    )
}

/// The first halves of [`WORD`] wherever Typst broke it at the end of a line.
fn breaks(source: Option<&str>, chosen: Option<&str>) -> BTreeSet<String> {
    let work = Work {
        metadata: WorkMetadata {
            title: "Contos".into(),
            language: source.map(String::from),
            ..Default::default()
        },
        // Words between the long one move its place on the line, so each break gets its turn.
        tree: vec![leaf(
            1,
            "Um",
            &(0..400)
                .map(|n| format!("{WORD} {} ", "a".repeat(n % 11 + 1)))
                .collect::<String>(),
        )],
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    let book = &mut project.volumes[0];
    book.layout.language = chosen.map(String::from);
    book.layout.hyphenate = true;
    book.layout.trim_width_mm = 80.0;
    book.layout.include_title_page = false;
    let ProjectSource::Literary(work) = &project.source else {
        unreachable!()
    };
    let (document, _, _) = compile_document_with_library(
        work,
        &project.volumes[0],
        &common::load_test_font().unwrap(),
        &LazyHash::new(Library::default()),
        &Default::default(),
        &Default::default(),
        &project.volumes[0].imposition,
    )
    .unwrap();
    document
        .pages()
        .iter()
        .flat_map(|page| common::extract_frame_lines(&page.frame, 0.0, 700.0))
        .filter_map(|line| {
            let broken = line.text.strip_suffix('\u{ad}')?;
            let piece = broken.split_whitespace().next_back()?;
            WORD.starts_with(piece).then(|| piece.to_string())
        })
        .collect()
}

#[test]
fn a_book_breaks_words_by_its_language_whatever_names_it() {
    let portuguese: BTreeSet<String> = ["pro", "prova", "provavel"].map(String::from).into();
    for tag in ["pt", "pt-BR", "pt_br", "por", "POR-br"] {
        assert_eq!(breaks(Some(tag), None), portuguese, "manuscript says {tag}");
    }
    let unnamed = breaks(None, None);
    assert_ne!(unnamed, portuguese, "nothing names the language");
    assert_eq!(unnamed, breaks(Some("en"), None));
    assert!(
        breaks(Some("vi"), None).is_empty(),
        "Typst has no patterns for Vietnamese"
    );
    for source in [None, Some("en"), Some("vi")] {
        assert_eq!(breaks(source, Some("pt-BR")), portuguese, "{source:?}");
    }
}

#[test]
fn a_chosen_language_is_canonical_reversible_and_archived() {
    let mut session = two_books(Some("vi"), None);
    let language = |session: &QuireSession| {
        let settings = session.get_volume_settings(1).unwrap();
        let status = settings.language.unwrap();
        (
            settings.layout.language,
            status.automatic,
            status.typeset,
            status.hyphenates,
        )
    };
    let automatic = (None, "vi".to_string(), "vi".to_string(), false);
    let chosen = (
        Some("pt-BR".to_string()),
        "vi".to_string(),
        "pt".to_string(),
        true,
    );
    assert_eq!(language(&session), automatic);

    set_language(&mut session, 1, Some(" por_br ")).unwrap();
    assert_eq!(language(&session), chosen);
    session.undo().unwrap();
    assert_eq!(language(&session), automatic);
    session.redo().unwrap();

    let archive = session.export_project_archive().unwrap();
    session.load_project_archive(&archive).unwrap();
    assert_eq!(language(&session), chosen);
    assert_eq!(
        session.project().unwrap().volumes[1].layout.language,
        None,
        "the other book keeps the manuscript's language"
    );

    for cleared in [None, Some("  ")] {
        set_language(&mut session, 1, Some("pt-BR")).unwrap();
        set_language(&mut session, 1, cleared).unwrap();
        assert_eq!(language(&session), automatic);
    }

    let before = session.project().unwrap().volumes.clone();
    for bad in ["Portuguese", "p", "pt--BR", "pt-BR\" + panic()"] {
        let error = set_language(&mut session, 1, Some(bad)).unwrap_err();
        assert!(error.to_string().contains("language"), "{bad}: {error}");
        assert_eq!(session.project().unwrap().volumes, before, "{bad}");
    }
}

#[test]
fn each_book_prints_labels_contents_and_subtitle_in_its_own_language() {
    let mut session = two_books(None, Some("{volume} ({n})"));
    for (id, language) in [(1, "pt-BR"), (2, "de")] {
        set_language(&mut session, id, Some(language)).unwrap();
    }

    let check = |session: &QuireSession, id: u32, code, part: &str, chapter: &str, contents| {
        let source = book_source(session, id);
        assert!(source.contains(&format!("lang: \"{code}\"")), "{source}");
        assert!(source.contains(contents), "{source}");
        assert!(source.contains(chapter), "{source}");
        let settings = session.get_volume_settings(id).unwrap();
        assert_eq!(settings.default_toc_title, contents);
        let book = session.project().unwrap().volume(id).unwrap();
        assert_eq!(book.subtitle, Some(format!("{part} ({id})")));
        assert_eq!(
            session
                .read_chapter(book.node_ids[0], 0, 1)
                .unwrap()
                .display_title
                .as_deref(),
            Some(chapter)
        );
    };
    check(&session, 1, "pt", "Parte 1", "Capítulo 1", "Sumário");
    check(&session, 2, "de", "Teil 2", "Kapitel 2", "Inhalt");

    set_language(&mut session, 2, None).unwrap();
    check(&session, 2, "en", "Part 2", "Chapter 2", "Contents");
    session.undo().unwrap();
    check(&session, 2, "de", "Teil 2", "Kapitel 2", "Inhalt");

    // A new partition keeps each book's settings, so its generated line must match them.
    let specs = session
        .project()
        .unwrap()
        .volumes
        .iter()
        .map(|book| PhysicalSplitSpec {
            title: book.title.clone(),
            subtitle: None,
            author_line: None,
            node_ids: book.node_ids.clone(),
            include_toc: None,
            toc: None,
        })
        .collect();
    session
        .set_physical_splits_with_options(specs, Some("{volume} ({n})"), None)
        .unwrap();
    check(&session, 1, "pt", "Parte 1", "Capítulo 1", "Sumário");
    check(&session, 2, "de", "Teil 2", "Kapitel 2", "Inhalt");
}

#[test]
fn smart_quotes_and_exports_follow_the_chosen_language() {
    let mut session = two_books(Some("en"), None);
    set_language(&mut session, 2, Some("de")).unwrap();
    session.apply_smart_typography(None, false).unwrap();
    let text = |id| {
        session.read_chapter(NodeId(id), 0, 1).unwrap().blocks[0]
            .text
            .clone()
    };
    assert_eq!(text(2), "He said “yes”.");
    assert_eq!(text(4), "She said „no“.");

    for (volume_id, language) in [(1, "en"), (2, "de")] {
        let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown);
        args.scope = ExportScope::Volume;
        args.volume_id = Some(volume_id);
        let markdown = String::from_utf8(session.export_manuscript(&args).unwrap().bytes).unwrap();
        let named = markdown
            .lines()
            .find(|line| line.starts_with("lang"))
            .unwrap_or_else(|| panic!("{markdown}"));
        assert!(named.contains(language), "{named}");
    }
}

#[test]
fn a_preset_neither_carries_nor_clears_the_book_language() {
    let mut session = two_books(Some("en"), None);
    set_language(&mut session, 1, Some("pt-BR")).unwrap();
    let preset = session.export_preset(&ExportPresetArgs::default()).unwrap();
    assert!(
        !preset.preset_json.contains("pt-BR"),
        "{}",
        preset.preset_json
    );
    session
        .apply_preset(&ApplyPresetArgs {
            preset_json: preset.preset_json,
            volume_id: None,
            apply_direction: true,
        })
        .unwrap();
    let languages: Vec<_> = session
        .project()
        .unwrap()
        .volumes
        .iter()
        .map(|book| book.layout.language.as_deref())
        .collect();
    assert_eq!(languages, [Some("pt-BR"), None]);
}

#[test]
fn a_chosen_cjk_language_asks_for_its_fonts() {
    let mut session = two_books(Some("en"), None);
    assert!(!project_needs_cjk_fonts(session.project().unwrap()));
    for (language, needed) in [("zh-Hant", true), ("pt-BR", false)] {
        let patch = TypographyPatch {
            language: Some(Some(language.into())),
            ..Default::default()
        };
        assert_eq!(typography_patch_needs_cjk_fonts(&patch), needed);
        session.set_typography(2, patch).unwrap();
        assert_eq!(project_needs_cjk_fonts(session.project().unwrap()), needed);
    }
}

#[test]
fn a_book_added_by_append_is_set_in_its_own_language_until_one_is_chosen() {
    use quire_core::importer::{AppendOptions, ImporterRegistry};
    use quire_core::diagnostics::WarningDetail;
    let registry = ImporterRegistry::new().with_builtin_text_importers();
    for as_new_book in [true, false] {
        let mut session = two_books(Some("pt"), None);
        for id in [1, 2] {
            set_language(&mut session, id, Some("pt-BR")).unwrap();
        }
        session
            .append_manuscript_with_registry(
                &registry,
                Some("lettre.md"),
                b"---\ntitle: Lettre\nlang: fr\n---\n\n# Lettre\n\nBonjour le monde.\n".to_vec(),
                AppendOptions {
                    new_volume_title: as_new_book.then(|| "Lettre".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let chosen: Vec<_> = session
            .project()
            .unwrap()
            .volumes
            .iter()
            .map(|book| book.layout.language.clone())
            .collect();
        let pt = Some("pt-BR".to_string());
        let expected = if as_new_book {
            vec![pt.clone(), pt, None]
        } else {
            vec![pt.clone(), pt]
        };
        assert_eq!(chosen, expected);
        // Languages that differ stay reported while any book still follows the manuscript.
        let reported = session
            .inspect_structure(0, 10)
            .unwrap()
            .structured_import_warnings
            .iter()
            .any(|w| {
                matches!(
                    w.detail,
                    Some(WarningDetail::CombineLanguageMismatch { .. })
                )
            });
        assert_eq!(reported, as_new_book);
    }
}

#[test]
fn direction_warnings_use_the_language_each_book_is_set_in() {
    let mut session = two_books(Some("en"), None);
    let rtl_books = |session: &QuireSession| {
        let report = session.inspect_structure(0, 10).unwrap();
        report
            .warnings
            .iter()
            .filter(|w| w.contains("is right-to-left"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(rtl_books(&session).is_empty());
    set_language(&mut session, 2, Some("he")).unwrap();
    let warnings = rtl_books(&session);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("'he'") && warnings[0].contains("volume 2"));
}

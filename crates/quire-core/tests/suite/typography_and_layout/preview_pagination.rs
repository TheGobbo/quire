use std::collections::BTreeMap;

use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    AssetStore, Block, ChapterStart, DEFAULT_PAPER_CALIPER_MM, Inline, LayoutSpec, LiteraryNode,
    NodeId, NodeKind, PhysicalBook, TocConfig, Work, WorkMetadata,
};
use quire_core::session::{ChapterOverridePatch, ImpositionPatch, TocPatch, TypographyPatch};
use quire_core::typeset::PreviewFormat;

use crate::common;

#[test]
fn sliding_window_preview_keep_with_next_and_compile_limit_override() {
    use quire_core::session::TypographyPatch;
    use quire_core::typeset::PreviewFormat;

    // Long chapter spanning 8+ pages + a second excluded boilerplate chapter.
    let long_para = Block::paragraph(vec![Inline::Text(
        "Craft bookbinding combines careful typographic rhythm with durable sewn signatures that open flat on the reading table. "
            .repeat(6),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Bindery Craft".into(),
            authors: vec!["Master Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter I".into(),
                blocks: (0..26).map(|_| long_para.clone()).collect(),
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "About the Publisher".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Published by the Press.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    // Assign only Chapter I to Vol 1 so Node 2 is excluded from print.
    session
        .set_physical_splits(vec![quire_core::structure::PhysicalSplitSpec {
            title: "Bindery Craft".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        }])
        .unwrap();

    // 1. Sliding-window preview: window 0 (pages 1..=3) vs window 1 (pages 4..=6).
    let w0 = session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 0, false, PreviewFormat::Svg)
        .expect("window 0");
    assert_eq!(w0.page_offset, 0);
    assert_eq!(w0.rendered_pages, 3);
    assert!(w0.total_chapter_pages >= 6);
    assert!(w0.truncated);

    let w1 = session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 3, false, PreviewFormat::Svg)
        .expect("window 1");
    assert_eq!(w1.page_offset, 3);
    assert_eq!(w1.rendered_pages, 3);
    assert_ne!(
        w0.svgs[0], w1.svgs[0],
        "second window must render later pages"
    );

    // Both preview entry points reject a page count outside the shared bound with a typed range.
    let bound = quire_core::model::bounds::BOUNDS.preview_pages;
    for kind in [None, Some(quire_core::typeset::PreviewPageKind::TitlePage)] {
        for max_pages in [bound.min - 1, bound.max + 1] {
            let err = session
                .preview_chapter_with_page_kind(
                    1,
                    Some(NodeId(1)),
                    max_pages,
                    0,
                    false,
                    PreviewFormat::Svg,
                    kind,
                )
                .expect_err("page count outside the preview bound");
            let quire_core::error::SessionError::OutOfRange(range) = err else {
                panic!("expected a typed range, got {err:?}");
            };
            assert_eq!(range.field, "max_pages");
            assert_eq!((range.min, range.max), (bound.min as f64, bound.max as f64));
            assert_eq!(range.got, max_pages as f64);
        }
    }

    // 2. Excluded chapter can be previewed when allow_unassigned = true (rejected when false).
    assert!(
        session
            .preview_chapter_window(1, Some(NodeId(2)), 2, 0, false, PreviewFormat::Svg)
            .is_err()
    );
    let ex_prev = session
        .preview_chapter_window(1, Some(NodeId(2)), 2, 0, true, PreviewFormat::Svg)
        .expect("preview excluded chapter");
    assert_eq!(ex_prev.node_id, NodeId(2));
    assert_eq!(ex_prev.rendered_pages, 1);

    // 3. Per-block keep_with_next compiles cleanly and remaps indices when an earlier block is deleted.
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![2, 5]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("set keep_with_next_blocks");
    let view = session.get_volume_settings(1).unwrap();
    let kept = view.layout.keep_with_next_blocks.get(&NodeId(1)).unwrap();
    assert!(kept.contains(&2) && kept.contains(&5));

    // Delete block 1 -> indices shift down to [1, 4].
    session.delete_blocks(NodeId(1), &[1]).unwrap();
    let view_after = session.get_volume_settings(1).unwrap();
    let kept_after = view_after
        .layout
        .keep_with_next_blocks
        .get(&NodeId(1))
        .unwrap();
    assert!(kept_after.contains(&1) && kept_after.contains(&4));

    // Uncompiled single-page & 1-sheet test print work directly from chapter preview.
    let test_1p = session
        .export_test_print_pdf(1, Some(NodeId(1)), 2, false)
        .expect("uncompiled 1-page test print");
    assert_eq!(
        lopdf::Document::load_mem(&test_1p)
            .unwrap()
            .get_pages()
            .len(),
        1
    );
    let test_sheet = session
        .export_test_print_pdf(1, Some(NodeId(1)), 2, true)
        .expect("uncompiled 1-sheet imposed test print");
    assert_eq!(
        lopdf::Document::load_mem(&test_sheet)
            .unwrap()
            .get_pages()
            .len(),
        2
    );

    // 4. Single-volume compile limit override setter round-trip + proportional word cap + unlimited compile.
    assert_eq!(session.max_compile_pages_override(), None);
    session.set_max_compile_pages_override(Some(200));
    let (eff_words, eff_pages) = session.effective_compile_limits_info();
    assert_eq!(
        (eff_pages, eff_words),
        (200, 60_000),
        "finite override below profile default lowers page cap and scales words proportionally"
    );
    session.set_max_compile_pages_override(Some(0));
    assert_eq!(session.max_compile_pages_override(), Some(0));
    assert_eq!(
        session.effective_compile_limits_info(),
        (usize::MAX, usize::MAX)
    );
    let diag = session
        .compile_and_inspect(1)
        .expect("compile with unlimited override");
    assert!(diag.total_pages >= 6);

    // 5. Single-page test print of a compiled Typst book prunes ALL other /Page objects
    //    (must strip catalog /Names -> /Dests so Typst chapter labels don't pull the full book in).
    let compiled_1p = session
        .export_test_print_pdf(1, None, 2, false)
        .expect("compiled 1-page test print");
    let compiled_1p_doc = lopdf::Document::load_mem(&compiled_1p).unwrap();
    let total_page_objs = compiled_1p_doc
        .objects
        .values()
        .filter(|obj| {
            obj.as_dict()
                .ok()
                .and_then(|d| d.get(b"Type").ok())
                .and_then(|t| t.as_name().ok())
                == Some(b"Page")
        })
        .count();
    assert_eq!(
        total_page_objs, 1,
        "single-page test print must contain exactly 1 /Page object after pruning, got {total_page_objs}"
    );

    // 6. Explicit node_id takes precedence over compiled_cache even for excluded chapters.
    let ex_1p = session
        .export_test_print_pdf(1, Some(NodeId(2)), 1, false)
        .expect("excluded chapter explicit test print");
    assert_eq!(
        lopdf::Document::load_mem(&ex_1p).unwrap().get_pages().len(),
        1
    );
    assert!(
        session
            .export_test_print_pdf(1, Some(NodeId(2)), 5, false)
            .is_err(),
        "page 5 of 1-page excluded Node 2 must error instead of reading compiled Vol 1 page 5"
    );

    // 7. Invalid keep_with_next block index is rejected, and valid index emits `sticky: true`.
    let mut bad_kwn = BTreeMap::new();
    bad_kwn.insert(NodeId(1), Some(vec![99_999]));
    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    keep_with_next_blocks: bad_kwn,
                    ..Default::default()
                },
            )
            .is_err(),
        "out-of-bounds keep_with_next index must be rejected"
    );
    let proj = session.project().unwrap();
    let vol_nodes: Vec<&LiteraryNode> = proj.volumes[0]
        .node_ids
        .iter()
        .filter_map(|&id| proj.work().unwrap().find_node(id))
        .collect();
    let generated_markup = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        &proj.volumes[0],
        &vol_nodes,
        &std::collections::HashMap::new(),
        &BTreeMap::new(),
    );
    assert!(
        generated_markup.contains("#block(sticky: true,"),
        "generated Typst markup must emit #block(sticky: true, ...) for keep_with_next_blocks"
    );

    // 8. Only a deliberate split change removes a book. The survivor keeps its typography.
    let mut splits = vec![
        quire_core::structure::PhysicalSplitSpec {
            title: "Vol One".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        },
        quire_core::structure::PhysicalSplitSpec {
            title: "Vol Two".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(2)],
            include_toc: None,
            toc: None,
        },
    ];
    session.set_physical_splits(splits.clone()).unwrap();
    session
        .set_typography(
            2,
            TypographyPatch {
                font_size_pt: Some(13.5),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        session
            .update_node(NodeId(1), None, None, Some(true))
            .is_err()
    );
    splits.remove(0);
    session.set_physical_splits(splits).unwrap();
    session
        .update_node(NodeId(1), None, None, Some(true))
        .unwrap();
    let surviving = session.get_volume_settings(1).unwrap();
    assert_eq!(surviving.title, "Vol Two");
    assert!(
        (surviving.layout.font_size_pt - 13.5).abs() < 1e-6,
        "surviving Vol Two must retain its own 13.5pt font size, got {}",
        surviving.layout.font_size_pt
    );
    assert!(
        session
            .update_node(NodeId(2), None, None, Some(true))
            .is_err(),
        "cannot exclude the last remaining printed chapter in the book"
    );
    session
        .update_node(NodeId(1), None, None, Some(false))
        .unwrap();

    // 9. Giant chapter (> 500 blocks) slides smoothly past the opening block cap.
    let giant_blocks: Vec<Block> = (0..620)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Giant chapter paragraph {i}: folding rag paper signatures with linen thread across the sewing frame."
            ))])
        })
        .collect();
    let giant_work = Work {
        metadata: WorkMetadata {
            title: "Giant Chapter Test".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Endless Chapter".into(),
            blocks: giant_blocks,
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut giant_session = common::make_session(giant_work, true).unwrap();
    let g_early = giant_session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 0, false, PreviewFormat::Svg)
        .expect("giant offset 0");
    let g_late = giant_session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 32, false, PreviewFormat::Svg)
        .expect("giant offset 32");
    assert!(
        g_late.page_offset >= 30,
        "giant chapter must advance past the 500-block opening cap (got offset {})",
        g_late.page_offset
    );
    assert_ne!(g_early.svgs[0], g_late.svgs[0]);
}

/// A test print without `node_id` always counts from volume page 1, compiled or not, and a
/// chapter test print always counts from that chapter's page 1.
#[test]
fn test_print_page_does_not_depend_on_compile_cache_state() {
    let para = |text: &str| Block::paragraph(vec![Inline::Text(text.repeat(20))]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Cache Parity".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![para("First chapter text on the opening page. ")],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![para("Second chapter text. ")],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    session
        .set_imposition(
            1,
            ImpositionPatch {
                creep_mm: Some(1.5),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .include_title_page
    );

    let prints = |session: &mut quire_core::session::QuireSession| -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        // Run the chapter print first so it is exercised before `None` warms the compile cache.
        for node in [Some(NodeId(1)), None] {
            for imposed in [false, true] {
                out.push(session.export_test_print_pdf(1, node, 1, imposed).unwrap());
            }
        }
        out
    };
    let page_count = |pdf: &[u8]| lopdf::Document::load_mem(pdf).unwrap().get_pages().len();

    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none()
    );
    let cold = prints(&mut session);
    let volume_pages = session.compile_and_inspect(1).unwrap().total_pages;
    let warm = prints(&mut session);

    let original = session.read_chapter(NodeId(2), 0, 1).unwrap().blocks[0]
        .text
        .clone();
    session
        .edit_block(NodeId(2), 0, "Edited text.".into())
        .unwrap();
    session.edit_block(NodeId(2), 0, original).unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none(),
        "an edit invalidates the compile cache"
    );
    let cold_again = prints(&mut session);

    assert!(cold == warm, "a warm cache must not change any test print");
    assert!(
        cold == cold_again,
        "an invalidated cache must not change any test print"
    );
    let [chapter_page, chapter_sheet, volume_page, volume_sheet] = &cold[..] else {
        unreachable!()
    };
    assert_eq!(page_count(volume_page), 1);
    assert_eq!(page_count(chapter_page), 1);
    assert_eq!(page_count(volume_sheet), 2);
    assert_eq!(page_count(chapter_sheet), 2);
    for proof in [volume_page, chapter_page] {
        let doc = lopdf::Document::load_mem(proof).unwrap();
        let print = doc
            .catalog()
            .unwrap()
            .get(b"ViewerPreferences")
            .unwrap()
            .as_dict()
            .unwrap();
        assert_eq!(
            print.get(b"PrintScaling").unwrap().as_name().unwrap(),
            b"None"
        );
        assert_eq!(print.get(b"Duplex").unwrap().as_name().unwrap(), b"Simplex");
    }
    assert_ne!(
        volume_page, chapter_page,
        "volume page 1 is the title page, not Chapter 1 page 1"
    );
    assert_ne!(volume_sheet, chapter_sheet);
    // Volume page 1 is in range for the volume, never bounded by Chapter 1's page count.
    assert!(
        session
            .export_test_print_pdf(1, None, volume_pages, false)
            .is_ok()
    );
}

/// `creep_excessive` follows the effective creep before compiling, after compiling, on an
/// imposition change that reuses the compile, and at impose time, always with the same text.
#[test]
fn creep_excessive_is_reported_live_and_matches_the_impose_time_warning() {
    use quire_core::diagnostics::{StructuredWarning, WarningCode};
    use quire_core::impose::CreepMode;

    let work = Work {
        metadata: WorkMetadata {
            title: "Creep".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: (1..=3)
            .map(|id| LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: format!("Chapter {id}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Sewn signatures open flat. ".repeat(20),
                )])],
                children: Vec::new(),
            })
            .collect(),
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let creep_messages = |warnings: &[StructuredWarning]| -> Vec<String> {
        warnings
            .iter()
            .filter(|w| w.code == WarningCode::CreepExcessive)
            .map(|w| w.message.clone())
            .collect()
    };

    session
        .set_typography(
            1,
            TypographyPatch {
                margin_inner_mm: Some(4.0),
                ..Default::default()
            },
        )
        .unwrap();
    let uncompiled = session
        .set_imposition(
            1,
            ImpositionPatch {
                creep_mm: Some(3.0),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(uncompiled.compiled_structured_warnings.is_none());
    let live = creep_messages(&uncompiled.structured_warnings);
    assert_eq!(live.len(), 1, "{:?}", uncompiled.structured_warnings);

    let compiled = session.compile_and_inspect(1).unwrap();
    assert_eq!(creep_messages(&compiled.structured_warnings), live);
    let imposed = session.impose_volume(1).unwrap();
    assert_eq!(creep_messages(&imposed.structured_warnings), live);

    // Auto creep on thin paper is far below the margin: the warning leaves every surface
    // without a recompile.
    let auto = session
        .set_imposition(
            1,
            ImpositionPatch {
                creep_mode: Some(CreepMode::Auto),
                paper_caliper_mm: Some(0.04),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(auto.imposition.creep_mm, 3.0);
    assert!(creep_messages(&auto.structured_warnings).is_empty());
    assert!(
        creep_messages(
            auto.compiled_structured_warnings
                .as_deref()
                .expect("compile kept")
        )
        .is_empty()
    );
    let imposed = session.impose_volume(1).unwrap();
    assert!(creep_messages(&imposed.structured_warnings).is_empty());
}

/// Each chapter fits on one page, so every start page is fixed by the break rules alone and the
/// pre-compile estimate must match the compiled book exactly: title page, recto TOC, divider
/// pages, a continued container that gets no divider, `chapter_start`, the recto end page with no
/// blank after it, and TOC depth filtering.
#[test]
fn volume_pagination_estimate_matches_compiled_breaks_dividers_and_toc() {
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::structure::{PhysicalSplitSpec, TocPreviewEntry, estimate_volume_pagination};

    let chapter = |id: u32| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "The clown smiled beneath the crimson moon. ".repeat(6),
        )])],
        children: Vec::new(),
    };
    let container =
        |id: u32, kind: NodeKind, title: &str, children: Vec<LiteraryNode>| LiteraryNode {
            id: NodeId(id),
            kind,
            title: title.into(),
            blocks: Vec::new(),
            children,
        };
    let work = Work {
        metadata: WorkMetadata {
            title: "Mysteries".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![
            container(
                10,
                NodeKind::Volume,
                "Volume 1: Clown",
                vec![
                    container(30, NodeKind::Part, "Part A", vec![chapter(1), chapter(2)]),
                    chapter(3),
                ],
            ),
            container(20, NodeKind::Volume, "Volume 2: Faceless", vec![chapter(4)]),
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let split = |title: &str, ids: &[u32]| PhysicalSplitSpec {
        title: title.into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: Some(true),
        toc: None,
    };
    session
        .set_physical_splits(vec![split("Book 1", &[1, 2]), split("Book 2", &[3, 4])])
        .unwrap();

    let comparable = |entries: &[TocPreviewEntry]| -> Vec<(NodeId, String, u8, usize, bool)> {
        entries
            .iter()
            .map(|e| (e.node_id, e.title.clone(), e.level, e.page, e.is_divider))
            .collect()
    };

    for (chapter_start, include_end_page, depth) in [
        (ChapterStart::Recto, false, 1),
        (ChapterStart::Recto, true, 2),
        (ChapterStart::NextPage, true, 3),
        (ChapterStart::NextPage, false, 2),
        (ChapterStart::SamePage, true, 2),
    ] {
        let case = format!("{chapter_start:?}, end page {include_end_page}, depth {depth}");
        for volume_id in [1, 2] {
            session
                .set_typography(
                    volume_id,
                    TypographyPatch {
                        chapter_start: Some(chapter_start),
                        include_end_page: Some(include_end_page),
                        toc: Some(TocPatch {
                            enabled: Some(true),
                            depth: Some(depth),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )
                .unwrap();
            let estimated = session.get_volume_settings(volume_id).unwrap();
            let summary = session.inspect_structure(0, 10).unwrap().volumes[volume_id as usize - 1]
                .estimated_pages;
            {
                let project = session.project().unwrap();
                let direct = estimate_volume_pagination(
                    project.work().unwrap(),
                    project.volume(volume_id).unwrap(),
                    1.0,
                    &project.containers_continued_in(volume_id),
                    &project.chapter_numbers(),
                );
                assert_eq!(direct.estimated_pages, summary, "{case}");
                assert_eq!(direct.toc_preview, estimated.toc_preview, "{case}");
            }
            assert!(estimated.toc_preview.iter().all(|e| !e.exact), "{case}");
            assert!(
                estimated.toc_preview.iter().all(|e| e.level <= depth),
                "{case}: {:?}",
                estimated.toc_preview
            );

            let diag = session.compile_and_inspect(volume_id).unwrap();
            let compiled = session.get_volume_settings(volume_id).unwrap();
            assert!(compiled.toc_preview.iter().all(|e| e.exact), "{case}");
            assert_eq!(summary, diag.total_pages, "{case}, book {volume_id}");
            assert_eq!(
                comparable(&estimated.toc_preview),
                comparable(&compiled.toc_preview),
                "{case}, book {volume_id}"
            );

            if volume_id == 2 {
                // Book 2 continues Volume 1: no divider page, and its TOC entry points at the
                // page where Chapter 3 opens.
                assert!(
                    !diag
                        .special_pages
                        .iter()
                        .any(|p| p.kind == SpecialPageKind::DividerPage
                            && p.node_id == Some(NodeId(10))),
                    "{case}"
                );
                let continued_entry = compiled
                    .toc_preview
                    .iter()
                    .find(|e| e.node_id == NodeId(10))
                    .map(|e| e.page);
                let chapter_3_start = diag
                    .chapters
                    .iter()
                    .find(|c| c.node_id == NodeId(3))
                    .map(|c| c.start_page);
                assert_eq!(continued_entry, chapter_3_start, "{case}");
            }
        }
    }

    // Depth filtering: depth 1 lists only the outermost containers, depth 3 adds every chapter.
    let levels = |session: &mut quire_core::session::QuireSession, depth: u8| -> Vec<u8> {
        session
            .set_typography(
                1,
                TypographyPatch {
                    toc: Some(TocPatch {
                        depth: Some(depth),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .unwrap()
            .toc_preview
            .iter()
            .map(|e| e.level)
            .collect()
    };
    assert_eq!(levels(&mut session, 1), vec![1]);
    assert_eq!(levels(&mut session, 2), vec![1, 2]);
    assert_eq!(levels(&mut session, 3), vec![1, 2, 3, 3]);
}

/// A recto chapter start pads a blank verso after every chapter but the last: the last page of
/// a book is the last page of text, and an end page follows a recto break with no blank after it.
#[test]
fn volume_pagination_adds_no_blank_after_last_chapter_or_end_page() {
    use quire_core::structure::estimate_volume_pagination;

    let one_page_chapter = |id: u32| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text("Short. ".repeat(20))])],
        children: Vec::new(),
    };
    let work = Work {
        tree: (1..=3).map(one_page_chapter).collect(),
        ..Default::default()
    };
    let estimate = |layout: LayoutSpec, toc_enabled: bool| {
        let book = PhysicalBook {
            id: 1,
            title: "Book".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2), NodeId(3)],
            toc: TocConfig {
                enabled: toc_enabled,
                ..Default::default()
            },
            layout,
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        let est = estimate_volume_pagination(
            &work,
            &book,
            1.0,
            &Default::default(),
            &work.whole_work_chapter_numbers(),
        );
        (
            est.estimated_pages,
            est.toc_preview.iter().map(|e| e.page).collect::<Vec<_>>(),
        )
    };
    let recto = LayoutSpec {
        chapter_start: ChapterStart::Recto,
        include_title_page: true,
        include_end_page: false,
        ..Default::default()
    };
    // Title 1, blank 2, chapters on 3, 5, 7 with blanks on 4 and 6; nothing after page 7.
    assert_eq!(estimate(recto.clone(), false), (7, vec![3, 5, 7]));
    // A recto TOC on 3 moves the chapters to 5, 7, 9.
    assert_eq!(estimate(recto.clone(), true), (9, vec![5, 7, 9]));
    // The end page takes the next recto after page 7 (blank 8): page 9, and the book ends there.
    let with_end = LayoutSpec {
        include_end_page: true,
        ..recto.clone()
    };
    assert_eq!(estimate(with_end, false), (9, vec![3, 5, 7]));
    let next_page = LayoutSpec {
        chapter_start: ChapterStart::NextPage,
        include_title_page: false,
        ..recto
    };
    assert_eq!(estimate(next_page, false), (3, vec![1, 2, 3]));
}

/// A truncated giant-chapter preview reports the chapter's raw page estimate as its total, with
/// no recto blank page added after it.
#[test]
fn truncated_chapter_preview_total_uses_raw_page_estimate() {
    use quire_core::structure::estimate_node_raw_pages;

    let make_chapter = |blocks: usize| LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Giant".into(),
        blocks: (0..blocks)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Line {i} of the giant."))]))
            .collect(),
        children: Vec::new(),
    };
    let layout = LayoutSpec {
        chapter_start: ChapterStart::Recto,
        ..Default::default()
    };
    // Pick a block count past the preview budget whose raw estimate rounds up to an odd page
    // count, where the old recto padding would have added a phantom page.
    let (blocks, raw_pages) = (600..700)
        .map(|n| {
            (
                n,
                estimate_node_raw_pages(&make_chapter(n), &layout).ceil() as usize,
            )
        })
        .find(|(_, pages)| pages % 2 == 1)
        .expect("an odd raw page count");
    let work = Work {
        tree: vec![make_chapter(blocks)],
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let preview = session
        .preview_chapter(1, Some(NodeId(1)), 1, PreviewFormat::Svg)
        .unwrap();
    assert!(preview.truncated && preview.total_pages_estimated);
    assert_eq!(preview.total_chapter_pages, raw_pages);
}

#[test]
fn chapter_leading_limits_follow_printed_chapters_and_preserve_requested_adjustments() {
    use quire_core::diagnostics::{StructuredWarning, WarningDetail};

    fn limits(warnings: &[StructuredWarning]) -> Vec<(u32, f64, f64, Option<usize>)> {
        warnings
            .iter()
            .filter_map(|warning| {
                let WarningDetail::ChapterLeadingLimited {
                    node_id,
                    requested_pt,
                    effective_pt,
                } = warning.detail.as_ref()?
                else {
                    return None;
                };
                assert!(!warning.is_informational());
                Some((*node_id, *requested_pt, *effective_pt, warning.page))
            })
            .collect()
    }

    // IDs deliberately differ from chapter numbers. The second and third adjustments
    // reach solid leading exactly or within the precision of the generated Typst source.
    let chapters = [(7, -4.0), (2, -0.875), (3, -0.8754), (1, -1.0)];
    let work = Work {
        metadata: WorkMetadata {
            title: "Tide tables".into(),
            ..Default::default()
        },
        tree: chapters
            .iter()
            .map(|&(id, _)| LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: format!("Section {id}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "The tide turned in the harbour. ".repeat(200),
                )])],
                children: Vec::new(),
            })
            .collect(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let patch = TypographyPatch {
        font_size_pt: Some(10.25),
        leading_pt: Some(11.125),
        include_title_page: Some(true),
        chapter_start: Some(ChapterStart::NextPage),
        chapter_overrides: chapters
            .into_iter()
            .map(|(id, delta)| {
                let adjustment = ChapterOverridePatch {
                    leading_delta_pt: Some(delta),
                    ..Default::default()
                };
                (NodeId(id), Some(adjustment))
            })
            .collect(),
        ..Default::default()
    };
    let version = session.state_version();
    let estimate = session
        .preview_typography_impact(1, patch.clone(), Some(version))
        .unwrap();
    assert_eq!(version, session.state_version());
    assert_eq!(
        limits(&estimate.structured_warnings),
        [(7, 7.125, 10.25, None), (1, 10.125, 10.25, None)]
    );
    session.set_typography(1, patch).unwrap();
    let compiled = session.compile_and_inspect(1).unwrap();
    let first = compiled.chapters[0].start_page;
    let last = compiled.chapters[3].start_page;
    assert!(first > 1 && last > first);
    assert_eq!(
        limits(&compiled.structured_warnings),
        [
            (7, 7.125, 10.25, Some(first)),
            (1, 10.125, 10.25, Some(last))
        ]
    );
    for (offset, format) in [(0, PreviewFormat::Svg), (1, PreviewFormat::Pdf)] {
        let preview = session
            .preview_chapter_window(1, Some(NodeId(7)), 1, offset, false, format)
            .unwrap();
        assert_eq!(
            limits(&preview.structured_warnings),
            [(7, 7.125, 10.25, Some(offset + 1))]
        );
    }
    let clear = session
        .preview_chapter(1, Some(NodeId(3)), 1, PreviewFormat::Svg)
        .unwrap();
    assert!(limits(&clear.structured_warnings).is_empty());

    let loosen = TypographyPatch {
        leading_pt: Some(14.25),
        ..Default::default()
    };
    let estimate = session
        .preview_typography_impact(1, loosen.clone(), None)
        .unwrap();
    let wire = serde_json::to_value(estimate).unwrap();
    assert!(wire.get("structured_warnings").is_none() && wire.get("warnings").is_none());
    let updated = session.set_typography(1, loosen).unwrap();
    assert_eq!(
        updated.layout.chapter_overrides[&NodeId(7)].leading_delta_pt,
        -4.0
    );
    assert!(limits(&session.compile_and_inspect(1).unwrap().structured_warnings).is_empty());
}

fn compile_trace_count(session: &quire_core::session::QuireSession) -> usize {
    session
        .export_trace_report()
        .traces
        .iter()
        .filter(|e| e.op == "compile_book")
        .count()
}

/// Builds a deterministic book whose single chapter ends with 1-3 trailing lines on its final
/// page so `nudge_trailing_pages` can pull it back cleanly.
fn build_short_trailing_work(
    leading_pt: Option<f64>,
) -> Option<(Work, quire_core::session::QuireSession)> {
    let sentence =
        "The binder folded linen sheets into signatures and pressed every spine under oak boards. ";
    let mut blocks: Vec<Block> = (0..18)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Paragraph {i}: {}",
                sentence.repeat(3)
            ))])
        })
        .collect();
    for extra in 0..25 {
        blocks.push(Block::paragraph(vec![Inline::Text(format!(
            "Tail {extra}: {sentence}"
        ))]));
        let work = Work {
            metadata: WorkMetadata {
                title: "Nudge Cache Test".into(),
                authors: vec!["Binder".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: blocks.clone(),
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = common::make_session(work.clone(), true)?;
        if let Some(leading) = leading_pt {
            s.set_typography(
                1,
                TypographyPatch {
                    font_size_pt: Some(10.0),
                    leading_pt: Some(leading),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let diag = s.compile_and_inspect(1).unwrap();
        if diag.short_trailing_pages.len() == 1 && diag.short_trailing_pages[0].trailing_lines <= 3
        {
            return Some((work, s));
        }
    }
    panic!("failed to construct a chapter with 1-3 trailing lines");
}

#[test]
fn nudge_dry_run_only_proposes_leading_that_can_be_printed() {
    for leading in [10.0, 10.036] {
        let Some((_, mut session)) = build_short_trailing_work(Some(leading)) else {
            return;
        };
        let version = session.state_version();
        let dry = session.nudge_trailing_pages(1, 0.5, 0.0, true).unwrap();
        assert_eq!(session.state_version(), version);
        assert_eq!(dry.before_short_trailing, 1);
        if leading == 10.0 {
            assert!(dry.actions.is_empty());
        } else {
            assert_eq!(dry.actions.len(), 1);
            assert_eq!(dry.actions[0].leading_delta_pt, 10.0 - leading);
        }
    }
}

#[test]
fn nudge_trailing_pages_dry_run_cache_reuses_compile_supports_undo_and_invalidates_on_edits() {
    let Some((work, mut session)) = build_short_trailing_work(None) else {
        return;
    };
    let mut uncached_session = common::make_session(work.clone(), true).unwrap();

    // 1. Dry-run miss compiles and populates cache without mutating chapter_overrides.
    session.clear_traces();
    let dry1 = session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .expect("first dry-run");
    assert!(dry1.dry_run);
    assert_eq!(dry1.actions.len(), 1);
    assert!(
        dry1.actions[0].resolved,
        "expected trailing page to resolve under nudge: {dry1:?}"
    );
    assert_eq!(dry1.after_short_trailing, 0);
    assert!(dry1.after_pages < dry1.before_pages);
    assert_eq!(compile_trace_count(&session), 1);
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );

    // 2. Repeated dry-run with same key hits cache with 0 compiles.
    session.clear_traces();
    let dry2 = session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .expect("second dry-run cache hit");
    assert_eq!(compile_trace_count(&session), 0);
    assert!(dry2.dry_run);
    assert_eq!(dry2.before_pages, dry1.before_pages);
    assert_eq!(dry2.after_pages, dry1.after_pages);
    assert_eq!(dry2.actions.len(), dry1.actions.len());

    // 3. Immediate apply hits cache with 0 compiles and matches direct uncached apply identically.
    session.clear_traces();
    let applied = session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .expect("cached apply");
    assert_eq!(
        compile_trace_count(&session),
        0,
        "full-resolution cached apply must not recompile"
    );
    assert!(!applied.dry_run);
    assert_eq!(applied.before_pages, dry1.before_pages);
    assert_eq!(applied.after_pages, dry1.after_pages);
    assert_eq!(applied.after_short_trailing, 0);
    assert_eq!(applied.after_sheets, dry1.after_sheets);
    assert!(session.compiled_pdf(1).is_some());

    let direct = uncached_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .expect("uncached apply");
    assert_eq!(applied.before_pages, direct.before_pages);
    assert_eq!(applied.after_pages, direct.after_pages);
    assert_eq!(applied.after_short_trailing, direct.after_short_trailing);
    assert_eq!(applied.after_sheets, direct.after_sheets);
    assert_eq!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides,
        uncached_session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
    );

    // Follow-up compile_and_inspect after cached apply hits the warm compiled_cache directly.
    session.clear_traces();
    let fresh = session.compile_and_inspect(1).unwrap();
    assert_eq!(fresh.total_pages, applied.after_pages);
    assert_eq!(
        fresh.short_trailing_pages.len(),
        applied.after_short_trailing
    );
    assert_eq!(fresh.signature_plan.total_sheets, applied.after_sheets);
    assert!(
        session
            .export_trace_report()
            .traces
            .iter()
            .any(|e| e.op == "compile_book" && e.summary.contains("cached=true")),
        "compile_and_inspect right after cached nudge apply should reuse compiled_cache"
    );

    // 4. Undo removes overrides cleanly and invalidates cache; redo restores overrides.
    let undone = session.undo().expect("undo cached nudge");
    assert_eq!(undone.reverted_action, "nudge_trailing_pages");
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
    let redone = session.redo().expect("redo cached nudge");
    assert_eq!(redone.reapplied_action, "nudge_trailing_pages");
    assert!(
        !session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
    session.undo().unwrap();

    // 5. Negative-zero vs positive-zero cache key normalization (no-op apply pushes no undo).
    let undo_before_noop = session.undo_depth();
    let zero_dry = session.nudge_trailing_pages(1, 0.0, 0.0, true).unwrap();
    assert!(zero_dry.actions.is_empty());
    session.clear_traces();
    let neg_zero_dry = session.nudge_trailing_pages(1, -0.0, -0.0, true).unwrap();
    assert_eq!(compile_trace_count(&session), 0);
    assert!(neg_zero_dry.dry_run);
    session.clear_traces();
    let neg_zero_apply = session.nudge_trailing_pages(1, -0.0, -0.0, false).unwrap();
    assert_eq!(compile_trace_count(&session), 0);
    assert!(!neg_zero_apply.dry_run);
    assert_eq!(session.undo_depth(), undo_before_noop);

    // 6. Typography change between dry-run and apply invalidates the cache.
    session.nudge_trailing_pages(1, 1.0, 0.02, true).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                font_size_pt: Some(11.5),
                ..Default::default()
            },
        )
        .unwrap();
    session.clear_traces();
    let _ = session.nudge_trailing_pages(1, 1.0, 0.02, false).unwrap();
    assert!(
        compile_trace_count(&session) >= 1,
        "typography edit must invalidate nudge cache"
    );

    // 7. Text change between dry-run and apply invalidates the cache.
    let mut text_session = common::make_session(work.clone(), true).unwrap();
    text_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    text_session
        .edit_block(NodeId(1), 0, "Edited opening paragraph text.".into())
        .unwrap();
    text_session.clear_traces();
    let _ = text_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert!(
        compile_trace_count(&text_session) >= 1,
        "text edit must invalidate nudge cache"
    );

    // 8. Non-PDF-invalidating imposition change between dry-run and apply invalidates the cache.
    let mut imp_session = common::make_session(work.clone(), true).unwrap();
    let imp_dry = imp_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    imp_session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(quire_core::model::ImpositionFormat::Octavo),
                ..Default::default()
            },
        )
        .unwrap();
    imp_session.clear_traces();
    let imp_apply = imp_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert!(
        compile_trace_count(&imp_session) >= 1,
        "imposition edit must invalidate nudge cache"
    );
    assert_ne!(
        imp_apply.after_sheets, imp_dry.after_sheets,
        "sheet count must reflect updated Octavo imposition rather than stale Folio cache"
    );

    // 9. LowMemory profile omits cached CompiledBook so apply runs a single compile (not 2).
    let mut low_session = common::make_session(work, true).unwrap();
    low_session.set_memory_profile(quire_core::typeset::MemoryProfile::LowMemory);
    let low_dry = low_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    assert_eq!(low_dry.after_short_trailing, 0);
    low_session.clear_traces();
    let low_apply = low_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert_eq!(
        compile_trace_count(&low_session),
        1,
        "LowMemory cache hit must run exactly one compile"
    );
    assert_eq!(low_apply.after_pages, low_dry.after_pages);
    assert_eq!(low_apply.after_short_trailing, 0);
    assert!(
        !low_session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
}

#[test]
fn a_glyph_beyond_the_typst_offset_limit_still_identifies_its_paragraph() {
    use quire_core::diagnostics::WarningCode;
    use quire_core::importer::MarkdownImporter;
    use quire_core::session::QuireSession;

    let words = "Bound in cloth. ";
    let body = words.repeat(usize::from(u16::MAX) / words.len() + 1) + "\u{e222}";
    let manuscript = format!("# Inventory\n\nOpening.\n\n{body}");
    let mut session = QuireSession::new();
    session.add_font_bytes(common::load_test_font_bytes().unwrap());
    session
        .import_source(&MarkdownImporter, manuscript.as_bytes())
        .unwrap();
    let book = session.compile_and_inspect(1).unwrap();
    let warning = book
        .structured_warnings
        .iter()
        .find(|w| w.code == WarningCode::MissingGlyphs)
        .unwrap();
    assert!(warning.page.unwrap() > book.chapters[0].start_page);
    let block = warning.source_block.unwrap();
    let read = session
        .read_chapter(block.node_id, block.block_index, 1)
        .unwrap();
    assert_eq!(read.blocks[0].text, body);
}

#[test]
fn printed_glyph_targets_follow_the_source_literal_across_shared_pages_and_generated_text() {
    use quire_core::diagnostics::{SourceBlock, StructuredWarning, WarningCode};

    let chapter = |id, blocks| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: "Folds".into(),
        blocks,
        children: vec![],
    };
    let line = Block::paragraph(vec![Inline::Strong(vec![Inline::Text(
        "Folio \"Été\" \\ \u{e222}".into(),
    )])]);
    for (headers, ornament, printed_body) in [
        (false, "*", true),
        (false, "\u{e222}", false),
        (true, "*", false),
    ] {
        let mut blocks = vec![Block::BlockQuote(vec![Block::SceneBreak])];
        if headers {
            blocks.extend(vec![
                Block::paragraph(vec![Inline::Text("Folio".into())]);
                160
            ]);
        }
        let block_index = blocks.len();
        blocks.extend([Block::BlockQuote(vec![line.clone()]), line.clone()]);
        let work = Work {
            metadata: WorkMetadata {
                title: "Inventory".into(),
                authors: vec!["Printer \u{e222}".into()],
                ..Default::default()
            },
            tree: vec![
                chapter(
                    17,
                    vec![Block::paragraph(vec![Inline::Text("First".into())])],
                ),
                chapter(22, blocks),
            ],
            ..Default::default()
        };
        let mut session = common::make_session(work, true).unwrap();
        session
            .set_typography(
                1,
                TypographyPatch {
                    include_title_page: Some(false),
                    chapter_start: Some(ChapterStart::SamePage),
                    running_headers: Some(headers),
                    scene_break_glyph: Some(ornament.into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let book = session.compile_and_inspect(1).unwrap();
        assert_eq!(book.chapters[0].start_page, book.chapters[1].start_page);
        let warning = book
            .structured_warnings
            .iter()
            .find(|w| w.code == WarningCode::MissingGlyphs)
            .unwrap();
        if headers {
            let page = warning.page.unwrap();
            assert!(page > book.chapters[1].start_page && page < book.chapters[1].end_page);
        } else {
            assert_eq!(warning.page, Some(book.chapters[1].start_page));
        }
        assert_eq!(
            warning.source_block,
            printed_body.then_some(SourceBlock {
                node_id: NodeId(22),
                block_index
            })
        );
        let encoded = serde_json::to_value(warning).unwrap();
        assert_eq!(encoded.get("source_block").is_some(), printed_body);
        let decoded: StructuredWarning = serde_json::from_value(encoded).unwrap();
        assert_eq!(&decoded, warning);
    }
}

#[test]
fn preview_diagnostics_follow_only_the_rendered_chapter_pages() {
    use quire_core::diagnostics::WarningDetail;

    let title = "On folding and sewing a thick gathering of rough edged handmade paper ".repeat(2);
    let chapter = |id, count| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: title.clone(),
        blocks: (0..count)
            .map(|i| {
                let marks = if id == 2 || i == 0 {
                    "\u{0378} \u{f001}"
                } else if i == count - 1 {
                    "\u{0379}"
                } else {
                    ""
                };
                Block::paragraph(vec![Inline::Text(format!(
                    "Sheet {i} has a narrow margin. {marks}"
                ))])
            })
            .collect(),
        children: Vec::new(),
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Book crafts".into(),
            ..Default::default()
        },
        tree: vec![chapter(1, 180), chapter(2, 850)],
        ..Default::default()
    };
    let mut session = common::make_session(work, true).unwrap();
    session.add_font_bytes(crate::traces_and_archive::portable_fallback_font());
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_title_size_pt: Some(26.0),
                chapter_top_space_mm: Some(4.0),
                running_headers: Some(true),
                include_title_page: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    let book = session.compile_and_inspect(1).unwrap();
    let book_start = book.chapters[0].start_page;
    assert!(book_start > 1);
    let missing = book
        .structured_warnings
        .iter()
        .find(|w| matches!(w.detail, Some(WarningDetail::MissingGlyphs { .. })))
        .unwrap();
    assert_eq!(missing.page, Some(book_start));
    assert_eq!(missing.source_block.unwrap().node_id, NodeId(1));
    assert_eq!(missing.source_block.unwrap().block_index, 0);
    assert!(missing.message.contains("U+0378") && missing.message.contains("U+0379"));

    for format in [PreviewFormat::Svg, PreviewFormat::Pdf] {
        // Only the opening and closing pages of chapter 1 contain missing
        // characters. Chapter 2 exceeds the preview budget and has both a
        // fallback and a missing glyph on every page of its sliding slice.
        for (node, offset, take) in [(1, 0, 1), (1, 1, 1), (1, 2, 1), (1, 100, 1), (2, 15, 2)] {
            let preview = session
                .preview_chapter_window(1, Some(NodeId(node)), take, offset, false, format)
                .unwrap();
            assert_eq!(preview.total_pages_estimated, node == 2);
            assert_eq!(preview.rendered_pages, take);
            let first = preview.page_offset + 1;
            let end = first + preview.rendered_pages;
            let mut source_block = None;
            let mut fallback_block = None;
            let mut glyphs = None;
            let mut fallback = None;
            let mut sink = None;
            let mut head = None;
            for warning in &preview.structured_warnings {
                if let Some(page) = warning.page {
                    assert!((first..end).contains(&page), "{first}..{end}: {warning:?}");
                }
                match &warning.detail {
                    Some(WarningDetail::MissingGlyphs {
                        distinct_count,
                        samples,
                    }) => {
                        assert_eq!(*distinct_count, 1);
                        assert_eq!(warning.page, Some(first));
                        let block = warning.source_block.expect("printed paragraph");
                        assert_eq!(block.node_id, NodeId(node));
                        if node == 1 {
                            assert_eq!(block.block_index, if first == 1 { 0 } else { 179 });
                        } else if let Some(pdf) = &preview.pdf_bytes
                            && let Some(text) = common::pdftotext(pdf, &["-layout"])
                        {
                            let sheet = text.split_once("Sheet ").unwrap().1;
                            assert!(sheet.starts_with(&format!("{} has", block.block_index)));
                        }
                        source_block = Some(block);
                        glyphs = Some(samples.as_str());
                    }
                    Some(WarningDetail::FallbackFontUsed { sample, .. }) => {
                        assert_eq!(sample, "\u{f001}");
                        assert!(warning.message.contains(&format!("Page {first} ")));
                        fallback_block = warning.source_block;
                        fallback = warning.page;
                    }
                    Some(WarningDetail::ChapterTitleExceedsSink { .. }) => sink = warning.page,
                    Some(WarningDetail::RunningHeadTruncated { .. }) => head = warning.page,
                    _ => {}
                }
            }
            if fallback.is_some() {
                assert_eq!(fallback_block, source_block);
            }
            assert_eq!(sink, (first == 1).then_some(first));
            assert_eq!(fallback, (node == 2 || first == 1).then_some(first));
            if node == 2 || first == 1 {
                assert!(glyphs.unwrap().contains("U+0378"));
            } else if first == preview.total_chapter_pages {
                assert!(glyphs.unwrap().contains("U+0379"));
            } else {
                assert_eq!(glyphs, None);
            }
            if node == 2 {
                assert_eq!(first, offset + 1);
                assert!(head.is_some());
            } else {
                assert_eq!(head, (first > 1 && first % 2 == 1).then_some(first));
            }
        }
    }
}

#[test]
fn preview_chapter_window_populates_structured_warnings_for_missing_glyphs() {
    use quire_core::diagnostics::WarningCode;

    let work = Work {
        metadata: WorkMetadata {
            title: "Glyph Preview".into(),
            authors: vec!["Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Uncovered Script".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Latin\u{2066}\u{2069} prose followed by Tibetan བོད glyphs.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Clean Latin".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Plain \u{2066}Latin\u{2069} text\u{FE0F}\u{E0100}\u{061C}\u{200D}.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();

    let missing = session
        .preview_chapter_window(1, Some(NodeId(1)), 2, 0, false, PreviewFormat::Svg)
        .expect("preview chapter with missing glyphs");
    assert_eq!(
        missing.structured_warnings.len(),
        missing.warnings.len(),
        "structured_warnings must stay 1:1 with warnings"
    );
    assert!(
        missing
            .structured_warnings
            .iter()
            .any(|w| w.code == WarningCode::MissingGlyphs && w.message.contains("U+0F56")),
        "expected MissingGlyphs structured warning in preview, got: {:?}",
        missing.structured_warnings
    );

    let compiled = session.compile_and_inspect(1).unwrap();
    let warning = compiled
        .structured_warnings
        .iter()
        .find(|w| w.code == WarningCode::MissingGlyphs)
        .unwrap();
    assert_eq!(warning.page, Some(compiled.chapters[0].start_page));
    let clean = session
        .preview_chapter_window(1, Some(NodeId(2)), 2, 0, false, PreviewFormat::Svg)
        .expect("preview clean chapter");
    assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);
    assert!(
        clean.structured_warnings.is_empty(),
        "{:?}",
        clean.structured_warnings
    );
}

#[test]
fn preview_divider_page_populates_structured_warnings_for_missing_glyphs() {
    use quire_core::diagnostics::WarningCode;

    let work = Work {
        metadata: WorkMetadata {
            title: "Divider Glyph Preview".into(),
            authors: vec!["Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "Part I: བོད་སྐད།".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(11),
                    kind: NodeKind::Chapter,
                    title: "Opening Chapter".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Plain Latin body text.".into(),
                    )])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(20),
                kind: NodeKind::Part,
                title: "Part II: Clean Latin".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(21),
                    kind: NodeKind::Chapter,
                    title: "Second Chapter".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "More plain Latin text.".into(),
                    )])],
                    children: Vec::new(),
                }],
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();

    let missing_div = session
        .preview_chapter_window(1, Some(NodeId(10)), 2, 0, false, PreviewFormat::Svg)
        .expect("preview divider with missing glyphs");
    assert_eq!(missing_div.node_id, NodeId(10));
    assert_eq!(missing_div.rendered_pages, 1);
    assert_eq!(
        missing_div.structured_warnings.len(),
        missing_div.warnings.len(),
        "divider preview structured_warnings must stay 1:1 with warnings"
    );
    assert!(
        missing_div
            .structured_warnings
            .iter()
            .any(|w| w.code == WarningCode::MissingGlyphs && w.message.contains("U+0F56")),
        "expected MissingGlyphs structured warning in divider preview, got: {:?}",
        missing_div.structured_warnings
    );

    let clean_div = session
        .preview_chapter_window(1, Some(NodeId(20)), 2, 0, false, PreviewFormat::Svg)
        .expect("preview clean divider");
    assert_eq!(clean_div.node_id, NodeId(20));
    assert_eq!(clean_div.rendered_pages, 1);
    assert!(clean_div.warnings.is_empty(), "{:?}", clean_div.warnings);
    assert!(
        clean_div.structured_warnings.is_empty(),
        "{:?}",
        clean_div.structured_warnings
    );
}

#[test]
fn sliced_chapter_back_navigation_and_test_print_preserve_opening_and_top_outer_folios() {
    use quire_core::model::{PageNumberPosition, PageNumberStart, Project};

    let mut work = Work::default();
    work.metadata.title = "Back Nav Book".into();
    work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: (0..1_000)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Sentinel line {i}."))]))
            .collect(),
        children: Vec::new(),
    }];
    let mut project = Project::from_work(work);
    {
        let l = &mut project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.trim_height_mm = 210.0;
        l.margin_top_mm = 16.0;
        l.margin_bottom_mm = 18.0;
        l.font_size_pt = 10.0;
        l.leading_pt = 13.5;
        l.running_headers = true;
        l.page_number_position = PageNumberPosition::TopOuter;
        l.page_number_start = PageNumberStart::FirstChapter;
        l.page_number_first = 241;
    }
    let archive = quire_core::archive::export_project_archive(&project).unwrap();
    let mut session = quire_core::session::QuireSession::new();
    session.load_project_archive(&archive).unwrap();
    session.add_shared_fonts(&common::load_test_font().unwrap());

    // 1. Prime cache at offset 5 (page 6), then navigate backward to page 1 Test Print.
    let p6 = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 5, false, PreviewFormat::Svg)
        .expect("page 6 preview");
    assert_eq!(p6.page_offset, 5);
    assert_eq!(p6.rendered_pages, 1);

    let pdf_p1 = session
        .export_test_print_pdf(1, Some(NodeId(1)), 1, false)
        .expect("page 1 test print after offset 5");
    if let Some(p1_text) = common::pdftotext(&pdf_p1, &["-layout"]) {
        assert!(
            p1_text.contains("Sentinel line 0."),
            "page 1 proof after offset 5 must contain opening paragraph, got: {p1_text}"
        );
        assert!(
            p1_text.rfind("241").unwrap() > p1_text.find("Sentinel line 0.").unwrap(),
            "opener page 1 must place TopOuter folio 241 in footer, got:\n{p1_text}"
        );
    }

    // 2. Prime cache at offset 7 (page 8), then navigate backward to page 3 (offset 2):
    // must NOT hit a shifted synthetic chapter opener or move TopOuter folio to the footer.
    let p8 = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 7, false, PreviewFormat::Svg)
        .expect("page 8 preview");
    assert_eq!(p8.page_offset, 7);
    let p3 = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 2, false, PreviewFormat::Svg)
        .expect("page 3 preview after offset 7");
    assert_eq!(p3.page_offset, 2);
    assert!(!p3.svgs[0].contains("Sentinel line 0."));

    let pdf_p3 = session
        .export_test_print_pdf(1, Some(NodeId(1)), 3, false)
        .expect("page 3 test print");
    if let Some(p3_text) = common::pdftotext(&pdf_p3, &["-layout"]) {
        let first_body = p3_text.find("Sentinel line").expect("page 3 body");
        assert!(
            p3_text.find("243").expect("folio 243") < first_body,
            "interior page 3 must place TopOuter folio 243 in top header, got:\n{p3_text}"
        );
        assert!(
            p3_text.find("Chapter 1").expect("running head") < first_body,
            "interior page 3 must print Chapter 1 running head above body, got:\n{p3_text}"
        );
    }

    // 3. Exact-origin Test Print for page 6 also preserves folio 246 in the top header.
    let pdf_p6 = session
        .export_test_print_pdf(1, Some(NodeId(1)), 6, false)
        .expect("page 6 test print");
    if let Some(p6_text) = common::pdftotext(&pdf_p6, &["-layout"]) {
        let first_body = p6_text.find("Sentinel line").expect("page 6 body");
        assert!(
            p6_text.find("246").expect("folio 246") < first_body,
            "page 6 proof must place TopOuter folio 246 in top header, got:\n{p6_text}"
        );
    }
}

#[test]
fn test_print_exact_proof_preserves_plates_hidden_images_oversized_blocks_and_sheets() {
    use quire_core::error::SessionError;
    use quire_core::impose::ImpositionFormat;
    use quire_core::model::{
        AssetId, ImagePlacement, ImageSpec, PageNumberPosition, PageNumberStart, Project,
        RunningHeadRecto,
    };
    use quire_core::typeset::MemoryProfile;

    let fonts = common::load_test_font().unwrap();
    let png = common::make_png(120, 180);

    // 1. Oversized second block (50 KiB) fits unclipped in ExactProof; unrenderable far page
    // inside a single 440 KiB block fails explicitly with InvalidInput.
    let mut blocks: Vec<Block> = (0..1_000)
        .map(|i| Block::paragraph(vec![Inline::Text(format!("Short line {i}."))]))
        .collect();
    blocks[1] = Block::paragraph(vec![Inline::Text("Book ".repeat(10_000))]);
    let mut work = Work::default();
    work.metadata.title = "Oversized Block".into();
    work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks,
        children: Vec::new(),
    }];
    let mut project = Project::from_work(work);
    {
        let l = &mut project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.trim_height_mm = 210.0;
        l.margin_top_mm = 16.0;
        l.margin_bottom_mm = 18.0;
        l.font_size_pt = 10.0;
        l.leading_pt = 13.5;
        l.page_number_position = PageNumberPosition::BottomCenter;
        l.page_number_start = PageNumberStart::FirstChapter;
        l.page_number_first = 241;
    }
    let archive = quire_core::archive::export_project_archive(&project).unwrap();
    let mut session = quire_core::session::QuireSession::new();
    session.load_project_archive(&archive).unwrap();
    session.add_shared_fonts(&fonts);

    let pdf_p4 = session
        .export_test_print_pdf(1, Some(NodeId(1)), 4, false)
        .expect("page 4 test print with oversized second block");
    if let Some(p4_text) = common::pdftotext(&pdf_p4, &["-layout"]) {
        assert!(p4_text.contains("244") && !p4_text.contains("Short line 0."));
    }
    let pdf_sheet = session
        .export_test_print_pdf(1, Some(NodeId(1)), 4, true)
        .expect("imposed sheet covering page 4");
    if let Some(sheet_text) = common::pdftotext(&pdf_sheet, &["-layout"]) {
        assert!(sheet_text.contains("244") && sheet_text.contains("Short line 0."));
    }

    // 2. Hidden image inside an oversized second BlockQuote must never leak `[Image: a] (alt: PRIVATE)`
    // in either LowMemory Test Print or interactive preview.
    let mut hidden_work = Work::default();
    hidden_work.metadata.title = "Hidden Quote".into();
    hidden_work.assets.insert("a", "image/png", png.clone());
    let mut hidden_blocks = vec![
        Block::paragraph(vec![Inline::Text("Lead.".into())]),
        Block::BlockQuote(vec![
            Block::Image {
                asset_id: AssetId("a".into()),
                alt: "PRIVATE".into(),
                caption: None,
            },
            Block::paragraph(vec![Inline::Text("word ".repeat(6_000))]),
        ]),
    ];
    hidden_blocks
        .extend((0..499).map(|i| Block::paragraph(vec![Inline::Text(format!("Tail {i}."))])));
    hidden_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: hidden_blocks,
        children: Vec::new(),
    }];
    let mut hidden_project = Project::from_work(hidden_work);
    hidden_project.volumes[0].layout.include_title_page = false;
    hidden_project.volumes[0].layout.include_end_page = false;
    hidden_project.image_overrides.insert(
        AssetId("a".into()),
        ImageSpec {
            placement: ImagePlacement::Hidden,
            ..ImageSpec::default()
        },
    );
    let hidden_archive = quire_core::archive::export_project_archive(&hidden_project).unwrap();
    let mut hidden_session = quire_core::session::QuireSession::new();
    hidden_session
        .load_project_archive(&hidden_archive)
        .unwrap();
    hidden_session.set_memory_profile(MemoryProfile::LowMemory);
    hidden_session.add_shared_fonts(&fonts);

    let hidden_pdf = hidden_session
        .export_test_print_pdf(1, Some(NodeId(1)), 1, false)
        .expect("LowMemory page 1 proof with hidden image in oversized quote");
    if let Some(txt) = common::pdftotext(&hidden_pdf, &["-layout"]) {
        assert!(!txt.contains("PRIVATE") && !txt.contains("[Image:"));
    }
    let hidden_prev = hidden_session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 0, false, PreviewFormat::Pdf)
        .expect("LowMemory interactive preview");
    if let Some(txt) = common::pdftotext(hidden_prev.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(!txt.contains("PRIVATE") && !txt.contains("[Image:"));
    }

    // 3. BlockQuote containing 5 FullPagePlate images: page 5 Test Print must match the opening
    // preview (unnumbered plate) rather than skipping plates via an estimated mid-chapter origin.
    let mut plate_work = Work::default();
    plate_work.metadata.title = "Plate Quote".into();
    plate_work.assets.insert("plate", "image/png", png.clone());
    let mut quote_children = vec![Block::paragraph(vec![Inline::Text("Opening.".into())])];
    for _ in 0..5 {
        quote_children.push(Block::Image {
            asset_id: AssetId("plate".into()),
            alt: "Plate".into(),
            caption: None,
        });
    }
    quote_children
        .extend((0..66).map(|i| Block::paragraph(vec![Inline::Text(format!("Quoted {i}."))])));
    let mut plate_blocks = vec![
        Block::BlockQuote(quote_children),
        Block::List {
            ordered: false,
            items: (0..30)
                .map(|i| vec![Inline::Text(format!("Item {i}"))])
                .collect(),
            start: None,
            list_style: None,
        },
    ];
    plate_blocks
        .extend((0..499).map(|i| Block::paragraph(vec![Inline::Text(format!("Body {i}."))])));
    plate_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: plate_blocks,
        children: Vec::new(),
    }];
    let mut plate_project = Project::from_work(plate_work);
    {
        let l = &mut plate_project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.trim_height_mm = 235.2;
        l.margin_top_mm = 16.0;
        l.margin_bottom_mm = 16.0;
        l.font_size_pt = 10.0;
        l.leading_pt = 12.0;
        l.page_number_position = PageNumberPosition::TopOuter;
        l.page_number_start = PageNumberStart::FirstChapter;
        l.page_number_first = 241;
    }
    plate_project.image_overrides.insert(
        AssetId("plate".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..ImageSpec::default()
        },
    );
    let plate_archive = quire_core::archive::export_project_archive(&plate_project).unwrap();
    let mut plate_session = quire_core::session::QuireSession::new();
    plate_session.load_project_archive(&plate_archive).unwrap();
    plate_session.add_shared_fonts(&fonts);

    let cold_plate_p5 = plate_session
        .export_test_print_pdf(1, Some(NodeId(1)), 5, false)
        .expect("cold page 5 proof inside plates");
    if let Some(txt) = common::pdftotext(&cold_plate_p5, &["-layout"]) {
        assert!(
            !txt.contains("245") && !txt.contains("Body "),
            "page 5 must be an unnumbered plate, not skipped body prose with folio 245: {txt:?}"
        );
    }

    // 4. Cached 6-page clipped preview must not prevent a subsequent 32-page Sextodecimo sheet
    // Test Print from recompiling and covering all 32 plates.
    let mut sheet_work = Work::default();
    sheet_work.metadata.title = "Plate Sheet".into();
    sheet_work.assets.insert("pl", "image/png", png);
    let mut sheet_blocks = vec![Block::paragraph(vec![Inline::Text("Lead.".into())])];
    for _ in 0..32 {
        sheet_blocks.push(Block::Image {
            asset_id: AssetId("pl".into()),
            alt: "Plate".into(),
            caption: None,
        });
    }
    sheet_blocks
        .extend((0..468).map(|i| Block::paragraph(vec![Inline::Text(format!("End {i}."))])));
    sheet_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: sheet_blocks,
        children: Vec::new(),
    }];
    let mut sheet_project = Project::from_work(sheet_work);
    {
        let l = &mut sheet_project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.trim_height_mm = 235.2;
        l.margin_top_mm = 16.0;
        l.margin_bottom_mm = 16.0;
        l.font_size_pt = 10.0;
        l.leading_pt = 12.0;
        sheet_project.volumes[0].imposition.format = ImpositionFormat::Sextodecimo;
    }
    sheet_project.image_overrides.insert(
        AssetId("pl".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..ImageSpec::default()
        },
    );
    let sheet_archive = quire_core::archive::export_project_archive(&sheet_project).unwrap();
    let mut sheet_session = quire_core::session::QuireSession::new();
    sheet_session.load_project_archive(&sheet_archive).unwrap();
    sheet_session.add_shared_fonts(&fonts);

    let _prime = sheet_session
        .preview_chapter_window(1, Some(NodeId(1)), 6, 0, false, PreviewFormat::Svg)
        .expect("prime 6-page clipped preview");
    let _sextodecimo = sheet_session
        .export_test_print_pdf(1, Some(NodeId(1)), 1, true)
        .expect("Sextodecimo 32-page sheet must bypass shorter clipped cache and succeed");

    // 5. PartAndChapter continuation slice preserves Part title (`North · Harbour`), and a
    // Part introduction suppresses chapter running heads even on shifted continuation previews.
    let mut part_work = Work::default();
    part_work.metadata.title = "Part Book".into();
    part_work.tree = vec![LiteraryNode {
        id: NodeId(10),
        title: "North".into(),
        kind: NodeKind::Part,
        blocks: (0..600)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Intro line {i}."))]))
            .collect(),
        children: vec![LiteraryNode {
            id: NodeId(11),
            title: "Harbour".into(),
            kind: NodeKind::Chapter,
            blocks: (0..600)
                .map(|i| Block::paragraph(vec![Inline::Text(format!("Harbour line {i}."))]))
                .collect(),
            children: Vec::new(),
        }],
    }];
    let mut part_project = Project::from_work(part_work);
    {
        let l = &mut part_project.volumes[0].layout;
        l.include_title_page = false;
        l.include_end_page = false;
        l.running_headers = true;
        l.running_head_recto = RunningHeadRecto::PartAndChapter;
        l.page_number_position = PageNumberPosition::TopOuter;
    }
    let part_archive = quire_core::archive::export_project_archive(&part_project).unwrap();
    let mut part_session = quire_core::session::QuireSession::new();
    part_session.load_project_archive(&part_archive).unwrap();
    part_session.add_shared_fonts(&fonts);

    let ch_shifted = part_session
        .preview_chapter_window(1, Some(NodeId(11)), 2, 6, false, PreviewFormat::Pdf)
        .expect("shifted Harbour chapter preview");
    if let Some(txt) = common::pdftotext(ch_shifted.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(
            txt.contains("North") && txt.contains("Harbour"),
            "PartAndChapter continuation slice must show North · Harbour, got:\n{txt}"
        );
    }
    let intro_shifted = part_session
        .preview_chapter_window(1, Some(NodeId(10)), 2, 6, false, PreviewFormat::Pdf)
        .expect("shifted Part intro preview");
    if let Some(txt) = common::pdftotext(intro_shifted.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(
            !txt.contains("North"),
            "Part introduction continuation preview must suppress chapter running heads, got:\n{txt}"
        );
    }

    // 6. Unrenderable far-away page inside one giant single block returns explicit InvalidInput.
    let mut giant_work = Work::default();
    giant_work.metadata.title = "Single Giant Block".into();
    giant_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Monumental ".repeat(40_000),
        )])],
        children: Vec::new(),
    }];
    let mut giant_project = Project::from_work(giant_work);
    giant_project.volumes[0].layout.include_title_page = false;
    giant_project.volumes[0].layout.include_end_page = false;
    let giant_archive = quire_core::archive::export_project_archive(&giant_project).unwrap();
    let mut giant_session = quire_core::session::QuireSession::new();
    giant_session.load_project_archive(&giant_archive).unwrap();
    giant_session.add_shared_fonts(&fonts);
    let err = giant_session
        .export_test_print_pdf(1, Some(NodeId(1)), 120, false)
        .expect_err("unrenderable page inside clipped single block must return InvalidInput");
    assert!(matches!(err, SessionError::InvalidInput(_)));

    // 7. Hidden images before a plate must not cause cold ExactProof to stop early on soft line
    // estimates or diverge from a warmed cache.
    let mut hidden_plate_work = Work::default();
    hidden_plate_work.metadata.title = "Hidden Before Plate".into();
    hidden_plate_work
        .assets
        .insert("hid", "image/png", common::make_png(120, 180));
    hidden_plate_work
        .assets
        .insert("plt", "image/png", common::make_png(120, 180));
    let mut hp_blocks: Vec<Block> = (0..16)
        .map(|_| Block::Image {
            asset_id: AssetId("hid".into()),
            alt: "Hidden".into(),
            caption: None,
        })
        .collect();
    hp_blocks.push(Block::Image {
        asset_id: AssetId("plt".into()),
        alt: "Plate".into(),
        caption: None,
    });
    hp_blocks.extend((0..500).map(|i| {
        Block::paragraph(vec![Inline::Text(format!(
            "Following paragraph {i} with steady print prose."
        ))])
    }));
    hidden_plate_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: hp_blocks,
        children: Vec::new(),
    }];
    let mut hp_project = Project::from_work(hidden_plate_work);
    hp_project.volumes[0].layout.include_title_page = false;
    hp_project.volumes[0].layout.include_end_page = false;
    hp_project.image_overrides.insert(
        AssetId("hid".into()),
        ImageSpec {
            placement: ImagePlacement::Hidden,
            ..ImageSpec::default()
        },
    );
    hp_project.image_overrides.insert(
        AssetId("plt".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..ImageSpec::default()
        },
    );
    let hp_archive = quire_core::archive::export_project_archive(&hp_project).unwrap();
    let mut hp_cold = quire_core::session::QuireSession::new();
    hp_cold.load_project_archive(&hp_archive).unwrap();
    hp_cold.add_shared_fonts(&fonts);
    let cold_hp_p2 = hp_cold
        .export_test_print_pdf(1, Some(NodeId(1)), 2, false)
        .expect("cold ExactProof page 2 after 16 hidden images must succeed");
    let _warm = hp_cold
        .preview_chapter_window(1, Some(NodeId(1)), 6, 0, false, PreviewFormat::Svg)
        .expect("warm interactive preview");
    let warm_hp_p2 = hp_cold
        .export_test_print_pdf(1, Some(NodeId(1)), 2, false)
        .expect("warm ExactProof page 2 must also succeed");
    assert_eq!(
        lopdf::Document::load_mem(&cold_hp_p2)
            .unwrap()
            .get_pages()
            .len(),
        1
    );
    assert_eq!(
        lopdf::Document::load_mem(&warm_hp_p2)
            .unwrap()
            .get_pages()
            .len(),
        1
    );

    // 8. Failed ExactProof stopped before an oversized block must not poison Interactive cache,
    // and an ExactProof doc that succeeded on page 1 must not hide an oversized block on page 2.
    let mut iso_work = Work::default();
    iso_work.metadata.title = "Proof Cache Isolation".into();
    iso_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: vec![
            Block::paragraph(vec![Inline::Text("Opening lead paragraph.".into())]),
            Block::paragraph(vec![Inline::Text(format!(
                "OVERSIZED_STORY_START {}",
                "chronicle ".repeat(30_000)
            ))]),
        ],
        children: Vec::new(),
    }];
    let mut iso_project = Project::from_work(iso_work);
    iso_project.volumes[0].layout.include_title_page = false;
    iso_project.volumes[0].layout.include_end_page = false;
    let iso_archive = quire_core::archive::export_project_archive(&iso_project).unwrap();
    let mut iso_session = quire_core::session::QuireSession::new();
    iso_session.load_project_archive(&iso_archive).unwrap();
    iso_session.add_shared_fonts(&fonts);
    assert!(
        iso_session
            .export_test_print_pdf(1, Some(NodeId(1)), 1, false)
            .is_err(),
        "ExactProof page 1 must reject when oversized block 1 starts on page 1"
    );
    let interactive_p1 = iso_session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 0, false, PreviewFormat::Pdf)
        .expect("Interactive page 1 after failed ExactProof must show clipped block 1");
    if let Some(txt) = common::pdftotext(interactive_p1.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(
            txt.contains("OVERSIZED_STORY_START"),
            "Interactive page 1 must not reuse incomplete ExactProof doc hiding block 1: {txt:?}"
        );
    }

    // 8b. ExactProof succeeding on page 1 before an oversized block on page 2 must still let
    // Interactive page 2 recompile and show that block's opening text.
    let mut iso2_blocks: Vec<Block> = (0..18)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Prefix paragraph {i} with steady lines filling more than a single page cleanly. "
            ).repeat(3))])
        })
        .collect();
    iso2_blocks.push(Block::paragraph(vec![Inline::Text(format!(
        "OVERSIZED_PAGE2_START {}",
        "chronicle ".repeat(30_000)
    ))]));
    let mut iso2_work = Work::default();
    iso2_work.metadata.title = "Proof Cache Page 2 Isolation".into();
    iso2_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: iso2_blocks,
        children: Vec::new(),
    }];
    let mut iso2_project = Project::from_work(iso2_work);
    iso2_project.volumes[0].layout.include_title_page = false;
    iso2_project.volumes[0].layout.include_end_page = false;
    let iso2_archive = quire_core::archive::export_project_archive(&iso2_project).unwrap();
    let mut iso2_session = quire_core::session::QuireSession::new();
    iso2_session.load_project_archive(&iso2_archive).unwrap();
    iso2_session.add_shared_fonts(&fonts);
    let _p1_ok = iso2_session
        .export_test_print_pdf(1, Some(NodeId(1)), 1, false)
        .expect("ExactProof page 1 before oversized block on page 2 must succeed");
    let interactive_p2 = iso2_session
        .preview_chapter_window(1, Some(NodeId(1)), 2, 1, false, PreviewFormat::Pdf)
        .expect("Interactive page 2..3 must bypass stopped_before_oversized cache");
    if let Some(txt) = common::pdftotext(interactive_p2.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(
            txt.contains("OVERSIZED_PAGE2_START"),
            "Interactive page 2..3 must show clipped opening of oversized block: {txt:?}"
        );
    }

    // 9. Ragged 64-column x 2001-row table counts rendered rectangular cells (128,064 > 4,000).
    let mut ragged_rows = vec![vec![vec![Inline::Text("Wide".into())]; 64]];
    ragged_rows.extend((0..2_000).map(|_| vec![vec![Inline::Text("x".into())]]));
    let mut ragged_work = Work::default();
    ragged_work.metadata.title = "Ragged Table".into();
    ragged_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: vec![Block::Table {
            headers: Vec::new(),
            rows: ragged_rows,
        }],
        children: Vec::new(),
    }];
    let ragged_project = Project::from_work(ragged_work);
    let (total_cells, max_table_cells) = quire_core::structure::count_volume_table_cells(
        ragged_project.work().unwrap(),
        &ragged_project.volumes[0],
    );
    assert_eq!(total_cells, 2_001 * 64);
    assert_eq!(max_table_cells, 2_001 * 64);

    // 10. All-empty-row table charges 1 column per row (2,001 cells, matching Typst emission).
    let mut empty_tbl_work = Work::default();
    empty_tbl_work.metadata.title = "Empty Row Table".into();
    empty_tbl_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: vec![Block::Table {
            headers: Vec::new(),
            rows: vec![Vec::new(); 2_001],
        }],
        children: Vec::new(),
    }];
    let empty_tbl_project = Project::from_work(empty_tbl_work);
    let (empty_total, empty_max) = quire_core::structure::count_volume_table_cells(
        empty_tbl_project.work().unwrap(),
        &empty_tbl_project.volumes[0],
    );
    assert_eq!(empty_total, 2_001);
    assert_eq!(empty_max, 2_001);

    // 11. Soft-budget ExactProof must never poison a warm Interactive window that touches the
    // slice's trailing boundary page.
    let mut soft_work = Work::default();
    soft_work.metadata.title = "Soft Stop Cache".into();
    soft_work
        .assets
        .insert("pl", "image/png", common::make_png(120, 180));
    let mut soft_blocks: Vec<Block> = (0..4)
        .map(|i| Block::paragraph(vec![Inline::Text(format!("Opener {i}."))]))
        .collect();
    for _ in 0..7 {
        soft_blocks.push(Block::Image {
            asset_id: AssetId("pl".into()),
            alt: "Plate".into(),
            caption: None,
        });
    }
    soft_blocks.push(Block::paragraph(vec![Inline::Text("Alpha.".into())]));
    soft_blocks.push(Block::paragraph(vec![Inline::Text("Bravo.".into())]));
    soft_blocks
        .extend((0..500).map(|i| Block::paragraph(vec![Inline::Text(format!("Rest {i}."))])));
    soft_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Chapter 1".into(),
        kind: NodeKind::Chapter,
        blocks: soft_blocks,
        children: Vec::new(),
    }];
    let mut soft_project = Project::from_work(soft_work);
    soft_project.volumes[0].layout.include_title_page = false;
    soft_project.volumes[0].layout.include_end_page = false;
    soft_project.image_overrides.insert(
        AssetId("pl".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..ImageSpec::default()
        },
    );
    let soft_archive = quire_core::archive::export_project_archive(&soft_project).unwrap();
    let mut soft_session = quire_core::session::QuireSession::new();
    soft_session.load_project_archive(&soft_archive).unwrap();
    soft_session.add_shared_fonts(&fonts);
    let _p1 = soft_session
        .export_test_print_pdf(1, Some(NodeId(1)), 1, false)
        .expect("ExactProof page 1 succeeds");
    let warm_9 = soft_session
        .preview_chapter_window(1, Some(NodeId(1)), 9, 0, false, PreviewFormat::Pdf)
        .expect("warm Interactive pages 1..=9 must recompile past soft-stop boundary");
    if let Some(txt) = common::pdftotext(warm_9.pdf_bytes.as_ref().unwrap(), &["-layout"]) {
        assert!(
            txt.contains("Bravo."),
            "warm Interactive pages 1..=9 must include Bravo. just like a cold preview: {txt:?}"
        );
    }
}

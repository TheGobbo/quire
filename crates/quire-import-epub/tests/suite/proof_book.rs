//! Proof Book invariant suite (`web/e2e/fixtures/proof-book/`).
//!
//! Single source of truth for text, inline markup, smart typography, find/replace, alignment,
//! nested blocks, captions, keep-with-next, CJK/bidi, archive, and print round-trips.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use quire_core::edit::{ReadChapterOptions, ReplaceOptions, SampleWindow, TextFormat};
use quire_core::model::{
    Block, Caption, ImageSpecPatch, Inline, LiteraryNode, NodeId, NodeKind, TextAlign, Work,
    image_source_caption,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_import_epub::EpubImporter;
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn repo_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn load_expected() -> Value {
    let raw = fs::read_to_string(repo_path("web/e2e/fixtures/proof-book.expected.json"))
        .expect("read proof-book.expected.json");
    serde_json::from_str(&raw).expect("parse proof-book.expected.json")
}

fn collect_files_sorted(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("read proof-book dir")
        .map(|e| e.expect("dir entry"))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        if p.is_dir() {
            collect_files_sorted(root, &p, out);
        } else {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
}

/// Builds the Proof Book EPUB in memory with `mimetype` stored first, matching `buildProofBookEpub`.
fn build_proof_book_epub() -> (Vec<u8>, usize, Vec<String>) {
    let root = repo_path("web/e2e/fixtures/proof-book");
    let mut files = Vec::new();
    collect_files_sorted(&root, &root, &mut files);

    files.sort_by(|(a, _), (b, _)| {
        let a_is = a == "mimetype";
        let b_is = b == "mimetype";
        b_is.cmp(&a_is).then_with(|| a.cmp(b))
    });

    let mut total_bytes = 0usize;
    let mut xhtml_sentinels = Vec::new();
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        for (rel, path) in &files {
            let data = fs::read(path).unwrap_or_else(|e| panic!("read {rel}: {e}"));
            total_bytes += data.len();
            if rel.ends_with(".xhtml") && !rel.ends_with("nav.xhtml") {
                let text = String::from_utf8_lossy(&data);
                extract_sentinels(&text, &mut xhtml_sentinels);
            }
            let opts = if rel == "mimetype" {
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
            } else {
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
            };
            zw.start_file(rel, opts).expect("start zip file");
            zw.write_all(&data).expect("write zip entry");
        }
        zw.finish().expect("finish zip");
    }
    (buf.into_inner(), total_bytes, xhtml_sentinels)
}

fn extract_sentinels(text: &str, out: &mut Vec<String>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 6 <= bytes.len() {
        if &bytes[i..i + 3] == b"QP-"
            && bytes[i + 3].is_ascii_digit()
            && bytes[i + 4].is_ascii_digit()
            && bytes[i + 5].is_ascii_digit()
        {
            out.push(text[i..i + 6].to_string());
            i += 6;
        } else {
            i += 1;
        }
    }
}

fn proof_session() -> QuireSession {
    let mut session = QuireSession::new();
    let font_path = repo_path("web/public/fonts/LiberationSerif-Regular.ttf");
    if let Ok(font) = fs::read(&font_path) {
        session.add_font_bytes(font);
    }
    let (epub, _, _) = build_proof_book_epub();
    session
        .import_source(&EpubImporter, &epub)
        .expect("import Proof Book EPUB");
    session
}

fn find_node_by_title<'a>(work: &'a Work, title: &str) -> &'a LiteraryNode {
    fn walk<'a>(nodes: &'a [LiteraryNode], title: &str) -> Option<&'a LiteraryNode> {
        for n in nodes {
            if n.title == title {
                return Some(n);
            }
            if let Some(found) = walk(&n.children, title) {
                return Some(found);
            }
        }
        None
    }
    walk(&work.tree, title).unwrap_or_else(|| panic!("node '{title}' not found"))
}

fn node_id_by_title(session: &QuireSession, title: &str) -> NodeId {
    let work = session.project().unwrap().work().unwrap();
    find_node_by_title(work, title).id
}

fn tree_json(work: &Work) -> Value {
    serde_json::to_value(&work.tree).expect("serialize work tree")
}

#[derive(Default)]
struct KindCoverage {
    blocks: BTreeSet<&'static str>,
    inlines: BTreeSet<&'static str>,
    aligns: BTreeSet<&'static str>,
    node_kinds: BTreeSet<&'static str>,
}

fn record_align(align: Option<TextAlign>, cov: &mut KindCoverage) {
    let tag = match align {
        None => "none",
        Some(TextAlign::Left) => "left",
        Some(TextAlign::Center) => "center",
        Some(TextAlign::Right) => "right",
    };
    cov.aligns.insert(tag);
}

fn record_inlines(inlines: &[Inline], cov: &mut KindCoverage) {
    for inline in inlines {
        match inline {
            Inline::Text(_) => {
                cov.inlines.insert("text");
            }
            Inline::Emphasis(children) => {
                cov.inlines.insert("emphasis");
                record_inlines(children, cov);
            }
            Inline::Strong(children) => {
                cov.inlines.insert("strong");
                record_inlines(children, cov);
            }
            Inline::Superscript(_) => {
                cov.inlines.insert("superscript");
            }
            Inline::Subscript(_) => {
                cov.inlines.insert("subscript");
            }
            Inline::LineBreak => {
                cov.inlines.insert("line_break");
            }
            Inline::Footnote(children) => {
                cov.inlines.insert("footnote");
                record_inlines(children, cov);
            }
            Inline::Ruby { .. } => {
                cov.inlines.insert("ruby");
            }
        }
    }
}

fn record_blocks(blocks: &[Block], cov: &mut KindCoverage) {
    for block in blocks {
        match block {
            Block::Paragraph { content, align } => {
                cov.blocks.insert("paragraph");
                record_align(*align, cov);
                record_inlines(content, cov);
            }
            Block::Heading { content, align, .. } => {
                cov.blocks.insert("heading");
                record_align(*align, cov);
                record_inlines(content, cov);
            }
            Block::Preformatted { content, .. } => {
                cov.blocks.insert("preformatted");
                record_inlines(content, cov);
            }
            Block::SceneBreak => {
                cov.blocks.insert("scene_break");
            }
            Block::BlockQuote(children) => {
                cov.blocks.insert("blockquote");
                record_blocks(children, cov);
            }
            Block::List { ordered, items, .. } => {
                cov.blocks.insert(if *ordered {
                    "ordered_list"
                } else {
                    "unordered_list"
                });
                for item in items {
                    record_inlines(item, cov);
                }
            }
            Block::Table { headers, rows } => {
                cov.blocks.insert("table");
                for h in headers {
                    record_inlines(h, cov);
                }
                for row in rows {
                    for cell in row {
                        record_inlines(cell, cov);
                    }
                }
            }
            Block::Image { .. } => {
                cov.blocks.insert("image");
            }
        }
    }
}

fn record_nodes(nodes: &[LiteraryNode], cov: &mut KindCoverage) {
    for node in nodes {
        let tag = match node.kind {
            NodeKind::FrontMatter => "front_matter",
            NodeKind::BackMatter => "back_matter",
            NodeKind::Part => "part",
            NodeKind::Volume => "volume",
            NodeKind::Book => "book",
            NodeKind::Chapter => "chapter",
        };
        cov.node_kinds.insert(tag);
        record_blocks(&node.blocks, cov);
        record_nodes(&node.children, cov);
    }
}

#[test]
fn proof_book_kind_inventory() {
    let mut session = proof_session();
    let expected = load_expected();
    let work = session.project().unwrap().work().unwrap();

    assert_eq!(work.metadata.title, expected["title"].as_str().unwrap());
    assert_eq!(
        work.metadata.authors.first().map(String::as_str),
        expected["author"].as_str()
    );

    // Verify importer node kinds on edge sections (`00-note`, `10-short`, `11-plate`, `12-index`, `13-colophon`).
    assert_eq!(
        find_node_by_title(work, "About This Book").kind,
        NodeKind::FrontMatter
    );
    assert_eq!(
        find_node_by_title(work, "10. One Line").kind,
        NodeKind::Chapter
    );
    assert_eq!(
        find_node_by_title(work, "11. Plate").kind,
        NodeKind::Chapter
    );
    assert_eq!(find_node_by_title(work, "Index").kind, NodeKind::BackMatter);
    assert_eq!(
        find_node_by_title(work, "Colophon").kind,
        NodeKind::BackMatter
    );

    // Dominant `.body { text-align: left }` must be suppressed on body paragraphs while explicit
    // `style="text-align:left"` on 05-align survives as TextAlign::Left.
    let align_node = find_node_by_title(work, "5. Alignment");
    for (i, blk) in align_node.blocks.iter().enumerate().take(7) {
        assert!(
            matches!(blk, Block::Paragraph { align: None, .. }),
            "5. Alignment block {i} should inherit default alignment"
        );
    }
    assert!(matches!(
        align_node.blocks[7],
        Block::Paragraph {
            align: Some(TextAlign::Center),
            ..
        }
    ));
    assert!(matches!(
        align_node.blocks[8],
        Block::Paragraph {
            align: Some(TextAlign::Right),
            ..
        }
    ));
    assert!(matches!(
        align_node.blocks[9],
        Block::Paragraph {
            align: Some(TextAlign::Left),
            ..
        }
    ));

    // Note on EPUB route limitations (blankbook/spec.md §6.2 X4 & nav flattening):
    // - Nested BlockQuote inside BlockQuote imports flat (`06-nested` [2]).
    // - `quire-import-epub` flattens nested nav `<ol>` entries, so `Part`, `Volume`, and `Book`
    //   containers are exercised via `group_literary` below.
    let mut cov = KindCoverage::default();
    record_nodes(&work.tree, &mut cov);

    let ch1_to_5: Vec<NodeId> = [
        "1. Plain Prose",
        "2. Every Inline",
        "3. Typewriter Marks",
        "4. Thread, thread, THREAD",
        "5. Alignment",
    ]
    .iter()
    .map(|t| node_id_by_title(&session, t))
    .collect();
    let ch6_to_11: Vec<NodeId> = [
        "6. Blocks Inside Blocks",
        "7. Figures and Captions",
        "8. 日本語と中文",
        "9. Right-to-Left Passages",
        "10. One Line",
        "11. Plate",
    ]
    .iter()
    .map(|t| node_id_by_title(&session, t))
    .collect();
    let part1 = session
        .group_literary(NodeKind::Part, "Part I: Text".into(), &ch1_to_5)
        .expect("group Part I");
    let part2 = session
        .group_literary(NodeKind::Part, "Part II: Objects".into(), &ch6_to_11)
        .expect("group Part II");
    let vol1 = session
        .group_literary(NodeKind::Volume, "Volume I".into(), &[part1])
        .expect("group Volume I");
    let _book1 = session
        .group_literary(NodeKind::Book, "Book One".into(), &[vol1, part2])
        .expect("group Book One");

    let work_grouped = session.project().unwrap().work().unwrap();
    record_nodes(&work_grouped.tree, &mut cov);

    assert_eq!(
        cov.blocks,
        BTreeSet::from([
            "blockquote",
            "heading",
            "image",
            "ordered_list",
            "paragraph",
            "scene_break",
            "table",
            "unordered_list",
        ])
    );
    assert_eq!(
        cov.inlines,
        BTreeSet::from([
            "emphasis",
            "footnote",
            "line_break",
            "ruby",
            "strong",
            "subscript",
            "superscript",
            "text",
        ])
    );
    assert_eq!(
        cov.aligns,
        BTreeSet::from(["center", "left", "none", "right"])
    );
    assert_eq!(
        cov.node_kinds,
        BTreeSet::from([
            "back_matter",
            "book",
            "chapter",
            "front_matter",
            "part",
            "volume",
        ])
    );
}

#[test]
fn proof_book_budget_and_sentinels() {
    let expected = load_expected();
    let (_, total_bytes, sentinels) = build_proof_book_epub();

    let max_bytes = expected["max_source_bytes"].as_u64().unwrap() as usize;
    let max_words = expected["max_words"].as_u64().unwrap() as usize;
    assert!(
        total_bytes <= max_bytes,
        "Proof Book source size {total_bytes} exceeds budget {max_bytes}"
    );
    assert_eq!(
        sentinels.len(),
        expected["sentinels_total"].as_u64().unwrap() as usize
    );
    let uniq: BTreeSet<&String> = sentinels.iter().collect();
    assert_eq!(
        uniq.len(),
        sentinels.len(),
        "every QP-nnn sentinel must be unique"
    );
    for pair in sentinels.windows(2) {
        let a: u32 = pair[0][3..].parse().unwrap();
        let b: u32 = pair[1][3..].parse().unwrap();
        assert!(
            a < b,
            "sentinels must be strictly rising: {} before {}",
            pair[0],
            pair[1]
        );
    }

    let session = proof_session();
    let report = session.inspect_structure(0, 100).expect("inspect");
    assert_eq!(
        report.total_nodes,
        expected["spine_files"].as_u64().unwrap() as usize
    );
    assert!(
        report.total_words <= max_words,
        "Proof Book word count {} exceeds budget {max_words}",
        report.total_words
    );

    let vol1 = session.project().unwrap().volume(1).unwrap();
    let about_id = node_id_by_title(&session, "About This Book");
    let colophon_id = node_id_by_title(&session, "Colophon");
    assert!(
        vol1.node_ids.contains(&about_id),
        "About This Book must not be auto-excluded"
    );
    assert!(
        vol1.node_ids.contains(&colophon_id),
        "Colophon must not be auto-excluded"
    );
}

#[test]
fn proof_book_markup_round_trip() {
    let mut session = proof_session();
    let node_ids: Vec<(NodeId, String)> = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .tree
        .iter()
        .map(|n| (n.id, n.title.clone()))
        .collect();

    let mut checked = 0usize;
    for (nid, title) in node_ids {
        let view = session
            .read_chapter_with(
                nid,
                0,
                200,
                ReadChapterOptions {
                    format: TextFormat::Markup,
                    include_neighbors: false,
                    include_inlines: true,
                },
            )
            .expect("read chapter");
        for blk in view.blocks {
            if blk.kind == "paragraph" || blk.kind == "heading" {
                let markup = blk.markup.as_deref().expect("markup returned");
                let res = session
                    .edit_block_with(
                        nid,
                        blk.index,
                        Some(markup.to_string()),
                        TextFormat::Markup,
                        None,
                    )
                    .unwrap_or_else(|e| {
                        panic!("markup round-trip failed on '{title}' [{}]: {e}", blk.index)
                    });
                assert!(
                    !res.changed,
                    "no-op markup save unexpectedly reported changed on '{title}' [{}]: {markup}",
                    blk.index
                );
                checked += 1;
            }
        }
    }
    assert!(
        checked >= 100,
        "expected at least 100 paragraph/heading blocks, checked {checked}"
    );
}

#[test]
fn proof_book_plain_edit_keeps_structure() {
    fn count_spans(inlines: &[Inline]) -> usize {
        inlines
            .iter()
            .map(|inl| match inl {
                Inline::Text(_) => 0,
                Inline::Emphasis(c) | Inline::Strong(c) | Inline::Footnote(c) => 1 + count_spans(c),
                Inline::Superscript(_)
                | Inline::Subscript(_)
                | Inline::LineBreak
                | Inline::Ruby { .. } => 1,
            })
            .sum()
    }

    let mut session = proof_session();
    let nid = node_id_by_title(&session, "2. Every Inline");

    // X1: seed `Emphasis[Strong]` on block [8] via Markup, then verify no-op round-trip.
    let seeded = "QP-038 <i>Round the spine <b>before</b> you back it.</i>";
    let r = session
        .edit_block_with(nid, 8, Some(seeded.into()), TextFormat::Markup, None)
        .expect("seed Emphasis[Strong]");
    assert!(r.changed);
    let noop = session
        .edit_block_with(nid, 8, Some(seeded.into()), TextFormat::Markup, None)
        .expect("no-op after seed");
    assert!(!noop.changed);

    // Appending one character to the plain text of every block in `02-inlines` must preserve the
    // inline span count with zero flattening warnings.
    let view = session
        .read_chapter_with(
            nid,
            0,
            50,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_neighbors: false,
                include_inlines: true,
            },
        )
        .expect("read 02-inlines");
    for blk in view.blocks {
        let before_spans = {
            let work = session.project().unwrap().work().unwrap();
            let node = find_node_by_title(work, "2. Every Inline");
            match &node.blocks[blk.index] {
                Block::Paragraph { content, .. } => count_spans(content),
                other => panic!("unexpected block in 02-inlines: {other:?}"),
            }
        };
        let next_plain = format!("{}!", blk.text);
        let res = session
            .edit_block_with(nid, blk.index, Some(next_plain), TextFormat::Plain, None)
            .unwrap_or_else(|e| panic!("plain edit failed on 02-inlines [{}]: {e}", blk.index));
        assert!(res.changed);
        assert!(
            res.warnings.is_empty(),
            "plain append on 02-inlines [{}] warned: {:?}",
            blk.index,
            res.warnings
        );
        let after_spans = {
            let work = session.project().unwrap().work().unwrap();
            let node = find_node_by_title(work, "2. Every Inline");
            match &node.blocks[blk.index] {
                Block::Paragraph { content, .. } => count_spans(content),
                _ => unreachable!(),
            }
        };
        if blk.index == 9 {
            // X2: `<strong>...<em>...</em>...</strong>` imports as 3 unmerged `Strong` runs
            // (4 spans total) and the edit normalizer merges adjacent `Strong` runs on save to
            // 1 `Strong` + 1 `Emphasis` (2 spans). A second plain edit preserves 2 == 2.
            assert_eq!(before_spans, 4);
            assert_eq!(after_spans, 2);
            let res2 = session
                .edit_block_with(
                    nid,
                    blk.index,
                    Some(format!("{}!!", blk.text)),
                    TextFormat::Plain,
                    None,
                )
                .expect("second plain edit on X2 block [9]");
            assert!(res2.warnings.is_empty());
            let after_spans2 = match &find_node_by_title(
                session.project().unwrap().work().unwrap(),
                "2. Every Inline",
            )
            .blocks[9]
            {
                Block::Paragraph { content, .. } => count_spans(content),
                _ => unreachable!(),
            };
            assert_eq!(after_spans2, 2);
        } else {
            assert_eq!(
                before_spans, after_spans,
                "inline span count changed on 02-inlines [{}]",
                blk.index
            );
        }
    }
}

#[test]
fn proof_book_smart_typography_idempotent_and_undo() {
    let mut session = proof_session();
    let expected = load_expected();
    let original_tree = tree_json(session.project().unwrap().work().unwrap());

    let smart_id = node_id_by_title(&session, "3. Typewriter Marks");
    let cjk_id = node_id_by_title(&session, "8. 日本語と中文");
    let bidi_id = node_id_by_title(&session, "9. Right-to-Left Passages");
    let index_id = node_id_by_title(&session, "Index");

    let immutable_before = |s: &QuireSession| -> Vec<Block> {
        let w = s.project().unwrap().work().unwrap();
        let smart = w.find_node(smart_id).unwrap();
        let cjk = w.find_node(cjk_id).unwrap();
        let bidi = w.find_node(bidi_id).unwrap();
        let idx = w.find_node(index_id).unwrap();
        vec![
            smart.blocks[0].clone(),
            smart.blocks[10].clone(),
            smart.blocks[11].clone(),
            smart.blocks[12].clone(),
            cjk.blocks[5].clone(),
            bidi.blocks[2].clone(),
            idx.blocks[4].clone(),
            idx.blocks[8].clone(),
        ]
    };
    let must_not_change = immutable_before(&session);

    let dry = session
        .apply_smart_typography(None, true)
        .expect("smart dry run");
    let actual_rules: BTreeMap<String, usize> =
        serde_json::from_value(serde_json::to_value(&dry.by_rule).expect("serialize by_rule"))
            .expect("deserialize by_rule");
    let expected_rules: BTreeMap<String, usize> =
        serde_json::from_value(expected["smart_typography"]["by_rule"].clone())
            .expect("expected by_rule");

    assert_eq!(
        dry.substitutions,
        expected["smart_typography"]["total_substitutions"]
            .as_u64()
            .unwrap() as usize,
        "smart typography substitutions mismatch: actual total={}, blocks_modified={}, by_rule={actual_rules:?}",
        dry.substitutions,
        dry.blocks_modified
    );
    assert_eq!(
        dry.blocks_modified,
        expected["smart_typography"]["blocks_modified"]
            .as_u64()
            .unwrap() as usize,
        "smart typography blocks_modified mismatch: actual by_rule={actual_rules:?}"
    );
    assert_eq!(
        actual_rules, expected_rules,
        "smart typography by_rule mismatch"
    );

    let applied = session
        .apply_smart_typography(None, false)
        .expect("smart apply");
    assert_eq!(applied.substitutions, dry.substitutions);

    // Must-not-change blocks remain byte-identical.
    assert_eq!(immutable_before(&session), must_not_change);

    // Second dry-run is strictly idempotent (zero changes).
    let second = session
        .apply_smart_typography(None, true)
        .expect("second smart dry run");
    assert_eq!(second.substitutions, 0);
    assert_eq!(second.blocks_modified, 0);

    // Undo restores exact original tree.
    session.undo().expect("undo smart typography");
    assert_eq!(
        tree_json(session.project().unwrap().work().unwrap()),
        original_tree
    );
}

#[test]
fn proof_book_replace_round_trip_and_expected_counts() {
    let mut session = proof_session();
    let expected = load_expected();
    let original_blocks: Vec<(String, Vec<Block>)> = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .tree
        .iter()
        .map(|n| (n.title.clone(), n.blocks.clone()))
        .collect();
    let original_tree = tree_json(session.project().unwrap().work().unwrap());

    let count_thread = |s: &mut QuireSession, cs: bool, ww: bool, titles: bool| -> usize {
        s.replace_text_with(
            None,
            "thread",
            "QPTHREADTOKEN",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: cs,
                whole_word: ww,
                regex: false,
                include_titles: titles,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            true,
        )
        .expect("dry run thread")
        .replacements
    };

    let rt = &expected["replace_thread"];
    assert_eq!(
        count_thread(&mut session, false, false, false),
        rt["any_case"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, true, false, false),
        rt["case_sensitive"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, false, true, false),
        rt["whole_word"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, true, true, false),
        rt["case_and_whole"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, false, false, true),
        rt["with_titles_any_case"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, true, false, true),
        rt["with_titles_case_sensitive"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, false, true, true),
        rt["with_titles_whole_word"].as_u64().unwrap() as usize
    );
    assert_eq!(
        count_thread(&mut session, true, true, true),
        rt["with_titles_case_and_whole"].as_u64().unwrap() as usize
    );

    for q in expected["other_searches"].as_array().unwrap() {
        let find = q["find"].as_str().unwrap();
        let cs = q["case_sensitive"].as_bool().unwrap();
        let ww = q["whole_word"].as_bool().unwrap();
        let hits = q["hits"].as_u64().unwrap() as usize;
        let rep = session
            .replace_text_with(
                None,
                find,
                "QPREPL",
                &ReplaceOptions {
                    caption_placements: false,
                    own_only: false,
                    case_sensitive: cs,
                    whole_word: ww,
                    regex: false,
                    include_titles: false,
                    samples: SampleWindow::default(),
                    skip: None,
                    only: None,
                },
                true,
            )
            .unwrap_or_else(|e| panic!("dry run '{find}' failed: {e}"));
        assert_eq!(
            rep.replacements, hits,
            "search {find:?} (cs={cs}, ww={ww}) expected {hits} hits, got {}",
            rep.replacements
        );
    }

    // Replace `thread` -> `QPTHREADTOKEN` -> `thread` with case_sensitive: true and whole_word: false.
    let fwd = session
        .replace_text_with(
            None,
            "thread",
            "QPTHREADTOKEN",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: true,
                whole_word: false,
                regex: false,
                include_titles: true,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            false,
        )
        .expect("replace forward");
    assert_eq!(
        fwd.replacements,
        rt["with_titles_case_sensitive"].as_u64().unwrap() as usize
    );

    let back = session
        .replace_text_with(
            None,
            "QPTHREADTOKEN",
            "thread",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: true,
                whole_word: false,
                regex: false,
                include_titles: true,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            false,
        )
        .expect("replace back");
    assert_eq!(back.replacements, fwd.replacements);

    // Every block except `04-find` [4] (where `thr<i>ead</i>` crosses an inline boundary per §6.2)
    // is tree-identical, and `04-find` [4] has identical plain text.
    let after_nodes = &session.project().unwrap().work().unwrap().tree;
    assert_eq!(after_nodes.len(), original_blocks.len());
    for ((orig_title, orig_blks), curr) in original_blocks.iter().zip(after_nodes.iter()) {
        assert_eq!(orig_title, &curr.title);
        assert_eq!(orig_blks.len(), curr.blocks.len());
        for (idx, (ob, cb)) in orig_blks.iter().zip(curr.blocks.iter()).enumerate() {
            if orig_title == "4. Thread, thread, THREAD" && idx == 4 {
                assert_eq!(ob.plain_text(), cb.plain_text());
            } else {
                assert_eq!(ob, cb, "round-trip mismatch on '{orig_title}' block {idx}");
            }
        }
    }

    // Two undos restore the exact original tree (including `04-find` [4]).
    session.undo().expect("undo replace back");
    session.undo().expect("undo replace forward");
    assert_eq!(
        tree_json(session.project().unwrap().work().unwrap()),
        original_tree
    );
}

#[test]
fn proof_book_captions_and_keep_with_next() {
    let mut session = proof_session();
    let expected = load_expected();

    let find_pairs = |blocks: &[Block]| -> Vec<(usize, usize)> {
        (0..blocks.len())
            .filter_map(|i| match image_source_caption(blocks, i) {
                Some(Caption::Paired(_)) => Some((i, i + 1)),
                _ => None,
            })
            .collect()
    };

    // Verify exact paired captions across the entire book.
    let work = session.project().unwrap().work().unwrap();
    let mut actual_pairs = Vec::new();
    for node in &work.tree {
        for (img_idx, cap_idx) in find_pairs(&node.blocks) {
            actual_pairs.push((node.title.clone(), img_idx, cap_idx));
        }
    }
    let expected_pairs: Vec<(String, usize, usize)> = expected["caption_pairs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["node_title"].as_str().unwrap().to_string(),
                p["image_index"].as_u64().unwrap() as usize,
                p["caption_index"].as_u64().unwrap() as usize,
            )
        })
        .collect();
    assert_eq!(actual_pairs, expected_pairs);

    // Set keep-with-next on image [3] in `7. Figures and Captions`, then delete paragraph [2]
    // (`QP-172`) and check that the pair survives at [2]+[3] and keep-with-next shifts 3 -> 2.
    let fig_id = node_id_by_title(&session, "7. Figures and Captions");
    let mut kwn = BTreeMap::new();
    kwn.insert(fig_id, Some(vec![3]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("set keep-with-next on [3]");
    assert_eq!(
        session
            .project()
            .unwrap()
            .volume(1)
            .unwrap()
            .layout
            .keep_with_next_blocks
            .get(&fig_id)
            .cloned(),
        Some(BTreeSet::from([3]))
    );

    session
        .delete_blocks(fig_id, &[2])
        .expect("delete paragraph QP-172");
    assert_eq!(
        session
            .project()
            .unwrap()
            .volume(1)
            .unwrap()
            .layout
            .keep_with_next_blocks
            .get(&fig_id)
            .cloned(),
        Some(BTreeSet::from([2])),
        "keep-with-next index must shift down from 3 to 2 after deleting block 2"
    );
    let fig_node = find_node_by_title(
        session.project().unwrap().work().unwrap(),
        "7. Figures and Captions",
    );
    assert_eq!(
        find_pairs(&fig_node.blocks),
        vec![(2, 3), (9, 10)],
        "caption pairs must shift cleanly to [2]+[3] and [9]+[10]"
    );
}

#[test]
fn proof_book_refusals() {
    let mut session = proof_session();
    let prose_id = node_id_by_title(&session, "1. Plain Prose");
    let nested_id = node_id_by_title(&session, "6. Blocks Inside Blocks");
    let tree_before_edits = tree_json(session.project().unwrap().work().unwrap());

    // Scene break (`1. Plain Prose` [5] and [7]).
    for idx in [5, 7] {
        let err = session
            .edit_block(prose_id, idx, "cannot edit scene break".into())
            .expect_err("scene_break must be refused");
        assert!(
            err.to_string().to_ascii_lowercase().contains("scene")
                || err.to_string().to_ascii_lowercase().contains("cannot"),
            "unexpected scene_break refusal: {err}"
        );
    }

    // BlockQuote [1], Unordered List [3], Ordered List [4], Table [6].
    for idx in [1, 3, 4, 6] {
        let err = session
            .edit_block(nested_id, idx, "cannot edit nested block".into())
            .expect_err("nested block must be refused");
        assert!(!err.to_string().is_empty());
    }
    assert_eq!(
        tree_json(session.project().unwrap().work().unwrap()),
        tree_before_edits
    );

    // Part container with no direct blocks.
    let part_id = session
        .group_literary(NodeKind::Part, "Part I: Text".into(), &[prose_id])
        .expect("group Part I");
    let err = session
        .edit_block(part_id, 0, "cannot edit container".into())
        .expect_err("container with no direct blocks must be refused");
    assert!(
        err.to_string().to_ascii_lowercase().contains("container")
            || err.to_string().to_ascii_lowercase().contains("block"),
        "unexpected container refusal: {err}"
    );
}

#[test]
fn proof_book_archive_round_trip() {
    let mut session = proof_session();
    let fig_id = node_id_by_title(&session, "7. Figures and Captions");
    let mut kwn = BTreeMap::new();
    kwn.insert(fig_id, Some(vec![3]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("keep_with_next");
    let asset_id = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .assets
        .items
        .keys()
        .next()
        .cloned()
        .expect("at least one image asset");
    session
        .configure_image(
            asset_id,
            ImageSpecPatch {
                caption_override: Some(Some("Overridden proof caption.".into())),
                ..Default::default()
            },
        )
        .expect("configure_image");

    let before_tree = tree_json(session.project().unwrap().work().unwrap());
    let before_title = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .metadata
        .title
        .clone();
    let before_report = session.inspect_structure(0, 100).expect("inspect before");
    let before_kwn = session
        .project()
        .unwrap()
        .volume(1)
        .unwrap()
        .layout
        .keep_with_next_blocks
        .clone();
    let before_overrides =
        serde_json::to_value(&session.project().unwrap().image_overrides).unwrap();

    let archive = session.export_project_archive().expect("export .quire");

    let mut reloaded = QuireSession::new();
    reloaded
        .load_project_archive(&archive)
        .expect("load .quire");
    let after_work = reloaded.project().unwrap().work().unwrap();
    let after_report = reloaded.inspect_structure(0, 100).expect("inspect after");

    assert_eq!(tree_json(after_work), before_tree);
    assert_eq!(after_work.metadata.title, before_title);
    assert_eq!(
        reloaded
            .project()
            .unwrap()
            .volume(1)
            .unwrap()
            .layout
            .keep_with_next_blocks,
        before_kwn
    );
    assert_eq!(
        serde_json::to_value(&reloaded.project().unwrap().image_overrides).unwrap(),
        before_overrides
    );
    assert_eq!(after_report.total_nodes, before_report.total_nodes);
    assert_eq!(after_report.total_words, before_report.total_words);
}

#[test]
fn proof_book_print_round_trip() {
    let font_path = repo_path("web/public/fonts/LiberationSerif-Regular.ttf");
    if !font_path.exists() {
        eprintln!(
            "skipping proof_book_print_round_trip: font missing at {}",
            font_path.display()
        );
        return;
    }

    let expected = load_expected();
    let (_, _, all_sentinels) = build_proof_book_epub();
    let mut session = proof_session();
    let diag = session.compile_and_inspect(1).expect("compile Proof Book");

    // Static page-number index diagnostic (DA-02) must fire on `12-index`.
    assert!(
        diag.structured_warnings
            .iter()
            .any(|w| w.code == quire_core::diagnostics::WarningCode::StaticIndexPages),
        "expected StaticIndexPages warning on Proof Book Index: {:?}",
        diag.warnings
    );

    let pdf_bytes = session.compiled_pdf(1).expect("compiled PDF bytes");
    let pdf = lopdf::Document::load_mem(pdf_bytes).expect("parse compiled PDF");
    let page_nums: Vec<u32> = (1..=pdf.get_pages().len() as u32).collect();
    let text = pdf.extract_text(&page_nums).expect("extract PDF text");

    let non_printable: BTreeSet<&str> = expected["non_printable_sentinels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let mut printable_count = 0usize;
    let mut last_pos = 0usize;
    for sentinel in &all_sentinels {
        if non_printable.contains(sentinel.as_str()) {
            assert!(
                !text.contains(sentinel.as_str()),
                "non-printable alt sentinel {sentinel} unexpectedly appeared in PDF text"
            );
            continue;
        }
        let first = text
            .find(sentinel.as_str())
            .unwrap_or_else(|| panic!("sentinel {sentinel} missing from compiled PDF text"));
        // `QP-158` lives inside a `<thead>` (`table.header(..., repeat: true)`), so it may repeat
        // once if the table crosses a page break. Every other sentinel must appear strictly once.
        if sentinel != "QP-158" {
            assert!(
                text[first + sentinel.len()..]
                    .find(sentinel.as_str())
                    .is_none(),
                "sentinel {sentinel} appeared more than once in compiled PDF text"
            );
        }
        assert!(
            first >= last_pos,
            "sentinel {sentinel} appeared out of order (pos {first} < {last_pos})"
        );
        last_pos = first;
        printable_count += 1;
    }
    assert_eq!(
        printable_count,
        expected["sentinels_printable"].as_u64().unwrap() as usize
    );
}

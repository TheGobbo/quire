//! Clean EPUB 3.3 export and round-trip invariant suite.

use std::io::{Cursor, Read};

use quire_core::archive::export_project_archive;
use quire_core::command::{CoreCommand, CoreOutput};
use quire_core::diagnostics::WarningDetail;
use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat, ExportScope};
use quire_core::importer::Importer;
use quire_core::model::{
    AssetStore, Block, ImagePlacement, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind,
    PageDirection, Project, SourceWritingMode, TextAlign, Work, WorkMetadata,
};
use quire_core::session::QuireSession;
use quire_core::testkit::book_diff::assert_same_book;
use quire_import_epub::EpubImporter;
use zip::ZipArchive;

fn make_png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for p in img.pixels_mut() {
        *p = image::Rgb(rgb);
    }
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encode png");
    out.into_inner()
}

fn make_webp(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for p in img.pixels_mut() {
        *p = image::Rgb(rgb);
    }
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::WebP)
        .expect("encode webp");
    out.into_inner()
}

fn make_svg() -> Vec<u8> {
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80" viewBox="0 0 120 80"><rect width="120" height="80" fill="#224466"/></svg>"##.to_vec()
}

fn export_epub_from_project(
    project: Project,
    args: ExportManuscriptArgs,
) -> (
    Vec<u8>,
    usize,
    Vec<quire_core::diagnostics::StructuredWarning>,
) {
    let mut session = QuireSession::new();
    let archive = export_project_archive(&project).expect("seed archive");
    session
        .load_project_archive(&archive)
        .expect("load archive");
    let out = session
        .execute(CoreCommand::ExportManuscript(args))
        .expect("export epub");
    match out {
        CoreOutput::ManuscriptExported {
            format,
            bytes,
            filename_ext,
            mime_type,
            hidden_images_omitted,
            structured_warnings,
            ..
        } => {
            assert_eq!(format, ExportManuscriptFormat::Epub);
            assert_eq!(filename_ext, "epub");
            assert_eq!(mime_type, "application/epub+zip");
            (bytes, hidden_images_omitted, structured_warnings)
        }
        _ => panic!("unexpected CoreOutput variant"),
    }
}

/// Verifies OCF 3.3 strict `mimetype` requirement: first ZIP entry, Stored (`0`),
/// zero local extra-field bytes (`bytes[28..30] == [0, 0]`), exact ASCII payload.
fn assert_valid_epub_mimetype_header(epub_bytes: &[u8]) {
    assert!(epub_bytes.len() > 60, "epub too small");
    assert_eq!(&epub_bytes[0..4], b"PK\x03\x04", "ZIP local file header");
    let compression = u16::from_le_bytes([epub_bytes[8], epub_bytes[9]]);
    assert_eq!(compression, 0, "mimetype must use Stored (0) compression");
    let fname_len = u16::from_le_bytes([epub_bytes[26], epub_bytes[27]]) as usize;
    assert_eq!(fname_len, 8, "mimetype filename length");
    assert_eq!(
        &epub_bytes[28..30],
        &[0, 0],
        "mimetype local header extra-field length must be [0, 0]"
    );
    assert_eq!(&epub_bytes[30..38], b"mimetype");
    assert_eq!(&epub_bytes[38..58], b"application/epub+zip");
}

#[test]
fn epub_export_round_trips_rich_corpus_hierarchy_heuristics_and_images() {
    let png_bytes = make_png(16, 12, [10, 20, 30]);
    let gallery_png_bytes = make_png(12, 12, [50, 90, 130]);
    let webp_bytes = make_webp(14, 10, [40, 80, 120]);
    let svg_bytes = make_svg();
    let hidden_png = make_png(8, 8, [200, 10, 10]);

    let mut assets = AssetStore::default();
    let png_id = assets.insert("plate.png", "image/png", png_bytes.clone());
    let gallery_png_id = assets.insert("gallery.png", "image/png", gallery_png_bytes.clone());
    let webp_id = assets.insert("sketch.webp", "image/webp", webp_bytes.clone());
    let svg_id = assets.insert("crest.svg", "image/svg+xml", svg_bytes.clone());
    let hidden_id = assets.insert("hidden.png", "image/png", hidden_png.clone());

    // Build a comprehensive mixed-depth + 3-tier corpus covering nested hierarchy and media edge cases.
    let work = Work {
        metadata: WorkMetadata {
            title: "Wave 4E Proof Anthology".into(),
            authors: vec!["Ada Lovelace".into(), "Charles Babbage".into()],
            language: Some("en".into()),
            identifier: Some("urn:isbn:9780000000001".into()),
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Foreword".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening dedication prose.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Book,
                title: "Book One".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Volume,
                    title: "Volume I".into(),
                    blocks: Vec::new(),
                    children: vec![LiteraryNode {
                        id: NodeId(4),
                        kind: NodeKind::Part,
                        title: "Part I: Craft & Traps".into(),
                        blocks: Vec::new(),
                        children: vec![
                            LiteraryNode {
                                id: NodeId(5),
                                kind: NodeKind::Chapter,
                                // Chapter titled "Cover" must stay NodeKind::Chapter via epub:type.
                                title: "Cover".into(),
                                blocks: vec![
                                    // Leading heading matching chapter title must NOT be stripped!
                                    Block::Heading {
                                        level: 2,
                                        content: vec![Inline::Text("Cover".into())],
                                        align: Some(TextAlign::Center),
                                    },
                                    // All 8 inline variants, including footnote starting with "1 mile north".
                                    Block::paragraph(vec![
                                        Inline::Text("Plain ".into()),
                                        Inline::Emphasis(vec![Inline::Text("italic".into())]),
                                        Inline::Text(" and ".into()),
                                        Inline::Strong(vec![Inline::Text("bold".into())]),
                                        Inline::Text(" H".into()),
                                        Inline::Subscript("2".into()),
                                        Inline::Text("O".into()),
                                        Inline::Superscript("3".into()),
                                        Inline::LineBreak,
                                        Inline::Ruby {
                                            base: "漢字".into(),
                                            annotation: "かんじ".into(),
                                        },
                                        Inline::Footnote(vec![
                                            Inline::Text("1 mile north of ".into()),
                                            Inline::Emphasis(vec![Inline::Text(
                                                "Greenwich".into(),
                                            )]),
                                        ]),
                                    ]),
                                    // Literal "***" paragraph alongside real Block::SceneBreak.
                                    Block::paragraph(vec![Inline::Text("***".into())]),
                                    Block::SceneBreak,
                                    // Literal "• item" inside list must NOT strip bullet!
                                    Block::list(
                                        false,
                                        vec![
                                            vec![Inline::Text("• item literal bullet".into())],
                                            vec![Inline::Text("Second normal item".into())],
                                        ],
                                    ),
                                    Block::list(
                                        true,
                                        vec![
                                            vec![Inline::Text("First step".into())],
                                            vec![Inline::Text("Second step".into())],
                                        ],
                                    ),
                                    Block::BlockQuote(vec![Block::aligned_paragraph(
                                        vec![Inline::Text("Quoted verse.".into())],
                                        Some(TextAlign::Right),
                                    )]),
                                    // Headerless table AND headered table.
                                    Block::Table {
                                        headers: Vec::new(),
                                        rows: vec![vec![
                                            vec![Inline::Text("A1".into())],
                                            vec![Inline::Text("B1".into())],
                                        ]],
                                    },
                                    Block::Table {
                                        headers: vec![
                                            vec![Inline::Text("Col A".into())],
                                            vec![Inline::Text("Col B".into())],
                                        ],
                                        rows: vec![vec![
                                            vec![Inline::Text("R1A".into())],
                                            vec![Inline::Text("R1B".into())],
                                        ]],
                                    },
                                ],
                                children: Vec::new(),
                            },
                            LiteraryNode {
                                id: NodeId(6),
                                kind: NodeKind::Chapter,
                                // >50% left-aligned poetry chapter must keep TextAlign::Left.
                                title: "Verse & Plates".into(),
                                blocks: vec![
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Line one of poem".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Line two of poem".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Line three of poem".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Line four of poem".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    Block::aligned_paragraph(
                                        vec![Inline::Text("Line five of poem".into())],
                                        Some(TextAlign::Left),
                                    ),
                                    // Image with caption overridden via image_overrides.
                                    Block::Image {
                                        asset_id: png_id.clone(),
                                        alt: "Front plate".into(),
                                        caption: Some("Original caption".into()),
                                    },
                                    // Uncaptioned WebP paired with following prose caption paragraph.
                                    Block::Image {
                                        asset_id: webp_id.clone(),
                                        alt: "Field sketch".into(),
                                        caption: None,
                                    },
                                    Block::paragraph(vec![Inline::Text(
                                        "Fig. 2: Field sketch".into(),
                                    )]),
                                    // SVG with suppressed caption override.
                                    Block::Image {
                                        asset_id: svg_id.clone(),
                                        alt: "Crest".into(),
                                        caption: Some("Removed caption".into()),
                                    },
                                    // Hidden image (omitted by default).
                                    Block::Image {
                                        asset_id: hidden_id.clone(),
                                        alt: "Hidden draft".into(),
                                        caption: None,
                                    },
                                ],
                                children: Vec::new(),
                            },
                        ],
                    }],
                }],
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Part,
                title: "Part II: Gallery".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(8),
                    kind: NodeKind::Chapter,
                    // [Image, Paragraph("Back")] must NOT trigger Gutenberg lightbox back-link stripper!
                    title: "Single Image With Back".into(),
                    blocks: vec![
                        Block::Image {
                            asset_id: gallery_png_id.clone(),
                            alt: "Gallery plate".into(),
                            caption: None,
                        },
                        Block::paragraph(vec![Inline::Text("Back".into())]),
                    ],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(9),
                kind: NodeKind::BackMatter,
                title: "Appendix A".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Trailing root back matter sibling.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets,
        source_format: None,
        source_page_direction: Some(PageDirection::Ltr),
        source_writing_mode: Some(SourceWritingMode::HorizontalLtr),
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: None,
        replaced_asset_ids: Default::default(),
        replaced_asset_source_hashes: Default::default(),
        structure_decision: None,
    };

    let mut project = Project::from_work(work.clone());
    project.image_overrides.insert(
        png_id.clone(),
        ImageSpec {
            caption_override: Some("Overridden print caption".into()),
            ..ImageSpec::default()
        },
    );
    project.image_overrides.insert(
        svg_id.clone(),
        ImageSpec {
            caption_override: Some(String::new()),
            ..ImageSpec::default()
        },
    );
    project.image_overrides.insert(
        hidden_id.clone(),
        ImageSpec {
            placement: ImagePlacement::Hidden,
            ..ImageSpec::default()
        },
    );

    let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Epub);
    args.modified_utc = Some("2026-06-15T12:34:56Z".into());
    let (epub_bytes, hidden_omitted, warnings) = export_epub_from_project(project.clone(), args);

    assert_valid_epub_mimetype_header(&epub_bytes);
    assert_eq!(hidden_omitted, 1);
    assert!(
        warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ExportHiddenImagesOmitted { count: 1 })
        )),
        "expected ExportHiddenImagesOmitted warning: {warnings:?}"
    );

    // Verify `nav.xhtml` is NOT listed in `<spine>` and `dcterms:modified` matches our UTC input.
    {
        let mut za = ZipArchive::new(Cursor::new(&epub_bytes)).expect("open epub zip");
        let mut opf_str = String::new();
        za.by_name("OEBPS/content.opf")
            .expect("content.opf")
            .read_to_string(&mut opf_str)
            .unwrap();
        assert!(opf_str.contains("2026-06-15T12:34:56Z"));
        let spine_part = opf_str.split("<spine").nth(1).unwrap();
        assert!(!spine_part.contains("idref=\"nav\""));
    }

    let reimported = EpubImporter.import(&epub_bytes).expect("reimport epub");

    // Expected work after image overrides (replaced caption on png, paired caption kept as the
    // paragraph after the webp, cleared caption on svg, hidden image omitted).
    let mut expected = work.clone();
    let verse_blocks = &mut expected.tree[1].children[0].children[0].children[1].blocks;
    // Update png caption to override
    if let Block::Image { caption, .. } = &mut verse_blocks[5] {
        *caption = Some("Overridden print caption".into());
    }
    // Webp (index 6) keeps its paired caption paragraph at index 7 unchanged.
    // SVG caption suppressed (index 8)
    if let Block::Image { caption, .. } = &mut verse_blocks[8] {
        *caption = None;
    }
    // Hidden image omitted (index 9)
    verse_blocks.remove(9);

    assert_same_book(&expected, &reimported);

    // Now export with `include_hidden_images: true` and verify the hidden image IS included.
    let mut args_inc = ExportManuscriptArgs::new(ExportManuscriptFormat::Epub);
    args_inc.include_hidden_images = true;
    let (epub_inc, hidden_omitted_inc, warnings_inc) = export_epub_from_project(project, args_inc);
    assert_eq!(hidden_omitted_inc, 0);
    assert!(warnings_inc.is_empty());
    let reimported_inc = EpubImporter
        .import(&epub_inc)
        .expect("reimport with hidden");
    let verse_inc = &reimported_inc.tree[1].children[0].children[0].children[1].blocks;
    assert_eq!(
        verse_inc.len(),
        10,
        "hidden image must be present when include_hidden_images=true"
    );
}

#[test]
fn epub_export_preserves_single_chapter_subheadings_vertical_rl_and_volume_scope() {
    // 1. Single-chapter book with h2..h6 aligned + unaligned subheadings must NOT be split by
    //    the lone-chapter heading split, and VerticalRl + Rtl page direction must survive.
    let single_work = Work {
        metadata: WorkMetadata {
            title: "縦書き単章".into(),
            authors: vec!["夏目漱石".into()],
            language: Some("ja".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "第一章".into(),
            blocks: vec![
                Block::Heading {
                    level: 2,
                    content: vec![Inline::Text("節二".into())],
                    align: None,
                },
                Block::paragraph(vec![Inline::Text("本文一段落。".into())]),
                Block::Heading {
                    level: 3,
                    content: vec![Inline::Text("節三".into())],
                    align: Some(TextAlign::Center),
                },
                Block::Heading {
                    level: 4,
                    content: vec![Inline::Text("節四".into())],
                    align: Some(TextAlign::Right),
                },
                Block::Heading {
                    level: 5,
                    content: vec![Inline::Text("節五".into())],
                    align: Some(TextAlign::Left),
                },
                Block::Heading {
                    level: 6,
                    content: vec![Inline::Text("節六".into())],
                    align: None,
                },
                Block::paragraph(vec![Inline::Text("本文二段落。".into())]),
            ],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        source_format: None,
        source_page_direction: Some(PageDirection::Rtl),
        source_writing_mode: Some(SourceWritingMode::VerticalRl),
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: None,
        replaced_asset_ids: Default::default(),
        replaced_asset_source_hashes: Default::default(),
        structure_decision: None,
    };
    let (bytes, _, _) = export_epub_from_project(
        Project::from_work(single_work.clone()),
        ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
    );
    assert_valid_epub_mimetype_header(&bytes);
    let reimported = EpubImporter
        .import(&bytes)
        .expect("reimport single chapter");
    assert_same_book(&single_work, &reimported);

    // 2. Single-Part hierarchy + ExportScope::Volume filtering.
    let mut multi_work = Work {
        metadata: WorkMetadata {
            title: "Two Volume Series".into(),
            authors: vec!["Author".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Ch 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Volume one text.".into(),
                    )])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Chapter,
                    title: "Ch 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Volume two text.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets: AssetStore::default(),
        source_format: None,
        source_page_direction: Some(PageDirection::Ltr),
        source_writing_mode: Some(SourceWritingMode::HorizontalLtr),
        detected_language: None,
        import_warnings: Vec::new(),
        structured_import_warnings: Vec::new(),
        next_node_id: None,
        replaced_asset_ids: Default::default(),
        replaced_asset_source_hashes: Default::default(),
        structure_decision: None,
    };
    // Verify single-Part round-trip first.
    let (single_part_epub, _, _) = export_epub_from_project(
        Project::from_work(multi_work.clone()),
        ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
    );
    let reimp_single_part = EpubImporter
        .import(&single_part_epub)
        .expect("reimport single part");
    assert_same_book(&multi_work, &reimp_single_part);

    // Split into 2 physical volumes and export Volume 2 only.
    let mut session = QuireSession::new();
    let archive = export_project_archive(&Project::from_work(multi_work.clone())).unwrap();
    session.load_project_archive(&archive).unwrap();
    session
        .set_physical_splits(vec![
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2)],
                include_toc: None,
                toc: None,
            },
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(3)],
                include_toc: None,
                toc: None,
            },
        ])
        .expect("split into 2 volumes");
    let mut vol_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Epub);
    vol_args.scope = ExportScope::Volume;
    vol_args.volume_id = Some(2);
    let out = session
        .execute(CoreCommand::ExportManuscript(vol_args))
        .expect("export vol 2");
    let CoreOutput::ManuscriptExported {
        bytes: vol2_epub, ..
    } = out
    else {
        panic!("expected ManuscriptExported");
    };
    let reimp_vol2 = EpubImporter.import(&vol2_epub).expect("reimport vol 2");
    multi_work.tree[0].children.remove(0);
    assert_eq!(reimp_vol2.tree.len(), 1);
    assert_eq!(reimp_vol2.tree[0].kind, NodeKind::Part);
    assert_eq!(reimp_vol2.tree[0].children.len(), 1);
    assert_eq!(reimp_vol2.tree[0].children[0].title, "Ch 2");
}

fn build_test_epub(entries: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        zw.start_file(
            "mimetype",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zw.write_all(b"application/epub+zip").unwrap();
        let container = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
        zw.start_file("META-INF/container.xml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(container.as_bytes()).unwrap();
        for (path, content) in entries {
            zw.start_file(*path, SimpleFileOptions::default()).unwrap();
            zw.write_all(content.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

fn max_tree_depth(nodes: &[LiteraryNode]) -> usize {
    nodes
        .iter()
        .map(|n| 1 + max_tree_depth(&n.children))
        .max()
        .unwrap_or(0)
}

#[test]
fn epub_export_preserves_container_epigraph_prose_and_roundtrips() {
    let mut work = Work::default();
    work.metadata.title = "Part Epigraph EPUB".into();
    work.metadata.language = Some("en".into());
    work.source_page_direction = Some(PageDirection::Ltr);
    work.source_writing_mode = Some(SourceWritingMode::HorizontalLtr);

    let ch = LiteraryNode {
        id: NodeId(2),
        kind: NodeKind::Chapter,
        title: "Chapter One".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "First chapter body.".into(),
        )])],
        children: Vec::new(),
    };
    let part = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Part,
        title: "Part I".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Epigraph prose owned directly by Part I.".into(),
        )])],
        children: vec![ch],
    };
    work.tree.push(part);
    work.next_node_id = Some(3);

    let (bytes, _, _) = export_epub_from_project(
        Project::from_work(work.clone()),
        ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
    );
    let reimported = EpubImporter
        .import(&bytes)
        .expect("reimport epub with container prose");
    assert_eq!(reimported.tree.len(), 1);
    assert_eq!(reimported.tree[0].kind, NodeKind::Part);
    assert_eq!(reimported.tree[0].title, "Part I");
    assert_eq!(reimported.tree[0].blocks.len(), 1);
    assert_eq!(
        reimported.tree[0].blocks[0],
        Block::paragraph(vec![Inline::Text(
            "Epigraph prose owned directly by Part I.".into()
        )])
    );
    assert_eq!(reimported.tree[0].children.len(), 1);
    assert_eq!(reimported.tree[0].children[0].title, "Chapter One");
}

#[test]
fn epub_split_suppression_only_gates_on_quire_chapter_title_not_generic_frontmatter() {
    // Third-party EPUB with titlepage.xhtml (<body epub:type="frontmatter">) plus a single large
    // body file containing multiple <h2> headings and no TOC fragments MUST still split on <h2>.
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:third-party-split</dc:identifier>
    <dc:title>Third Party Omnibus</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="tp" href="titlepage.xhtml" media-type="application/xhtml+xml"/>
    <item id="body" href="body.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="tp"/>
    <itemref idref="body"/>
  </spine>
</package>"#;
    let nav = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="titlepage.xhtml">Title Page</a></li>
  <li><a href="body.xhtml">Book Text</a></li>
</ol></nav></body></html>"#;
    let titlepage = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body epub:type="frontmatter"><h1>Third Party Omnibus</h1><p>By An Author</p></body></html>"#;
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <h2>Chapter One</h2>
  <p>Opening scene prose in chapter one.</p>
  <h2>Chapter Two</h2>
  <p>Second scene prose in chapter two.</p>
  <h2>Chapter Three</h2>
  <p>Third scene prose in chapter three.</p>
</body></html>"#;

    let epub = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/titlepage.xhtml", titlepage),
        ("OEBPS/body.xhtml", body),
    ]);
    let imported = EpubImporter.import(&epub).expect("import third-party epub");
    let chapter_titles: Vec<&str> = imported
        .tree
        .iter()
        .filter(|n| n.kind == NodeKind::Chapter)
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(
        chapter_titles,
        vec!["Chapter One", "Chapter Two", "Chapter Three"],
        "generic epub:type=frontmatter on titlepage must not suppress single-file h2 splitting"
    );
}

#[test]
fn epub_deep_nested_nav_is_capped_and_roundtrips_through_quire_archive() {
    use quire_core::archive::import_project_archive;

    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:deep-nav</dc:identifier>
    <dc:title>Deep Nav Book</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;

    let mut nav = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>"#,
    );
    for i in 1..=60 {
        nav.push_str(&format!("<li><span epub:type=\"part\">Part {i}</span><ol>"));
    }
    nav.push_str(r#"<li><a href="ch1.xhtml">Deep Chapter</a></li>"#);
    for _ in 1..=60 {
        nav.push_str("</ol></li>");
    }
    nav.push_str("</ol></nav></body></html>");

    let ch1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body><h1>Deep Chapter</h1><p>Survives depth cap and archive round-trip.</p></body></html>"#;

    let epub = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", &nav),
        ("OEBPS/ch1.xhtml", ch1),
    ]);
    let imported = EpubImporter.import(&epub).expect("import 60-deep nav epub");
    // Container nesting depth <= 8 (so total tree depth including leaf chapter <= 9).
    let depth = max_tree_depth(&imported.tree);
    assert!(
        depth <= 9,
        "expected container depth <= 8 (tree depth <= 9), got {depth}"
    );
    assert_eq!(imported.reading_order_nodes().len(), 1);

    let archive = export_project_archive(&Project::from_work(imported))
        .expect("export capped work to .quire");
    let reloaded = import_project_archive(&archive).expect("reload .quire archive");
    assert_eq!(reloaded.work().unwrap().reading_order_nodes().len(), 1);
}

#[test]
fn epub_trailing_doc_backlink_still_strips_redundant_leading_note_number() {
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:trailing-backlink</dc:identifier>
    <dc:title>Footnotes Book</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;
    let ch1 = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Notes</title></head>
<body>
  <h1>Notes</h1>
  <p>External note<a id="r1" epub:type="noteref" href="#fn1">1</a> and Quire note<a id="r2" epub:type="noteref" href="#fn2">2</a>.</p>
  <aside id="fn1" epub:type="footnote"><p>1. External prose <a role="doc-backlink" href="#r1">↩</a></p></aside>
  <aside id="fn2" epub:type="footnote"><p><a role="doc-backlink" href="#r2">2.</a> 2. Preserved numbered item</p></aside>
</body></html>"##;

    let epub = build_test_epub(&[("OEBPS/content.opf", opf), ("OEBPS/ch1.xhtml", ch1)]);
    let imported = EpubImporter.import(&epub).expect("import footnotes epub");
    let inlines = imported.tree[0]
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Paragraph { content, .. } => Some(content),
            _ => None,
        })
        .expect("expected paragraph");
    let notes: Vec<String> = inlines
        .iter()
        .filter_map(|inl| match inl {
            Inline::Footnote(inner) => {
                let mut s = String::new();
                for child in inner {
                    child.plain_text(&mut s);
                }
                Some(s)
            }
            _ => None,
        })
        .collect();
    assert_eq!(notes.len(), 2);
    assert_eq!(
        notes[0], "External prose",
        "trailing doc-backlink must still strip redundant leading '1.'"
    );
    assert_eq!(
        notes[1], "2. Preserved numbered item",
        "leading doc-backlink must preserve intentional numbered text after it"
    );
}

#[test]
fn epub_unlinked_spine_item_inherits_active_nav_container() {
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:unlinked-spine</dc:identifier>
    <dc:title>Active Container Inheritance</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/>
    <item id="inter" href="inter.xhtml" media-type="application/xhtml+xml"/>
    <item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/>
    <item id="app" href="app.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="c1"/>
    <itemref idref="inter"/>
    <itemref idref="c2"/>
    <itemref idref="app"/>
  </spine>
</package>"#;
    let nav = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><span epub:type="part">Part I</span>
    <ol>
      <li><a href="c1.xhtml">Chapter One</a></li>
      <li><a href="c2.xhtml">Chapter Two</a></li>
    </ol>
  </li>
  <li><a href="app.xhtml">Appendix A</a></li>
</ol></nav></body></html>"#;
    let c1 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title></head><body><h1>Chapter One</h1><p>One.</p></body></html>"#;
    let inter = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Interlude</title></head><body><h1>Interlude</h1><p>Between chapters.</p></body></html>"#;
    let c2 = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter Two</title></head><body><h1>Chapter Two</h1><p>Two.</p></body></html>"#;
    let app = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Appendix A</title></head><body><h1>Appendix A</h1><p>Notes.</p></body></html>"#;

    let epub = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav),
        ("OEBPS/c1.xhtml", c1),
        ("OEBPS/inter.xhtml", inter),
        ("OEBPS/c2.xhtml", c2),
        ("OEBPS/app.xhtml", app),
    ]);
    let imported = EpubImporter.import(&epub).expect("import epub");
    assert_eq!(
        imported.tree.len(),
        2,
        "Part I must not split into duplicate parts around unlinked spine item: {:#?}",
        imported.tree
    );
    assert_eq!(imported.tree[0].kind, NodeKind::Part);
    assert_eq!(imported.tree[0].title, "Part I");
    let part_children: Vec<&str> = imported.tree[0]
        .children
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(
        part_children,
        vec!["Chapter One", "Interlude", "Chapter Two"]
    );
    assert_eq!(imported.tree[1].title, "Appendix A");
}

#[test]
fn epub_deep_large_nav_containers_with_10k_entries_import_fast_and_bounded() {
    // 8 nested <span epub:type="part"> containers each with a 16 KiB title
    // (including multibyte UTF-8 characters across the 512-byte boundary) and 10,000 leaf <a>
    // entries must import quickly with bounded memory and capped container titles (<= 512 B).
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:h1-container-arena</dc:identifier>
    <dc:title>Indexed Nav Arena</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;

    let big_title = format!("{}{}", "あ".repeat(170), "X".repeat(16 * 1024));
    let mut nav = String::with_capacity(512 * 1024);
    nav.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>"#,
    );
    for i in 1..=8 {
        nav.push_str(&format!(
            "<li><span epub:type=\"part\">P{i} {big_title}</span><ol>"
        ));
    }
    nav.push_str(r#"<li><a href="ch1.xhtml">Lead</a></li>"#);
    for i in 1..10_000 {
        nav.push_str(&format!(r#"<li><a href="ch1.xhtml#s{i}">S{i}</a></li>"#));
    }
    for _ in 1..=8 {
        nav.push_str("</ol></li>");
    }
    nav.push_str("</ol></nav></body></html>");

    let ch1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body><h1>Lead</h1><p>Bounded container arena prose.</p></body></html>"#;

    let epub = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", &nav),
        ("OEBPS/ch1.xhtml", ch1),
    ]);
    let imported = EpubImporter
        .import(&epub)
        .expect("8 nested 16 KiB containers x 10,000 nav entries must import cleanly");

    assert_eq!(max_tree_depth(&imported.tree), 9);
    let mut cur = &imported.tree[0];
    for lvl in 1..=8 {
        assert_eq!(cur.kind, NodeKind::Part);
        assert!(
            cur.title.len() <= 512,
            "container level {lvl} title must be capped at 512 bytes (got {})",
            cur.title.len()
        );
        assert!(cur.title.starts_with(&format!("P{lvl} ")));
        cur = &cur.children[0];
    }
    assert_eq!(cur.kind, NodeKind::Chapter);
    assert_eq!(cur.title, "Lead");
}

#[test]
fn epub_single_spine_fragment_split_places_unmatched_intro_inside_typed_nav_container() {
    // Single-spine-file EPUB using fragment splits with a typed nav container
    // linked to the unfragmented file must keep the intro prose on that container rather than
    // dropping it at root beside an empty duplicate container.
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:l1-frag-container</dc:identifier>
    <dc:title>Single Spine Containers</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="book" href="book.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="book"/></spine>
</package>"#;

    let nav_linked = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><a href="book.xhtml" epub:type="part">Part I</a>
    <ol>
      <li><a href="book.xhtml#ch1">Chapter 1</a></li>
      <li><a href="book.xhtml#ch2">Chapter 2</a></li>
    </ol>
  </li>
</ol></nav></body></html>"#;

    let book = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <p>Part I epigraph intro.</p>
  <h2 id="ch1">Chapter 1</h2>
  <p>First chapter body.</p>
  <h2 id="ch2">Chapter 2</h2>
  <p>Second chapter body.</p>
</body></html>"#;

    let epub_linked = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav_linked),
        ("OEBPS/book.xhtml", book),
    ]);
    let imported = EpubImporter
        .import(&epub_linked)
        .expect("import single-spine fragment container epub");
    assert_eq!(
        imported.tree.len(),
        1,
        "intro must not land at root beside an empty duplicate container: {:#?}",
        imported.tree
    );
    assert_eq!(imported.tree[0].kind, NodeKind::Part);
    assert_eq!(imported.tree[0].title, "Part I");
    assert_eq!(
        imported.tree[0].blocks,
        vec![Block::paragraph(vec![Inline::Text(
            "Part I epigraph intro.".into()
        )])]
    );
    let child_titles: Vec<&str> = imported.tree[0]
        .children
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(child_titles, vec!["Chapter 1", "Chapter 2"]);

    // Also verify <span> container wrapping unfragmented intro + fragment chapters.
    let nav_span = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
  <li><span epub:type="part">Part I</span>
    <ol>
      <li><a href="book.xhtml">Intro</a></li>
      <li><a href="book.xhtml#ch1">Chapter 1</a></li>
      <li><a href="book.xhtml#ch2">Chapter 2</a></li>
    </ol>
  </li>
</ol></nav></body></html>"#;
    let epub_span = build_test_epub(&[
        ("OEBPS/content.opf", opf),
        ("OEBPS/nav.xhtml", nav_span),
        ("OEBPS/book.xhtml", book),
    ]);
    let imported_span = EpubImporter
        .import(&epub_span)
        .expect("import span container single-spine epub");
    assert_eq!(imported_span.tree.len(), 1);
    assert_eq!(imported_span.tree[0].kind, NodeKind::Part);
    let span_children: Vec<&str> = imported_span.tree[0]
        .children
        .iter()
        .map(|n| n.title.as_str())
        .collect();
    assert_eq!(span_children, vec!["Intro", "Chapter 1", "Chapter 2"]);
}

#[test]
fn epub_third_party_epub_type_without_quire_chapter_title_does_not_override_heuristics() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    // Third-party EPUBs (such as Standard Ebooks `<section epub:type="part">`
    // divider pages or lightbox wrappers tagged with `epub:type="bodymatter chapter"`) without
    // `<h1 class="quire-chapter-title">` must NOT override `classify_node` / lightbox heuristics.
    let opf = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="id">urn:test:l2-third-party-epub-type</dc:identifier>
    <dc:title>Standard Ebooks Style</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="text/chapter-1.xhtml" media-type="application/xhtml+xml"/>
    <item id="lb" href="text/lightbox.xhtml" media-type="application/xhtml+xml"/>
    <item id="qcov" href="text/quire-cover.xhtml" media-type="application/xhtml+xml"/>
    <item id="img1" href="images/plate.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="lb"/>
    <itemref idref="qcov"/>
  </spine>
</package>"#;

    let ch1 = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Part I</title></head>
<body epub:type="bodymatter">
  <section epub:type="part">
    <h1>Part I</h1>
    <p>Third-party section without quire-chapter-title.</p>
  </section>
</body></html>"#;

    let lb = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Plate Wrapper</title></head>
<body epub:type="bodymatter chapter">
  <p><img src="../images/plate.png" alt="Full Plate"/></p>
  <p><a href="chapter-1.xhtml">Back</a></p>
</body></html>"#;

    let qcov = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Cover</title></head>
<body epub:type="bodymatter chapter">
  <section epub:type="bodymatter chapter">
    <h1 class="quire-chapter-title">Cover</h1>
    <p>Quire-exported chapter legitimately named Cover.</p>
  </section>
</body></html>"#;

    let png = make_png(8, 8, [30, 60, 90]);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        zw.start_file(
            "mimetype",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zw.write_all(b"application/epub+zip").unwrap();
        zw.start_file("META-INF/container.xml", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
        )
        .unwrap();
        for (path, data) in [
            ("OEBPS/content.opf", opf.as_bytes()),
            ("OEBPS/text/chapter-1.xhtml", ch1.as_bytes()),
            ("OEBPS/text/lightbox.xhtml", lb.as_bytes()),
            ("OEBPS/text/quire-cover.xhtml", qcov.as_bytes()),
            ("OEBPS/images/plate.png", png.as_slice()),
        ] {
            zw.start_file(path, SimpleFileOptions::default()).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }

    let imported = EpubImporter
        .import(&cursor.into_inner())
        .expect("import third-party epub");
    assert_eq!(imported.tree.len(), 3);
    assert_eq!(
        imported.tree[0].kind,
        NodeKind::Chapter,
        "third-party <section epub:type='part'> must not override classify_node"
    );
    assert_eq!(
        imported.tree[1].kind,
        NodeKind::BackMatter,
        "third-party lightbox wrapper with epub:type='chapter' must stay BackMatter"
    );
    assert_eq!(
        imported.tree[2].kind,
        NodeKind::Chapter,
        "Quire-exported chapter with quire-chapter-title named Cover must stay Chapter"
    );
}

/// A preformatted block, at the top level or in a blockquote, exports as `<pre>` and imports back
/// unchanged: every line, its indentation and inner space runs, blank lines, markup characters,
/// per-line emphasis, and the language.
#[test]
fn epub_export_round_trips_preformatted_blocks() {
    use quire_core::testkit::run_seeded;
    let words = [
        "fn",
        "main()",
        "{",
        "}",
        "a < b && c > d",
        "\"quoted\"",
        "x  =  1;",
        "someVeryLongIdentifierNameWithoutAnyBreak",
    ];
    run_seeded("epub_preformatted_roundtrip", 40, |_seed, rng| {
        let mut blocks = vec![Block::paragraph(vec![Inline::Text("Before.".into())])];
        for _ in 0..1 + rng.range(3) {
            let mut content = Vec::new();
            let line_count = 1 + rng.range(6);
            for idx in 0..line_count {
                let blank = idx > 0 && idx + 1 < line_count && rng.bool_pct(20);
                if idx > 0 {
                    content.push(Inline::LineBreak);
                }
                if blank {
                    continue;
                }
                let indent = " ".repeat(rng.range(9));
                let word = words[rng.range(words.len())].to_string();
                if rng.bool_pct(25) {
                    if !indent.is_empty() {
                        content.push(Inline::Text(indent));
                    }
                    content.push(Inline::Emphasis(vec![Inline::Text(word)]));
                } else {
                    content.push(Inline::Text(format!("{indent}{word}")));
                }
            }
            let language = rng
                .bool_pct(50)
                .then(|| ["rust", "python", "java"][rng.range(3)].to_string());
            let block = Block::Preformatted { content, language };
            if rng.bool_pct(30) {
                blocks.push(Block::BlockQuote(vec![block]));
            } else {
                blocks.push(block);
            }
            blocks.push(Block::paragraph(vec![Inline::Text("Between.".into())]));
        }
        let mut work = Work::default();
        work.metadata.title = "Code Book".into();
        work.metadata.language = Some("en".into());
        work.source_page_direction = Some(PageDirection::Ltr);
        work.source_writing_mode = Some(SourceWritingMode::HorizontalLtr);
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Listings".into(),
            blocks,
            children: Vec::new(),
        });
        work.next_node_id = Some(2);
        let (bytes, _, _) = export_epub_from_project(
            Project::from_work(work.clone()),
            ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        );
        let reimported = EpubImporter.import(&bytes).expect("reimport");
        assert_same_book(&work, &reimported);
    });
}

/// An untitled node leaves as an EPUB with a fallback label ("Chapter 2", "Part 1") in its
/// contents entry and `<title>`, so e-readers list it, and comes back untitled with its kind
/// (`DA-12`). A book with no language leaves as `und` and comes back with none.
#[test]
fn epub_export_round_trips_untitled_nodes_and_a_book_with_no_language() {
    let para = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
    let node = |id: u32, kind: NodeKind, title: &str, blocks: Vec<Block>| LiteraryNode {
        id: NodeId(id),
        kind,
        title: title.into(),
        blocks,
        children: Vec::new(),
    };
    let mut work = Work::default();
    work.metadata.title = "Untitled Pieces".into();
    work.source_page_direction = Some(PageDirection::Ltr);
    work.source_writing_mode = Some(SourceWritingMode::HorizontalLtr);
    work.tree = vec![
        node(1, NodeKind::FrontMatter, "", vec![para("An epigraph.")]),
        node(2, NodeKind::Chapter, "Opening", vec![para("Titled prose.")]),
        node(3, NodeKind::Chapter, "", vec![para("Untitled prose.")]),
        LiteraryNode {
            children: vec![node(5, NodeKind::Chapter, "", vec![para("Inside.")])],
            ..node(4, NodeKind::Part, "", vec![para("A part's own prose.")])
        },
        LiteraryNode {
            children: vec![node(7, NodeKind::Chapter, "Within", vec![para("More.")])],
            ..node(6, NodeKind::Part, "", Vec::new())
        },
        node(8, NodeKind::Chapter, "", Vec::new()),
        node(9, NodeKind::BackMatter, "", vec![para("A colophon.")]),
    ];
    work.next_node_id = Some(10);

    let (bytes, _, _) = export_epub_from_project(
        Project::from_work(work.clone()),
        ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
    );
    let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).expect("open epub");
    let mut nav = String::new();
    archive
        .by_name("OEBPS/nav.xhtml")
        .expect("nav.xhtml")
        .read_to_string(&mut nav)
        .expect("read nav");
    assert!(
        nav.contains(">Chapter 2</a>") && nav.contains(">Part 2</span>"),
        "e-readers list untitled nodes by their fallback label: {nav}"
    );

    let reimported = EpubImporter.import(&bytes).expect("reimport");
    assert_same_book(&work, &reimported);
}

/// Vertical text can be bound on the left, and the spine then says so.
#[test]
fn epub_export_round_trips_vertical_text_bound_on_either_side() {
    for (side, spine) in [
        (PageDirection::Ltr, r#"page-progression-direction="ltr""#),
        (PageDirection::Rtl, r#"page-progression-direction="rtl""#),
    ] {
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
                children: Vec::new(),
            }],
            source_page_direction: Some(side),
            source_writing_mode: Some(SourceWritingMode::VerticalRl),
            next_node_id: Some(2),
            ..Work::default()
        };
        work.metadata.title = "Neko".into();
        work.metadata.language = Some("ja".into());
        let (bytes, _, _) = export_epub_from_project(
            Project::from_work(work.clone()),
            ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        );
        let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice())).expect("open epub");
        let mut opf = String::new();
        archive
            .by_name("OEBPS/content.opf")
            .expect("content.opf")
            .read_to_string(&mut opf)
            .expect("read opf");
        assert!(opf.contains(spine), "{opf}");

        let reimported = EpubImporter.import(&bytes).expect("reimport");
        assert_same_book(&work, &reimported);
        let layout = &Project::from_work(reimported).volumes[0].layout;
        assert_eq!(layout.page_direction, side);
    }
}

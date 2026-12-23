//! Made-up books that hold every feature a trip could lose.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use quire_core::importer::postprocess::collapse_title_ws;
use quire_core::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AssetStore, Block, ChapterHeadingOrnamentPosition,
    ChapterLabelMode, ImagePlacement, ImageRotation, ImageSpec, Inline, LiteraryNode, NodeId,
    NodeKind, OrderedListStyle, PageArtworkFraming, PageDirection, PageNumberPosition, Project,
    RunningHeadRecto, SourceWritingMode, TextAlign, TextCase, Work, WorkMetadata,
};

fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encode png");
    out.into_inner()
}

/// A lossless WebP picture with an alpha channel, which the Word export writes as a PNG.
fn webp(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(w, h, image::Rgba(rgba));
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::WebP)
        .expect("encode webp");
    out.into_inner()
}

fn text(s: &str) -> Inline {
    Inline::Text(s.into())
}

fn para(content: Vec<Inline>) -> Block {
    Block::paragraph(content)
}

fn node(id: u32, kind: NodeKind, title: &str, blocks: Vec<Block>) -> LiteraryNode {
    LiteraryNode {
        id: NodeId(id),
        kind,
        title: title.into(),
        blocks,
        children: Vec::new(),
    }
}

/// A left-to-right book with front and back matter, a part holding a chapter and a nested part
/// with its own prose, untitled front matter, chapter and part, every block and inline kind,
/// framed and captioned pictures (one of them a WebP), a chapter left out of print, and a part
/// with nothing printed in it.
pub fn every_feature() -> Project {
    let mut assets = AssetStore::default();
    let plate = assets.insert("plate.png", "image/png", png(16, 12, [10, 20, 30]));
    let map = assets.insert("map.png", "image/png", png(12, 12, [50, 90, 130]));
    let sketch = assets.insert("sketch.png", "image/png", png(10, 14, [140, 60, 20]));
    let study = assets.insert("study.webp", "image/webp", webp(14, 10, [120, 60, 30, 200]));

    let rich = vec![
        para(vec![
            text("Plain, "),
            Inline::Emphasis(vec![
                text("italic "),
                Inline::Strong(vec![text("bold inside")]),
            ]),
            text(", "),
            Inline::Strong(vec![text("bold")]),
            text(", H"),
            Inline::Subscript("2".into()),
            text("O and E=mc"),
            Inline::Superscript("2".into()),
            text(", "),
            Inline::Ruby {
                base: "漢字".into(),
                annotation: "かんじ".into(),
            },
            text(" and a note"),
            Inline::Footnote(vec![
                text("A note with "),
                Inline::Emphasis(vec![text("emphasis")]),
            ]),
            text(" mid-sentence."),
        ]),
        para(vec![
            text("A second note at the end."),
            Inline::Footnote(vec![text("Second note.")]),
        ]),
        // Neighbouring runs of one style, as EPUBs split them: `<em>Forbidden</em><em>Love:</em>`.
        para(vec![
            text("See "),
            Inline::Emphasis(vec![text("Forbidden")]),
            Inline::Emphasis(vec![text("Love:")]),
            Inline::Emphasis(vec![text("Mysteries")]),
            text(" and "),
            Inline::Strong(vec![text("very")]),
            Inline::Strong(vec![text("bold")]),
            text("."),
            Inline::Footnote(vec![
                Inline::Emphasis(vec![text("Split")]),
                Inline::Emphasis(vec![text("title")]),
            ]),
        ]),
        // Runs that start or end with a run of the other style, as a dictionary entry does.
        para(vec![
            Inline::Strong(vec![
                Inline::Emphasis(vec![text("fluent")]),
                text(" adjective: able to speak easily"),
            ]),
            text(", and "),
            Inline::Emphasis(vec![
                text("a word set "),
                Inline::Strong(vec![text("hard")]),
            ]),
            text("."),
        ]),
        // Runs of the two styles touching, with no space between.
        para(vec![
            Inline::Strong(vec![text("The river keeps what it")]),
            Inline::Emphasis(vec![text("takes")]),
            Inline::Strong(vec![text(".")]),
        ]),
        Block::Heading {
            level: 2,
            content: vec![text("A subheading")],
            align: None,
        },
        Block::aligned_paragraph(vec![text("Centred line.")], Some(TextAlign::Center)),
        Block::aligned_paragraph(vec![text("Signed, the author.")], Some(TextAlign::Right)),
        Block::aligned_paragraph(vec![text("A ragged left line.")], Some(TextAlign::Left)),
        Block::Heading {
            level: 3,
            content: vec![text("A smaller heading")],
            align: Some(TextAlign::Center),
        },
        Block::SceneBreak,
        Block::BlockQuote(vec![
            para(vec![text("Quoted prose.")]),
            para(vec![
                text("Roses are red,"),
                Inline::LineBreak,
                text("violets are blue."),
            ]),
        ]),
        Block::Preformatted {
            content: vec![
                text("fn main() {"),
                Inline::LineBreak,
                text("    println!(\"hi\");"),
                Inline::LineBreak,
                text("}"),
            ],
            language: Some("rust".into()),
        },
        Block::Preformatted {
            content: vec![
                text("  The verse keeps"),
                Inline::LineBreak,
                text("      its indent."),
            ],
            language: None,
        },
        Block::List {
            ordered: true,
            items: vec![vec![text("Third step")], vec![text("Fourth step")]],
            start: Some(3),
            list_style: Some(OrderedListStyle::LowerRoman),
        },
        Block::list(false, vec![vec![text("Loose item")], vec![text("Another")]]),
        Block::Table {
            headers: vec![vec![text("Name")], vec![text("Value")]],
            rows: vec![vec![vec![text("width")], vec![text("140 mm")]]],
        },
        // A table with no header row.
        Block::Table {
            headers: Vec::new(),
            rows: vec![
                vec![vec![text("Monday")], vec![text("fold")]],
                vec![vec![text("Tuesday")], vec![text("sew")]],
            ],
        },
    ];

    let work = Work {
        metadata: WorkMetadata {
            title: "Every\u{a0}Feature, tome\u{202f}1".into(),
            authors: vec!["Ada Lovelace".into(), "Charles Babbage".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            node(
                1,
                NodeKind::FrontMatter,
                "Dedication",
                vec![Block::aligned_paragraph(
                    vec![Inline::Emphasis(vec![text("For the binders.")])],
                    Some(TextAlign::Center),
                )],
            ),
            node(
                8,
                NodeKind::FrontMatter,
                "",
                vec![para(vec![text("An epigraph with no title.")])],
            ),
            LiteraryNode {
                children: vec![
                    node(
                        3,
                        NodeKind::Chapter,
                        "The First\u{a0}Chapter, tome\u{202f}1",
                        rich,
                    ),
                    LiteraryNode {
                        children: vec![node(
                            5,
                            NodeKind::Chapter,
                            "A Section",
                            vec![
                                para(vec![text("Section prose.")]),
                                Block::Image {
                                    asset_id: study.clone(),
                                    alt: "A study".into(),
                                    caption: None,
                                },
                            ],
                        )],
                        ..node(
                            4,
                            NodeKind::Part,
                            "Pictures",
                            vec![
                                para(vec![text("Before the plate.")]),
                                Block::Image {
                                    asset_id: plate.clone(),
                                    alt: r"A [dark] plate \ 1".into(),
                                    caption: Some(r#"The "plate" \ one"#.into()),
                                },
                                Block::Image {
                                    asset_id: map.clone(),
                                    alt: "A map".into(),
                                    caption: None,
                                },
                                para(vec![text("After the map.")]),
                                // A paired caption: print shows the paragraph as the caption.
                                Block::Image {
                                    asset_id: sketch,
                                    alt: "A sketch".into(),
                                    caption: None,
                                },
                                para(vec![
                                    text("Fig. 3. A "),
                                    Inline::Emphasis(vec![text("quick")]),
                                    text(" sketch,"),
                                    Inline::LineBreak,
                                    text("drawn on site."),
                                ]),
                            ],
                        )
                    },
                ],
                ..node(
                    2,
                    NodeKind::Part,
                    "Part One",
                    vec![para(vec![text("The part's own epigraph.")])],
                )
            },
            node(
                9,
                NodeKind::Chapter,
                "",
                vec![para(vec![text("A chapter with no title.")])],
            ),
            LiteraryNode {
                children: vec![node(
                    11,
                    NodeKind::Chapter,
                    "Inside an Untitled Part",
                    vec![para(vec![text("Prose in a part with no title.")])],
                )],
                ..node(10, NodeKind::Part, "", Vec::new())
            },
            node(
                6,
                NodeKind::Chapter,
                "Notes to Self",
                vec![para(vec![text("Left out of print.")])],
            ),
            // A part with nothing printed in it: the default export leaves the whole part out.
            LiteraryNode {
                children: vec![
                    node(
                        13,
                        NodeKind::Chapter,
                        "Sources",
                        vec![para(vec![text("Where the stories came from.")])],
                    ),
                    node(
                        14,
                        NodeKind::Chapter,
                        "Errata",
                        vec![para(vec![text("Corrections to the first printing.")])],
                    ),
                ],
                ..node(12, NodeKind::Part, "Appendices", Vec::new())
            },
            node(
                7,
                NodeKind::BackMatter,
                "Afterword",
                vec![para(vec![text("Thanks.")])],
            ),
        ],
        assets,
        source_page_direction: Some(PageDirection::Ltr),
        source_writing_mode: Some(SourceWritingMode::HorizontalLtr),
        next_node_id: Some(15),
        ..Work::default()
    };

    let mut project = Project::from_work(work);
    // No importer takes this text for a scene break, so an export has to mark the break itself.
    project.volumes[0].layout.scene_break_glyph = "~ ❧ ~".into();
    project.volumes[0]
        .node_ids
        .retain(|id| ![NodeId(6), NodeId(13), NodeId(14)].contains(id));
    project.image_overrides.insert(
        plate,
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            rotation: ImageRotation::Deg90,
            width_percent: 60.0,
            ..ImageSpec::default()
        },
    );
    project.image_overrides.insert(
        study,
        ImageSpec {
            width_percent: 40.0,
            grayscale: true,
            ..ImageSpec::default()
        },
    );
    project.image_overrides.insert(
        map,
        ImageSpec {
            caption_override: Some("A map drawn in Quire".into()),
            ..ImageSpec::default()
        },
    );
    project
}

fn keep_every_block(nodes: &[LiteraryNode], kept: &mut BTreeMap<NodeId, BTreeSet<usize>>) {
    for node in nodes {
        if !node.blocks.is_empty() {
            kept.insert(node.id, (0..node.blocks.len()).collect());
        }
        keep_every_block(&node.children, kept);
    }
}

/// `book` with every setting on that adds words, art or a look around the manuscript: title,
/// contents, added and end pages, running heads, chapter labels, ornaments and title case.
fn dressed(mut book: Project) -> Project {
    let rose = book
        .custom_assets
        .insert("rose.png", "image/png", png(24, 12, [160, 30, 60]));
    let work = book.work().expect("literary");
    let divided = work.tree.iter().find(|n| !n.children.is_empty());
    let after_title = divided.map_or(AddedPagePosition::AfterTitle, |n| {
        AddedPagePosition::AfterDivider { node_id: n.id }
    });
    let mut kept = BTreeMap::new();
    keep_every_block(&work.tree, &mut kept);
    let volume = &mut book.volumes[0];
    volume.subtitle = Some("With all its pages".into());
    volume.toc.enabled = true;
    volume.toc.depth = 3;

    let layout = &mut volume.layout;
    layout.include_title_page = true;
    layout.include_end_page = true;
    layout.running_headers = true;
    layout.running_head_case = TextCase::SmallCaps;
    layout.running_head_recto = RunningHeadRecto::PartAndChapter;
    layout.page_number_position = PageNumberPosition::BottomOuter;
    layout.hyphenate = true;
    layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
    layout.chapter_title_case = TextCase::Uppercase;
    layout.accent_color = Some("#8A1C1C".into());
    layout.chapter_heading_ornament_asset = Some(rose.clone());
    layout.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Below;
    layout.divider_ornament.asset = Some(rose.clone());
    layout.divider_ornament.show_rule = true;
    layout.end_page_asset = Some(rose);
    let page = |id: &str, kind: AddedPageKind, position, text: &str| AddedPage {
        id: id.into(),
        kind,
        position,
        starts_on: kind.default_starts_on(),
        name: format!("The {id} page"),
        heading: Some("Chapter 99".into()),
        text: Some(text.into()),
        source: Some("A source".into()),
        asset_id: None,
        framing: PageArtworkFraming::default(),
        list_in_contents: true,
        enabled: true,
    };
    use AddedPageKind::{BlankLeaf, Credits, Dedication, Epigraph, HalfTitle};
    layout.added_pages = vec![
        page("half", HalfTitle, AddedPagePosition::BeforeTitle, ""),
        page("credits", Credits, AddedPagePosition::AfterTitle, "© Quire"),
        page(
            "dedication",
            Dedication,
            AddedPagePosition::BeforeContents,
            "For A.",
        ),
        page("blank", BlankLeaf, AddedPagePosition::AfterContents, ""),
        page("epigraph", Epigraph, after_title, "* * *\n\nTwo\nlines"),
        page(
            "last",
            Credits,
            AddedPagePosition::BeforeEnd,
            "The last word.",
        ),
    ];
    layout.keep_with_next_blocks = kept;
    book
}

/// A right-to-left Arabic book.
pub fn right_to_left() -> Project {
    let work = Work {
        metadata: WorkMetadata {
            title: "كتاب".into(),
            authors: vec!["مؤلف".into()],
            language: Some("ar".into()),
            identifier: None,
        },
        tree: vec![
            node(
                1,
                NodeKind::Chapter,
                "الفصل الأول",
                vec![para(vec![
                    text("نص "),
                    Inline::Emphasis(vec![text("مائل")]),
                    text(" وحاشية"),
                    Inline::Footnote(vec![text("حاشية.")]),
                ])],
            ),
            node(
                2,
                NodeKind::Chapter,
                "الفصل الثاني",
                vec![para(vec![text("نص آخر.")])],
            ),
        ],
        source_page_direction: Some(PageDirection::Rtl),
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        next_node_id: Some(3),
        ..Work::default()
    };
    Project::from_work(work)
}

/// A book bound on a side that its text does not say: a translated manga, or a Japanese novel set
/// in columns.
pub fn bound_on(side: PageDirection, language: &str, writing_mode: SourceWritingMode) -> Project {
    let work = Work {
        metadata: WorkMetadata {
            title: "The Side of the Spine".into(),
            authors: vec!["Ada Lovelace".into()],
            language: Some(language.into()),
            identifier: None,
        },
        tree: vec![
            node(
                1,
                NodeKind::Chapter,
                "Opening",
                vec![
                    para(vec![
                        text("A line with a note"),
                        Inline::Footnote(vec![text("The note.")]),
                        text(" in it."),
                    ]),
                    Block::list(true, vec![vec![text("First")], vec![text("Second")]]),
                ],
            ),
            node(
                2,
                NodeKind::Chapter,
                "Closing",
                vec![para(vec![text("The last line.")])],
            ),
        ],
        source_page_direction: Some(side),
        source_writing_mode: Some(writing_mode),
        next_node_id: Some(3),
        ..Work::default()
    };
    Project::from_work(work)
}

/// Paragraphs of ornaments between scene breaks, with every spacing that an importer evens out.
/// Some of them are short enough for a scene break only after that. Each also stands under a ruby
/// and beside a note, in plain and in nested styles.
pub fn ornament_paragraphs() -> Project {
    let mut blocks = vec![para(vec![text("Before.")])];
    for glyph in ["*", "§", "❦", "—"] {
        for count in 1..=14 {
            for gap in [
                "", " ", "  ", "    ", "\t", "\u{a0}", " \u{a0} ", "\u{2009}", "\u{3000}",
            ] {
                let line = vec![glyph; count].join(gap);
                // The words under a ruby have no other spaces than these in any import.
                let ruby = Inline::Ruby {
                    base: collapse_title_ws(&line),
                    annotation: "flowers".into(),
                };
                let note = Inline::Footnote(vec![text("Flowers.")]);
                for content in [
                    vec![text(&line)],
                    vec![Inline::Strong(vec![Inline::Emphasis(vec![text(&line)])])],
                    vec![ruby.clone()],
                    vec![Inline::Strong(vec![Inline::Emphasis(vec![ruby])])],
                    vec![Inline::Emphasis(vec![text(&line)]), note],
                ] {
                    blocks.extend([Block::SceneBreak, para(content)]);
                }
            }
            let mut lines = vec![text(glyph)];
            for _ in 1..count {
                lines.extend([Inline::LineBreak, text(glyph)]);
            }
            blocks.extend([Block::SceneBreak, para(lines)]);
        }
    }
    let work = Work {
        metadata: WorkMetadata {
            title: "Ornaments".into(),
            authors: vec!["Ada Lovelace".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![node(1, NodeKind::Chapter, "Only", blocks)],
        next_node_id: Some(2),
        ..Work::default()
    };
    Project::from_work(work)
}

/// A book that names no language, with an untitled chapter.
pub fn no_language() -> Project {
    let work = Work {
        metadata: WorkMetadata {
            title: "Nameless Tongue".into(),
            authors: vec!["Anonymous".into()],
            language: None,
            identifier: None,
        },
        tree: vec![
            node(
                1,
                NodeKind::Chapter,
                "Opening",
                vec![para(vec![text("Words in no named language.")])],
            ),
            node(
                2,
                NodeKind::Chapter,
                "",
                vec![para(vec![text("More words, under no title.")])],
            ),
        ],
        next_node_id: Some(3),
        ..Work::default()
    };
    Project::from_work(work)
}

/// A book with an untitled chapter that holds only a picture, captioned in Quire. Quire's own
/// export writes that caption into the file, so the chapter comes back with caption text.
pub fn untitled_picture_chapter() -> Project {
    let mut assets = AssetStore::default();
    let plate = assets.insert("frontispiece.png", "image/png", png(10, 14, [200, 180, 40]));
    let work = Work {
        metadata: WorkMetadata {
            title: "Untitled Plate".into(),
            authors: vec!["Ada Lovelace".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            node(
                1,
                NodeKind::Chapter,
                "Opening",
                vec![para(vec![text("Before the plate.")])],
            ),
            node(
                2,
                NodeKind::Chapter,
                "",
                vec![Block::Image {
                    asset_id: plate.clone(),
                    alt: "A frontispiece".into(),
                    caption: None,
                }],
            ),
            node(
                3,
                NodeKind::Chapter,
                "Closing",
                vec![para(vec![text("After the plate.")])],
            ),
        ],
        assets,
        source_page_direction: Some(PageDirection::Ltr),
        source_writing_mode: Some(SourceWritingMode::HorizontalLtr),
        next_node_id: Some(4),
        ..Work::default()
    };
    let mut project = Project::from_work(work);
    project.image_overrides.insert(
        plate,
        ImageSpec {
            caption_override: Some("The frontispiece, captioned in Quire".into()),
            ..ImageSpec::default()
        },
    );
    project
}

pub const EVERY_FEATURE: &str = "every-feature";

/// A chapter of `count` pictures, no two alike, before a paragraph with a footnote.
pub fn of_pictures(count: u32) -> Project {
    let mut assets = AssetStore::default();
    let mut blocks: Vec<Block> = (0..count)
        .map(|i| {
            let [_, r, g, b] = i.to_be_bytes();
            Block::Image {
                asset_id: assets.insert(
                    format!("scan-{i:05}.png"),
                    "image/png",
                    png(1, 1, [r, g, b]),
                ),
                alt: String::new(),
                caption: None,
            }
        })
        .collect();
    blocks.push(para(vec![
        text("The last page"),
        Inline::Footnote(vec![text("Of the album.")]),
    ]));
    Project::from_work(Work {
        metadata: WorkMetadata {
            title: "The Album".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![node(1, NodeKind::Chapter, "Scans", blocks)],
        assets,
        ..Default::default()
    })
}

pub fn all() -> Vec<(&'static str, Project)> {
    vec![
        (EVERY_FEATURE, every_feature()),
        ("dressed", dressed(every_feature())),
        ("right-to-left", right_to_left()),
        ("dressed-right-to-left", dressed(right_to_left())),
        (
            "right-bound",
            bound_on(PageDirection::Rtl, "en", SourceWritingMode::HorizontalLtr),
        ),
        (
            "right-bound-japanese",
            bound_on(PageDirection::Rtl, "ja", SourceWritingMode::HorizontalLtr),
        ),
        (
            "vertical",
            bound_on(PageDirection::Rtl, "ja", SourceWritingMode::VerticalRl),
        ),
        (
            "left-bound-vertical",
            bound_on(PageDirection::Ltr, "ja", SourceWritingMode::VerticalRl),
        ),
        ("no-language", no_language()),
        ("untitled-picture-chapter", untitled_picture_chapter()),
    ]
}

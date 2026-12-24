//! A file laid out as the book and a clean one hold the same manuscript, so both read back as the
//! same book, whatever structure the reader asks for.

use quire_core::export::docx::export_docx;
use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat, ExportScope};
use quire_core::importer::{Importer, StructurePolicy};
use quire_core::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AssetId, Block, ChapterHeadingStyle, ChapterStart,
    ImagePlacement, ImageRotation, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind,
    PageArtworkFit, PhysicalBook, Project, TextCase, Work,
};
use quire_import_docx::DocxImporter;

use super::tiny_png;

const POLICIES: [StructurePolicy; 5] = [
    StructurePolicy::Auto,
    StructurePolicy::H1PartsH2Chapters,
    StructurePolicy::H1Chapters,
    StructurePolicy::H2Chapters,
    StructurePolicy::SingleChapter,
];

fn prose(s: impl Into<String>) -> Block {
    Block::paragraph(vec![Inline::Text(s.into())])
}

fn subheading(level: u8, s: impl Into<String>) -> Block {
    Block::Heading {
        level,
        content: vec![Inline::Text(s.into())],
        align: None,
    }
}

/// Text with a subheading of every level, each with words under it.
fn sectioned(of: &str) -> Vec<Block> {
    let mut blocks = vec![prose(format!("{of} begins."))];
    for level in [2, 3, 4, 5, 6, 3, 2] {
        blocks.push(subheading(level, format!("{of}, heading {level}")));
        blocks.push(prose(format!("{of}, under heading {level}.")));
    }
    blocks
}

fn node(id: u32, kind: NodeKind, blocks: Vec<Block>, children: Vec<LiteraryNode>) -> LiteraryNode {
    LiteraryNode {
        id: NodeId(id),
        kind,
        title: format!("Title {id}"),
        blocks,
        children,
    }
}

/// Parts in parts, each with an introduction, and chapters at several depths.
fn nested_book() -> Work {
    use NodeKind::{BackMatter, Book, Chapter, FrontMatter, Part, Volume};
    let chapter = |id, kind| node(id, kind, sectioned(&format!("Text {id}")), Vec::new());
    let inner = node(5, Part, sectioned("Text 5"), vec![chapter(6, Chapter)]);
    let middle = vec![inner, chapter(7, Chapter)];
    let middle = node(4, Volume, sectioned("Text 4"), middle);
    let bare = node(9, Part, Vec::new(), vec![chapter(10, Chapter)]);
    let outer = vec![chapter(3, Chapter), middle, chapter(8, Chapter), bare];
    Work {
        tree: vec![
            chapter(1, FrontMatter),
            node(2, Book, sectioned("Text 2"), outer),
            chapter(11, BackMatter),
        ],
        ..Work::default()
    }
}

/// Containers in containers down to a chapter with a title of this level.
fn deep_book(level: u32) -> Work {
    let mut tree = node(level, NodeKind::Chapter, sectioned("The end"), Vec::new());
    for id in (1..level).rev() {
        let introduction = sectioned(&format!("Text {id}"));
        tree = node(id, NodeKind::Part, introduction, vec![tree]);
    }
    Work {
        tree: vec![tree],
        ..Work::default()
    }
}

/// Settings that change how a book layout writes the titles and the text.
fn dress(project: &mut Project) {
    for volume in &mut project.volumes {
        volume.toc.enabled = true;
        volume.toc.depth = 3;
        let layout = &mut volume.layout;
        layout.include_title_page = true;
        layout.include_end_page = true;
        layout.running_headers = true;
        layout.chapter_title_case = TextCase::SmallCaps;
        layout.chapter_heading_style = ChapterHeadingStyle::Centered;
    }
}

/// All that an import makes of the file.
fn read(
    project: &Project,
    volume: Option<u32>,
    include_book_layout: bool,
    policy: StructurePolicy,
) -> String {
    let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    args.include_book_layout = include_book_layout;
    if volume.is_some() {
        args.scope = ExportScope::Volume;
        args.volume_id = volume;
    }
    let file = export_docx(project, &args).expect("export").bytes;
    let work = DocxImporter
        .import_with_policy(&file, policy)
        .expect("import");
    let assets: Vec<_> = (work.assets.items.iter())
        .map(|(id, asset)| (id, &asset.mime, &asset.bytes))
        .collect();
    format!(
        "{:#?}\n{:#?}\n{:#?}\n{:#?}\n{assets:?}",
        work.tree, work.structured_import_warnings, work.import_warnings, work.structure_decision,
    )
}

#[track_caller]
fn assert_reads_as_the_clean_file(project: &Project, volume: Option<u32>, book: &str) {
    for policy in POLICIES {
        let clean = read(project, volume, false, policy);
        let laid_out = read(project, volume, true, policy);
        let differs = clean
            .lines()
            .zip(laid_out.lines())
            .position(|(a, b)| a != b);
        assert!(
            clean == laid_out,
            "{book}, {policy:?}, line {differs:?}:\n{}\n---\n{}",
            clean
                .lines()
                .skip(differs.unwrap_or(0))
                .take(12)
                .collect::<Vec<_>>()
                .join("\n"),
            laid_out
                .lines()
                .skip(differs.unwrap_or(0))
                .take(12)
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
}

#[test]
fn docx_a_laid_out_book_has_the_structure_of_the_clean_one_under_every_policy() {
    let mut books = vec![("nested".to_string(), nested_book())];
    books.extend([1, 2, 3, 6, 7, 8, 9, 10, 12].map(|n| (format!("{n} levels"), deep_book(n))));
    for (name, work) in books {
        let mut project = Project::from_work(work);
        assert_reads_as_the_clean_file(&project, None, &name);
        dress(&mut project);
        for (start, heading) in [
            (ChapterStart::Recto, ChapterHeadingStyle::Centered),
            (ChapterStart::SamePage, ChapterHeadingStyle::Left),
        ] {
            let layout = &mut project.volumes[0].layout;
            layout.chapter_start = start;
            layout.chapter_heading_style = heading;
            assert_reads_as_the_clean_file(&project, None, &name);
        }
    }
}

/// The subheadings of a container's own text belong to that container, as those of a chapter do.
#[test]
fn docx_subheadings_keep_their_levels_in_every_introduction() {
    let work = nested_book();
    for include_book_layout in [false, true] {
        let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        args.include_book_layout = include_book_layout;
        let file = export_docx(&Project::from_work(work.clone()), &args).expect("export");
        let read = DocxImporter.import(&file.bytes).expect("import");
        assert_eq!(
            format!("{:#?}", read.tree),
            format!("{:#?}", work.tree),
            "book layout: {include_book_layout}"
        );
    }
}

/// A reader who asks for the chapters at level 2 gets them with the subheadings of the manuscript,
/// down to the sixth level, although those are below level 6 in the file.
#[test]
fn docx_subheadings_keep_their_levels_in_chapters_under_a_part() {
    let chapters = [2, 3].map(|id| {
        let text = sectioned(&format!("Text {id}"));
        node(id, NodeKind::Chapter, text, Vec::new())
    });
    let work = Work {
        tree: vec![node(1, NodeKind::Part, Vec::new(), chapters.to_vec())],
        ..Work::default()
    };
    for include_book_layout in [false, true] {
        let mut project = Project::from_work(work.clone());
        dress(&mut project);
        let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        args.include_book_layout = include_book_layout;
        let file = export_docx(&project, &args).expect("export").bytes;
        for policy in [
            StructurePolicy::Auto,
            StructurePolicy::H1PartsH2Chapters,
            StructurePolicy::H2Chapters,
        ] {
            let read = DocxImporter
                .import_with_policy(&file, policy)
                .expect("import");
            let read: Vec<_> = (read.tree.iter())
                .flat_map(|part| [std::slice::from_ref(part), &part.children].concat())
                .filter(|node| node.kind == NodeKind::Chapter)
                .map(|chapter| (chapter.title, chapter.blocks))
                .collect();
            let source = chapters
                .each_ref()
                .map(|c| (c.title.clone(), c.blocks.clone()));
            assert_eq!(
                read, source,
                "{policy:?}, book layout: {include_book_layout}"
            );
        }
    }
}

/// A part whose own text ends a volume opens with a divider there, and its file has no chapter
/// under it.
#[test]
fn docx_the_volumes_of_a_split_part_read_as_their_clean_files_do() {
    let mut project = Project::from_work(nested_book());
    dress(&mut project);
    let epigraph = AddedPage {
        id: "epigraph".into(),
        kind: AddedPageKind::Epigraph,
        position: AddedPagePosition::AfterDivider { node_id: NodeId(2) },
        starts_on: AddedPageKind::Epigraph.default_starts_on(),
        name: "Epigraph".into(),
        heading: None,
        text: Some("Words before the part.".into()),
        source: None,
        asset_id: None,
        framing: Default::default(),
        list_in_contents: true,
        enabled: true,
    };
    project.volumes[0].layout.added_pages = vec![epigraph];
    let first = project.volumes[0].clone();
    let volume = |id: u32, nodes: &[u32]| PhysicalBook {
        id,
        node_ids: nodes.iter().copied().map(NodeId).collect(),
        ..first.clone()
    };
    project.volumes = vec![
        volume(1, &[1, 2]),
        volume(2, &[3, 4, 5]),
        volume(3, &[6, 7, 8, 10, 11]),
    ];
    for id in 1..=3 {
        assert_reads_as_the_clean_file(&project, Some(id), &format!("volume {id}"));
    }
}

#[test]
fn docx_plates_come_back_as_the_pictures_they_are() {
    let picture = |caption: Option<&str>| Block::Image {
        asset_id: AssetId("plate.png".into()),
        alt: "A coast".into(),
        caption: caption.map(str::to_string),
    };
    let quote = vec![
        prose("Quoted."),
        picture(None),
        prose("Figure 2."),
        prose("Still quoted."),
    ];
    let blocks = vec![
        picture(None),
        prose("After the first."),
        picture(None),
        prose("Figure 1. The coast"),
        picture(Some("Its own caption")),
        Block::BlockQuote(quote),
        prose("The last words."),
        picture(None),
    ];
    let chapters = vec![
        node(2, NodeKind::Chapter, blocks.clone(), Vec::new()),
        node(3, NodeKind::Chapter, vec![prose("Next.")], Vec::new()),
    ];
    let mut work = Work {
        tree: vec![node(1, NodeKind::Part, blocks, chapters)],
        ..Work::default()
    };
    let plate = work.assets.insert("plate.png", "image/png", tiny_png());
    for plate_fit in [
        PageArtworkFit::Margins,
        PageArtworkFit::Contain,
        PageArtworkFit::Cover,
    ] {
        for (chapter_start, rotation, zoom) in [
            (ChapterStart::Recto, ImageRotation::Deg0, 1.0),
            (ChapterStart::SamePage, ImageRotation::Deg90, 1.5),
            (ChapterStart::NextPage, ImageRotation::Deg180, 1.0),
            (ChapterStart::SamePage, ImageRotation::Deg270, 3.0),
        ] {
            let mut project = Project::from_work(work.clone());
            dress(&mut project);
            let layout = &mut project.volumes[0].layout;
            layout.chapter_start = chapter_start;
            layout.keep_with_next_blocks = [(NodeId(2), [0, 2, 3].into())].into();
            let spec = ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                plate_fit,
                rotation,
                zoom,
                offset_x: 0.7,
                offset_y: -0.4,
                ..ImageSpec::default()
            };
            project.image_overrides.insert(plate.clone(), spec);
            let case = format!("{plate_fit:?} {chapter_start:?} {rotation:?}");
            assert_reads_as_the_clean_file(&project, None, &case);
        }
    }
}

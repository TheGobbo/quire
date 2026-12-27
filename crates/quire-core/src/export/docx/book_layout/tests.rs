use std::collections::{BTreeMap, BTreeSet, HashSet};

use image::ImageFormat;

use super::super::export_docx_with_budget;
use super::super::style_names::{
    CONTENTS_ENTRIES, DIVIDERS, GENERATED, GENERATED_BASE, StyleName, is_generated_style,
};
use super::super::tests::{
    W, assert_strict_ppr_order, export_parts_with, flat_and_nested_books, make_rgb_image, node,
    part, style, text, w_child, w_val,
};
use crate::error::SessionError;
use crate::export::{ExportManuscriptArgs, ExportManuscriptFormat, ExportScope};
use crate::model::{
    AddedPage, AddedPageKind, AddedPagePosition, Block, ChapterHeadingOrnamentPosition,
    ChapterHeadingStyle, ChapterLabelMode, ChapterStart, Inline, LayoutSpec, NodeId, NodeKind,
    PageArtworkFraming, PageDirection, PageNumberPosition, Project, RunningHeadRecto, TextCase,
    TextDirection, Work,
};

mod art;
mod openings;
mod plates;

const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

type Parts = BTreeMap<String, Vec<u8>>;
type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn book_args() -> ExportManuscriptArgs {
    let mut args = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    args.include_book_layout = true;
    args
}

fn export(project: &Project) -> Parts {
    export_parts_with(project, &book_args())
}

fn is_generated(style_id: &str) -> bool {
    is_generated_style(style_id, StyleName::Unnamed)
}

fn added_page(kind: AddedPageKind, position: AddedPagePosition, text: &str) -> AddedPage {
    AddedPage {
        id: format!("{kind:?}").to_lowercase(),
        kind,
        position,
        starts_on: kind.default_starts_on(),
        name: format!("Page <{text}> \"a\\b\" & more"),
        heading: None,
        text: Some(text.into()),
        source: None,
        asset_id: None,
        framing: PageArtworkFraming::default(),
        list_in_contents: true,
        enabled: true,
    }
}

/// Turns on everything that only a book layout shows. The parts of the file that a clean export
/// writes do not depend on any of it.
fn dress(project: &mut Project) {
    let rose = project.custom_assets.insert(
        "rose.png",
        "image/png",
        make_rgb_image(24, 12, ImageFormat::Png),
    );
    let first = project.work().expect("literary").tree[0].id;
    let volume = &mut project.volumes[0];
    volume.title = "The <Book> & \"Co\"".into();
    volume.subtitle = Some("A subtitle".into());
    volume.author_line = Some("Ada & Charles".into());
    volume.toc.enabled = true;
    volume.toc.depth = 3;
    let layout = &mut volume.layout;
    layout.include_title_page = true;
    layout.include_end_page = true;
    layout.running_headers = true;
    layout.running_head_recto = RunningHeadRecto::PartAndChapter;
    layout.page_number_position = PageNumberPosition::BottomOuter;
    layout.hyphenate = true;
    layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
    layout.chapter_title_case = TextCase::Uppercase;
    layout.chapter_title_size_pt = 21.5;
    layout.chapter_top_space_mm = 20.0;
    layout.chapter_after_space_mm = 10.0;
    layout.accent_color = Some("#8A1C1C".into());
    layout.chapter_heading_ornament_asset = Some(rose.clone());
    layout.divider_ornament.asset = Some(rose.clone());
    layout.divider_ornament.show_rule = true;
    layout.title_page_ornament.show_rule = true;
    layout.title_page_ornament.asset = Some(rose);
    layout.title_page_ornament.position = ChapterHeadingOrnamentPosition::Behind;
    layout.title_page_ornament.opacity = 0.4;
    use AddedPageKind::{BlankLeaf, Credits, Dedication, Epigraph, HalfTitle};
    use AddedPagePosition::{
        AfterContents, AfterDivider, AfterTitle, BeforeContents, BeforeEnd, BeforeTitle,
    };
    layout.added_pages = vec![
        added_page(HalfTitle, BeforeTitle, "half"),
        added_page(Credits, AfterTitle, "credits"),
        added_page(Dedication, BeforeContents, "dedication"),
        added_page(BlankLeaf, AfterContents, ""),
        added_page(Epigraph, AfterDivider { node_id: first }, "epigraph"),
        added_page(Credits, BeforeEnd, "colophon"),
    ];
    layout.keep_with_next_blocks = [(first, BTreeSet::from([0]))].into();
}

fn dressed_books() -> [Project; 2] {
    flat_and_nested_books().map(|mut project| {
        dress(&mut project);
        project
    })
}

fn with_layout(project: &Project, change: impl FnOnce(&mut LayoutSpec)) -> Project {
    let mut project = project.clone();
    change(&mut project.volumes[0].layout);
    project
}

/// Two chapters of prose in a part, which nothing decorates.
fn plain_book() -> Project {
    let prose = |s: &str| {
        vec![
            Block::paragraph(text(s)),
            Block::paragraph(text("And on it goes.")),
        ]
    };
    let chapters = vec![
        node(2, NodeKind::Chapter, prose("One."), Vec::new()),
        node(3, NodeKind::Chapter, prose("Two."), Vec::new()),
    ];
    Project::from_work(Work {
        tree: vec![node(1, NodeKind::Part, Vec::new(), chapters)],
        ..Default::default()
    })
}

/// One chapter of `blocks` whose title has this level, with the contents at full depth.
fn book_with_a_chapter_at(level: usize, blocks: Vec<Block>) -> Project {
    let mut tree = node(level as u32, NodeKind::Chapter, blocks, Vec::new());
    for id in (1..level as u32).rev() {
        tree = node(id, NodeKind::Part, Vec::new(), vec![tree]);
    }
    let mut project = Project::from_work(Work {
        tree: vec![tree],
        ..Default::default()
    });
    project.volumes[0].toc.enabled = true;
    project.volumes[0].toc.depth = 3;
    project
}

fn w_all<'a, 'i>(xml: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    xml.descendants().filter(move |n| n.has_tag_name((W, tag)))
}

/// The words under `node`, with a line feed for each line break.
fn words(node: Node<'_, '_>) -> String {
    let shown = |n: Node<'_, '_>| match n {
        _ if n.has_tag_name((W, "br")) => Some("\n".to_string()),
        _ if n.has_tag_name((W, "t")) => n.text().map(str::to_string),
        _ => None,
    };
    node.descendants().filter_map(shown).collect()
}

fn instructions(node: Node<'_, '_>) -> Vec<String> {
    w_all(node, "instrText")
        .filter_map(|n| n.text())
        .map(|s| s.trim().to_string())
        .collect()
}

fn style_of<'a>(p: Node<'a, '_>) -> &'a str {
    w_child(p, "pPr")
        .and_then(|pr| w_val(pr, "pStyle"))
        .unwrap_or("Normal")
}

/// The top-level paragraphs of each section, with its properties.
fn sections<'a, 'i>(
    document: &'a roxmltree::Document<'i>,
) -> Vec<(Vec<Node<'a, 'i>>, Node<'a, 'i>)> {
    let body = w_child(document.root_element(), "body").expect("body");
    let mut out = Vec::new();
    let mut open = Vec::new();
    for child in body.children().filter(Node::is_element) {
        if child.has_tag_name((W, "sectPr")) {
            assert!(child.next_sibling_element().is_none(), "the last child");
            out.push((std::mem::take(&mut open), child));
            continue;
        }
        open.push(child);
        if let Some(props) = w_child(child, "pPr").and_then(|pr| w_child(pr, "sectPr")) {
            out.push((std::mem::take(&mut open), props));
        }
    }
    assert!(open.is_empty(), "text after the last section");
    out
}

/// The section that `title` opens or stands in.
fn section_with<'a, 'i>(document: &'a roxmltree::Document<'i>, title: &str) -> Node<'a, 'i> {
    sections(document)
        .into_iter()
        .find(|(content, _)| {
            content
                .iter()
                .any(|p| !is_generated(style_of(*p)) && words(*p) == title)
        })
        .unwrap_or_else(|| panic!("no section with {title}"))
        .1
}

/// The part that `section` names for a page of this `kind`: `headerReference` or
/// `footerReference`, on a `default`, `even` or `first` page.
fn margin_part(parts: &Parts, section: Node<'_, '_>, kind: &str, page: &str) -> String {
    let id = section
        .children()
        .find(|n| n.has_tag_name((W, kind)) && n.attribute((W, "type")) == Some(page))
        .and_then(|n| n.attribute((R, "id")))
        .unwrap_or_else(|| panic!("no {kind} for {page} pages"));
    let rels = part(parts, "word/_rels/document.xml.rels");
    let target = rels
        .root_element()
        .children()
        .find(|n| n.attribute("Id") == Some(id))
        .and_then(|n| n.attribute("Target"))
        .expect("relationship");
    format!("word/{target}")
}

/// The first paragraph of a header or footer: its `w:jc`, its words and its fields.
fn margin_line(parts: &Parts, name: &str) -> (Option<String>, String, Vec<String>) {
    let xml = part(parts, name);
    let p = w_all(xml.root_element(), "p").next().expect("paragraph");
    let jc = w_child(p, "pPr").and_then(|pr| w_val(pr, "jc"));
    (jc.map(str::to_string), words(p), instructions(p))
}

fn assert_order(node: Node<'_, '_>, order: &[&str], context: &str) {
    let ranks: Vec<usize> = node
        .children()
        .filter(Node::is_element)
        .map(|n| {
            let tag = n.tag_name().name();
            let rank = order.iter().position(|t| *t == tag);
            rank.unwrap_or_else(|| panic!("{context}: unexpected <{tag}>"))
        })
        .collect();
    assert!(ranks.is_sorted(), "{context}: {ranks:?}");
}

/// Every setting of a layout that changes which parts and sections a file has.
fn layout_variants(project: &Project) -> Vec<Project> {
    let mut out = Vec::new();
    for chapter_start in [
        ChapterStart::Recto,
        ChapterStart::NextPage,
        ChapterStart::SamePage,
    ] {
        for position in [
            PageNumberPosition::BottomCenter,
            PageNumberPosition::BottomOuter,
            PageNumberPosition::TopOuter,
        ] {
            for (binding, direction) in [
                (PageDirection::Ltr, TextDirection::Ltr),
                (PageDirection::Rtl, TextDirection::Ltr),
                (PageDirection::Rtl, TextDirection::Rtl),
            ] {
                for (running_headers, recto) in [
                    (false, RunningHeadRecto::Chapter),
                    (true, RunningHeadRecto::PartAndChapter),
                    (true, RunningHeadRecto::Book),
                ] {
                    out.push(with_layout(project, |l| {
                        l.chapter_start = chapter_start;
                        l.page_number_position = position;
                        l.page_direction = binding;
                        l.text_direction = direction;
                        l.running_headers = running_headers;
                        l.running_head_recto = recto;
                    }));
                }
            }
        }
    }
    out
}

#[test]
fn a_clean_file_holds_nothing_of_the_book_layout() {
    let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    assert!(!clean.include_book_layout);
    for mut project in flat_and_nested_books() {
        let undressed = export_parts_with(&project, &clean);
        let volume_title = project.volumes[0].title.clone();
        dress(&mut project);
        // The title of the volume names the file.
        project.volumes[0].title = volume_title;
        let dressed = export_parts_with(&project, &clean);
        assert!(undressed == dressed, "a setting of the book layout got in");
        for (name, bytes) in &dressed {
            assert!(!name.contains("header") && !name.contains("footer"));
            if name.ends_with(".xml") {
                let xml = String::from_utf8_lossy(bytes);
                for mark in [
                    // Every name of a generated style starts with that of the one it is based on.
                    GENERATED_BASE,
                    "titlePg",
                    "evenAndOddHeaders",
                    "autoHyphenation",
                    "updateFields",
                    "fldChar",
                ] {
                    assert!(!xml.contains(mark), "{name}: {mark}");
                }
            }
        }
    }
}

/// An import knows the styles of the layout by the names listed in `style_names`, so the exporter
/// defines those and no others.
#[test]
fn the_listed_style_names_are_exactly_the_styles_a_layout_adds() {
    let styles_of = |args: &ExportManuscriptArgs| -> BTreeSet<(String, String)> {
        let parts = export_parts_with(&book_with_a_chapter_at(9, Vec::new()), args);
        let styles = part(&parts, "word/styles.xml");
        w_all(styles.root_element(), "style")
            .map(|s| {
                let id = s.attribute((W, "styleId")).expect("style ID");
                (id.to_string(), w_val(s, "name").expect("name").to_string())
            })
            .collect()
    };
    let clean = styles_of(&ExportManuscriptArgs::new(ExportManuscriptFormat::Docx));
    let dressed = styles_of(&book_args());
    let listed = GENERATED
        .into_iter()
        .chain(DIVIDERS.map(|(style, _)| style))
        .map(|style| (style, style))
        .chain(CONTENTS_ENTRIES)
        .map(|(id, name)| (id.to_string(), name.to_string()));
    assert_eq!(
        dressed.difference(&clean).cloned().collect::<BTreeSet<_>>(),
        listed.collect()
    );
}

/// The parts of a file refer only to what it holds, and their elements stand in the order of the
/// schema.
fn assert_well_formed(parts: &Parts) {
    const SECT_PR: [&str; 10] = [
        "headerReference",
        "footerReference",
        "type",
        "pgSz",
        "pgMar",
        "vAlign",
        "titlePg",
        "textDirection",
        "bidi",
        "rtlGutter",
    ];
    const R_PR: [&str; 15] = [
        "rStyle",
        "rFonts",
        "b",
        "bCs",
        "i",
        "iCs",
        "caps",
        "smallCaps",
        "color",
        "spacing",
        "sz",
        "szCs",
        "vertAlign",
        "rtl",
        "lang",
    ];
    let styles = part(parts, "word/styles.xml");
    let defined: HashSet<&str> = w_all(styles.root_element(), "style")
        .filter_map(|n| n.attribute((W, "styleId")))
        .collect();
    let settings = part(parts, "word/settings.xml");
    assert_order(
        settings.root_element(),
        &[
            "mirrorMargins",
            "autoHyphenation",
            "evenAndOddHeaders",
            "updateFields",
        ],
        "settings",
    );
    let written = ["word/document.xml", "word/styles.xml"].map(str::to_string);
    let margins = parts
        .keys()
        .filter(|n| n.starts_with("word/header") || n.starts_with("word/footer"));
    for name in written.iter().chain(margins) {
        assert_strict_ppr_order(std::str::from_utf8(&parts[name]).expect("UTF-8"), name);
        let xml = part(parts, name);
        let root = xml.root_element();
        for props in w_all(root, "rPr") {
            assert_order(props, &R_PR, name);
        }
        for used in w_all(root, "pStyle").chain(w_all(root, "basedOn")) {
            let id = used.attribute((W, "val")).expect("style ID");
            assert!(defined.contains(id), "{name}: {id} is not defined");
        }
        let mut open_fields = 0;
        for mark in w_all(root, "fldChar") {
            match mark.attribute((W, "fldCharType")) {
                Some("begin") => open_fields += 1,
                Some("end") => open_fields -= 1,
                _ => assert!(open_fields > 0, "{name}"),
            }
            assert!((0..=2).contains(&open_fields), "{name}");
        }
        assert_eq!(open_fields, 0, "{name}");
    }

    let document = part(parts, "word/document.xml");
    let root = document.root_element();
    for (content, props) in sections(&document) {
        assert!(!content.is_empty(), "a section with no paragraph");
        assert_order(props, &SECT_PR, "sectPr");
        assert_eq!(
            props
                .children()
                .filter(|n| n.has_tag_name((W, "type")))
                .count(),
            1
        );
        let opens_blank = w_child(props, "titlePg").is_some();
        for kind in ["headerReference", "footerReference"] {
            margin_part(parts, props, kind, "default");
            if opens_blank {
                margin_part(parts, props, kind, "first");
            }
        }
    }
    let marks: Vec<Node<'_, '_>> = w_all(root, "bookmarkStart").collect();
    for attribute in ["id", "name"] {
        let distinct: HashSet<_> = marks.iter().map(|n| n.attribute((W, attribute))).collect();
        assert_eq!(distinct.len(), marks.len(), "bookmark {attribute}s");
    }
    assert_eq!(w_all(root, "bookmarkEnd").count(), marks.len());
    let names: HashSet<_> = marks.iter().map(|n| n.attribute((W, "name"))).collect();
    for link in w_all(root, "hyperlink") {
        let anchor = link.attribute((W, "anchor"));
        assert!(names.contains(&anchor), "{anchor:?} leads nowhere");
    }
}

#[test]
fn every_layout_writes_a_package_in_schema_order_with_no_loose_ends() {
    for project in dressed_books().iter().flat_map(layout_variants) {
        let parts = export(&project);
        assert_well_formed(&parts);
        let document = part(&parts, "word/document.xml");
        assert!(w_all(document.root_element(), "hyperlink").next().is_some());
    }
}

#[test]
fn settings_follow_the_layout() {
    let project = plain_book();
    for (hyphenate, running_headers, position, contents) in [
        (true, false, PageNumberPosition::BottomCenter, false),
        (false, true, PageNumberPosition::BottomCenter, false),
        (false, false, PageNumberPosition::BottomOuter, true),
        (false, false, PageNumberPosition::TopOuter, false),
        (true, true, PageNumberPosition::BottomOuter, true),
    ] {
        let mut project = with_layout(&project, |l| {
            l.hyphenate = hyphenate;
            l.running_headers = running_headers;
            l.page_number_position = position;
        });
        project.volumes[0].toc.enabled = contents;
        let parts = export(&project);
        let settings = part(&parts, "word/settings.xml");
        let has = |tag| w_child(settings.root_element(), tag).is_some();
        let facing_pages_differ = running_headers || position != PageNumberPosition::BottomCenter;
        assert!(has("mirrorMargins"));
        assert_eq!(has("autoHyphenation"), hyphenate);
        assert_eq!(has("evenAndOddHeaders"), facing_pages_differ);
        assert_eq!(has("updateFields"), contents);
        let document = part(&parts, "word/document.xml");
        assert_eq!(
            instructions(document.root_element())
                .iter()
                .any(|i| i.starts_with("TOC ")),
            contents
        );
    }
}

#[test]
fn chapters_start_on_the_page_the_layout_says() {
    for (chapter_start, expected) in [
        (ChapterStart::Recto, "oddPage"),
        (ChapterStart::NextPage, "nextPage"),
    ] {
        let parts = export(&with_layout(&plain_book(), |l| {
            l.chapter_start = chapter_start
        }));
        let document = part(&parts, "word/document.xml");
        for title in ["Title: 2", "Title: 3"] {
            let section = section_with(&document, title);
            assert_eq!(w_val(section, "type"), Some(expected), "{title}");
            assert!(w_child(section, "titlePg").is_some(), "{title}");
        }
        // The part stands on a right-hand page whatever its chapters do.
        let divider = section_with(&document, "Title: 1");
        assert_eq!(w_val(divider, "type"), Some("oddPage"));
        assert!(w_child(divider, "titlePg").is_none());
    }

    let parts = export(&with_layout(&plain_book(), |l| {
        l.chapter_start = ChapterStart::SamePage;
        l.chapter_top_space_mm = 40.0;
        l.chapter_break_space_mm = 15.0;
    }));
    let document = part(&parts, "word/document.xml");
    let [first, second] = ["Title: 2", "Title: 3"].map(|t| section_with(&document, t));
    assert_eq!(first, second, "one chapter runs on from the other");
    assert_eq!(
        w_val(first, "type"),
        Some("oddPage"),
        "after a divider page"
    );
    let second = w_all(document.root_element(), "p")
        .find(|p| words(*p) == "Title: 3")
        .expect("second chapter");
    let spacing = w_child(w_child(second, "pPr").expect("pPr"), "spacing").expect("spacing");
    assert_eq!(spacing.attribute((W, "before")), Some("850"), "15 mm");
}

/// Two kinds of front matter share a page but not a running head, so Word needs a section break
/// that is no page break.
#[test]
fn a_chapter_that_flows_under_another_head_gets_a_continuous_section() {
    let prose = || vec![Block::paragraph(text("Prose."))];
    let project = Project::from_work(Work {
        tree: vec![
            node(1, NodeKind::FrontMatter, prose(), Vec::new()),
            node(2, NodeKind::Chapter, prose(), Vec::new()),
        ],
        ..Default::default()
    });
    let parts = export(&with_layout(&project, |l| {
        l.chapter_start = ChapterStart::SamePage
    }));
    let document = part(&parts, "word/document.xml");
    let chapter = section_with(&document, "Title: 2");
    assert_eq!(w_val(chapter, "type"), Some("continuous"));
    assert!(w_child(chapter, "titlePg").is_none(), "it opens no page");
}

#[test]
fn running_heads_and_page_numbers_stand_at_the_outer_edge() {
    use PageNumberPosition::{BottomCenter, BottomOuter, TopOuter};
    // `w:jc` counts `left` as the edge that a paragraph starts from.
    for (binding, direction, [recto, verso]) in [
        (PageDirection::Ltr, TextDirection::Ltr, ["right", "left"]),
        (PageDirection::Rtl, TextDirection::Ltr, ["left", "right"]),
        (PageDirection::Rtl, TextDirection::Rtl, ["right", "left"]),
    ] {
        for position in [
            PageNumberPosition::None,
            BottomCenter,
            BottomOuter,
            TopOuter,
        ] {
            let mut project = with_layout(&plain_book(), |l| {
                l.page_direction = binding;
                l.text_direction = direction;
                l.page_number_position = position;
                l.running_headers = true;
            });
            project.volumes[0].author_line = Some("Ada Lovelace".into());
            let context = format!("{binding:?} {direction:?} {position:?}");
            let parts = export(&project);
            let document = part(&parts, "word/document.xml");
            let section = section_with(&document, "Title: 2");
            let line = |kind, page| margin_line(&parts, &margin_part(&parts, section, kind, page));

            for (page, edge, head_words, head_field) in [
                ("default", recto, "", Some("STYLEREF \"QuireChapter\"")),
                ("even", verso, "Ada Lovelace", None),
            ] {
                let (jc, words, fields) = line("headerReference", page);
                let (foot_jc, _, foot_fields) = line("footerReference", page);
                assert!(words.contains(head_words), "{context}: {words}");
                assert_eq!(
                    fields.iter().find(|f| *f != "PAGE").map(String::as_str),
                    head_field,
                    "{context}"
                );
                match position {
                    PageNumberPosition::None => {
                        assert_eq!(jc.as_deref(), Some(edge), "{context} {page}");
                        assert!(!fields.iter().any(|f| f == "PAGE"), "{context} {page}");
                        assert!(foot_fields.is_empty(), "{context} {page}");
                    }
                    TopOuter => {
                        // The number is outside the head: first on the line where the line
                        // starts from the outer edge.
                        assert_eq!(jc.as_deref(), Some("left"), "{context}");
                        let name = margin_part(&parts, section, "headerReference", page);
                        let xml = part(&parts, &name);
                        let mut runs = xml.descendants().filter(|n| {
                            n.has_tag_name((W, "instrText"))
                                || n.has_tag_name((W, "tab")) && n.attribute((W, "val")).is_none()
                        });
                        let first = runs.next().and_then(|n| n.text()).map(str::trim);
                        assert_eq!(first == Some("PAGE"), edge == "left", "{context} {page}");
                        assert!(foot_fields.is_empty(), "{context}");
                    }
                    BottomOuter | BottomCenter => {
                        assert_eq!(jc.as_deref(), Some(edge), "{context} {page}");
                        assert_eq!(foot_fields, ["PAGE"], "{context}");
                        let foot = if position == BottomOuter {
                            edge
                        } else {
                            "center"
                        };
                        assert_eq!(foot_jc.as_deref(), Some(foot), "{context} {page}");
                    }
                }
            }

            // A chapter opens without a running head, and with a footer folio unless disabled.
            let (_, words, fields) = line("headerReference", "first");
            assert!(words.is_empty() && fields.is_empty(), "{context}");
            let (_, _, fields) = line("footerReference", "first");
            if position == PageNumberPosition::None {
                assert!(fields.is_empty(), "{context}");
            } else {
                assert_eq!(fields, ["PAGE"], "{context}");
            }
            // A divider page has neither.
            let divider = section_with(&document, "Title: 1");
            for kind in ["headerReference", "footerReference"] {
                let name = margin_part(&parts, divider, kind, "default");
                let (_, words, fields) = margin_line(&parts, &name);
                assert!(words.is_empty() && fields.is_empty(), "{context}");
            }
        }
    }
}

/// A chapter that starts on the next page can open on either side, and only a frame follows the
/// page it lands on.
#[test]
fn the_number_of_an_opener_on_either_side_is_framed_at_the_outer_edge() {
    for (binding, edge) in [
        (PageDirection::Ltr, "outside"),
        (PageDirection::Rtl, "inside"),
    ] {
        let parts = export(&with_layout(&plain_book(), |l| {
            l.chapter_start = ChapterStart::NextPage;
            l.page_number_position = PageNumberPosition::BottomOuter;
            l.page_direction = binding;
        }));
        let document = part(&parts, "word/document.xml");
        let section = section_with(&document, "Title: 3");
        let name = margin_part(&parts, section, "footerReference", "first");
        let xml = part(&parts, &name);
        let frame = w_all(xml.root_element(), "framePr").next().expect("frame");
        assert_eq!(frame.attribute((W, "xAlign")), Some(edge));
    }
}

#[test]
fn the_recto_head_names_what_the_layout_asks_for() {
    for (recto, words, field) in [
        (RunningHeadRecto::Book, "The Book", None),
        (RunningHeadRecto::Chapter, "The Book", Some("QuireChapter")),
        (
            RunningHeadRecto::PartAndChapter,
            "Title: 1 \u{b7} The Book",
            Some("QuireChapter"),
        ),
    ] {
        let mut project = with_layout(&plain_book(), |l| {
            l.running_head_recto = recto;
            l.running_head_case = TextCase::SmallCaps;
            l.running_head_italic = true;
            l.running_head_size_pt = 7.5;
        });
        project.volumes[0].title = "The Book".into();
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        let section = section_with(&document, "Title: 2");
        let name = margin_part(&parts, section, "headerReference", "default");
        let (_, shown, fields) = margin_line(&parts, &name);
        assert_eq!(shown, words, "{recto:?}");
        let expected: Vec<String> = field
            .map(|s| format!("STYLEREF \"{s}\""))
            .into_iter()
            .collect();
        assert_eq!(fields, expected, "{recto:?}");
        let xml = part(&parts, &name);
        for run in w_all(xml.root_element(), "r") {
            let look = w_child(run, "rPr").expect("rPr");
            assert!(w_child(look, "i").is_some() && w_child(look, "smallCaps").is_some());
            assert_eq!(w_val(look, "sz"), Some("15"));
        }
    }
}

#[test]
fn titles_keep_their_words_and_their_style_carries_the_look() {
    let [_, nested] = dressed_books();
    for (case, tag) in [
        (TextCase::AsWritten, None),
        (TextCase::Uppercase, Some("caps")),
        (TextCase::SmallCaps, Some("smallCaps")),
    ] {
        for (heading, jc) in [
            (ChapterHeadingStyle::Centered, "center"),
            (ChapterHeadingStyle::Left, "left"),
            (ChapterHeadingStyle::Ornamental, "center"),
        ] {
            let parts = export(&with_layout(&nested, |l| {
                l.chapter_title_case = case;
                l.chapter_heading_style = heading;
                l.chapter_heading_ornament_asset = None;
            }));
            let styles = part(&parts, "word/styles.xml");
            let chapter = style(&styles, "QuireChapter");
            let p_pr = w_child(chapter, "pPr").expect("pPr");
            let r_pr = w_child(chapter, "rPr").expect("rPr");
            assert_eq!(w_val(p_pr, "jc"), Some(jc));
            assert_eq!(w_val(r_pr, "sz"), Some("43"), "21.5 pt");
            assert_eq!(w_val(r_pr, "color"), Some("8A1C1C"));
            for t in ["caps", "smallCaps"] {
                assert_eq!(w_child(r_pr, t).is_some(), tag == Some(t), "{case:?}");
            }
            let spacing = w_child(p_pr, "spacing").expect("spacing");
            assert_eq!(spacing.attribute((W, "before")), Some("1134"), "20 mm");
            assert_eq!(spacing.attribute((W, "after")), Some("567"), "10 mm");

            let document = part(&parts, "word/document.xml");
            let paragraphs: Vec<_> = w_all(document.root_element(), "p").collect();
            let title = paragraphs
                .iter()
                .position(|p| style_of(*p) == "QuireChapter")
                .expect("chapter title");
            assert_eq!(words(paragraphs[title]), "Title: 4");
            let label = paragraphs[title - 1];
            assert_eq!(style_of(label), "QuireGeneratedLabel");
            assert_eq!(words(label), "Chapter 1");
            let has_rule = style_of(paragraphs[title + 1]) == "QuireGeneratedRule";
            assert_eq!(has_rule, heading == ChapterHeadingStyle::Ornamental);
        }
    }
}

/// An untitled chapter prints a name of its own, which stays out of the manuscript.
#[test]
fn an_untitled_chapter_prints_its_fallback_title_apart() {
    let mut project = plain_book();
    let work = project.work_mut().expect("literary");
    work.tree[0].children[1].title = String::new();
    let parts = export(&project);
    let document = part(&parts, "word/document.xml");
    let paragraphs: Vec<_> = w_all(document.root_element(), "p").collect();
    let titles: Vec<usize> = (0..paragraphs.len())
        .filter(|i| style_of(paragraphs[*i]) == "QuireChapter")
        .collect();
    let [_, untitled] = titles[..] else {
        panic!("two chapters: {titles:?}");
    };
    assert_eq!(words(paragraphs[untitled]), "");
    let shown = paragraphs[untitled + 1];
    assert_eq!(style_of(shown), "QuireGeneratedHeading");
    assert_eq!(words(shown), "Chapter 2");
}

#[test]
fn front_and_back_matter_come_in_book_order() {
    let [_, mut nested] = dressed_books();
    nested.volumes[0].toc.title = "Contents".into();
    let parts = export(&nested);
    let document = part(&parts, "word/document.xml");
    let shown: Vec<(String, String)> = w_all(document.root_element(), "p")
        .map(|p| (style_of(p).to_string(), words(p)))
        .collect();
    let mut at = 0;
    for (style_id, expected) in [
        ("QuireGeneratedAdded", "half"),
        ("QuireGeneratedTitle", "The <Book> & \"Co\""),
        ("QuireGeneratedSubtitle", "A subtitle"),
        ("QuireGeneratedRule", ""),
        ("QuireGeneratedAuthor", "Ada & Charles"),
        ("QuireGeneratedAdded", "credits"),
        ("QuireGeneratedAdded", "dedication"),
        ("QuireGeneratedToc", "Contents"),
        ("QuireGeneratedPageBreak", "\u{a0}"),
        ("QuireGeneratedPageBreak", "\u{a0}"),
        ("QuireBook", "Title: 1"),
        ("QuireGeneratedAdded", "epigraph"),
        ("QuireHeading2", "Subheading: inside a chapter"),
        ("QuireVolume", "Title: 2"),
        ("QuirePart", "Title: 3"),
        ("QuireChapter", "Title: 4"),
        ("QuireGeneratedAdded", "colophon"),
        ("QuireGeneratedEnd", ""),
    ] {
        let found = shown[at..].iter().position(|(s, words)| {
            s == style_id && (words == expected || style_id == "QuireGeneratedEnd")
        });
        at += found.unwrap_or_else(|| panic!("no {style_id} {expected:?} after {at}")) + 1;
    }

    // Each page of its own is a section without heads or numbers, apart from the contents.
    let title_page = sections(&document)
        .into_iter()
        .find(|(content, _)| style_of(content[content.len() - 1]) == "QuireGeneratedAuthor")
        .expect("title page");
    assert_eq!(w_val(title_page.1, "type"), Some("oddPage"));
    let foot = margin_part(&parts, title_page.1, "footerReference", "default");
    assert!(margin_line(&parts, &foot).2.is_empty());
}

#[test]
fn contents_list_the_titles_of_the_book() {
    let [_, nested] = dressed_books();
    let parts = export(&nested);
    let document = part(&parts, "word/document.xml");
    let fields = instructions(document.root_element());
    // Four levels of titles: print counts every chapter as the third at most.
    let toc: Vec<&String> = fields.iter().filter(|i| i.starts_with("TOC ")).collect();
    assert_eq!(toc, [r#"TOC \o "1-4" \h \z \u \f"#]);
    let marked: Vec<&String> = fields.iter().filter(|i| i.starts_with("TC ")).collect();
    assert_eq!(marked.len(), 5, "a blank leaf is not listed");
    assert_eq!(marked[0], r#"TC "Page <half> \"a\\b\" & more" \l "1""#);

    let entries: Vec<(String, String)> = w_all(document.root_element(), "p")
        .filter(|p| w_all(*p, "hyperlink").next().is_some())
        .map(|p| (style_of(p).to_string(), words(p)))
        .collect();
    let titles: Vec<(&str, &str)> = entries
        .iter()
        .filter(|(_, words)| words.starts_with("Title"))
        .map(|(s, words)| (s.as_str(), words.as_str()))
        .collect();
    assert_eq!(
        titles,
        [
            ("QuireGeneratedToc1", "Title: 1"),
            ("QuireGeneratedToc2", "Title: 2"),
            ("QuireGeneratedToc3", "Title: 3"),
            ("QuireGeneratedToc4", "Title: 4"),
        ]
    );
    // Word finds the styles of the entries it writes itself by these names.
    let styles = part(&parts, "word/styles.xml");
    let first = style(&styles, "QuireGeneratedToc1");
    assert_eq!(w_val(first, "name"), Some("toc 1"));

    let mut shallow = nested;
    shallow.volumes[0].toc.depth = 1;
    let parts = export(&shallow);
    let document = part(&parts, "word/document.xml");
    let fields = instructions(document.root_element());
    assert!(fields.iter().any(|i| i.starts_with(r#"TOC \o "1-1""#)));
}

/// Subheadings have outline levels too, and contents that go by them would list every one.
#[test]
fn subheadings_stay_below_every_level_of_the_contents() {
    for depth in [1, 4, 6, 7, 8, 9, 12] {
        let subheading = Block::Heading {
            level: 2,
            content: text("Subheading"),
            align: None,
        };
        let project = book_with_a_chapter_at(depth, vec![subheading]);
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        let styles = part(&parts, "word/styles.xml");
        let toc = instructions(document.root_element());
        let listed = depth.clamp(3, 9);
        assert!(
            toc.contains(&format!("TOC \\o \"1-{listed}\" \\h \\z \\u")),
            "{toc:?}"
        );
        let p = w_all(document.root_element(), "p")
            .find(|p| words(*p) == "Subheading")
            .expect("subheading");
        let p_pr = w_child(style(&styles, style_of(p)), "pPr").expect("pPr");
        let level = w_val(p_pr, "outlineLvl").expect("level");
        // The first level is 0, and 9 is no level at all.
        let level: usize = level.parse().expect("number");
        assert!((listed..=9).contains(&level), "{depth}: {level}");
    }
}

#[test]
fn openings_start_flush_and_kept_blocks_stay_with_the_next() {
    let blocks = vec![
        Block::paragraph(text("Opening.")),
        Block::paragraph(text("Second.")),
        Block::SceneBreak,
        Block::paragraph(text("After the break.")),
        Block::paragraph(text("Fifth.")),
        Block::Heading {
            level: 2,
            content: text("Heading"),
            align: None,
        },
        Block::paragraph(text("After the heading.")),
        Block::paragraph(text("Last.")),
    ];
    let project = Project::from_work(Work {
        tree: vec![node(1, NodeKind::Chapter, blocks, Vec::new())],
        ..Default::default()
    });
    let project = with_layout(&project, |l| {
        l.scene_break_glyph = "***".into();
        l.keep_with_next_blocks = [(NodeId(1), BTreeSet::from([1, 2, 4]))].into();
    });
    let parts = export(&project);
    let document = part(&parts, "word/document.xml");
    let find = |words_of: &str| {
        w_all(document.root_element(), "p")
            .find(|p| words(*p) == words_of)
            .and_then(|p| w_child(p, "pPr"))
            .unwrap_or_else(|| panic!("no {words_of}"))
    };
    for (words_of, is_flush, is_kept) in [
        ("Opening.", true, false),
        ("Second.", false, true),
        ("***", false, true),
        ("After the break.", true, false),
        ("Fifth.", false, true),
        ("After the heading.", true, false),
        ("Last.", false, false),
    ] {
        let p_pr = find(words_of);
        let first_line = w_child(p_pr, "ind").and_then(|n| n.attribute((W, "firstLine")));
        assert_eq!(first_line == Some("0"), is_flush, "{words_of}");
        assert_eq!(w_child(p_pr, "keepNext").is_some(), is_kept, "{words_of}");
    }
}

/// A part that opened in an earlier volume gets no second page, but the file keeps its title.
#[test]
fn a_volume_that_continues_a_part_prints_no_second_divider() {
    let mut project = plain_book();
    let mut second = project.volumes[0].clone();
    project.volumes[0].node_ids = vec![NodeId(2)];
    second.id += 1;
    second.title = "The second volume".into();
    second.node_ids = vec![NodeId(3)];
    let id = second.id;
    project.volumes.push(second);

    let mut args = book_args();
    args.scope = ExportScope::Volume;
    args.volume_id = Some(id);
    let parts = export_parts_with(&project, &args);
    let document = part(&parts, "word/document.xml");
    assert_eq!(
        section_with(&document, "Title: 1"),
        section_with(&document, "Title: 3")
    );
    let title = w_all(document.root_element(), "p")
        .find(|p| style_of(*p) == "QuireGeneratedTitle")
        .expect("title page");
    assert_eq!(words(title), "The second volume");
}

/// A table has no paragraph to end a section with, and a chapter can hold nothing else.
#[test]
fn a_chapter_that_ends_in_a_table_still_ends_its_section() {
    let table = Block::Table {
        headers: vec![text("A")],
        rows: vec![vec![text("B")]],
    };
    let project = Project::from_work(Work {
        tree: vec![
            node(1, NodeKind::Chapter, vec![table], Vec::new()),
            node(2, NodeKind::Chapter, Vec::new(), Vec::new()),
        ],
        ..Default::default()
    });
    let parts = export(&project);
    let document = part(&parts, "word/document.xml");
    assert_ne!(
        section_with(&document, "Title: 1"),
        section_with(&document, "Title: 2")
    );
    for cell in w_all(document.root_element(), "tc") {
        assert_eq!(w_all(cell, "sectPr").count(), 0);
    }
}

#[test]
fn what_the_layout_adds_counts_toward_the_size_of_the_file() {
    let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    let text_len = 64 * 1024;
    let project = with_layout(&plain_book(), |l| {
        let long = "a".repeat(text_len);
        let page = added_page(
            AddedPageKind::Epigraph,
            AddedPagePosition::BeforeTitle,
            &long,
        );
        l.added_pages = vec![page];
    });
    assert!(export_docx_with_budget(&project, &clean, text_len).is_ok());
    let result = export_docx_with_budget(&project, &book_args(), text_len);
    assert!(matches!(
        result,
        Err(SessionError::ProjectArchiveFull { .. })
    ));
}

/// An empty paragraph prints nothing, so the words after it still open the chapter.
#[test]
fn an_empty_paragraph_does_not_take_the_flush_start() {
    let blocks = vec![
        Block::paragraph(vec![Inline::Text(" ".into())]),
        Block::paragraph(text("The first words.")),
    ];
    let project = Project::from_work(Work {
        tree: vec![node(1, NodeKind::Chapter, blocks, Vec::new())],
        ..Default::default()
    });
    let parts = export(&project);
    let document = part(&parts, "word/document.xml");
    let opening = w_all(document.root_element(), "p")
        .find(|p| words(*p) == "The first words.")
        .and_then(|p| w_child(p, "pPr"))
        .expect("opening");
    let first_line = w_child(opening, "ind").and_then(|n| n.attribute((W, "firstLine")));
    assert_eq!(first_line, Some("0"));
}

#[test]
fn page_numbering_none_anchor_first_number_and_folio_size_match_print() {
    use crate::model::{ImagePlacement, ImageSpec, PageNumberStart};

    // 1. PageNumberPosition::None omits PAGE fields, adds \n to TOC, and avoids evenAndOddHeaders
    //    when running headers are off.
    let mut none_project = with_layout(&plain_book(), |l| {
        l.page_number_position = PageNumberPosition::None;
        l.running_headers = false;
    });
    none_project.volumes[0].toc.enabled = true;
    fn utf8(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).expect("utf-8 xml")
    }
    let parts = export(&none_project);
    let settings = utf8(&parts["word/settings.xml"]);
    assert!(!settings.contains("evenAndOddHeaders"));
    for (name, xml) in &parts {
        if name.starts_with("word/header") || name.starts_with("word/footer") {
            assert!(
                !utf8(xml).contains("PAGE"),
                "{name} must not contain PAGE field"
            );
        }
    }
    assert!(
        utf8(&parts["word/document.xml"]).contains("\\n"),
        "TOC instruction must include \\n when page numbers are None"
    );

    // 2. TopOuter folio size is explicitly set from page_number_size_pt (11.5pt = 23 half-pts),
    //    independent of running_head_size_pt (7.0pt = 14 half-pts).
    let sized = with_layout(&plain_book(), |l| {
        l.running_headers = true;
        l.running_head_size_pt = 7.0;
        l.page_number_position = PageNumberPosition::TopOuter;
        l.page_number_size_pt = 11.5;
    });
    let parts = export(&sized);
    let styles_xml = utf8(&parts["word/styles.xml"]);
    assert!(
        styles_xml.contains("w:styleId=\"QuireGeneratedFolio\"")
            && styles_xml.contains("w:val=\"23\""),
        "folio style must declare 11.5pt (23 half-pt)"
    );
    let document = part(&parts, "word/document.xml");
    let ch_sec = section_with(&document, "Title: 2");
    let header_name = margin_part(&parts, ch_sec, "headerReference", "default");
    let header_xml = utf8(&parts[&header_name]);
    assert!(
        header_xml.contains("<w:sz w:val=\"23\"/>") && header_xml.contains("<w:sz w:val=\"14\"/>"),
        "TopOuter header must size folio (23) independently from running head (14): {header_xml}"
    );

    // 3. FirstChapter + page_number_first = 241 + SamePage + FrontMatter + FullPagePlate:
    //    - FrontMatter suppresses folios while keeping running heads.
    //    - Chapter 1 promotes from SamePage to nextPage and sets <w:pgNumType w:start="241"/>
    //      strictly after <w:pgMar> and before <w:titlePg/>.
    //    - Text after a full-page plate inside Chapter 1 does NOT repeat <w:pgNumType/>.
    let png = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let mut work = Work {
        tree: vec![
            node(
                1,
                NodeKind::FrontMatter,
                vec![Block::paragraph(text("Preface body."))],
                Vec::new(),
            ),
            node(
                2,
                NodeKind::Chapter,
                vec![
                    Block::paragraph(text("Before plate.")),
                    Block::Image {
                        asset_id: crate::model::AssetId("plate.png".into()),
                        alt: "Plate".into(),
                        caption: None,
                    },
                    Block::paragraph(text("After plate.")),
                ],
                Vec::new(),
            ),
            node(
                3,
                NodeKind::Chapter,
                vec![Block::paragraph(text("Chapter two."))],
                Vec::new(),
            ),
        ],
        ..Default::default()
    };
    work.assets.insert("plate.png", "image/png", png);
    let mut anchored = Project::from_work(work);
    anchored.image_overrides.insert(
        crate::model::AssetId("plate.png".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    anchored.volumes[0].toc.enabled = true;
    {
        let l = &mut anchored.volumes[0].layout;
        l.chapter_start = ChapterStart::SamePage;
        l.running_headers = true;
        l.page_number_position = PageNumberPosition::BottomCenter;
        l.page_number_start = PageNumberStart::FirstChapter;
        l.page_number_first = 241;
    }
    let parts = export(&anchored);
    let document = part(&parts, "word/document.xml");

    // Pre-anchor Preface section suppresses PAGE fields in both default & first footers,
    // while preserving the STYLEREF running head on default header.
    let pref_sec = section_with(&document, "Preface body.");
    let (_, _, pref_foot) = margin_line(
        &parts,
        &margin_part(&parts, pref_sec, "footerReference", "default"),
    );
    assert!(
        pref_foot.is_empty(),
        "Preface must suppress folios: {pref_foot:?}"
    );
    let (_, _, pref_head) = margin_line(
        &parts,
        &margin_part(&parts, pref_sec, "headerReference", "default"),
    );
    assert!(!pref_head.is_empty(), "Preface must keep running head");

    // Chapter 1 opening section promotes to nextPage and carries <w:pgNumType w:start="241"/>
    // in strict ECMA-376 child order (after pgMar, before titlePg).
    let ch1_sec = section_with(&document, "Before plate.");
    assert_eq!(
        w_child(ch1_sec, "type").and_then(|n| n.attribute((W, "val"))),
        Some("nextPage"),
        "anchor chapter under SamePage must promote to nextPage"
    );
    let pg_num = w_child(ch1_sec, "pgNumType").expect("anchor chapter pgNumType");
    assert_eq!(pg_num.attribute((W, "start")), Some("241"));
    let child_names: Vec<&str> = ch1_sec
        .children()
        .filter(|n| n.is_element())
        .map(|n| n.tag_name().name())
        .collect();
    let idx_mar = child_names.iter().position(|&n| n == "pgMar").unwrap();
    let idx_num = child_names.iter().position(|&n| n == "pgNumType").unwrap();
    let idx_title = child_names.iter().position(|&n| n == "titlePg").unwrap();
    assert!(
        idx_mar < idx_num && idx_num < idx_title,
        "ECMA-376 order: {child_names:?}"
    );

    // Section after the plate inside Chapter 1 must NOT restart page numbering again.
    let after_plate_sec = section_with(&document, "After plate.");
    assert!(
        w_child(after_plate_sec, "pgNumType").is_none(),
        "section after full-page plate must never repeat pgNumType"
    );
    assert_eq!(
        utf8(&parts["word/document.xml"])
            .matches("<w:pgNumType ")
            .count(),
        1,
        "only the anchor section may emit pgNumType"
    );

    // 4. Pre-anchor Contents entries split into two TOC \f fields: `P` with \n (no page numbers)
    //    and `C` (live regenerated page numbers), keeping heading outlineLvl intact.
    let doc_xml = utf8(&parts["word/document.xml"]);
    assert!(
        doc_xml.contains("TOC \\f P \\h \\z \\n"),
        "pre-anchor Contents entries must use TOC \\f P with \\n: {doc_xml}"
    );
    assert!(
        doc_xml.contains("TOC \\f C \\h \\z"),
        "numbered Contents entries must use TOC \\f C without \\n: {doc_xml}"
    );
    assert!(
        !doc_xml.contains("TOC \\o "),
        "split TOC must not use \\o (which would number pre-anchor headings): {doc_xml}"
    );
    assert!(
        doc_xml.contains("TC \"Title: 1\" \\l \"1\" \\f P")
            && doc_xml.contains("TC \"Title: 2\" \\l \"1\" \\f C")
            && doc_xml.contains("TC \"Title: 3\" \\l \"1\" \\f C"),
        "headings before vs at/after anchor must tag TC table P vs C"
    );

    // 5. Even first page number (240) on physical recto swaps default/even header/footer
    //    templates, mirrors horizontal pgMar for <w:mirrorMargins/>, and uses evenPage breaks
    //    for subsequent recto chapters so outer edges stay on physical recto/verso.
    let two_chapters = Project::from_work(Work {
        tree: vec![
            node(
                1,
                NodeKind::Chapter,
                vec![Block::paragraph(text("First chapter."))],
                Vec::new(),
            ),
            node(
                2,
                NodeKind::Chapter,
                vec![Block::paragraph(text("Second chapter."))],
                Vec::new(),
            ),
        ],
        ..Default::default()
    });
    for dir in [PageDirection::Ltr, PageDirection::Rtl] {
        let mut even_book = with_layout(&two_chapters, |l| {
            l.include_title_page = false;
            l.page_direction = dir;
            l.chapter_start = ChapterStart::Recto;
            l.running_headers = true;
            l.page_number_position = PageNumberPosition::BottomOuter;
            l.page_number_start = PageNumberStart::FirstPage;
            l.page_number_first = 240;
            l.margin_inner_mm = 22.0;
            l.margin_outer_mm = 11.0;
        });
        even_book.volumes[0].toc.enabled = false;
        let parts = export(&even_book);
        let doc = part(&parts, "word/document.xml");
        let ch1_sec = section_with(&doc, "First chapter.");
        let ch2_sec = section_with(&doc, "Second chapter.");
        assert_eq!(
            w_child(ch1_sec, "pgNumType").and_then(|n| n.attribute((W, "start"))),
            Some("240")
        );
        assert_eq!(
            w_child(ch1_sec, "type").and_then(|n| n.attribute((W, "val"))),
            Some("nextPage"),
            "even start on section 1 must not emit conflicting oddPage break"
        );
        assert_eq!(
            w_child(ch2_sec, "type").and_then(|n| n.attribute((W, "val"))),
            Some("evenPage"),
            "subsequent recto chapters under even-start parity must break to evenPage"
        );
        let even_foot = margin_part(&parts, ch1_sec, "footerReference", "even");
        let default_foot = margin_part(&parts, ch1_sec, "footerReference", "default");
        let (even_jc, _, _) = margin_line(&parts, &even_foot);
        let (default_jc, _, _) = margin_line(&parts, &default_foot);
        if dir == PageDirection::Ltr {
            assert_eq!(
                even_jc.as_deref(),
                Some("right"),
                "LTR even=240 (recto) outer is right"
            );
            assert_eq!(
                default_jc.as_deref(),
                Some("left"),
                "LTR odd=241 (verso) outer is left"
            );
            let pg_mar = w_child(ch1_sec, "pgMar").unwrap();
            let left: u32 = pg_mar.attribute((W, "left")).unwrap().parse().unwrap();
            let right: u32 = pg_mar.attribute((W, "right")).unwrap().parse().unwrap();
            assert!(
                left < right,
                "LTR even-start swaps pgMar so mirrorMargins puts inner on left of page 240"
            );
        } else {
            assert_eq!(
                even_jc.as_deref(),
                Some("left"),
                "RTL even=240 (recto) outer is left"
            );
            assert_eq!(
                default_jc.as_deref(),
                Some("right"),
                "RTL odd=241 (verso) outer is right"
            );
            let pg_mar = w_child(ch1_sec, "pgMar").unwrap();
            let left: u32 = pg_mar.attribute((W, "left")).unwrap().parse().unwrap();
            let right: u32 = pg_mar.attribute((W, "right")).unwrap().parse().unwrap();
            assert!(
                left > right,
                "RTL even-start swaps pgMar so mirrorMargins puts inner on right of page 240"
            );
        }
        // Export reports Word's facing-page parity caveat for even starting page numbers.
        let res = crate::export::docx::export_docx(&even_book, &book_args()).unwrap();
        assert!(res.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(crate::diagnostics::WarningDetail::DocxExportPageNumberParity { first: 240 })
        )));
    }

    // 6. Two consecutive margin-fitted full-page plates under even-start parity BOTH keep
    //    swapped horizontal margins, and even-start after a Title Page avoids `oddPage` conflict.
    let mut two_plates_work = Work {
        tree: vec![node(
            1,
            NodeKind::Chapter,
            vec![
                Block::paragraph(text("Before two plates.")),
                Block::Image {
                    asset_id: crate::model::AssetId("p1.png".into()),
                    alt: "Plate 1".into(),
                    caption: None,
                },
                Block::Image {
                    asset_id: crate::model::AssetId("p2.png".into()),
                    alt: "Plate 2".into(),
                    caption: None,
                },
                Block::paragraph(text("After two plates.")),
            ],
            Vec::new(),
        )],
        ..Default::default()
    };
    let png = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    two_plates_work
        .assets
        .insert("p1.png", "image/png", png.clone());
    two_plates_work.assets.insert("p2.png", "image/png", png);
    let mut plates_proj = Project::from_work(two_plates_work);
    for id in ["p1.png", "p2.png"] {
        plates_proj.image_overrides.insert(
            crate::model::AssetId(id.into()),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                plate_fit: crate::model::PageArtworkFit::Margins,
                ..Default::default()
            },
        );
    }
    {
        let l = &mut plates_proj.volumes[0].layout;
        l.include_title_page = false;
        l.page_direction = PageDirection::Ltr;
        l.page_number_position = PageNumberPosition::BottomOuter;
        l.page_number_start = PageNumberStart::FirstPage;
        l.page_number_first = 240;
        l.margin_inner_mm = 22.0;
        l.margin_outer_mm = 11.0;
    }
    let plate_parts = export(&plates_proj);
    let plate_doc = part(&plate_parts, "word/document.xml");
    let sect_prs: Vec<_> = w_all(plate_doc.root_element(), "sectPr").collect();
    // 4 sections: Before text, Plate 1, Plate 2, After text, and EVERY section keeps left < right!
    assert_eq!(sect_prs.len(), 4);
    for (i, sp) in sect_prs.iter().enumerate() {
        let mar = w_child(*sp, "pgMar").unwrap();
        let left: u32 = mar.attribute((W, "left")).unwrap().parse().unwrap();
        let right: u32 = mar.attribute((W, "right")).unwrap().parse().unwrap();
        assert!(
            left < right,
            "section {i} (including consecutive plate 2) must keep swapped margins: left={left} right={right}"
        );
    }
}

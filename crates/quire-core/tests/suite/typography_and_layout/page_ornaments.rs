//! The ornament and rule printed with the words of title, divider and end pages, checked on the
//! laid-out pages, the page previews, the exported PDF, and the files a book is saved to.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use quire_core::archive::export_project_archive;
use quire_core::diagnostics::{SpecialPageKind, StructuredWarning, WarningDetail};
use quire_core::error::{ErrorCode, SessionError};
use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
use quire_core::images::{
    AssetBatchPayload, AssetBatchRowStatus, AssetBatchSelectionReport, DpiSeverity,
    ImageDiagnostic, ImageRole, StagedBatchFileInput,
};
use quire_core::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetId, AssetStore,
    ChapterHeadingOrnamentPosition as Position, ChapterLabelMode, ChapterStart, LayoutSpec, NodeId,
    PageOrnamentPatch, PageOrnamentSpec, PageSizeMode, PhysicalBook, Project, Work,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::structure::{BookPageEntry, BookPageKey, PhysicalSplitSpec};
use quire_core::typeset::{
    ChapterPreview, MemoryProfile, PreviewFormat, PreviewPageKind, compile_document_with_library,
    new_library, preview_divider_page, preview_special_page,
};
use typst::visualize::ImageKind;

use super::chapter_craft::{
    MM, Picture, Printed, Rule, Run, chapter, compile, compile_with_diagnostics, first_book, part,
    printed, three_page_title, work_of,
};
use crate::common;

/// A page whose words can print with an ornament and a rule.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Page {
    Title,
    /// The divider of a container, by its ID.
    Divider(u32),
    End,
}

const OUTER: Page = Page::Divider(10);
const INNER: Page = Page::Divider(20);
const PAGES: [Page; 4] = [Page::Title, OUTER, INNER, Page::End];

impl Page {
    fn spec(self, layout: &mut LayoutSpec) -> &mut PageOrnamentSpec {
        match self {
            Page::Title => &mut layout.title_page_ornament,
            Page::Divider(_) => &mut layout.divider_ornament,
            Page::End => &mut layout.end_page_ornament,
        }
    }

    fn patch(self, change: PageOrnamentPatch) -> TypographyPatch {
        let mut patch = TypographyPatch::default();
        let slot = match self {
            Page::Title => &mut patch.title_page_ornament,
            Page::Divider(_) => &mut patch.divider_ornament,
            Page::End => &mut patch.end_page_ornament,
        };
        *slot = Some(change);
        patch
    }

    fn field(self) -> &'static str {
        match self {
            Page::Title => "title_page_ornament",
            Page::Divider(_) => "divider_ornament",
            Page::End => "end_page_ornament",
        }
    }

    fn role(self) -> ImageRole {
        match self {
            Page::Title => ImageRole::TitlePageOrnament,
            Page::Divider(_) => ImageRole::DividerOrnament,
            Page::End => ImageRole::EndPageOrnament,
        }
    }

    fn set_artwork(self, layout: &mut LayoutSpec, id: AssetId) {
        match self {
            Page::Title => layout.title_page_asset = Some(id),
            Page::Divider(node) => {
                layout.divider_page_assets.insert(NodeId(node), id);
            }
            Page::End => layout.end_page_asset = Some(id),
        }
    }

    /// Its lines from top to bottom, as `(text, size)`. The author of a title page comes last,
    /// under the ornament and the rule.
    fn lines(self) -> &'static [(&'static str, f64)] {
        match self {
            Page::Title => &[
                ("Craft Book", 20.0),
                ("A Subtitle", 12.0),
                ("An Author", 11.0),
            ],
            OUTER => &[("Volume One", 18.0)],
            Page::Divider(_) => &[("Part One", 16.0)],
            Page::End => &[("Finis", 16.0), ("A Colophon", 11.0)],
        }
    }

    fn rule_mm(self) -> f64 {
        if self == Page::End { 28.0 } else { 34.0 }
    }
}

/// A book that prints all of `PAGES`: a volume that holds a part, both with a divider.
fn paged_work(assets: AssetStore) -> Work {
    let inner = part(20, "Part One", vec![chapter(1, "Opening", 2)]);
    work_of(vec![part(10, "Volume One", vec![inner])], assets)
}

fn with_words(book: &mut PhysicalBook) {
    book.subtitle = Some("A Subtitle".into());
    book.author_line = Some("An Author".into());
    book.layout.include_title_page = true;
    book.layout.include_end_page = true;
    book.layout.end_page_title = Some("Finis".into());
    book.layout.end_page_subtitle = Some("A Colophon".into());
}

/// `compile`, for a book that prints all of `PAGES`.
fn compile_pages(
    work: &Work,
    edit: impl FnOnce(&mut PhysicalBook),
) -> Option<(typst_layout::PagedDocument, LayoutSpec)> {
    compile(work, |b| {
        with_words(b);
        edit(b);
    })
}

/// A session on `paged_work`, with every page of `PAGES` switched on.
fn paged_session(assets: AssetStore) -> Option<QuireSession> {
    let mut session = common::make_session(paged_work(assets), true)?;
    let include = TypographyPatch {
        include_title_page: Some(true),
        include_end_page: Some(true),
        ..Default::default()
    };
    session.set_typography(1, include).unwrap();
    Some(session)
}

/// What one page prints.
struct Printout<'a> {
    page: usize,
    /// The lines above the rule.
    title: Vec<&'a Run>,
    author: Option<&'a Run>,
    pictures: Vec<&'a Picture>,
    rules: Vec<&'a Rule>,
}

// A line box, as the document preamble sets it.
fn top(line: &Run) -> f64 {
    line.y - 0.72 * line.size
}

fn bottom(line: &Run) -> f64 {
    line.y + 0.28 * line.size
}

impl Printout<'_> {
    fn title_top(&self) -> f64 {
        top(self.title[0])
    }

    fn title_bottom(&self) -> f64 {
        bottom(self.title.last().unwrap())
    }

    fn baselines(&self) -> Vec<f64> {
        self.title.iter().chain(&self.author).map(|l| l.y).collect()
    }
}

fn printout(p: &Printed, page: Page) -> Printout<'_> {
    let mut title: Vec<&Run> = (page.lines().iter())
        .map(|(text, size)| p.find(text, *size))
        .collect();
    let at = title[0].page;
    assert!(
        title.iter().all(|line| line.page == at),
        "{page:?} is one page"
    );
    Printout {
        page: at,
        author: (page == Page::Title).then(|| title.pop().unwrap()),
        title,
        pictures: p.pictures.iter().filter(|i| i.page == at).collect(),
        rules: p.rules.iter().filter(|r| r.page == at).collect(),
    }
}

fn assert_mm(what: &str, got_pt: f64, want_mm: f64) {
    assert!(
        (got_pt / MM - want_mm).abs() < 0.1,
        "{what} prints {:.2} mm, want {want_mm:.2} mm",
        got_pt / MM
    );
}

/// The space the body sets between paragraphs, in mm.
fn paragraph_mm(layout: &LayoutSpec) -> f64 {
    (layout.leading_pt - layout.font_size_pt) / MM
}

/// How far under what is above it the rule of `page` prints.
fn rule_gap_mm(page: Page, layout: &LayoutSpec, gap_mm: f64) -> f64 {
    gap_mm
        + if page == Page::End {
            paragraph_mm(layout)
        } else {
            0.0
        }
}

/// The gap is the space printed between the parts of a page, measured between their edges: the
/// art's edge, the line boxes, and the rule. The whole stack is centered on the text area.
#[test]
fn page_parts_print_the_set_gap_apart_in_a_centered_stack() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let work = paged_work(assets);
    for position in [Position::Above, Position::Below] {
        for (gap_mm, height_mm, rule) in [(0.0, 10.0, true), (4.0, 14.0, true), (11.0, 25.0, false)]
        {
            let Some((doc, layout)) = compile_pages(&work, |b| {
                for page in PAGES {
                    *page.spec(&mut b.layout) = PageOrnamentSpec {
                        asset: Some(art.clone()),
                        position,
                        height_mm,
                        opacity: 1.0,
                        gap_mm,
                        show_rule: rule,
                    };
                }
            }) else {
                return;
            };
            let p = printed(&doc);
            for page in PAGES {
                let what = |part: &str| format!("{page:?}, {position:?}, rule {rule}: {part}");
                let d = printout(&p, page);
                let [art] = d.pictures[..] else {
                    panic!("{}", what("one ornament"));
                };
                assert_mm(&what("art height"), art.height, height_mm);
                let (mut top_edge, mut bottom_edge) = (d.title_top(), d.title_bottom());
                if position == Position::Above {
                    let space = top_edge - (art.y + art.height);
                    assert_mm(&what("art to title"), space, gap_mm);
                    top_edge = art.y;
                } else {
                    assert_mm(&what("title to art"), art.y - bottom_edge, gap_mm);
                    bottom_edge = art.y + art.height;
                }
                assert_eq!(d.rules.len(), usize::from(rule), "{}", what("rule"));
                for line in &d.rules {
                    let want = rule_gap_mm(page, &layout, gap_mm);
                    assert_mm(&what("stack to rule"), line.y - bottom_edge, want);
                    assert_mm(&what("rule length"), line.length, page.rule_mm());
                    bottom_edge = line.y;
                }
                if let Some(author) = d.author {
                    let want = 12.0 + paragraph_mm(&layout);
                    assert_mm(&what("stack to author"), top(author) - bottom_edge, want);
                    bottom_edge = bottom(author);
                }
                let text_middle =
                    layout.margin_top_mm + (layout.trim_height_mm - layout.margin_bottom_mm);
                assert_mm(&what("stack middle"), top_edge + bottom_edge, text_middle);
            }
        }
    }
}

/// With no ornament set, a divider and an end page print their words over the rule and a title
/// page prints its words alone. The rule can be turned off and on. Chapter pages print neither.
#[test]
fn a_page_without_an_ornament_prints_its_words_and_the_rule_that_is_on() {
    let work = paged_work(AssetStore::default());
    for toggled in [false, true] {
        let Some((doc, layout)) = compile_pages(&work, |b| {
            for page in [Page::Title, OUTER, Page::End] {
                page.spec(&mut b.layout).show_rule ^= toggled;
            }
        }) else {
            return;
        };
        let p = printed(&doc);
        assert!(p.pictures.is_empty());
        let mut rules = 0;
        for page in PAGES {
            let d = printout(&p, page);
            let shown = (page != Page::Title) != toggled;
            assert_eq!(d.rules.len(), usize::from(shown), "{page:?}, {toggled}");
            rules += d.rules.len();
            for line in &d.rules {
                let gap_mm = if page == Page::End { 5.0 } else { 4.0 };
                let want = rule_gap_mm(page, &layout, gap_mm);
                assert_mm("title to rule", line.y - d.title_bottom(), want);
                assert_mm("rule length", line.length, page.rule_mm());
            }
        }
        assert_eq!(p.rules.len(), rules, "no other page prints a rule");
    }
}

/// Title and end pages nobody styled keep the places their lines had before they could be styled:
/// each line a paragraph below the last, 4, 12 or 5 mm further down, and the rule the same way.
#[test]
fn an_unstyled_title_or_end_page_keeps_the_spacing_of_its_lines() {
    let work = paged_work(AssetStore::default());
    for (font_size_pt, leading_pt) in [(10.5, 13.5), (9.0, 9.0), (12.0, 30.0)] {
        let Some((doc, layout)) = compile_pages(&work, |b| {
            b.layout.font_size_pt = font_size_pt;
            b.layout.leading_pt = leading_pt;
        }) else {
            return;
        };
        let p = printed(&doc);
        let paragraph = paragraph_mm(&layout);
        let exactly = |what: &str, got_pt: f64, want_mm: f64| {
            let got = got_pt / MM;
            assert!(
                (got - want_mm).abs() < 1e-3,
                "{what} at leading {leading_pt}: {got} mm, was {want_mm} mm"
            );
        };
        for page in [Page::Title, Page::End] {
            let d = printout(&p, page);
            let subtitle = top(d.title[1]) - bottom(d.title[0]);
            exactly("title to subtitle", subtitle, 4.0 + paragraph);
        }
        let title = printout(&p, Page::Title);
        let author = title.author.unwrap();
        let space = top(author) - title.title_bottom();
        exactly("subtitle to author", space, 12.0 + paragraph);
        let end = printout(&p, Page::End);
        let rule = end.rules[0].y;
        exactly(
            "subtitle to rule",
            rule - end.title_bottom(),
            5.0 + paragraph,
        );
        let middle = layout.margin_top_mm + (layout.trim_height_mm - layout.margin_bottom_mm);
        exactly("title page", title.title_top() + bottom(author), middle);
        exactly("end page", end.title_top() + rule, middle);
    }
}

/// A small page with a tall ornament still prints its words on that one page, so the pages after it
/// keep their numbers and sides.
#[test]
fn an_ornament_taller_than_the_page_never_opens_a_second_one() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(100, 400));
    let work = paged_work(assets);
    let laid_out = |asset: Option<&AssetId>| {
        compile_pages(&work, |b| {
            b.layout.page_size = PageSizeMode::Fixed;
            b.layout.margin_anchor = None;
            b.layout.trim_width_mm = 90.0;
            b.layout.trim_height_mm = 90.0;
            for page in PAGES {
                let spec = page.spec(&mut b.layout);
                spec.asset = asset.cloned();
                spec.height_mm = 60.0;
                spec.show_rule = true;
            }
        })
    };
    let (Some((doc, _)), Some((plain, _))) = (laid_out(Some(&art)), laid_out(None)) else {
        return;
    };
    let (p, without) = (printed(&doc), printed(&plain));
    for page in PAGES {
        assert_eq!(
            printout(&p, page).page,
            printout(&without, page).page,
            "{page:?}"
        );
    }
    assert_eq!(doc.pages().len(), plain.pages().len());
}

/// A 90 x 50 mm page with a text area of 70 x 30 mm.
fn small_page() -> TypographyPatch {
    TypographyPatch {
        page_size: Some(PageSizeMode::Fixed),
        trim_width_mm: Some(90.0),
        trim_height_mm: Some(50.0),
        margin_inner_mm: Some(10.0),
        margin_outer_mm: Some(10.0),
        margin_top_mm: Some(10.0),
        margin_bottom_mm: Some(10.0),
        ..Default::default()
    }
}

/// Fails unless `art` is inside the text area of the page `small_page` sets.
fn assert_in_small_text_area(what: &str, art: &Picture) {
    let mm = [art.x, art.y, art.x + art.width, art.y + art.height].map(|pt| pt / MM);
    let [left, top, right, bottom] = mm;
    let fits = left >= 9.99 && top >= 9.99 && right <= 80.01 && bottom <= 40.01;
    assert!(fits, "{what} prints from {mm:?} mm");
}

fn role_dpi(rows: &[ImageDiagnostic], role: ImageRole) -> Option<f64> {
    rows.iter().find(|d| d.role == role)?.effective_dpi
}

/// The ornament of a page is never taller than its text area, and above or below the words never
/// taller than the room they leave. The settings, the compiled book and a batch all measure the
/// ornament at the height it prints, not at the height it is set to.
#[test]
fn an_ornament_prints_and_is_measured_inside_a_page_too_small_for_its_set_height() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 128));
    let Some(mut session) = paged_session(assets) else {
        return;
    };
    let layout = session.set_typography(1, small_page()).unwrap().layout;
    let paragraph = paragraph_mm(&layout);
    for page in [Page::Title, OUTER, Page::End] {
        for position in [Position::Behind, Position::Above, Position::Below] {
            for rule in [false, true] {
                let case = format!("{page:?}, {position:?}, rule {rule}");
                let settings = session
                    .set_typography(
                        1,
                        page.patch(PageOrnamentPatch {
                            asset: Some(Some(stamp.clone())),
                            position: Some(position),
                            height_mm: Some(60.0),
                            opacity: Some(1.0),
                            gap_mm: Some(2.0),
                            show_rule: Some(rule),
                        }),
                    )
                    .unwrap();
                let compiled = session.compile_and_inspect(1).unwrap();
                let p = printed(&laid_out(&session));
                // The two dividers print titles of 18 and 16 pt.
                let titles: &[f64] = match page {
                    Page::Title => &[20.0],
                    Page::Divider(_) => &[18.0, 16.0],
                    Page::End => &[16.0],
                };
                let rule_mm = match (rule, page) {
                    (false, _) => 0.0,
                    (true, Page::End) => 2.0 + paragraph,
                    (true, _) => 2.0,
                };
                assert_eq!(p.pictures.len(), titles.len(), "{case}");
                for (art, title_pt) in p.pictures.iter().zip(titles) {
                    assert_in_small_text_area(&case, art);
                    assert_mm(&case, art.width, art.height / MM / 4.0);
                    let words = title_pt / MM + 2.0 + rule_mm;
                    let room = match position {
                        Position::Behind => 30.0,
                        _ => 30.0 - words,
                    };
                    assert_mm(&case, art.height, room);
                }
                let tallest = (p.pictures.iter())
                    .max_by(|a, b| a.height.total_cmp(&b.height))
                    .unwrap();
                let dpi = Some((128.0 * 25.4 / (tallest.height / MM) * 10.0).round() / 10.0);
                let role = page.role();
                assert_eq!(role_dpi(&compiled.image_warnings, role), dpi, "{case}");
                assert_eq!(role_dpi(&settings.artwork_diagnostics, role), dpi, "{case}");
                assert_eq!(batch_resolution(&mut session, &stamp).0, dpi, "{case}");
                if position != Position::Behind {
                    let row = compiled.image_warnings.iter().find(|d| d.role == role);
                    assert_eq!(row.unwrap().page, Some(tallest.page + 1), "{case}");
                }
            }
        }
        let cleared = PageOrnamentPatch {
            asset: Some(None),
            show_rule: Some(false),
            ..Default::default()
        };
        session.set_typography(1, page.patch(cleared)).unwrap();
    }
}

/// Lays out the first volume of `session` with the fonts of the tests.
fn laid_out(session: &QuireSession) -> typst_layout::PagedDocument {
    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let (doc, ..) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &common::load_test_font().unwrap(),
        &new_library(),
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("compile");
    doc
}

/// A title of several lines takes the room of its ornament line by line, and a title that needs
/// more than the page prints without one, on two pages. The compiled book reports what is left. The
/// settings do not know where a title wraps, so they can only report less than the printed resolution.
#[test]
fn a_wrapped_title_leaves_its_ornament_the_rest_of_the_page() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(8, 32));
    let Some(mut session) = paged_session(assets) else {
        return;
    };
    let layout = session.set_typography(1, small_page()).unwrap().layout;
    for lines in 1..=4 {
        // Joined by no-break spaces, each copy of the name keeps to a line of its own.
        let title = ["A\u{a0}Name\u{a0}on\u{a0}One\u{a0}Line"; 4][..lines].join(" ");
        for position in [Position::Above, Position::Below] {
            let case = format!("{lines} lines, {position:?}");
            let settings = session
                .set_typography(
                    1,
                    TypographyPatch {
                        title: Some(title.clone()),
                        ..Page::Title.patch(PageOrnamentPatch {
                            asset: Some(Some(stamp.clone())),
                            position: Some(position),
                            height_mm: Some(60.0),
                            gap_mm: Some(1.0),
                            ..Default::default()
                        })
                    },
                )
                .unwrap();
            let compiled = session.compile_and_inspect(1).unwrap();
            let p = printed(&laid_out(&session));
            let role = ImageRole::TitlePageOrnament;
            let measured = role_dpi(&compiled.image_warnings, role);
            let set = role_dpi(&settings.artwork_diagnostics, role).unwrap();
            let title_pages = if lines == 4 { 0..=1 } else { 0..=0 };
            let words = p.runs.iter().filter(|run| title_pages.contains(&run.page));
            assert_eq!(words.count(), lines, "{case}");
            let room = 29.0 - lines as f64 * 20.0 / MM - (lines - 1) as f64 * paragraph_mm(&layout);
            assert_eq!(room > 0.0, lines < 4, "{case}");
            if lines == 4 {
                assert!(p.pictures.is_empty(), "{case}");
                assert_eq!(measured, None, "{case}");
                continue;
            }
            let [art] = &p.pictures[..] else {
                panic!("{case} prints one ornament");
            };
            assert_in_small_text_area(&case, art);
            assert_mm(&case, art.height, room);
            let dpi = (32.0 * 25.4 / (art.height / MM) * 10.0).round() / 10.0;
            assert_eq!(measured, Some(dpi), "{case}");
            assert!(
                set <= dpi,
                "{case}: {set} DPI in the settings, {dpi} printed"
            );
            assert_eq!(set == dpi, lines == 1, "{case}");
        }
    }
}

/// A title that takes several pages breaks between them whatever its ornament and rule are set to.
/// Every word prints inside the page, so the PDF can be printed, and the page numbers start after the
/// chapter opening as they do without an ornament. The words leave no room above or below them, so
/// the ornament only prints behind them, on their first page.
#[test]
fn a_title_of_several_pages_keeps_its_words_and_pages_with_any_ornament_and_rule() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art.png", "image/png", common::make_png(400, 400));
    let work = work_of(vec![chapter(1, "Dawn", 1)], assets);
    let mut plain = None;
    for position in [
        None,
        Some(Position::Above),
        Some(Position::Below),
        Some(Position::Behind),
    ] {
        for show_rule in [false, true] {
            let case = format!("{position:?}, rule {show_rule}");
            let mut project = Project::from_work(work.clone());
            project.volumes[0] = first_book(&project, |b| {
                three_page_title(b);
                b.layout.page_size = PageSizeMode::Fixed;
                b.layout.margin_anchor = None;
                let spec = Page::Title.spec(&mut b.layout);
                spec.asset = position.map(|_| art.clone());
                spec.position = position.unwrap_or(Position::Above);
                spec.show_rule = show_rule;
            });
            let mut session = QuireSession::new();
            let Some(font) = common::load_test_font_bytes() else {
                return;
            };
            session.add_font_bytes(font);
            session
                .load_project_archive(&export_project_archive(&project).unwrap())
                .unwrap();
            let compiled = session.compile_and_inspect(1).unwrap();
            session.ensure_print_ready(1).expect(&case);
            let p = printed(&laid_out(&session));
            let title_size = session.project().unwrap().volumes[0]
                .layout
                .chapter_title_size_pt;
            let opening = p.find("Dawn", title_size).page;
            assert!(opening >= 3, "{case}");
            assert_eq!(compiled.first_folio.unwrap().page, opening + 1, "{case}");
            let words = p.runs.iter().filter(|run| run.page < opening);
            let printed: (String, usize) = (words.map(|run| run.text.trim()).collect(), opening);
            assert_eq!(
                *plain.get_or_insert_with(|| printed.clone()),
                printed,
                "{case}"
            );
            let rules = p.rules.iter().filter(|rule| rule.page < opening);
            assert_eq!(rules.count(), usize::from(show_rule), "{case}");
            let art: Vec<_> = p.pictures.iter().map(|picture| picture.page).collect();
            let behind = position == Some(Position::Behind);
            assert_eq!(art, Vec::from_iter(behind.then_some(0)), "{case}");
        }
    }
}

/// The ornament of a chapter heading keeps to the room under the space above the heading.
#[test]
fn a_heading_ornament_prints_inside_a_page_too_small_for_its_set_height() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 64));
    let work = work_of(vec![chapter(1, "Opening", 1)], assets);
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    for position in [Position::Behind, Position::Above, Position::Below] {
        let case = format!("{position:?}");
        let settings = session
            .set_typography(
                1,
                TypographyPatch {
                    include_title_page: Some(false),
                    chapter_top_space_mm: Some(8.0),
                    chapter_ornament_gap_mm: Some(2.0),
                    chapter_title_size_pt: Some(20.0),
                    chapter_label_mode: Some(ChapterLabelMode::None),
                    chapter_heading_ornament_asset: Some(Some(stamp.clone())),
                    chapter_heading_ornament_position: Some(position),
                    chapter_heading_ornament_height_mm: Some(35.0),
                    chapter_heading_ornament_opacity: Some(1.0),
                    ..small_page()
                },
            )
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        let p = printed(&laid_out(&session));
        let [art] = &p.pictures[..] else {
            panic!("{case} prints one ornament");
        };
        assert_in_small_text_area(&case, art);
        let room = match position {
            Position::Behind => 22.0,
            _ => 20.0 - 20.0 / MM,
        };
        assert_mm(&case, art.height, room);
        let dpi = Some((64.0 * 25.4 / (art.height / MM) * 10.0).round() / 10.0);
        let role = ImageRole::ChapterHeadingOrnament;
        assert_eq!(role_dpi(&compiled.image_warnings, role), dpi, "{case}");
        assert_eq!(role_dpi(&settings.artwork_diagnostics, role), dpi, "{case}");
        assert_eq!(batch_resolution(&mut session, &stamp).0, dpi, "{case}");
    }
}

/// With chapters that follow each other on the page, only a heading under the text of another
/// chapter prints without the space above it. The settings and a batch measure the ornament with that
/// space where every heading opens a page: one chapter alone, or each chapter after a divider.
#[test]
fn a_heading_ornament_is_measured_without_the_top_space_only_where_a_heading_follows_text() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(88, 176));
    let opening = |id: u32| chapter(id, "Opening", 1);
    let mut introduced = part(30, "Part Three", vec![opening(3)]);
    introduced.blocks = opening(4).blocks;
    for (tree, dpi) in [
        (vec![opening(1)], 203.2),
        (
            vec![
                part(10, "Part One", vec![opening(1)]),
                part(20, "Part Two", vec![opening(2)]),
            ],
            203.2,
        ),
        (vec![opening(1), opening(2)], 149.0),
        // The words of a part have no heading, but the chapter under them does.
        (vec![introduced], 149.0),
    ] {
        let case = format!("{} chapters and parts, {dpi} DPI", tree.len());
        let Some(mut session) = common::make_session(work_of(tree, assets.clone()), true) else {
            return;
        };
        let settings = session
            .set_typography(
                1,
                TypographyPatch {
                    include_title_page: Some(false),
                    chapter_start: Some(ChapterStart::SamePage),
                    chapter_top_space_mm: Some(8.0),
                    chapter_heading_ornament_asset: Some(Some(stamp.clone())),
                    chapter_heading_ornament_position: Some(Position::Behind),
                    chapter_heading_ornament_height_mm: Some(35.0),
                    chapter_heading_ornament_opacity: Some(1.0),
                    ..small_page()
                },
            )
            .unwrap();
        let p = printed(&laid_out(&session));
        let tallest = p.pictures.iter().map(|art| art.height).fold(0.0, f64::max);
        let printed_dpi = (176.0 * 25.4 / (tallest / MM) * 10.0).round() / 10.0;
        assert_eq!(printed_dpi, dpi, "{case}");
        let dpi = Some(dpi);
        let role = ImageRole::ChapterHeadingOrnament;
        assert_eq!(role_dpi(&settings.artwork_diagnostics, role), dpi, "{case}");
        assert_eq!(batch_resolution(&mut session, &stamp).0, dpi, "{case}");
    }
}

/// The opacity a picture was prepared at, from the strongest pixel of a PNG or the group opacity
/// of an SVG.
fn printed_opacity(picture: &Picture) -> f64 {
    match &picture.kind {
        ImageKind::Raster(raster) => {
            let rgba = image::load_from_memory(raster.data()).unwrap().to_rgba8();
            f64::from(rgba.pixels().map(|px| px.0[3]).max().unwrap()) / 255.0
        }
        ImageKind::Svg(svg) => {
            let text = std::str::from_utf8(svg.data()).unwrap();
            text.split_once(" opacity=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map_or(1.0, |(value, _)| value.parse().unwrap())
        }
        ImageKind::Pdf(_) => panic!("unexpected PDF ornament"),
    }
}

const TALL_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200"><rect width="100" height="200" fill="#2F5D3A"/></svg>"##;

/// Behind the title, the ornament is centered on the page's words and rule at the set height and
/// prints at the set opacity. It moves none of them.
#[test]
fn an_ornament_behind_is_centered_on_the_words_and_never_moves_them() {
    let png = ("image/png", common::make_png(400, 200));
    let svg = ("image/svg+xml", TALL_SVG.as_bytes().to_vec());
    for ((mime, bytes), height_mm, opacity, rule) in [
        (&png, 30.0, 0.4, true),
        (&png, 30.0, 1.0, false),
        (&svg, 60.0, 0.25, true),
        (&svg, 3.0, 1.0, true),
    ] {
        let mut assets = AssetStore::default();
        let art = assets.insert("art", *mime, bytes.clone());
        let work = paged_work(assets);
        let laid_out = |asset: Option<&AssetId>| {
            compile_pages(&work, |b| {
                for page in PAGES {
                    *page.spec(&mut b.layout) = PageOrnamentSpec {
                        asset: asset.cloned(),
                        position: Position::Behind,
                        height_mm,
                        opacity,
                        gap_mm: 7.0,
                        show_rule: rule,
                    };
                }
            })
        };
        let (Some((doc, _)), Some((plain, _))) = (laid_out(Some(&art)), laid_out(None)) else {
            return;
        };
        let (p, plain) = (printed(&doc), printed(&plain));
        for page in PAGES {
            let what = |part: &str| format!("{page:?}, {mime} at {opacity}: {part}");
            let (d, without) = (printout(&p, page), printout(&plain, page));
            let [art] = d.pictures[..] else {
                panic!("{}", what("one ornament"));
            };
            assert_mm(&what("art height"), art.height, height_mm);
            let got = printed_opacity(art);
            assert!((got - opacity).abs() < 0.01, "{}", what("opacity"));
            assert_eq!(d.rules.len(), usize::from(rule), "{}", what("rule"));
            let places = |d: &Printout| {
                let mut places = d.baselines();
                places.extend(d.rules.iter().map(|rule| rule.y));
                places
            };
            for (with, without) in places(&d).into_iter().zip(places(&without)) {
                assert!((with - without).abs() < 1e-3, "{}", what("a part moved"));
            }
            let last = (d.author.map(bottom))
                .or(d.rules.first().map(|rule| rule.y))
                .unwrap_or(d.title_bottom());
            let offset = (2.0 * art.y + art.height) - (d.title_top() + last);
            assert_mm(&what("offset from the stack's middle"), offset, 0.0);
        }
    }
}

/// Chapter headings and every page can print one picture behind their titles, each at a strength
/// of its own.
#[test]
fn headings_and_pages_print_a_shared_picture_at_their_own_opacity() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let work = paged_work(assets);
    let strength = |page| match page {
        Page::Title => 0.6,
        Page::Divider(_) => 0.2,
        Page::End => 0.4,
    };
    let Some((doc, layout)) = compile_pages(&work, |b| {
        b.layout.chapter_heading_ornament_asset = Some(art.clone());
        b.layout.chapter_heading_ornament_position = Position::Behind;
        b.layout.chapter_heading_ornament_opacity = 0.8;
        for page in PAGES {
            let spec = page.spec(&mut b.layout);
            spec.asset = Some(art.clone());
            spec.position = Position::Behind;
            spec.opacity = strength(page);
        }
    }) else {
        return;
    };
    let p = printed(&doc);
    let heading = p.find("Opening", layout.chapter_title_size_pt).page;
    let places = PAGES.map(|page| (printout(&p, page).page, strength(page)));
    for (at, opacity) in places.into_iter().chain([(heading, 0.8)]) {
        let mut art = p.pictures.iter().filter(|i| i.page == at);
        let got = printed_opacity(art.next().expect("one ornament"));
        assert!(art.next().is_none(), "one ornament");
        assert!((got - opacity).abs() < 0.01, "page {at} prints at {got}");
    }
}

/// Full-page artwork replaces the words, ornament, and rule of its own page only.
#[test]
fn full_page_artwork_replaces_the_ornament_and_rule_on_its_page_only() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let plate = assets.insert("plate", "image/png", common::make_png(300, 400));
    let work = paged_work(assets);
    for covered in PAGES {
        let Some((doc, _)) = compile_pages(&work, |b| {
            for page in PAGES {
                let spec = page.spec(&mut b.layout);
                spec.asset = Some(art.clone());
                spec.show_rule = true;
            }
            covered.set_artwork(&mut b.layout, plate.clone());
        }) else {
            return;
        };
        let p = printed(&doc);
        let (text, size) = covered.lines()[0];
        assert!(
            !(p.runs.iter()).any(|r| r.text == text && (r.size - size).abs() < 0.01),
            "the artwork replaces the words of {covered:?}"
        );
        for page in PAGES.into_iter().filter(|page| *page != covered) {
            let d = printout(&p, page);
            assert_eq!((d.pictures.len(), d.rules.len()), (1, 1), "{page:?}");
        }
        assert_eq!(
            (p.pictures.len(), p.rules.len()),
            (PAGES.len(), PAGES.len() - 1),
            "one full page and an ornament on each other page"
        );
    }
}

/// Every way a page can be set, as the book `edit` that sets it.
fn page_settings(page: Page, art: &AssetId) -> Vec<impl Fn(&mut PhysicalBook) + use<>> {
    let mut settings = Vec::new();
    for (position, opacity) in [
        (None, 1.0),
        (Some(Position::Above), 1.0),
        (Some(Position::Below), 1.0),
        (Some(Position::Behind), 1.0),
        (Some(Position::Behind), 0.35),
    ] {
        for show_rule in [true, false] {
            let art = art.clone();
            settings.push(move |b: &mut PhysicalBook| {
                *page.spec(&mut b.layout) = PageOrnamentSpec {
                    asset: position.map(|_| art.clone()),
                    position: position.unwrap_or(Position::Below),
                    height_mm: 20.0,
                    opacity,
                    gap_mm: 6.0,
                    show_rule,
                };
            });
        }
    }
    settings
}

fn preview(
    work: &Work,
    page: Page,
    edit: impl FnOnce(&mut PhysicalBook),
) -> Option<ChapterPreview> {
    let fonts = common::load_test_font()?;
    let project = Project::from_work(work.clone());
    let book = first_book(&project, |b| {
        with_words(b);
        edit(b);
    });
    let (work, library) = (project.work().unwrap(), new_library());
    let (assets, overrides) = (AssetStore::default(), &project.image_overrides);
    let (format, memory) = (PreviewFormat::Svg, MemoryProfile::Balanced);
    let kind = match page {
        Page::Title => PreviewPageKind::TitlePage,
        Page::End => PreviewPageKind::EndPage,
        Page::Divider(id) => {
            let node = work.find_node(NodeId(id)).unwrap();
            let preview = preview_divider_page(
                work, &book, node, &fonts, &library, &assets, overrides, format, memory,
            );
            return Some(preview.expect("divider preview"));
        }
    };
    let preview = preview_special_page(
        work, &book, kind, &fonts, &library, &assets, overrides, format, memory,
    );
    Some(preview.expect("page preview"))
}

/// The preview of a page is the page the book prints, whatever its ornament and rule are set to.
#[test]
fn a_page_preview_is_the_page_the_book_prints_for_every_ornament_and_rule() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let work = paged_work(assets);
    let mut seen = HashSet::new();
    for page in PAGES {
        for edit in page_settings(page, &art) {
            let Some((doc, _)) = compile_pages(&work, &edit) else {
                return;
            };
            let at = printout(&printed(&doc), page).page;
            let book_svg = typst_svg::svg(&doc.pages()[at], &typst_svg::SvgOptions::default());
            let preview = preview(&work, page, &edit).unwrap();
            assert!(
                preview.svgs == [book_svg.clone()],
                "{page:?}: the preview differs from the printed page"
            );
            assert!(
                seen.insert(book_svg),
                "{page:?}: two settings print the same page"
            );
        }
    }
}

/// How many pictures and rules one page of `pdf` draws.
fn drawn(pdf: &[u8], page: usize) -> (usize, usize) {
    let doc = lopdf::Document::load_mem(pdf).expect("valid PDF");
    let id = doc.get_pages()[&(page as u32)];
    let ops = doc.get_and_decode_page_content(id).unwrap().operations;
    let count = |name: &str| ops.iter().filter(|op| op.operator == name).count();
    (count("Do"), count("S"))
}

#[test]
fn the_exported_pdf_draws_the_ornament_and_rule_of_each_page() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let Some(mut session) = paged_session(assets) else {
        return;
    };
    for position in [
        None,
        Some(Position::Above),
        Some(Position::Below),
        Some(Position::Behind),
    ] {
        for rule in [true, false] {
            for page in [Page::Title, OUTER, Page::End] {
                let change = PageOrnamentPatch {
                    asset: Some(position.map(|_| art.clone())),
                    position,
                    opacity: Some(0.5),
                    show_rule: Some(rule),
                    ..Default::default()
                };
                session.set_typography(1, page.patch(change)).unwrap();
            }
            let diagnostics = session.compile_and_inspect(1).unwrap();
            let pdf = session.compiled_pdf(1).unwrap();
            let mut kinds = Vec::new();
            for marker in &diagnostics.special_pages {
                kinds.push(marker.kind);
                assert_eq!(
                    drawn(pdf, marker.page),
                    (usize::from(position.is_some()), usize::from(rule)),
                    "{}: {position:?}, rule {rule}",
                    marker.title
                );
            }
            assert_eq!(
                kinds,
                [
                    SpecialPageKind::TitlePage,
                    SpecialPageKind::DividerPage,
                    SpecialPageKind::DividerPage,
                    SpecialPageKind::EndPage,
                ]
            );
        }
    }
}

fn ornament_warnings(warnings: &[StructuredWarning]) -> Vec<&WarningDetail> {
    warnings
        .iter()
        .filter_map(|w| w.detail.as_ref())
        .filter(|d| {
            matches!(
                d,
                WarningDetail::UnreadableLayoutAsset { .. }
                    | WarningDetail::HeadingOrnamentNotFaded { .. }
            )
        })
        .collect()
}

/// The places whose damaged ornament `bad` the warnings report, and nothing else.
fn unreadable(warnings: &[StructuredWarning], bad: &AssetId) -> Vec<ImageRole> {
    (ornament_warnings(warnings).into_iter())
        .map(|detail| match detail {
            WarningDetail::UnreadableLayoutAsset { role, asset_id, .. } if *asset_id == bad.0 => {
                *role
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

/// An ornament whose file is damaged or gone leaves the words and the rule as they print without
/// one. The damaged one is reported by the book and by the preview of each page that would print
/// it, and by nothing else.
#[test]
fn an_ornament_that_does_not_load_leaves_the_plain_page_and_is_reported_where_it_would_print() {
    let mut assets = AssetStore::default();
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let plate = assets.insert("plate", "image/png", common::make_png(300, 400));
    let work = paged_work(assets);
    for page in PAGES {
        for (asset, reported) in [(bad.clone(), true), (AssetId("gone".into()), false)] {
            for position in [Position::Above, Position::Below, Position::Behind] {
                let set = |b: &mut PhysicalBook, asset: Option<AssetId>| {
                    with_words(b);
                    let spec = page.spec(&mut b.layout);
                    spec.asset = asset;
                    spec.position = position;
                    spec.opacity = 0.5;
                    spec.show_rule = true;
                };
                let Some((plain, _)) = compile(&work, |b| set(b, None)) else {
                    return;
                };
                let edit = |b: &mut PhysicalBook| set(b, Some(asset.clone()));
                let (doc, diagnostics, _) = compile_with_diagnostics(&work, edit).unwrap();
                let (p, plain) = (printed(&doc), printed(&plain));
                let (d, plain) = (printout(&p, page), printout(&plain, page));
                assert_eq!(d.baselines(), plain.baselines(), "{page:?} {position:?}");
                assert_eq!((d.pictures.len(), d.rules.len()), (0, 1));
                let role = Vec::from_iter(reported.then(|| page.role()));
                let warnings = &diagnostics.structured_warnings;
                assert_eq!(unreadable(warnings, &bad), role, "{page:?}");
                for other in PAGES {
                    let preview = preview(&work, other, edit).unwrap();
                    let expected = if other.role() == page.role() {
                        role.clone()
                    } else {
                        Vec::new()
                    };
                    assert_eq!(
                        unreadable(&preview.structured_warnings, &bad),
                        expected,
                        "preview of {other:?}"
                    );
                }
            }
        }
        // Full-page artwork on the page, or no such page at all, leaves nowhere to print it.
        let covered = compile_with_diagnostics(&work, |b| {
            with_words(b);
            page.spec(&mut b.layout).asset = Some(bad.clone());
            for page in PAGES {
                page.set_artwork(&mut b.layout, plate.clone());
            }
        });
        let chapters_only = work_of(vec![chapter(1, "Opening", 2)], work.assets.clone());
        let absent = compile_with_diagnostics(&chapters_only, |b| {
            page.spec(&mut b.layout).asset = Some(bad.clone());
        });
        for (_, diagnostics, _) in [covered, absent].into_iter().flatten() {
            let warnings = &diagnostics.structured_warnings;
            assert_eq!(unreadable(warnings, &bad), [], "{page:?}");
            let slots = &diagnostics.image_warnings;
            assert!(!slots.iter().any(|d| d.role == page.role()), "{page:?}");
        }
    }
}

/// Full-page artwork that does not load falls back to the words, which then print the ornament in
/// the book and in the preview.
#[test]
fn a_page_whose_artwork_does_not_load_prints_its_words_and_ornament() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let work = paged_work(assets);
    for page in PAGES {
        let edit = |b: &mut PhysicalBook| {
            let spec = page.spec(&mut b.layout);
            spec.asset = Some(art.clone());
            spec.show_rule = true;
            page.set_artwork(&mut b.layout, bad.clone());
        };
        let Some((doc, _)) = compile_pages(&work, edit) else {
            return;
        };
        let p = printed(&doc);
        let d = printout(&p, page);
        assert_eq!((d.pictures.len(), d.rules.len()), (1, 1), "{page:?}");
        let printed_page = &doc.pages()[d.page];
        let preview = preview(&work, page, edit).unwrap();
        assert!(
            preview.svgs
                == [typst_svg::svg(
                    printed_page,
                    &typst_svg::SvgOptions::default()
                )],
            "{page:?}"
        );
    }
}

/// A part with an introduction prints its divider before it. The preview of that divider is the
/// printed page with its artwork, with artwork that does not load, and without any, also when the
/// introduction is left out of the book.
#[test]
fn the_divider_of_a_part_with_an_introduction_previews_as_the_page_the_book_prints() {
    let mut assets = AssetStore::default();
    let plate = assets.insert("plate.png", "image/png", common::make_png(300, 400));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let mut introduced = part(10, "Volume One", vec![chapter(1, "Opening", 1)]);
    introduced.blocks = chapter(2, "", 1).blocks;
    let tree = vec![
        introduced,
        part(20, "Volume Two", vec![chapter(3, "Closing", 1)]),
    ];
    let Some(mut session) = common::make_session(work_of(tree, assets), true) else {
        return;
    };
    let preview = |session: &mut QuireSession, volume: u32, node: u32| {
        session.preview_chapter_with_page_kind(
            volume,
            Some(NodeId(node)),
            1,
            0,
            false,
            PreviewFormat::Svg,
            Some(PreviewPageKind::DividerPage),
        )
    };
    for left_out in [false, true] {
        session
            .update_node(NodeId(10), None, None, Some(left_out))
            .unwrap();
        for artwork in [None, Some(&plate), Some(&bad)] {
            let case = format!("{artwork:?}, introduction left out: {left_out}");
            let patch = TypographyPatch {
                divider_page_assets: BTreeMap::from([(NodeId(10), artwork.cloned())]),
                ..Default::default()
            };
            session.set_typography(1, patch).unwrap();
            let compiled = session.compile_and_inspect(1).unwrap();
            let marker = (compiled.special_pages.iter())
                .find(|p| p.kind == SpecialPageKind::DividerPage && p.node_id == Some(NodeId(10)))
                .expect(&case);
            let doc = laid_out(&session);
            let page = &doc.pages()[marker.page - 1];
            let shown = preview(&mut session, 1, 10).expect(&case);
            assert!(
                shown.svgs == [typst_svg::svg(page, &typst_svg::SvgOptions::default())],
                "{case}"
            );
            let damaged = artwork == Some(&bad);
            let reported = unreadable(&shown.structured_warnings, &bad);
            let expected = Vec::from_iter(damaged.then_some(ImageRole::DividerPage));
            assert_eq!(reported, expected, "{case}");
        }
    }

    // Neither a chapter nor the container of another volume has a divider to preview.
    let split = |ids: &[u32]| PhysicalSplitSpec {
        title: "Book".into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: None,
        toc: None,
    };
    session
        .set_physical_splits(vec![split(&[1]), split(&[3])])
        .unwrap();
    for (volume, node, previews) in [(1, 10, true), (2, 20, true), (1, 20, false), (1, 1, false)] {
        let shown = preview(&mut session, volume, node);
        assert_eq!(shown.is_ok(), previews, "volume {volume}, node {node}");
    }
}

/// The rows of a book's pages tell assigned artwork that gives way to the words of its page from
/// artwork that prints, also for a page that is switched off.
#[test]
fn a_page_row_tells_whether_its_artwork_gives_way_to_its_words() {
    let mut assets = AssetStore::default();
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let plate = assets.insert("plate.png", "image/png", common::make_png(300, 400));
    let Some(mut session) = paged_session(assets) else {
        return;
    };
    let added = |asset: Option<&AssetId>| AddedPage {
        id: "insert".into(),
        kind: AddedPageKind::Dedication,
        position: AddedPagePosition::AfterTitle,
        starts_on: AddedPageStart::NextPage,
        name: "Insert".into(),
        heading: None,
        text: Some("Words of an insert.".into()),
        source: None,
        asset_id: asset.cloned(),
        framing: Default::default(),
        list_in_contents: false,
        enabled: true,
    };
    for (included, artwork) in [
        (true, None),
        (true, Some(&plate)),
        (true, Some(&bad)),
        (false, Some(&bad)),
    ] {
        let patch = TypographyPatch {
            include_title_page: Some(included),
            include_end_page: Some(included),
            title_page_asset: Some(artwork.cloned()),
            end_page_asset: Some(artwork.cloned()),
            divider_page_assets: BTreeMap::from([(NodeId(20), artwork.cloned())]),
            added_pages: Some(vec![added(artwork)]),
            ..Default::default()
        };
        let view = session.set_typography(1, patch).unwrap();
        let rows = |pick: fn(&BookPageEntry) -> bool| -> Vec<BookPageKey> {
            let picked = view.book_pages.iter().filter(|row| pick(row));
            picked.map(|row| row.key.clone()).collect()
        };
        let pages = vec![
            BookPageKey::TitlePage,
            BookPageKey::AddedPage {
                id: "insert".into(),
            },
            BookPageKey::DividerPage {
                node_id: NodeId(20),
            },
            BookPageKey::EndPage,
        ];
        let expected = |shown: bool| if shown { pages.clone() } else { vec![] };
        let case = format!("{artwork:?}, included {included}");
        assert_eq!(
            rows(|row| row.has_artwork),
            expected(artwork.is_some()),
            "{case}"
        );
        assert_eq!(
            rows(|row| row.artwork_fallback),
            expected(artwork == Some(&bad)),
            "{case}"
        );
    }
}

/// A picture that cannot be faded prints at full strength, and the warnings of the book, its Typst
/// source and the page previews name the ornament it is set as.
#[test]
fn an_ornament_that_cannot_be_faded_is_reported_for_its_own_slot() {
    // An SVG with no children has nothing to fade.
    let blank = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"/>"#;
    let mut assets = AssetStore::default();
    let blank = assets.insert("blank.svg", "image/svg+xml", blank.to_vec());
    let work = paged_work(assets);
    let pages = [Page::Title, OUTER, Page::End];
    for (heading, set, opacity) in [
        (true, &pages[..0], 0.5),
        (false, &pages[..1], 0.5),
        (false, &pages[1..2], 0.5),
        (false, &pages[2..], 0.5),
        (true, &pages[..], 0.5),
        (true, &pages[..], 1.0),
    ] {
        let edit = |b: &mut PhysicalBook| {
            with_words(b);
            let l = &mut b.layout;
            l.chapter_heading_ornament_asset = heading.then(|| blank.clone());
            l.chapter_heading_ornament_position = Position::Behind;
            l.chapter_heading_ornament_opacity = opacity;
            for page in pages {
                let spec = page.spec(l);
                spec.asset = set.contains(&page).then(|| blank.clone());
                spec.position = Position::Behind;
                spec.opacity = opacity;
            }
        };
        let Some((_, diagnostics, _)) = compile_with_diagnostics(&work, edit) else {
            return;
        };
        let roles = |warnings: &[StructuredWarning]| -> Vec<ImageRole> {
            (ornament_warnings(warnings).into_iter())
                .map(|detail| match detail {
                    WarningDetail::HeadingOrnamentNotFaded { role, asset_id } => {
                        assert_eq!(*asset_id, blank.0);
                        *role
                    }
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let faded = opacity < 1.0;
        let expected: Vec<ImageRole> = (heading.then_some(ImageRole::ChapterHeadingOrnament))
            .into_iter()
            .chain(set.iter().map(|page| page.role()))
            .filter(|_| faded)
            .collect();
        let mut project = Project::from_work(work.clone());
        project.volumes[0] = first_book(&project, edit);
        let mut session = QuireSession::new();
        session.add_font_bytes(common::load_test_font_bytes().unwrap());
        session
            .load_project_archive(&export_project_archive(&project).unwrap())
            .unwrap();
        let (_, exported) = typst_bundle(&mut session, 1);
        for warnings in [&diagnostics.structured_warnings, &exported] {
            let mut got = roles(warnings);
            got.sort();
            assert_eq!(got, expected);
        }
        for page in pages {
            let preview = preview(&work, page, edit).unwrap();
            let expected = Vec::from_iter((faded && set.contains(&page)).then(|| page.role()));
            assert_eq!(roles(&preview.structured_warnings), expected, "{page:?}");
        }
    }
}

/// A volume that holds only the introduction of a part prints no chapter heading. An ornament of
/// headings is then reported neither by the compiled book nor by its Typst source.
#[test]
fn a_volume_without_a_chapter_heading_reports_no_heading_ornament() {
    let blank = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"/>"#;
    let mut assets = AssetStore::default();
    let blank = assets.insert("blank.svg", "image/svg+xml", blank.to_vec());
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let mut introduced = part(10, "Part One", vec![chapter(1, "Opening", 1)]);
    introduced.blocks = chapter(2, "", 1).blocks;
    let Some(mut session) = common::make_session(work_of(vec![introduced], assets), true) else {
        return;
    };
    let split = |id: u32| PhysicalSplitSpec {
        title: format!("Book {id}"),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(id)],
        include_toc: None,
        toc: None,
    };
    session
        .set_physical_splits(vec![split(10), split(1)])
        .unwrap();
    for asset in [&blank, &bad] {
        for (volume, reported) in [(1, 0), (2, 1)] {
            let patch = TypographyPatch {
                chapter_heading_ornament_asset: Some(Some(asset.clone())),
                chapter_heading_ornament_position: Some(Position::Behind),
                chapter_heading_ornament_opacity: Some(0.5),
                ..Default::default()
            };
            session.set_typography(volume, patch).unwrap();
            let compiled = session.compile_and_inspect(volume).unwrap();
            let (source, exported) = typst_bundle(&mut session, volume);
            let headings = source.matches("] <quire-chapter-heading>").count();
            assert_eq!(headings, reported, "volume {volume}");
            for warnings in [&compiled.structured_warnings, &exported] {
                let warnings = ornament_warnings(warnings);
                assert_eq!(warnings.len(), reported, "volume {volume}: {warnings:?}");
            }
        }
    }
}

/// A title or end page the book leaves out prints no ornament, so its picture is neither measured
/// nor reported, also in a batch that replaces it.
#[test]
fn the_ornament_of_a_page_the_book_leaves_out_is_not_measured_or_reported() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let Some(mut session) = paged_session(assets) else {
        return;
    };
    for page in [Page::Title, Page::End] {
        for (asset, readable) in [(&stamp, true), (&bad, false)] {
            for included in [true, false] {
                let settings = session
                    .set_typography(
                        1,
                        TypographyPatch {
                            include_title_page: Some(included),
                            include_end_page: Some(included),
                            ..page.patch(PageOrnamentPatch {
                                asset: Some(Some(asset.clone())),
                                height_mm: Some(20.32),
                                ..Default::default()
                            })
                        },
                    )
                    .unwrap();
                let compiled = session.compile_and_inspect(1).unwrap();
                let case = format!("{page:?}, {}, included {included}", asset.0);
                for rows in [&settings.artwork_diagnostics, &compiled.image_warnings] {
                    let mut own = rows.iter().filter(|d| d.role == page.role());
                    let row = own.next();
                    assert_eq!(row.is_some(), included, "{case}");
                    assert!(own.next().is_none(), "{case}");
                    let dpi = row.and_then(|d| d.effective_dpi);
                    assert_eq!(dpi, (included && readable).then_some(40.0), "{case}");
                }
                let reported = !unreadable(&compiled.structured_warnings, &bad).is_empty();
                assert_eq!(reported, included && !readable, "{case}");
                let at = (compiled.image_warnings.iter())
                    .find(|d| d.role == page.role())
                    .and_then(|d| d.page);
                let kind = match page {
                    Page::Title => SpecialPageKind::TitlePage,
                    _ => SpecialPageKind::EndPage,
                };
                let marker = compiled.special_pages.iter().find(|p| p.kind == kind);
                let printed_at = marker.map(|marker| marker.page).filter(|_| readable);
                assert_eq!(at, printed_at, "{case}");
                if readable {
                    let expected = if included {
                        (Some(40.0), Some(80.0))
                    } else {
                        (None, None)
                    };
                    assert_eq!(batch_resolution(&mut session, &stamp), expected, "{case}");
                }
            }
        }
        let cleared = PageOrnamentPatch {
            asset: Some(None),
            ..Default::default()
        };
        session.set_typography(1, page.patch(cleared)).unwrap();
    }
}

/// The resolution of `id` before and after a batch that gives it twice the pixels.
fn batch_resolution(session: &mut QuireSession, id: &AssetId) -> (Option<f64>, Option<f64>) {
    let review = session
        .stage_book_asset_batch(
            AssetBatchPayload::Files(vec![StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: common::make_png(64, 64),
                mime: None,
                declared_size_bytes: None,
            }]),
            None,
        )
        .unwrap();
    (review.rows[0].dpi_before, review.rows[0].dpi_after)
}

/// Prints `stamp` 20.32 mm tall: 40 DPI from 32 pixels.
fn print_stamp(stamp: &AssetId) -> PageOrnamentPatch {
    PageOrnamentPatch {
        asset: Some(Some(stamp.clone())),
        height_mm: Some(20.32),
        ..Default::default()
    }
}

/// The settings always report the ornament's print resolution. The compiled book reports it on
/// the first divider that prints it, and a replacement is measured only while one does. Artwork
/// that does not load covers no divider.
#[test]
fn divider_ornament_resolution_follows_the_dividers_that_print_it() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let Some(mut session) = common::make_session(paged_work(assets), true) else {
        return;
    };
    let ornament = |rows: &[ImageDiagnostic]| -> Option<ImageDiagnostic> {
        rows.iter()
            .find(|d| d.role == ImageRole::DividerOrnament)
            .cloned()
    };
    // The artwork of the outer and the inner divider.
    for artwork in [
        [None, None],
        [Some(&plate), None],
        [Some(&plate), Some(&plate)],
        [Some(&bad), Some(&plate)],
        [Some(&plate), Some(&bad)],
    ] {
        let dividers = [10, 20].into_iter().zip(artwork);
        let first = dividers
            .clone()
            .find_map(|(id, art)| (art != Some(&plate)).then_some(id));
        let settings = session
            .set_typography(
                1,
                TypographyPatch {
                    divider_page_assets: dividers
                        .map(|(id, art)| (NodeId(id), art.cloned()))
                        .collect(),
                    ..OUTER.patch(print_stamp(&stamp))
                },
            )
            .unwrap();
        let set = ornament(&settings.artwork_diagnostics).expect("the settings report it");
        assert_eq!(set.effective_dpi, Some(40.0));
        assert_eq!(set.severity, DpiSeverity::Critical);
        assert!(set.note.unwrap().contains("lower the ornament height"));

        let compiled = session.compile_and_inspect(1).unwrap();
        let printed = ornament(&compiled.image_warnings);
        let first_page = first.map(|id| {
            compiled
                .special_pages
                .iter()
                .find(|p| p.kind == SpecialPageKind::DividerPage && p.node_id == Some(NodeId(id)))
                .unwrap()
                .page
        });
        assert_eq!(printed.as_ref().and_then(|d| d.page), first_page);
        assert_eq!(
            printed.map(|d| d.effective_dpi),
            first.map(|_| Some(40.0)),
            "{artwork:?}"
        );
        assert_eq!(
            batch_resolution(&mut session, &stamp),
            match first {
                Some(_) => (Some(40.0), Some(80.0)),
                None => (None, None),
            },
            "{artwork:?}"
        );
    }
}

/// A batch can repair the artwork of the one divider that showed its title and replace the ornament
/// printed there. Before and After follow the files each of them has.
#[test]
fn a_repaired_divider_plate_ends_the_use_of_its_ornament_after_the_batch() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let new_plate = common::make_png(1200, 1601);
    let (old_stamp, new_stamp) = (common::make_png(32, 32), common::make_png(64, 64));
    // The inner divider, the files of the batch, and the resolution of the ornament.
    for (inner, files, before, after) in [
        (
            Some(&plate),
            vec![(&bad, &new_plate), (&stamp, &new_stamp)],
            Some(40.0),
            None,
        ),
        (
            Some(&plate),
            vec![(&bad, &new_plate), (&stamp, &old_stamp)],
            Some(40.0),
            None,
        ),
        (
            Some(&plate),
            vec![(&stamp, &new_stamp)],
            Some(40.0),
            Some(80.0),
        ),
        // The inner divider still shows its title.
        (
            None,
            vec![(&bad, &new_plate), (&stamp, &new_stamp)],
            Some(40.0),
            Some(80.0),
        ),
    ] {
        let Some(mut session) = common::make_session(paged_work(assets.clone()), true) else {
            return;
        };
        let settings = TypographyPatch {
            divider_page_assets: BTreeMap::from([
                (NodeId(10), Some(bad.clone())),
                (NodeId(20), inner.cloned()),
            ]),
            ..OUTER.patch(print_stamp(&stamp))
        };
        session.set_typography(1, settings).unwrap();
        let files: Vec<_> = (files.into_iter())
            .map(|(id, bytes)| StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: bytes.clone(),
                mime: None,
                declared_size_bytes: None,
            })
            .collect();
        let review = session
            .stage_book_asset_batch(AssetBatchPayload::Files(files), None)
            .unwrap();
        // Everything selected, the preview of the selection measures what staging measured.
        let all = session.preview_book_asset_batch(&review.batch_id, None, None);
        let staged: Vec<_> = (review.rows.iter())
            .filter(|row| row.status == AssetBatchRowStatus::Matched)
            .map(|row| {
                let before = (row.dpi_before, row.severity_before);
                let after = (row.dpi_after, row.severity_after);
                (row.matched_asset_id.clone().unwrap(), before, after)
            })
            .collect();
        assert_eq!(resolutions(all.unwrap()), staged);
        let row = |id: &AssetId| {
            (review.rows.iter()).find(|row| row.matched_asset_id.as_ref() == Some(id))
        };
        let ornament = row(&stamp).unwrap();
        assert_eq!((ornament.dpi_before, ornament.dpi_after), (before, after));
        assert_eq!(ornament.severity_after.is_some(), after.is_some());
        if let Some(repaired) = row(&bad) {
            let severity = (repaired.severity_before, repaired.severity_after);
            assert_eq!(
                severity,
                (Some(DpiSeverity::Critical), Some(DpiSeverity::Ok))
            );
            assert!(repaired.dpi_before.is_none() && repaired.dpi_after.is_some());
        }

        // The compiled book agrees with both sides.
        let printed = |session: &mut QuireSession| {
            let compiled = session.compile_and_inspect(1).unwrap();
            let mut rows = compiled.image_warnings.into_iter();
            rows.find(|d| d.role == ImageRole::DividerOrnament)
                .and_then(|d| d.effective_dpi)
        };
        assert_eq!(printed(&mut session), before);
        session
            .apply_book_asset_batch(&review.batch_id, None, None)
            .unwrap();
        assert_eq!(printed(&mut session), after);
    }
}

type Resolution = (Option<f64>, Option<DpiSeverity>);

/// Every illustration of a previewed selection, with the values before and after.
fn resolutions(preview: AssetBatchSelectionReport) -> Vec<(AssetId, Resolution, Resolution)> {
    (preview.dpi.into_iter())
        .map(|row| {
            let before = (row.dpi_before, row.severity_before);
            (row.asset_id, before, (row.dpi_after, row.severity_after))
        })
        .collect()
}

/// Whether a repaired plate covers its divider depends on whether it is selected, and so does the
/// resolution of the ornament there. The review shows what applying its selection prints.
#[test]
fn the_after_of_an_ornament_follows_the_plates_selected_with_it() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let Some(mut session) = common::make_session(paged_work(assets), true) else {
        return;
    };
    let settings = TypographyPatch {
        divider_page_assets: BTreeMap::from([
            (NodeId(10), Some(bad.clone())),
            (NodeId(20), Some(plate)),
        ]),
        ..OUTER.patch(print_stamp(&stamp))
    };
    session.set_typography(1, settings).unwrap();
    let printed = |session: &mut QuireSession| {
        let compiled = session.compile_and_inspect(1).unwrap();
        (compiled.image_warnings.into_iter())
            .find(|d| d.role == ImageRole::DividerOrnament)
            .map(|d| (d.effective_dpi, Some(d.severity)))
    };
    let low = (Some(40.0), Some(DpiSeverity::Critical));
    let sharper = (Some(80.0), Some(DpiSeverity::Critical));
    let not_printed = (None, None);
    let broken = (None, Some(DpiSeverity::Critical));
    // The files put in place, what the review says of the ornament, and what the book then prints.
    for (selected, after, prints) in [
        (vec![&bad, &stamp], not_printed, None),
        (vec![&stamp], sharper, Some(sharper)),
        // Left out, the new ornament still shows what ticking it would print.
        (vec![&bad], not_printed, None),
        (vec![], sharper, Some(low)),
    ] {
        let files = [(&bad, (1200, 1601)), (&stamp, (64, 64))].map(|(id, (width, height))| {
            StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: common::make_png(width, height),
                mime: None,
                declared_size_bytes: None,
            }
        });
        let batch = session
            .stage_book_asset_batch(AssetBatchPayload::Files(files.into()), None)
            .unwrap();
        let ids: Vec<AssetId> = selected.into_iter().cloned().collect();
        let preview = session
            .preview_book_asset_batch(&batch.batch_id, Some(&ids), None)
            .unwrap();
        assert_eq!(preview.projected_delta_bytes == 0, ids.is_empty());
        let mut rows = resolutions(preview);
        rows.sort_by_key(|(id, ..)| id != &stamp);
        let [ornament, repaired] = &rows[..] else {
            panic!("both illustrations are measured: {rows:?}");
        };
        assert_eq!(*ornament, (stamp.clone(), low, after), "{ids:?}");
        assert_eq!((&repaired.0, repaired.1), (&bad, broken));
        assert_eq!(repaired.2.1, Some(DpiSeverity::Ok), "{ids:?}");

        assert_eq!(printed(&mut session), Some(low));
        let applied = session.apply_book_asset_batch(&batch.batch_id, Some(&ids), None);
        if ids.is_empty() {
            assert!(matches!(applied, Err(SessionError::InvalidInput(_))));
        }
        assert_eq!(printed(&mut session), prints, "{ids:?}");
        if applied.is_ok() {
            session.undo().unwrap();
        }
    }
}

/// Repairing the full-page artwork of a title or end page ends the use of the ornament its words
/// printed with, in the same batch that replaces the ornament.
#[test]
fn a_repaired_title_or_end_plate_ends_the_use_of_its_ornament() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    for page in [Page::Title, Page::End] {
        let Some(mut session) = paged_session(assets.clone()) else {
            return;
        };
        let mut patch = page.patch(print_stamp(&stamp));
        match page {
            Page::Title => patch.title_page_asset = Some(Some(bad.clone())),
            _ => patch.end_page_asset = Some(Some(bad.clone())),
        }
        session.set_typography(1, patch).unwrap();
        assert_eq!(
            batch_resolution(&mut session, &stamp),
            (Some(40.0), Some(80.0)),
            "{page:?}"
        );
        let files = [(&bad, (1200, 1600)), (&stamp, (64, 64))].map(|(id, (width, height))| {
            StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: common::make_png(width, height),
                mime: None,
                declared_size_bytes: None,
            }
        });
        let review = session
            .stage_book_asset_batch(AssetBatchPayload::Files(files.into()), None)
            .unwrap();
        let row = (review.rows.iter())
            .find(|row| row.matched_asset_id.as_ref() == Some(&stamp))
            .unwrap();
        assert_eq!(
            (row.dpi_before, row.dpi_after),
            (Some(40.0), None),
            "{page:?}"
        );
        session
            .apply_book_asset_batch(&review.batch_id, None, None)
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        let mut slots = compiled.image_warnings.iter();
        assert!(!slots.any(|d| d.role == page.role()), "{page:?}");
    }
}

/// A page setting takes the values inside its bounds and refuses the rest without changing the
/// book. An ornament has to be in the project, a blank ID or `null` clears it, and an omitted key
/// keeps it.
#[test]
fn page_settings_refuse_what_they_cannot_print_and_keep_what_a_patch_omits() {
    let Some(mut session) = paged_session(AssetStore::default()) else {
        return;
    };
    session
        .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
        .unwrap();
    for page in [Page::Title, OUTER, Page::End] {
        let patch = |change: &str| {
            let json = format!("{{\"{}\": {change}}}", page.field());
            serde_json::from_str::<TypographyPatch>(&json).unwrap()
        };
        let before = session.get_volume_settings(1).unwrap().layout;
        let set = session
            .set_typography(
                1,
                patch(
                    r#"{"asset": "  fleuron ", "position": "behind", "height_mm": 60,
                        "opacity": 0.1, "gap_mm": 20, "show_rule": false}"#,
                ),
            )
            .unwrap()
            .layout;
        let mut want = before;
        *page.spec(&mut want) = PageOrnamentSpec {
            asset: Some(AssetId("fleuron".into())),
            position: Position::Behind,
            height_mm: 60.0,
            opacity: 0.1,
            gap_mm: 20.0,
            show_rule: false,
        };
        assert_eq!(set, want, "{page:?} changes and no other page does");
        for (refused, field) in [
            (r#"{"height_mm": 2.9}"#, "height_mm"),
            (r#"{"height_mm": 60.1}"#, "height_mm"),
            (r#"{"opacity": 0.09}"#, "opacity"),
            (r#"{"opacity": 1.01}"#, "opacity"),
            (r#"{"gap_mm": -0.1}"#, "gap_mm"),
            (r#"{"gap_mm": 20.1}"#, "gap_mm"),
            (r#"{"asset": "not-in-the-project"}"#, "asset"),
        ] {
            let error = session.set_typography(1, patch(refused)).unwrap_err();
            assert_eq!(error.code(), ErrorCode::InvalidInput, "{refused}: {error}");
            let named = format!("{}.{field}", page.field());
            assert!(error.to_string().contains(&named), "{named}: {error}");
            assert_eq!(
                session.get_volume_settings(1).unwrap().layout,
                set,
                "{refused}"
            );
        }
        for cleared in [r#"{"asset": null}"#, r#"{"asset": "  "}"#] {
            let mut layout = session.set_typography(1, patch(cleared)).unwrap().layout;
            let spec = page.spec(&mut layout);
            assert_eq!((&spec.asset, spec.position), (&None, Position::Behind));
            session.undo().unwrap();
        }
        let mut kept = session
            .set_typography(1, patch(r#"{"show_rule": true}"#))
            .unwrap()
            .layout;
        assert_eq!(page.spec(&mut kept).asset, Some(AssetId("fleuron".into())));
    }
}

/// A patch built in Rust and sent as JSON keeps the ornament when it does not name one, clears it
/// when it says so, and sets the one it names. Its other fields apply in every case.
#[test]
fn an_ornament_patch_sent_as_json_keeps_clears_or_sets_the_ornament_as_it_was_built() {
    let Some(mut session) = paged_session(AssetStore::default()) else {
        return;
    };
    let [old, new] = ["old", "new"].map(|id| {
        let svg = TALL_SVG.as_bytes().to_vec();
        session.add_custom_asset(id, "image/svg+xml", svg).unwrap();
        AssetId(id.into())
    });
    for page in [Page::Title, OUTER, Page::End] {
        for (asset, expected) in [
            (None, Some(&old)),
            (Some(None), None),
            (Some(Some(new.clone())), Some(&new)),
        ] {
            let before = PageOrnamentPatch {
                asset: Some(Some(old.clone())),
                height_mm: Some(12.0),
                ..Default::default()
            };
            session.set_typography(1, page.patch(before)).unwrap();
            let patch = page.patch(PageOrnamentPatch {
                asset: asset.clone(),
                height_mm: Some(31.0),
                ..Default::default()
            });
            let sent = serde_json::to_string(&patch).unwrap();
            let received = serde_json::from_str(&sent).unwrap();
            let mut layout = session.set_typography(1, received).unwrap().layout;
            let spec = page.spec(&mut layout);
            assert_eq!(spec.asset.as_ref(), expected, "{page:?}, {asset:?}: {sent}");
            assert_eq!(spec.height_mm, 31.0, "{page:?}, {asset:?}");
        }
    }
}

/// A layout stored before pages had these settings reads as their defaults.
#[test]
fn a_layout_stored_without_page_ornaments_reads_as_their_defaults() {
    let mut stored = serde_json::to_value(LayoutSpec::default()).unwrap();
    for page in [Page::Title, OUTER, Page::End] {
        let removed = stored.as_object_mut().unwrap().remove(page.field());
        assert!(removed.is_some(), "{page:?} is stored by name");
    }
    let layout: LayoutSpec = serde_json::from_value(stored).unwrap();
    assert_eq!(layout, LayoutSpec::default());
}

/// A bug report tells which titles print an ornament, each from its own setting.
#[test]
fn a_bug_report_tells_which_titles_print_an_ornament() {
    let Some(mut session) = paged_session(AssetStore::default()) else {
        return;
    };
    session
        .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
        .unwrap();
    for set in 0..5 {
        let slot = |on: bool| Some(on.then(|| AssetId("fleuron".into())));
        let ornament = |on: bool| {
            Some(PageOrnamentPatch {
                asset: slot(on),
                ..Default::default()
            })
        };
        let patch = TypographyPatch {
            chapter_heading_ornament_asset: slot(set == 1),
            title_page_ornament: ornament(set == 2),
            divider_ornament: ornament(set == 3),
            end_page_ornament: ornament(set == 4),
            ..Default::default()
        };
        session.set_typography(1, patch).unwrap();
        let summary = session.export_trace_report().project_summary.unwrap();
        let layout = &summary.volumes[0].layout;
        assert_eq!(
            [
                layout.has_chapter_heading_ornament_asset,
                layout.has_title_page_ornament_asset,
                layout.has_divider_ornament_asset,
                layout.has_end_page_ornament_asset,
            ],
            [set == 1, set == 2, set == 3, set == 4]
        );
    }
}

/// The Typst source of a volume and what its export reports.
fn typst_bundle(session: &mut QuireSession, volume_id: u32) -> (String, Vec<StructuredWarning>) {
    let args = ExportManuscriptArgs {
        volume_id: Some(volume_id),
        ..ExportManuscriptArgs::new(ExportManuscriptFormat::TypstBundle)
    };
    let out = session.export_manuscript(&args).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&out.bytes)).unwrap();
    let mut source = String::new();
    zip.by_name("main.typ")
        .unwrap()
        .read_to_string(&mut source)
        .unwrap();
    (source, out.structured_warnings)
}

/// A volume reports the artwork and the ornament of the dividers it prints itself, in the compiled
/// book and in its Typst source alike. Plates that load cover the ornament, and a volume that
/// continues a container prints no divider for it.
#[test]
fn damaged_divider_pictures_are_reported_only_by_a_volume_that_would_print_them() {
    let mut assets = AssetStore::default();
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let torn = assets.insert("torn.png", "image/png", b"not a plate".to_vec());
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let chapters = (1..=2).map(|id| chapter(id, "Opening", 2)).collect();
    let tree = vec![part(10, "Volume One", vec![part(20, "Part One", chapters)])];
    let Some(mut session) = common::make_session(work_of(tree, assets), true) else {
        return;
    };
    let split = |id: u32| PhysicalSplitSpec {
        title: format!("Book {id}"),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(id)],
        include_toc: None,
        toc: None,
    };
    session
        .set_physical_splits(vec![split(1), split(2)])
        .unwrap();
    let ornament = (ImageRole::DividerOrnament, &bad);
    let torn_plate = (ImageRole::DividerPage, &torn);
    // The plates of the outer and the inner divider, and what the first volume reports.
    for (plates, reported) in [
        ([None, None], vec![ornament]),
        ([Some(&plate), None], vec![ornament]),
        ([Some(&plate), Some(&plate)], vec![]),
        ([Some(&plate), Some(&torn)], vec![ornament, torn_plate]),
    ] {
        for (volume, expected) in [(1, reported), (2, vec![])] {
            let patch = TypographyPatch {
                divider_page_assets: [10, 20]
                    .into_iter()
                    .zip(plates)
                    .map(|(id, asset)| (NodeId(id), asset.cloned()))
                    .collect(),
                ..OUTER.patch(PageOrnamentPatch {
                    asset: Some(Some(bad.clone())),
                    ..Default::default()
                })
            };
            session.set_typography(volume, patch).unwrap();
            let compiled = session.compile_and_inspect(volume).unwrap();
            let (_, exported) = typst_bundle(&mut session, volume);
            for warnings in [&compiled.structured_warnings, &exported] {
                let got: Vec<_> = (ornament_warnings(warnings).into_iter())
                    .map(|detail| match detail {
                        WarningDetail::UnreadableLayoutAsset { role, asset_id, .. } => {
                            (*role, asset_id.as_str())
                        }
                        other => panic!("{other:?}"),
                    })
                    .collect();
                let expected: Vec<_> = (expected.iter())
                    .map(|(role, id)| (*role, id.0.as_str()))
                    .collect();
                assert_eq!(got, expected, "volume {volume}, plates {plates:?}");
            }
            let measured: Vec<_> = (compiled.image_warnings.iter())
                .map(|row| (row.role, &row.asset_id))
                .filter(|(_, id)| **id != plate)
                .collect();
            assert_eq!(measured.len(), expected.len(), "{measured:?}");
            assert!(expected.iter().all(|row| measured.contains(row)));
        }
    }
}

/// A saved book carries the file and settings of each page's ornament, and the Typst source of the
/// same book prints it. A damaged file is reported there as it is in the compiled book.
#[test]
fn a_saved_book_and_its_typst_source_carry_the_ornament_of_each_page() {
    for (page, marker) in [
        (Page::Title, "title-page-ornament"),
        (OUTER, "divider-ornament"),
        (Page::End, "end-page-ornament"),
    ] {
        let Some(mut session) = paged_session(AssetStore::default()) else {
            return;
        };
        session
            .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
            .unwrap();
        let change = PageOrnamentPatch {
            asset: Some(Some(AssetId("fleuron".into()))),
            position: Some(Position::Above),
            height_mm: Some(21.0),
            gap_mm: Some(6.0),
            show_rule: Some(false),
            ..Default::default()
        };
        let saved = session
            .set_typography(1, page.patch(change))
            .unwrap()
            .layout;
        let archive = session.export_project_archive().unwrap();
        let mut reopened = QuireSession::new();
        reopened.add_font_bytes(common::load_test_font_bytes().unwrap());
        reopened.load_project_archive(&archive).unwrap();
        assert_eq!(reopened.get_volume_settings(1).unwrap().layout, saved);
        let shown = |session: &mut QuireSession| {
            let (kind, node) = match page {
                Page::Title => (PreviewPageKind::TitlePage, None),
                Page::Divider(id) => (PreviewPageKind::DividerPage, Some(NodeId(id))),
                Page::End => (PreviewPageKind::EndPage, None),
            };
            session
                .preview_chapter_with_page_kind(
                    1,
                    node,
                    1,
                    0,
                    false,
                    PreviewFormat::Svg,
                    Some(kind),
                )
                .unwrap()
                .svgs
        };
        assert!(shown(&mut reopened) == shown(&mut session));

        let (source, warnings) = typst_bundle(&mut reopened, 1);
        assert_eq!(source.matches(marker).count(), 1);
        assert!(ornament_warnings(&warnings).is_empty(), "{warnings:?}");

        // Damaged, it is reported while the page shows its words, and not under full-page artwork.
        for covered in [false, true] {
            let mut project = reopened.project().unwrap().clone();
            project
                .custom_assets
                .insert("fleuron", "image/svg+xml", b"<svg".to_vec());
            if covered {
                let plate = TALL_SVG.as_bytes().to_vec();
                (project.custom_assets).insert("plate", "image/svg+xml", plate);
                page.set_artwork(&mut project.volumes[0].layout, AssetId("plate".into()));
            }
            let mut damaged = QuireSession::new();
            damaged.add_font_bytes(common::load_test_font_bytes().unwrap());
            damaged
                .load_project_archive(&export_project_archive(&project).unwrap())
                .unwrap();
            let (source, warnings) = typst_bundle(&mut damaged, 1);
            assert_eq!(source.matches(marker).count(), 0);
            // The other divider still shows its title.
            let shows_words = !covered || page == OUTER;
            let expected = Vec::from_iter(shows_words.then(|| page.role()));
            assert_eq!(unreadable(&warnings, &AssetId("fleuron".into())), expected);
        }
    }
}

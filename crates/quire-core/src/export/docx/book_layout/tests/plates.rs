//! Pictures that print sets on pages of their own, and the captions of those in the text.

use super::*;
use crate::model::bounds::{BOUNDS, TEXT_BLOCK_MIN_MM};
use crate::model::{
    AssetId, ImagePlacement, ImageRotation, ImageSpec, PageArtworkFit, SourceWritingMode, TextAlign,
};

const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WPG: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";

fn plate() -> ImageSpec {
    ImageSpec {
        placement: ImagePlacement::FullPagePlate,
        ..ImageSpec::default()
    }
}

fn picture(id: &str) -> Block {
    Block::Image {
        asset_id: AssetId(id.into()),
        alt: String::new(),
        caption: None,
    }
}

fn prose(s: &str) -> Block {
    Block::paragraph(text(s))
}

/// Chapters 1, 2, … with these blocks, which can show `wide.png`, twice as wide as high.
fn book(chapters: Vec<Vec<Block>>, spec: ImageSpec) -> Project {
    book_with_a_picture_of((40, 20), chapters, spec)
}

/// The same with a `wide.png` of this many pixels across and down.
fn book_with_a_picture_of(
    (across, down): (u32, u32),
    chapters: Vec<Vec<Block>>,
    spec: ImageSpec,
) -> Project {
    let mut work = Work {
        tree: (1..)
            .zip(chapters)
            .map(|(id, blocks)| node(id, NodeKind::Chapter, blocks, Vec::new()))
            .collect(),
        ..Default::default()
    };
    let png = make_rgb_image(across, down, ImageFormat::Png);
    let wide = work.assets.insert("wide.png", "image/png", png);
    let mut project = Project::from_work(work);
    project.image_overrides.insert(wide, spec);
    let layout = &mut project.volumes[0].layout;
    layout.running_headers = true;
    layout.divider_ornament.show_rule = false;
    project
}

/// The words of each section, `#` for a picture, with how it starts and whether its first page is
/// one that opens a chapter.
fn outline(parts: &Parts) -> Vec<(Vec<String>, String, bool)> {
    let document = part(parts, "word/document.xml");
    sections(&document)
        .iter()
        .map(|(content, props)| {
            let shown = content
                .iter()
                .map(|p| match w_all(*p, "drawing").next() {
                    Some(_) => "#".to_string(),
                    None => words(*p),
                })
                .collect();
            let start = w_val(*props, "type").expect("type").to_string();
            (shown, start, w_child(*props, "titlePg").is_some())
        })
        .collect()
}

fn section(shown: &[&str], start: &str, opens: bool) -> (Vec<String>, String, bool) {
    let shown = shown.iter().map(|s| s.to_string()).collect();
    (shown, start.to_string(), opens)
}

/// `w:pgMar` of the only section with a picture.
fn plate_page<'a>(document: &'a roxmltree::Document<'_>) -> Node<'a, 'a> {
    let with_picture =
        |content: &[Node<'_, '_>]| (content.iter()).any(|p| w_all(*p, "drawing").next().is_some());
    let (_, props) = sections(document)
        .into_iter()
        .find(|(content, _)| with_picture(content))
        .expect("plate");
    let id = props.id();
    document.get_node(id).expect("section")
}

#[test]
fn a_plate_has_a_page_of_its_own_and_the_text_goes_on_after_it() {
    let chapter = vec![
        prose("Before."),
        picture("wide.png"),
        prose("Figure 1."),
        prose("After it."),
    ];
    let project = with_layout(&book(vec![chapter], plate()), |l| {
        l.chapter_start = ChapterStart::Recto
    });
    let parts = export(&project);
    assert_well_formed(&parts);
    let shown = outline(&parts);
    let at = shown.len() - 3;
    assert_eq!(
        shown[at..],
        [
            section(&["Title: 1", "Before."], "oddPage", true),
            section(&["#", "Figure 1."], "nextPage", false),
            section(&["After it."], "nextPage", false),
        ]
    );

    // The page of the plate has neither head nor number, and the next one has those of the chapter.
    let document = part(&parts, "word/document.xml");
    let found = sections(&document);
    let [.., (_, opening), (_, plate), (_, rest)] = &found[..] else {
        panic!("three sections");
    };
    for kind in ["headerReference", "footerReference"] {
        for page in ["default", "even"] {
            let (_, words, fields) = margin_line(&parts, &margin_part(&parts, *plate, kind, page));
            assert!(words.is_empty() && fields.is_empty());
            assert_eq!(
                margin_part(&parts, *rest, kind, page),
                margin_part(&parts, *opening, kind, page)
            );
        }
    }
}

#[test]
fn plates_in_a_row_and_at_the_edges_of_a_chapter_leave_no_blank_section() {
    let two = |s: &str| vec![picture("wide.png"), picture("wide.png"), prose(s)];
    let introduction = node(1, NodeKind::Part, two("Introduction."), {
        let last = vec![prose("Chapter."), picture("wide.png")];
        vec![node(2, NodeKind::Chapter, last, Vec::new())]
    });
    let mut project = book(Vec::new(), plate());
    project.work_mut().expect("literary").tree = vec![introduction];
    project.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];
    let parts = export(&with_layout(&project, |l| {
        l.chapter_start = ChapterStart::Recto
    }));
    assert_well_formed(&parts);
    let shown = outline(&parts);
    let at = shown
        .iter()
        .position(|(words, ..)| words[..] == ["Title: 1"])
        .expect("divider");
    assert_eq!(
        shown[at..],
        [
            section(&["Title: 1"], "oddPage", false),
            // The first plate takes the page that the introduction starts on.
            section(&["#"], "oddPage", false),
            section(&["#"], "nextPage", false),
            section(&["Introduction."], "nextPage", false),
            section(&["Title: 2", "Chapter."], "oddPage", true),
            section(&["#"], "nextPage", false),
        ]
    );
}

#[test]
fn a_chapter_that_flows_on_starts_a_new_page_after_a_plate() {
    let chapters = || {
        vec![
            vec![prose("One."), picture("wide.png")],
            vec![picture("wide.png"), prose("Two.")],
            vec![prose("Three.")],
        ]
    };
    let same_page = |project: &Project| {
        export(&with_layout(project, |l| {
            l.chapter_start = ChapterStart::SamePage;
            l.chapter_top_space_mm = 40.0;
            l.chapter_break_space_mm = 15.0;
            l.include_title_page = false;
            l.include_end_page = false;
        }))
    };
    let mut project = book(chapters(), plate());
    project.volumes[0].toc.enabled = false;
    let parts = same_page(&project);
    assert_well_formed(&parts);
    assert_eq!(
        outline(&parts),
        [
            section(&["Title: 1", "One."], "oddPage", true),
            section(&["#"], "nextPage", false),
            section(&["Title: 2"], "nextPage", true),
            section(&["#"], "nextPage", false),
            section(&["Two.", "Title: 3", "Three."], "nextPage", false),
        ]
    );
    let document = part(&parts, "word/document.xml");
    let space_above = |title: &str| {
        let p = w_all(document.root_element(), "p")
            .find(|p| words(*p) == title)
            .expect("title");
        let spacing = w_child(w_child(p, "pPr").expect("pPr"), "spacing");
        spacing.and_then(|n| n.attribute((W, "before")).map(str::to_string))
    };
    // The style sets the space of a chapter at the top of a page.
    assert_eq!(space_above("Title: 2"), None);
    assert_eq!(space_above("Title: 3").as_deref(), Some("850"), "15 mm");
}

#[test]
fn a_plate_in_a_quote_leaves_the_words_around_it_quoted() {
    let quote = Block::BlockQuote(vec![
        prose("Said before."),
        picture("wide.png"),
        prose("Figure 1."),
        prose("Said after."),
    ]);
    let project = book(vec![vec![prose("Text."), quote, prose("More.")]], plate());
    let parts = export(&project);
    assert_well_formed(&parts);
    let document = part(&parts, "word/document.xml");
    let found: Vec<Vec<(&str, String)>> = sections(&document)
        .iter()
        .map(|(content, _)| content.iter().map(|p| (style_of(*p), words(*p))).collect())
        .collect();
    let at = found
        .iter()
        .position(|content| content.iter().any(|(id, _)| *id == "QuireFigure"))
        .expect("plate");
    let quoted = |s: &str| ("Quote", s.to_string());
    assert_eq!(found[at - 1].last(), Some(&quoted("Said before.")));
    assert_eq!(found[at][1..], [quoted("Figure 1.")]);
    let after = [quoted("Said after."), ("Normal", "More.".to_string())];
    assert_eq!(found[at + 1], after);
}

/// A drawing: its size before it turns, its turn in degrees, and the crop of the left, top, right
/// and bottom of the picture.
type Shot = ((f64, f64), u32, [f64; 4]);

/// The only element with this name under `root`.
fn one<'a>(root: Node<'a, 'a>, ns: &str, tag: &str) -> Option<Node<'a, 'a>> {
    let mut found = root.descendants().filter(|n| n.has_tag_name((ns, tag)));
    let first = found.next();
    assert!(found.next().is_none(), "one {tag}");
    first
}

fn number(n: Node<'_, '_>, name: &str) -> f64 {
    n.attribute(name)
        .map_or(0.0, |v| v.parse().expect("number"))
}

fn size_of(n: Node<'_, '_>) -> (f64, f64) {
    (number(n, "cx"), number(n, "cy"))
}

fn shot(inline: Node<'_, '_>) -> Shot {
    let picture = one(inline, PIC, "pic").expect("picture");
    let frame = one(picture, A, "xfrm").expect("xfrm");
    let crop = one(picture, A, "srcRect").map_or([0.0; 4], |rect| {
        ["l", "t", "r", "b"].map(|side| number(rect, side) / 100_000.0)
    });
    let turn = (number(frame, "rot") / 60_000.0) as u32;
    (size_of(one(frame, A, "ext").expect("ext")), turn, crop)
}

/// The only drawing of the file, which takes up as much of its line as it does of the page.
fn drawing_of(parts: &Parts) -> Shot {
    let document = part(parts, "word/document.xml");
    let inlines: Vec<_> = document
        .descendants()
        .filter(|n| n.has_tag_name((WP, "inline")))
        .collect();
    let first = shot(inlines[0]);
    let (size, turn, _) = first;
    let extent = size_of(one(inlines[0], WP, "extent").expect("extent"));
    if turn.is_multiple_of(180) {
        assert_eq!(inlines.len(), 1);
        assert_eq!(extent, size);
        return first;
    }

    assert_eq!(extent, (size.1, size.0), "the size on its side");
    let group = one(inlines[0], WPG, "wgp").expect("group");
    let group_frame = one(group, WPG, "grpSpPr").expect("grpSpPr");
    for tag in ["ext", "chExt"] {
        assert_eq!(size_of(one(group_frame, A, tag).expect(tag)), extent);
    }
    let place = one(one(group, PIC, "pic").expect("picture"), A, "off").expect("off");
    let middle = |at: &str, length: f64| number(place, at) + length / 2.0;
    assert!((middle("x", size.0) - extent.0 / 2.0).abs() <= 1.0);
    assert!((middle("y", size.1) - extent.1 / 2.0).abs() <= 1.0);

    // Readers without groups get the same picture alone, no larger, with the room it needs around
    // its line.
    let [_, alone] = inlines[..] else {
        panic!("two forms");
    };
    let (alone_size, alone_turn, alone_crop) = shot(alone);
    assert_eq!((alone_turn, alone_crop), (turn, first.2));
    let scale = alone_size.0 / size.0;
    assert!(scale <= 1.0);
    assert!((alone_size.1 - size.1 * scale).abs() <= 1.0 + size.1 / size.0);
    let longest = alone_size.0.max(alone_size.1);
    let (across, down) = footprint(alone);
    assert!((across - longest).abs() <= 1.0 && (down - longest).abs() <= 1.0);
    first
}

/// The width and the height that a drawing declares, with what it reaches out of its line.
fn footprint(inline: Node<'_, '_>) -> (f64, f64) {
    let (width, height) = size_of(one(inline, WP, "extent").expect("extent"));
    let out = |a: &str, b: &str| {
        one(inline, WP, "effectExtent").map_or(0.0, |out| number(out, a) + number(out, b))
    };
    (width + out("l", "r"), height + out("t", "b"))
}

/// EMU in a twip. Indents and spaces are whole twips.
const TWIP: f64 = 635.0;
/// The least depth of a picture that a reader can make out, in EMU: 4 mm.
const VISIBLE: f64 = 4.0 * 36_000.0;

/// The value of an attribute that holds twips, in EMU. One that is not there is 0.
fn twips(parent: Node<'_, '_>, tag: &str, name: &str) -> f64 {
    let value = w_child(parent, tag).and_then(|n| n.attribute((W, name)));
    value.map_or(0.0, |v| v.parse::<f64>().expect("twips") * TWIP)
}

/// The width and the height of the text on the pages of a section.
fn text_area(section: Node<'_, '_>) -> (f64, f64) {
    let margin = |side| twips(section, "pgMar", side);
    (
        twips(section, "pgSz", "w") - margin("left") - margin("right"),
        twips(section, "pgSz", "h") - margin("top") - margin("bottom"),
    )
}

/// How far a paragraph reaches down the page with the space above it, when a line of the text is this
/// long, in a font whose letters and lines take these shares of its size. The size, the space and
/// the indents are those in the file.
fn depth_of_text(
    styles: &roxmltree::Document<'_>,
    p: Node<'_, '_>,
    line_length: f64,
    (letter_em, line_em): (f64, f64),
) -> f64 {
    let own = style(styles, style_of(p));
    let normal = style(styles, "Normal");
    let p_pr = |style| w_child(style, "pPr").expect("pPr");
    let half_points = w_child(own, "rPr")
        .and_then(|r_pr| w_val(r_pr, "sz"))
        .or_else(|| {
            let defaults = w_all(styles.root_element(), "rPrDefault").next()?;
            w_val(w_child(defaults, "rPr")?, "sz")
        })
        .expect("size");
    let size = half_points.parse::<f64>().expect("half points") * 10.0 * TWIP;
    // A line is as high as its font needs, and often no lower than the leading of the book.
    let line_rule = [own, normal].into_iter().find_map(|style| {
        let rule = w_child(p_pr(style), "spacing")?.attribute((W, "lineRule"))?;
        Some((rule, twips(p_pr(style), "spacing", "line")))
    });
    let least_line = match line_rule {
        Some(("atLeast", line)) => line,
        _ => 0.0,
    };
    let indents = twips(p_pr(own), "ind", "left") + twips(p_pr(own), "ind", "right");
    let em_in_line = ((line_length - indents) / size).max(1.0);
    // The paragraph, its style and `Normal`, the first one that says how the first line starts.
    let first_line = [w_child(p, "pPr").expect("pPr"), p_pr(own), p_pr(normal)]
        .into_iter()
        .find(|p_pr| w_child(*p_pr, "ind").is_some_and(|n| n.has_attribute((W, "firstLine"))))
        .map_or(0.0, |p_pr| twips(p_pr, "ind", "firstLine"));
    let mut lines = 0.0;
    for (at, line) in words(p).split('\n').enumerate() {
        lines += 1.0;
        let mut used = if at == 0 { first_line / size } else { 0.0 };
        for word in line.split(' ') {
            // The letters of East Asia fill a square, and a line can end after each.
            for part in word.split_inclusive(|c| c >= '\u{2E80}') {
                let width: f64 = (part.chars())
                    .map(|c| if c >= '\u{2E80}' { 1.0 } else { letter_em })
                    .sum();
                if used > 0.0 && used + width > em_in_line {
                    lines += 1.0;
                    used = 0.0;
                }
                used += width;
                // A word that is longer than a line goes on in the next ones.
                while used > em_in_line {
                    lines += 1.0;
                    used -= em_in_line;
                }
            }
            used += letter_em;
        }
    }
    twips(p_pr(own), "spacing", "before") + lines * (line_em * size).max(least_line)
}

/// Asserts that a plate and the paragraph after it stand on one page, as far as a page of the file
/// has room for both, and that the picture is never too small to see. Both forms of a plate that
/// lies on its side do.
fn assert_shares_its_page_with_its_caption(parts: &Parts, is_vertical: bool, context: &str) {
    let document = part(parts, "word/document.xml");
    let styles = part(parts, "word/styles.xml");
    let (text_w, text_h) = text_area(plate_page(&document));
    // The lines of vertical text follow each other from the right to the left.
    let (page_depth, line_length) = if is_vertical {
        (text_w, text_h)
    } else {
        (text_h, text_w)
    };
    let mut paragraphs = w_all(document.root_element(), "p");
    let figure = paragraphs
        .find(|p| style_of(*p) == "QuireFigure")
        .expect("figure");
    let caption = paragraphs.next().expect("caption");
    let p_pr = w_child(figure, "pPr").expect("pPr");
    assert!(w_child(p_pr, "keepNext").is_some(), "{context}: a caption");
    let spaces = twips(p_pr, "spacing", "before") + twips(p_pr, "spacing", "after");
    // In an ordinary font, and in one that takes hardly any room.
    let [depth_of_caption, least_depth] =
        [(0.5, 1.2), (0.4, 1.0)].map(|font| depth_of_text(&styles, caption, line_length, font));
    let holds_both = |caption: f64| page_depth - (2.5 * 36_000.0) - caption >= VISIBLE;
    for inline in figure
        .descendants()
        .filter(|n| n.has_tag_name((WP, "inline")))
    {
        let (across, down) = footprint(inline);
        let depth = if is_vertical { across } else { down };
        assert!(
            depth >= VISIBLE,
            "{context}: a picture {across} x {down} EMU"
        );
        if holds_both(depth_of_caption) {
            assert!(
                spaces + depth + depth_of_caption <= page_depth,
                "{context}: {spaces} + {depth} + {depth_of_caption} on {page_depth}"
            );
        } else if !holds_both(least_depth) {
            // Print gives such a caption 55% of the page at most, and a square is no deeper than its
            // line is long.
            let least = (0.45 * page_depth).min(0.9 * line_length) - TWIP;
            assert!(depth >= least, "{context}: {depth} on {page_depth}");
        }
    }
}

/// Word moves a picture that does not fit to another page, or lets it run off the paper. So each
/// form of a plate fits its line and its page, with the space around it, and the one for readers
/// without groups is as large as they allow. The line and the page are those of the file, whose
/// margins never close and whose paper has a limit, whatever print does.
#[test]
fn both_forms_of_a_plate_fit_in_their_line_and_on_their_page() {
    use ImageRotation::{Deg0, Deg90, Deg270};
    let mut cases = Vec::new();
    let bounds = BOUNDS.layout;
    let largest = (bounds.trim_width_mm.max, bounds.trim_height_mm.max);
    let (narrowest, lowest) = (bounds.trim_width_mm.min, bounds.trim_height_mm.min);
    let even = |margin: f64| Some((margin, margin));
    for (paper, margins) in [
        ((148.0, 210.0), None),
        ((210.0, 148.0), None),
        ((148.0, 210.0), even(0.0)),
        ((210.0, 148.0), even(0.0)),
        (largest, None),
        (largest, even(0.0)),
        // Print has no less text on a page than 20 mm across and down.
        ((lowest, lowest), even((lowest - 20.0) / 2.0)),
        // The paper of the file is lower than that of print, and its margins are as high.
        ((narrowest, largest.1), Some((15.0, 273.0))),
        ((largest.0, lowest), Some((largest.0 / 2.0 - 10.0, 15.0))),
    ] {
        for pixels in [(40, 20), (20, 40), (30, 30)] {
            for plate_fit in [
                PageArtworkFit::Margins,
                PageArtworkFit::Contain,
                PageArtworkFit::Cover,
            ] {
                for rotation in [Deg0, Deg90, Deg270] {
                    cases.push((paper, margins, pixels, plate_fit, rotation));
                }
            }
        }
    }
    for (paper, margins, pixels, plate_fit, rotation) in cases {
        for (zoom, offset, caption, is_vertical) in [
            (1.0, 0.0, None, false),
            (1.0, 1.0, None, false),
            (2.0, -0.6, None, false),
            (1.0, 0.0, Some("The coast"), false),
            (1.5, 0.4, Some("The coast"), false),
            (1.0, 0.0, None, true),
            (1.0, -1.0, None, true),
            (1.0, 0.0, Some("The coast"), true),
            (1.0, 0.0, Some("The coast at dawn"), false),
            (1.0, 0.0, Some("The coast at dawn"), true),
        ] {
            let context = format!(
                "{paper:?} {margins:?} {pixels:?} {plate_fit:?} {rotation:?} {zoom} {offset} \
                 {caption:?} {is_vertical}"
            );
            let spec = ImageSpec {
                plate_fit,
                rotation,
                zoom,
                offset_x: offset,
                offset_y: offset,
                caption_override: caption.map(str::to_string),
                ..plate()
            };
            let chapters = vec![vec![picture("wide.png")]];
            let mut project = book_with_a_picture_of(pixels, chapters, spec);
            if is_vertical {
                let work = project.work_mut().expect("literary");
                work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
            }
            let project = with_layout(&project, |l| {
                (l.trim_width_mm, l.trim_height_mm) = paper;
                if let Some((beside, above)) = margins {
                    (l.margin_inner_mm, l.margin_outer_mm) = (beside, beside);
                    (l.margin_top_mm, l.margin_bottom_mm) = (above, above);
                }
            });
            let parts = export(&project);
            let (_, turn, _) = drawing_of(&parts);
            // A square is as deep as the frame lets it be.
            if caption.is_some() && pixels.0 == pixels.1 {
                assert_shares_its_page_with_its_caption(&parts, is_vertical, &context);
            }

            let document = part(&parts, "word/document.xml");
            let (text_w, text_h) = text_area(plate_page(&document));
            let figure = w_all(document.root_element(), "p")
                .find(|p| style_of(*p) == "QuireFigure")
                .expect("figure");
            let p_pr = w_child(figure, "pPr").expect("pPr");
            let indents = twips(p_pr, "ind", "left") + twips(p_pr, "ind", "right");
            let spaces = twips(p_pr, "spacing", "before") + twips(p_pr, "spacing", "after");
            // Lines of vertical text run down the page.
            let room = if is_vertical {
                (text_w - spaces, text_h - indents)
            } else {
                (text_w - indents, text_h - spaces)
            };
            let forms: Vec<_> = figure
                .descendants()
                .filter(|n| n.has_tag_name((WP, "inline")))
                .map(footprint)
                .collect();
            for (across, down) in &forms {
                assert!(
                    *across <= room.0 && *down <= room.1,
                    "{context}: {across} x {down} in {room:?}"
                );
            }
            if turn.is_multiple_of(180) {
                continue;
            }
            let [group, alone] = forms[..] else {
                panic!("two forms: {context}");
            };
            // Print leaves a little of the height free, a line of vertical text needs a little of
            // the width, and a caption has its place beside the picture that most readers show.
            let is_whole = alone.0 >= group.0.max(group.1) - 2.0;
            let little = |room: f64, text: f64| (0.08 * room.max(text)).max(81.0 * TWIP);
            let free = if is_vertical {
                little(room.0, text_w)
            } else {
                3.0 * TWIP
            };
            let fills_width = room.0 - alone.0 <= free;
            let fills_height = room.1 - alone.1 <= little(room.1, text_h);
            assert!(
                is_whole || fills_width || fills_height || caption.is_some(),
                "{context}: {alone:?} in {room:?}"
            );
        }
    }
}

/// The caption of a plate can be long, in letters that fill a square, or a paragraph of the text,
/// which is larger than a caption and can be in a quote. Pages of every size have room for some.
#[test]
fn a_plate_leaves_its_caption_the_room_that_its_own_style_needs() {
    let long = "A chart of the coast at dawn, with the old lighthouse. ".repeat(6);
    let square = "\u{591c}\u{660e}\u{3051}\u{306e}\u{6d77}\u{5cb8}".repeat(4);
    let label = "Figure 1. The old lighthouse at dawn";
    let squares = (54..90)
        .step_by(3)
        .map(|side| (f64::from(side), f64::from(side)));
    let papers = (squares.chain([(148.0, 210.0), (210.0, 148.0)]))
        .map(|paper| (paper, SOME_MARGINS))
        .chain(smallest_papers())
        .map(|paper| (paper, true));
    // The settings of a book refuse these margins on paper this small.
    let too_small = [50.0, 53.0].map(|side| (((side, side), SOME_MARGINS), false));
    for (paper, can_be_a_book) in papers.chain(too_small) {
        for (caption, below, in_quote) in [
            (Some(long.as_str()), None, false),
            (Some(square.as_str()), None, false),
            (None, Some(label), false),
            (None, Some(label), true),
        ] {
            for (plate_fit, rotation, is_vertical) in [
                (PageArtworkFit::Margins, ImageRotation::Deg0, false),
                (PageArtworkFit::Margins, ImageRotation::Deg90, true),
                (PageArtworkFit::Cover, ImageRotation::Deg90, false),
                (PageArtworkFit::Contain, ImageRotation::Deg0, true),
            ] {
                let context =
                    format!("{paper:?} {caption:?} {in_quote} {plate_fit:?} {rotation:?}");
                let spec = ImageSpec {
                    plate_fit,
                    rotation,
                    caption_override: caption.map(str::to_string),
                    ..plate()
                };
                let mut blocks = vec![picture("wide.png")];
                blocks.extend(below.map(prose));
                if in_quote {
                    blocks = vec![Block::BlockQuote(blocks)];
                }
                let mut project = book_with_a_picture_of((30, 30), vec![blocks], spec);
                if is_vertical {
                    let work = project.work_mut().expect("literary");
                    work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
                }
                let project = on_paper(&project, paper);
                assert_eq!(is_valid(&project), can_be_a_book, "{context}");
                assert_shares_its_page_with_its_caption(&export(&project), is_vertical, &context);
            }
        }
    }
}

/// The width and the height of the paper, and the inner, outer, top and bottom margins, in mm.
type Paper = ((f64, f64), [f64; 4]);

const SOME_MARGINS: [f64; 4] = [18.0, 16.0, 16.0, 18.0];

/// The smallest paper that a book can have, with margins that leave it the least text.
fn smallest_papers() -> [Paper; 3] {
    let bounds = BOUNDS.layout;
    let paper = (bounds.trim_width_mm.min, bounds.trim_height_mm.min);
    assert_eq!(paper.0, paper.1);
    let both = paper.0 - TEXT_BLOCK_MIN_MM;
    let (wide, narrow) = (both * 0.6, both * 0.4);
    [
        [both / 2.0; 4],
        [wide, narrow, wide, narrow],
        [narrow, wide, narrow, wide],
    ]
    .map(|margins| (paper, margins))
}

/// Paper of every kind that a book can have, from the smallest on.
fn papers_of_a_book() -> Vec<Paper> {
    let mut papers = smallest_papers().to_vec();
    papers.extend([
        ((50.0, 80.0), [15.0, 15.0, 16.0, 18.0]),
        ((80.0, 50.0), [18.0, 16.0, 15.0, 15.0]),
        ((60.0, 60.0), SOME_MARGINS),
        ((148.0, 210.0), SOME_MARGINS),
    ]);
    papers
}

/// `project` on this paper.
fn on_paper(project: &Project, (paper, margins): Paper) -> Project {
    with_layout(project, |l| {
        (l.trim_width_mm, l.trim_height_mm) = paper;
        [
            l.margin_inner_mm,
            l.margin_outer_mm,
            l.margin_top_mm,
            l.margin_bottom_mm,
        ] = margins;
    })
}

fn is_valid(project: &Project) -> bool {
    project.volumes[0].layout.validate(None, None).is_ok()
}

/// How a caption stands in the text: its own alignment, if it has one, and whether it is in a quote.
type InText = (Option<TextAlign>, bool);

const EVERY_WAY_IN_TEXT: [InText; 6] = [
    (None, false),
    (Some(TextAlign::Left), false),
    (Some(TextAlign::Center), false),
    (Some(TextAlign::Right), false),
    (None, true),
    (Some(TextAlign::Center), true),
];

/// A book with a square plate that `caption`, a paragraph of the text, follows.
fn book_with_a_caption_in_the_text(
    caption: Vec<Inline>,
    (align, in_quote): InText,
    is_vertical: bool,
) -> Project {
    let caption = Block::aligned_paragraph(caption, align);
    let mut blocks = vec![picture("wide.png"), caption];
    if in_quote {
        blocks = vec![Block::BlockQuote(blocks)];
    }
    let mut project = book_with_a_picture_of((30, 30), vec![blocks], plate());
    if is_vertical {
        let work = project.work_mut().expect("literary");
        work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
    }
    project
}

/// The writer can break the lines of a caption, and each takes a line of the page however short it
/// is.
#[test]
fn a_plate_leaves_its_caption_room_for_every_line_that_the_writer_broke() {
    let broken = |lines: [&str; 3]| {
        let mut content = text(lines[0]);
        for line in &lines[1..] {
            content.push(Inline::LineBreak);
            if !line.is_empty() {
                content.extend(text(line));
            }
        }
        content
    };
    let captions = [
        broken(["Figure 1.", "North", "South"]),
        vec![Inline::Emphasis(broken(["Figure 1.", "North", "South"]))],
        // A line that shows nothing is as high as any.
        broken(["Figure 1.", "", "South"]),
        broken(["Figure 1.", "North", ""]),
    ];
    for paper in [(148.0, 210.0), (210.0, 148.0), (60.0, 60.0), (80.0, 120.0)] {
        for caption in &captions {
            for (in_quote, is_vertical) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let context = format!("{paper:?} {caption:?} {in_quote} {is_vertical}");
                let project =
                    book_with_a_caption_in_the_text(caption.clone(), (None, in_quote), is_vertical);
                let project = on_paper(&project, (paper, SOME_MARGINS));
                assert!(is_valid(&project), "{context}");
                let parts = export(&project);
                assert_shares_its_page_with_its_caption(&parts, is_vertical, &context);
                let document = part(&parts, "word/document.xml");
                let shown = w_all(document.root_element(), "p")
                    .map(words)
                    .find(|words| words.starts_with("Figure 1."))
                    .expect("caption");
                assert_eq!(shown.split('\n').count(), 3, "{context}");
            }
        }
    }
}

/// Asserts that a plate shares its page with a caption in the text on each of `papers`, at every size
/// that the text can have. `can_be_a_book` tells whether a book can have such paper.
fn assert_captions_of_every_size_fit_on(papers: &[Paper], can_be_a_book: bool) {
    let bounds = BOUNDS.layout;
    let sea = |count: usize| format!("Figure 1. {}", "\u{6d77}".repeat(count));
    let captions = [
        sea(1),
        sea(8),
        sea(24),
        "Figure 1. The old lighthouse at dawn".into(),
    ];
    let sizes = [
        bounds.font_size_pt.min,
        5.5,
        7.0,
        bounds.font_size_pt.default,
        24.0,
        36.0,
        bounds.font_size_pt.max,
    ];
    let ratio = bounds.leading_ratio;
    for caption in &captions {
        for in_text in EVERY_WAY_IN_TEXT {
            for is_vertical in [false, true] {
                let project = book_with_a_caption_in_the_text(text(caption), in_text, is_vertical);
                for paper in papers {
                    let project = on_paper(&project, *paper);
                    for size in sizes {
                        for (leading, indent_em) in [
                            (ratio.min, bounds.indent_em.min),
                            (ratio.default, bounds.indent_em.default),
                            (ratio.min, bounds.indent_em.max),
                            (ratio.max, bounds.indent_em.default),
                        ] {
                            let project = with_layout(&project, |l| {
                                l.font_size_pt = size;
                                l.leading_pt = size * leading;
                                l.indent_em = indent_em;
                            });
                            let context = format!(
                                "{paper:?} {in_text:?} {is_vertical} {size} pt x {leading}, \
                                 {indent_em} em: {caption}"
                            );
                            assert_eq!(is_valid(&project), can_be_a_book, "{context}");
                            let parts = export(&project);
                            assert_shares_its_page_with_its_caption(&parts, is_vertical, &context);
                        }
                    }
                }
            }
        }
    }
}

/// Word gets the size of the text, its leading and its indent within limits, and lays out a caption
/// in the text with those. The settings of the book go further both ways.
#[test]
fn a_plate_leaves_its_caption_room_at_every_size_that_the_text_can_have() {
    assert_captions_of_every_size_fit_on(&papers_of_a_book(), true);
}

/// The settings of a book leave more text on its smallest paper than these margins do. A file that
/// is written with them all the same keeps the caption on the page of its plate.
#[test]
fn a_plate_leaves_its_caption_room_between_margins_that_no_book_can_have() {
    let papers = [(50.0, 50.0), (50.0, 80.0), (80.0, 50.0)].map(|paper| (paper, SOME_MARGINS));
    assert_captions_of_every_size_fit_on(&papers, false);
}

/// The first line of a caption starts further in only where its style in the file says so. A
/// paragraph that is aligned on its own, or stands in a quote, has as much room as in a book whose
/// paragraphs have no indent.
#[test]
fn only_a_caption_that_is_indented_in_the_file_takes_the_room_of_an_indent() {
    let caption = "Figure 1. \u{6d77}";
    for paper in papers_of_a_book() {
        for in_text in EVERY_WAY_IN_TEXT {
            for (is_vertical, justify) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let context = format!("{paper:?} {in_text:?} {is_vertical} {justify}");
                let project = book_with_a_caption_in_the_text(text(caption), in_text, is_vertical);
                let [indented, flush] = [3.5, 0.0].map(|indent_em| {
                    let project = with_layout(&on_paper(&project, paper), |l| {
                        l.font_size_pt = 6.0;
                        l.leading_pt = 24.0;
                        l.indent_em = indent_em;
                        l.justify = justify;
                    });
                    assert!(is_valid(&project), "{context}");
                    export(&project)
                });
                assert_shares_its_page_with_its_caption(&indented, is_vertical, &context);

                let document = part(&indented, "word/document.xml");
                let styles = part(&indented, "word/styles.xml");
                let own = w_all(document.root_element(), "p")
                    .find(|p| words(*p) == caption)
                    .map(style_of)
                    .expect("caption");
                let p_pr = w_child(style(&styles, own), "pPr").expect("pPr");
                let is_indented = twips(p_pr, "ind", "firstLine") > 0.0;
                assert_eq!(is_indented, in_text == (None, false), "{context}: {own}");
                if !is_indented {
                    assert_eq!(drawing_of(&indented), drawing_of(&flush), "{context}");
                }
            }
        }
    }
}

/// A crop is rounded, and the two cuts from a very long picture leave less of it than that. A
/// picture with nothing left between them does not show.
#[test]
fn a_crop_always_leaves_a_part_of_the_picture() {
    for pixels in [(40_000, 1), (1, 40_000)] {
        for rotation in [ImageRotation::Deg0, ImageRotation::Deg90] {
            for (zoom, offset) in [(1.0, 0.0), (3.0, 0.0), (3.0, 1.0), (3.0, -1.0)] {
                let spec = ImageSpec {
                    plate_fit: PageArtworkFit::Cover,
                    rotation,
                    zoom,
                    offset_x: offset,
                    offset_y: offset,
                    ..plate()
                };
                let chapters = vec![vec![picture("wide.png")]];
                let parts = export(&book_with_a_picture_of(pixels, chapters, spec));
                let document = part(&parts, "word/document.xml");
                let crops: Vec<_> = document
                    .descendants()
                    .filter(|n| n.has_tag_name((A, "srcRect")))
                    .collect();
                let forms = if rotation == ImageRotation::Deg0 {
                    1
                } else {
                    2
                };
                assert_eq!(crops.len(), forms);
                for crop in crops {
                    for (start, end) in [("l", "r"), ("t", "b")] {
                        let cut = number(crop, start) + number(crop, end);
                        assert!(
                            (0.0..100_000.0).contains(&cut),
                            "{pixels:?} {rotation:?} {zoom} {offset}: {start} and {end} cut {cut}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_plate_is_framed_turned_and_cropped_as_print_does_it() {
    use ImageRotation::{Deg0, Deg90, Deg180, Deg270};
    for (plate_fit, zoom) in [
        (PageArtworkFit::Margins, 1.0),
        (PageArtworkFit::Contain, 1.0),
        (PageArtworkFit::Cover, 1.0),
        (PageArtworkFit::Margins, 3.0),
        (PageArtworkFit::Cover, 2.0),
    ] {
        // The index of the edge of the picture that lies at the right of the page.
        for (rotation, right_edge) in [(Deg0, 2), (Deg90, 1), (Deg180, 0), (Deg270, 3)] {
            let context = format!("{plate_fit:?} {zoom} {rotation:?}");
            let spec = ImageSpec {
                plate_fit,
                rotation,
                zoom,
                offset_x: 1.0,
                ..plate()
            };
            let project = book(vec![vec![picture("wide.png")]], spec);
            let layout = &project.volumes[0].layout;
            let (body_w, body_h) = (
                crate::images::body_width_mm(layout),
                crate::images::body_height_mm(layout),
            );
            let (trim_w, trim_h) = (layout.trim_width_mm, layout.trim_height_mm);
            let parts = export(&project);
            assert_well_formed(&parts);
            let ((width, height), turn, crop) = drawing_of(&parts);
            assert_eq!(turn, u32::from(rotation.degrees()), "{context}");

            // Nothing is stretched: the picture is twice as wide as high.
            let [left, top, right, bottom] = crop;
            let shown = 2.0 * (1.0 - left - right) / (1.0 - top - bottom);
            assert!((width / height / shown - 1.0).abs() < 1e-3, "{context}");

            let mm = |emu: f64| emu / 36_000.0;
            let (on_page_w, on_page_h) = rotation.rotated_dims_f64(mm(width), mm(height));
            let (room_w, room_h) = match plate_fit {
                PageArtworkFit::Margins => (body_w, body_h),
                _ => (trim_w, trim_h),
            };
            assert!(
                on_page_w <= room_w + 0.01 && on_page_h <= room_h,
                "{context}"
            );
            if plate_fit == PageArtworkFit::Cover {
                assert!((on_page_w - trim_w).abs() < 0.01, "{context}");
                assert!(on_page_h > trim_h - 2.0, "{context}");
            }

            // The focus is at the right of the page, so that side loses nothing.
            assert_eq!(crop[right_edge], 0.0, "{context}");
            let is_cut = zoom > 1.0 || plate_fit == PageArtworkFit::Cover;
            assert_eq!(crop.iter().any(|share| *share > 0.0), is_cut, "{context}");
        }
    }
}

/// A picture that reaches the edges of the paper needs a page without margins, and its caption
/// still stands under the text.
#[test]
fn only_a_plate_that_bleeds_has_a_page_without_margins() {
    for (plate_fit, bleeds) in [
        (PageArtworkFit::Margins, false),
        (PageArtworkFit::Contain, true),
        (PageArtworkFit::Cover, true),
    ] {
        let spec = ImageSpec {
            plate_fit,
            caption_override: Some("The coast".into()),
            ..plate()
        };
        let project = book(vec![vec![picture("wide.png"), prose("Text.")]], spec);
        let project = with_layout(&project, |l| {
            l.margin_inner_mm = 22.0;
            l.margin_outer_mm = 12.0;
        });
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        let page_margins = |section: Node<'_, '_>| {
            let margins = w_child(section, "pgMar").expect("pgMar");
            ["top", "right", "bottom", "left"].map(|side| {
                let value = margins.attribute((W, side)).expect("margin");
                value.parse::<i64>().expect("number")
            })
        };
        let [top, right, bottom, left] = page_margins(plate_page(&document));
        let text = page_margins(section_with(&document, "Text."));
        assert_eq!(right + left, text[1] + text[3], "a line keeps its length");
        assert_eq!((top, bottom) == (0, 0), bleeds);
        let is_even = (left - right).abs() <= 1;
        assert_eq!(is_even, bleeds, "the same on left and right pages");

        let figure = w_all(document.root_element(), "p")
            .find(|p| style_of(*p) == "QuireFigure")
            .expect("figure");
        let indent = w_child(w_child(figure, "pPr").expect("pPr"), "ind").expect("ind");
        let ends = ["left", "right"].map(|end| {
            let value = indent.attribute((W, end)).expect("indent");
            value.parse::<i64>().expect("number")
        });
        assert_eq!(ends, if bleeds { [-left, -right] } else { [0, 0] });
        let caption = w_all(document.root_element(), "p").find(|p| words(*p) == "The coast");
        assert_eq!(caption.map(style_of), Some("Caption"));
    }
}

/// Print has no page for a picture it cannot load, and the file keeps it in the text.
#[test]
fn a_picture_that_does_not_load_gets_no_page_of_its_own() {
    let blocks = vec![prose("Before."), picture("wide.png"), prose("After.")];
    let mut project = book(vec![blocks], plate());
    let work = project.work_mut().expect("literary");
    work.assets
        .insert("wide.png", "image/png", b"not a picture".to_vec());
    let shown = outline(&export(&project));
    let expected = ["Title: 1", "Before.", "#", "After."];
    assert!(
        shown.iter().any(|(words, ..)| words[..] == expected),
        "{shown:?}"
    );
}

#[test]
fn an_image_that_stays_with_the_next_paragraph_takes_its_caption_along() {
    let kept = |placement, caption: Option<&str>, marks: &[usize]| -> Vec<(String, bool)> {
        let spec = ImageSpec {
            placement,
            caption_override: caption.map(str::to_string),
            ..ImageSpec::default()
        };
        let blocks = vec![
            prose("Before."),
            picture("wide.png"),
            prose("Figure 1."),
            prose("After."),
        ];
        let project = with_layout(&book(vec![blocks], spec), |l| {
            let marks = marks.iter().copied().collect();
            l.keep_with_next_blocks = [(NodeId(1), marks)].into();
        });
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        w_all(document.root_element(), "p")
            .filter(|p| !is_generated(style_of(*p)))
            .skip(1)
            .map(|p| {
                let p_pr = w_child(p, "pPr").expect("pPr");
                (words(p), w_child(p_pr, "keepNext").is_some())
            })
            .collect()
    };
    let expected = |caption: &str, caption_is_kept: bool| {
        [
            ("Before.", false),
            // The picture always stays with its caption.
            ("", true),
            (caption, caption_is_kept),
            ("After.", false),
        ]
        .map(|(words, is_kept)| (words.to_string(), is_kept))
    };
    use ImagePlacement::{FullPagePlate, Inline};
    for caption in [None, Some("Figure one")] {
        let shown = caption.unwrap_or("Figure 1.");
        // A mark on the caption belongs to the picture above it too.
        for marks in [&[1][..], &[2], &[1, 2]] {
            assert_eq!(
                kept(Inline, caption, marks),
                expected(shown, true),
                "{marks:?}"
            );
            // A plate is alone on its page.
            assert_eq!(kept(FullPagePlate, caption, marks), expected(shown, false));
        }
        assert_eq!(kept(Inline, caption, &[]), expected(shown, false));
    }
}

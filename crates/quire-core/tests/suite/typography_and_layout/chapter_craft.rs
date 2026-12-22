//! Chapter openings, labels, lead-ins, accent ink, running heads, and ornaments printed behind
//! headings, checked on the laid-out pages rather than on the Typst source.

use std::collections::{BTreeMap, HashMap};

use quire_core::diagnostics::{BookDiagnostics, LineBounds};
use quire_core::model::{
    AccentTargets, AssetStore, Block, ChapterHeadingOrnamentPosition, ChapterHeadingStyle,
    ChapterLabelMode, DropCapStyle, Inline, LayoutSpec, LiteraryNode, NodeId, NodeKind,
    OpeningLeadIn, OpeningLeadInStyle, PhysicalBook, Project, RunningHeadRecto, TextCase,
    TextDirection, Work, WorkMetadata,
};
use quire_core::typeset::{compile_document_with_library, generate_typst_source, new_library};
use typst::layout::{Frame, FrameItem, Transform};
use typst::text::{FontStyle, FontWeight};
use typst::visualize::{Geometry, ImageKind, Paint};
use typst_layout::PagedDocument;

use crate::common;

pub(super) const MM: f64 = 72.0 / 25.4;
const BODY: &str = "Liberation Serif";
const ACCENT: &str = "#8B1A1A";
const OPENING: &str = "The binder trimmed the folded sheets and sewed each signature by hand, \
                       then glued the spine, pressed the book overnight, and cased it in cloth \
                       the next morning before the light failed. Later she lettered the spine \
                       in gold, wrapped the finished volume in paper, and set it on the shelf \
                       beside the others she had bound that winter.";

fn prose(count: usize) -> Vec<Block> {
    (0..count)
        .map(|i| {
            let text = if i == 0 {
                OPENING.to_string()
            } else {
                format!("{OPENING} Passage {i} goes on.")
            };
            Block::paragraph(vec![Inline::Text(text)])
        })
        .collect()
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

pub(super) fn chapter(id: u32, title: &str, paragraphs: usize) -> LiteraryNode {
    node(id, NodeKind::Chapter, title, prose(paragraphs))
}

pub(super) fn part(id: u32, title: &str, children: Vec<LiteraryNode>) -> LiteraryNode {
    LiteraryNode {
        children,
        ..node(id, NodeKind::Part, title, Vec::new())
    }
}

pub(super) fn work_of(tree: Vec<LiteraryNode>, assets: AssetStore) -> Work {
    Work {
        metadata: WorkMetadata {
            title: "Craft Book".into(),
            language: Some("en".into()),
            ..WorkMetadata::default()
        },
        tree,
        assets,
        ..Default::default()
    }
}

/// Lays out the first volume after `edit`, or `None` when no test font is available.
pub(super) fn compile(
    work: &Work,
    edit: impl FnOnce(&mut PhysicalBook),
) -> Option<(PagedDocument, LayoutSpec)> {
    compile_with_diagnostics(work, edit).map(|(doc, _, layout)| (doc, layout))
}

/// The first volume after `edit`, in the test font and with no title page.
pub(super) fn first_book(project: &Project, edit: impl FnOnce(&mut PhysicalBook)) -> PhysicalBook {
    let mut book = project.volumes[0].clone();
    book.layout.include_title_page = false;
    book.layout.font_family = BODY.into();
    edit(&mut book);
    book.layout.validate(None, None).expect("valid layout");
    book
}

/// `compile`, with the diagnostics the core reports for the same layout.
pub(super) fn compile_with_diagnostics(
    work: &Work,
    edit: impl FnOnce(&mut PhysicalBook),
) -> Option<(PagedDocument, BookDiagnostics, LayoutSpec)> {
    let fonts = common::load_test_font()?;
    let library = new_library();
    let project = Project::from_work(work.clone());
    let book = first_book(&project, edit);
    let (doc, diagnostics, _) = compile_document_with_library(
        project.work().unwrap(),
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &project.image_overrides,
        &book.imposition,
    )
    .expect("compile");
    Some((doc, diagnostics, book.layout))
}

fn source_of(work: &Work, edit: impl FnOnce(&mut LayoutSpec)) -> String {
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.include_title_page = false;
    edit(&mut book.layout);
    let nodes: Vec<&LiteraryNode> = work.tree.iter().collect();
    generate_typst_source(work, &book, &nodes, &HashMap::new(), &BTreeMap::new())
}

/// One shaped text run on a page, in page coordinates.
#[derive(Debug, Clone)]
pub(super) struct Run {
    pub(super) page: usize,
    x: f64,
    /// Baseline.
    pub(super) y: f64,
    width: f64,
    pub(super) size: f64,
    pub(super) text: String,
    fill: String,
    italic: bool,
    bold: bool,
    /// Height above the baseline of the first glyph's outline.
    glyph_top: f64,
    /// Advance of trailing spaces and punctuation, which Typst hangs into the margin.
    hanging: f64,
    clipped: bool,
}

#[derive(Clone)]
pub(super) struct Picture {
    pub(super) page: usize,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) kind: ImageKind,
}

#[derive(Debug, Clone)]
pub(super) struct Rule {
    pub(super) page: usize,
    pub(super) y: f64,
    pub(super) length: f64,
    stroke: String,
}

fn hex(paint: &Paint) -> String {
    match paint {
        Paint::Solid(color) => color.to_hex().to_uppercase().to_string(),
        _ => String::new(),
    }
}

#[derive(Default)]
pub(super) struct Printed {
    pub(super) runs: Vec<Run>,
    pub(super) pictures: Vec<Picture>,
    pub(super) rules: Vec<Rule>,
}

pub(super) fn printed(doc: &PagedDocument) -> Printed {
    fn walk(frame: &Frame, t: Transform, page: usize, clipped: bool, out: &mut Printed) {
        for (pos, item) in frame.items() {
            let local = t.pre_concat(Transform::translate(pos.x, pos.y));
            match item {
                FrameItem::Group(group) => walk(
                    &group.frame,
                    local.pre_concat(group.transform),
                    page,
                    clipped || group.clip.is_some(),
                    out,
                ),
                FrameItem::Text(text) => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let size = text.size.to_pt();
                    let face =
                        ttf_parser::Face::parse(text.font.data().as_slice(), text.font.index())
                            .expect("font face");
                    let glyph_top = text
                        .glyphs
                        .first()
                        .and_then(|g| face.glyph_bounding_box(ttf_parser::GlyphId(g.id)))
                        .map_or(0.0, |b| {
                            f64::from(b.y_max) / f64::from(face.units_per_em()) * size
                        });
                    let variant = text.font.info().variant;
                    out.runs.push(Run {
                        page,
                        x: local.tx.to_pt(),
                        y: local.ty.to_pt(),
                        width: text
                            .glyphs
                            .iter()
                            .map(|g| g.x_advance.at(text.size).to_pt())
                            .sum(),
                        size,
                        text: text.text.to_string(),
                        fill: hex(&text.fill),
                        italic: variant.style != FontStyle::Normal,
                        bold: variant.weight >= FontWeight::SEMIBOLD,
                        glyph_top,
                        hanging: text
                            .glyphs
                            .iter()
                            .rev()
                            .take_while(|g| {
                                text.text[g.range()]
                                    .chars()
                                    .all(|c| c.is_whitespace() || c.is_ascii_punctuation())
                            })
                            .map(|g| g.x_advance.at(text.size).to_pt())
                            .sum(),
                        clipped,
                    });
                }
                FrameItem::Image(image, size, _) => out.pictures.push(Picture {
                    page,
                    x: local.tx.to_pt(),
                    y: local.ty.to_pt(),
                    width: size.x.to_pt(),
                    height: size.y.to_pt(),
                    kind: image.kind().clone(),
                }),
                FrameItem::Shape(shape, _) => {
                    if let (Geometry::Line(end), Some(stroke)) = (&shape.geometry, &shape.stroke) {
                        out.rules.push(Rule {
                            page,
                            y: local.ty.to_pt(),
                            length: end.x.to_pt(),
                            stroke: hex(&stroke.paint),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Printed::default();
    for (i, page) in doc.pages().iter().enumerate() {
        walk(&page.frame, Transform::identity(), i, false, &mut out);
    }
    out
}

impl Printed {
    fn page_text(&self, page: usize) -> String {
        let mut runs: Vec<&Run> = self.runs.iter().filter(|r| r.page == page).collect();
        runs.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        runs.iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn pages(&self) -> usize {
        self.runs.iter().map(|r| r.page + 1).max().unwrap_or(0)
    }

    /// The run of `text` printed at `size`, the way a chapter title prints.
    pub(super) fn find(&self, text: &str, size: f64) -> &Run {
        self.runs
            .iter()
            .find(|r| r.text == text && (r.size - size).abs() < 0.01)
            .unwrap_or_else(|| panic!("no {text:?} at {size}pt"))
    }

    /// Body-size lines below `below_y` on `page`, as (baseline, text, runs), top to bottom.
    fn body_lines(&self, page: usize, body_pt: f64, below_y: f64) -> Vec<(f64, String, Vec<&Run>)> {
        let mut runs: Vec<&Run> = self
            .runs
            .iter()
            .filter(|r| {
                r.page == page
                    && r.y > below_y
                    && r.size <= body_pt + 0.01
                    && r.size > body_pt * 0.7
            })
            .collect();
        runs.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut lines: Vec<(f64, String, Vec<&Run>)> = Vec::new();
        for run in runs {
            match lines.last_mut() {
                Some(line) if (run.y - line.0).abs() < 1.0 => {
                    line.1.push(' ');
                    line.1.push_str(&run.text);
                    line.2.push(run);
                }
                _ => lines.push((run.y, run.text.clone(), vec![run])),
            }
        }
        lines
    }

    /// Running-head runs: everything printed above the text block.
    fn heads(&self, layout: &LayoutSpec) -> Vec<&Run> {
        let top = layout.margin_top_mm * MM;
        self.runs.iter().filter(|r| r.y < top - 1.0).collect()
    }
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

fn is_upper(word: &str) -> bool {
    word.chars()
        .filter(|c| c.is_alphabetic())
        .all(char::is_uppercase)
}

/// A typographic drop cap prints its capital from the cap line of the first line down to the
/// baseline of the last line it spans, for every supported line count, with the cap measured
/// from the fonts rather than guessed.
#[test]
fn typographic_drop_cap_spans_first_cap_line_to_last_baseline() {
    for lines in 2u8..=5 {
        let work = work_of(vec![chapter(1, "Opening", 3)], AssetStore::default());
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.drop_cap = DropCapStyle::Typographic {
                font_family: None,
                lines,
                gap_mm: 1.5,
            };
        }) else {
            return;
        };
        let p = printed(&doc);
        let cap = p
            .runs
            .iter()
            .find(|r| r.text == "T" && r.size > layout.font_size_pt * 1.5)
            .expect("drop cap");
        let body = p.body_lines(cap.page, layout.font_size_pt, cap.y - cap.size);
        let first = body[0].0;
        let last = body[usize::from(lines) - 1].0;
        assert!(
            (cap.y - last).abs() < 0.3,
            "{lines} lines: cap baseline {} vs {last}",
            cap.y
        );
        // `H` sets the body's cap line; the cap's own outline top must meet it.
        let body_cap = cap_height_pt(&doc, layout.font_size_pt);
        let cap_top = cap.y - cap.glyph_top;
        assert!(
            (cap_top - (first - body_cap)).abs() < 0.3,
            "{lines} lines: cap top {cap_top:.2} vs body cap line {:.2}",
            first - body_cap
        );
    }
}

/// The body font's `H` height at `size`, read from the first body-size run in `doc`.
fn cap_height_pt(doc: &PagedDocument, size: f64) -> f64 {
    fn find(frame: &Frame, size: f64) -> Option<f64> {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => {
                    if let Some(h) = find(&g.frame, size) {
                        return Some(h);
                    }
                }
                FrameItem::Text(text) if (text.size.to_pt() - size).abs() < 0.01 => {
                    let face =
                        ttf_parser::Face::parse(text.font.data().as_slice(), text.font.index())
                            .ok()?;
                    let h = face.glyph_bounding_box(face.glyph_index('H')?)?;
                    return Some(f64::from(h.y_max) / f64::from(face.units_per_em()) * size);
                }
                _ => {}
            }
        }
        None
    }
    doc.pages()
        .iter()
        .find_map(|p| find(&p.frame, size))
        .expect("body text")
}

/// A first-line lead-in styles exactly the first printed line of the opening paragraph, with
/// no drop cap, beside a typographic cap, and beside a woodcut cap: that line prints entirely in
/// capitals, the next one does not, no word is lost or repeated, and no line leaves its column.
#[test]
fn first_line_lead_in_styles_exactly_the_first_printed_line() {
    let mut assets = AssetStore::default();
    let initial = assets.insert("t-initial", "image/png", common::make_png(240, 240));
    let caps = [
        ("no cap", DropCapStyle::None),
        (
            "typographic",
            DropCapStyle::Typographic {
                font_family: None,
                lines: 3,
                gap_mm: 1.5,
            },
        ),
        (
            "woodcut",
            DropCapStyle::WoodcutImages {
                assets_by_letter: BTreeMap::from([('T', initial)]),
                lines: 3,
                gap_mm: 1.5,
            },
        ),
    ];
    for (name, drop_cap) in caps {
        let work = work_of(vec![chapter(1, "Opening", 3)], assets.clone());
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.drop_cap = drop_cap.clone();
            b.layout.opening_lead_in = OpeningLeadIn::FirstLine;
            b.layout.opening_lead_in_style = OpeningLeadInStyle::Uppercase;
        }) else {
            return;
        };
        let p = printed(&doc);
        let title = p.find("Opening", layout.chapter_title_size_pt);
        let lines = p.body_lines(title.page, layout.font_size_pt, title.y);
        let (first, second) = (&lines[0].1, &lines[1].1);
        assert!(words(first).len() >= 4, "{name}: {first:?}");
        assert!(
            words(first).iter().all(|w| is_upper(w)),
            "{name}: {first:?}"
        );
        assert!(!is_upper(second), "{name}: {second:?}");

        let opening = if matches!(drop_cap, DropCapStyle::None) {
            OPENING.to_string()
        } else {
            OPENING[1..].to_string()
        };
        let printed_words: Vec<String> = words(&format!("{first} {second}"))
            .iter()
            .map(|w| w.to_lowercase())
            .collect();
        let source_words: Vec<String> = words(&opening).iter().map(|w| w.to_lowercase()).collect();
        assert_eq!(
            printed_words,
            source_words[..printed_words.len()],
            "{name}: the lead-in line keeps every word in order"
        );
        let right = (layout.trim_width_mm - layout.margin_outer_mm) * MM;
        for (_, text, runs) in &lines {
            for run in runs {
                assert!(
                    run.x + run.width - run.hanging <= right + 0.5,
                    "{name}: {text:?} leaves the column at {right:.2}pt: {run:?}"
                );
            }
        }
    }
}

/// A word lead-in styles exactly the first N words, counting the word the drop cap opens.
#[test]
fn word_lead_in_styles_exactly_the_first_words() {
    for (name, drop_cap) in [
        ("no cap", DropCapStyle::None),
        (
            "typographic",
            DropCapStyle::Typographic {
                font_family: None,
                lines: 3,
                gap_mm: 1.5,
            },
        ),
    ] {
        let work = work_of(vec![chapter(1, "Opening", 3)], AssetStore::default());
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.drop_cap = drop_cap.clone();
            b.layout.opening_lead_in = OpeningLeadIn::Words;
            b.layout.opening_lead_in_words = 3;
            b.layout.opening_lead_in_style = OpeningLeadInStyle::BoldUppercase;
        }) else {
            return;
        };
        let p = printed(&doc);
        let title = p.find("Opening", layout.chapter_title_size_pt);
        let lines = p.body_lines(title.page, layout.font_size_pt, title.y);
        let first = words(&lines[0].1);
        assert!(first[..3].iter().all(|w| is_upper(w)), "{name}: {first:?}");
        assert!(!is_upper(&first[3]), "{name}: {first:?}");
        let bold: Vec<&str> = lines[0]
            .2
            .iter()
            .filter(|r| r.bold)
            .map(|r| r.text.trim())
            .collect();
        assert_eq!(
            words(&bold.join(" ")),
            first[..3].to_vec(),
            "{name}: only the lead-in words are bold"
        );
    }
}

/// A lead-in never styles text it cannot style safely: a verse opening, preformatted text, and
/// a right-to-left chapter keep their opening as written.
#[test]
fn lead_in_skips_verse_preformatted_and_right_to_left_openings() {
    fn with_lead(l: &mut LayoutSpec) {
        l.opening_lead_in = OpeningLeadIn::Words;
        l.opening_lead_in_words = 3;
    }
    // Call sites only: the preamble defines both functions whatever the book holds.
    let lead_marks = |src: &str| {
        src.lines().any(|line| {
            !line.starts_with("#let")
                && (line.contains("#quire-lead-in(")
                    || line.contains("#quire-dropcap(") && line.contains(", lead: "))
        })
    };

    let prose_work = work_of(vec![chapter(1, "Opening", 2)], AssetStore::default());
    assert!(lead_marks(&source_of(&prose_work, with_lead)));
    fn cap_and_lead(l: &mut LayoutSpec) {
        with_lead(l);
        l.drop_cap = DropCapStyle::Typographic {
            font_family: None,
            lines: 3,
            gap_mm: 1.5,
        };
    }
    assert!(lead_marks(&source_of(&prose_work, cap_and_lead)));

    let verse = Block::paragraph(vec![
        Inline::Text("Full fathom five".into()),
        Inline::LineBreak,
        Inline::Text("Thy father lies".into()),
        Inline::LineBreak,
        Inline::Text("Of his bones are coral made".into()),
    ]);
    let code = Block::Preformatted {
        content: vec![Inline::Text("let x = 1;".into())],
        language: None,
    };
    // The opening paragraph is the chapter's first paragraph block, as for the drop cap: a
    // verse opening keeps the whole chapter unstyled, while preformatted text is not a
    // paragraph, so it prints as written and the prose after it opens the chapter.
    for (name, opening, styled_after) in [("verse", verse, false), ("preformatted", code, true)] {
        let mut blocks = vec![opening];
        blocks.extend(prose(1));
        let work = work_of(
            vec![node(1, NodeKind::Chapter, "Opening", blocks)],
            AssetStore::default(),
        );
        for edit in [with_lead as fn(&mut LayoutSpec), cap_and_lead] {
            let src = source_of(&work, edit);
            assert_eq!(lead_marks(&src), styled_after, "{name}: {src}");
            if styled_after {
                let code_at = src.find("let x = 1;").expect("code line");
                let lead_at = src
                    .lines()
                    .filter(|l| !l.starts_with("#let"))
                    .find(|l| l.contains("#quire-lead-in(") || l.contains("#quire-dropcap("))
                    .and_then(|l| src.find(l))
                    .unwrap();
                assert!(code_at < lead_at, "{name}: the code block stays as written");
            }
        }
    }

    let mut hebrew = work_of(
        vec![node(
            1,
            NodeKind::Chapter,
            "פתיחה",
            vec![Block::paragraph(vec![Inline::Text(
                "הכורך חתך את הגיליונות המקופלים ותפר כל קונטרס ביד.".into(),
            )])],
        )],
        AssetStore::default(),
    );
    hebrew.metadata.language = Some("he".into());
    let src = source_of(&hebrew, |l| {
        with_lead(l);
        assert_eq!(l.text_direction, TextDirection::Rtl);
    });
    assert!(!lead_marks(&src), "{src}");
}

/// Chapter labels count Chapter nodes only, across parts, and print above the title; front
/// and back matter, part dividers, the table of contents, and running heads never show them.
#[test]
fn chapter_labels_number_chapters_only_and_stay_out_of_contents_and_heads() {
    let work = work_of(
        vec![
            node(1, NodeKind::FrontMatter, "Preface", prose(2)),
            part(
                10,
                "Book One",
                vec![chapter(11, "Arrival", 14), chapter(12, "Departure", 14)],
            ),
            part(20, "Book Two", vec![chapter(21, "Return", 14)]),
            node(30, NodeKind::BackMatter, "Notes", prose(2)),
        ],
        AssetStore::default(),
    );
    let Some((doc, layout)) = compile(&work, |b| {
        b.toc.enabled = true;
        b.toc.depth = 2;
        b.layout.running_headers = true;
        b.layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
    }) else {
        return;
    };
    let p = printed(&doc);
    for (title, label) in [
        ("Arrival", "CHAPTER 1"),
        ("Departure", "CHAPTER 2"),
        ("Return", "CHAPTER 3"),
    ] {
        let run = p.find(title, layout.chapter_title_size_pt);
        let label_run = p
            .runs
            .iter()
            .find(|r| r.page == run.page && r.text.contains("CHAPTER"))
            .unwrap_or_else(|| panic!("{title} has no label"));
        assert_eq!(label_run.text.trim(), label, "{title}");
        assert!(
            label_run.y < run.y,
            "{title}: the label prints above the title"
        );
    }
    let labelled_pages: Vec<usize> = (0..p.pages())
        .filter(|&i| p.page_text(i).to_lowercase().contains("chapter"))
        .collect();
    assert_eq!(
        labelled_pages.len(),
        3,
        "only the three chapter openings: {labelled_pages:?}"
    );

    let toc = (0..p.pages())
        .find(|&i| p.page_text(i).contains("Contents"))
        .expect("contents page");
    let toc_text = p.page_text(toc);
    for title in ["Arrival", "Departure", "Return"] {
        assert!(toc_text.contains(title), "{toc_text}");
    }
    let heads = p.heads(&layout);
    assert!(
        heads.iter().any(|r| r.text.contains("Arrival")),
        "{heads:?}"
    );
    assert!(
        heads
            .iter()
            .all(|r| !r.text.to_lowercase().contains("chapter")),
        "{heads:?}"
    );
}

fn head_texts(p: &Printed, layout: &LayoutSpec) -> Vec<String> {
    let mut by_page: BTreeMap<usize, Vec<&Run>> = BTreeMap::new();
    for run in p.heads(layout) {
        by_page.entry(run.page).or_default().push(run);
    }
    let mut out: Vec<String> = by_page
        .values_mut()
        .map(|runs| {
            runs.sort_by(|a, b| a.x.total_cmp(&b.x));
            runs.iter()
                .map(|r| r.text.trim())
                .filter(|t| !t.chars().all(|c| c.is_ascii_digit()))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn opening_folios_follow_the_actual_title_and_blank_pages() {
    use quire_core::model::{
        ChapterStart::{NextPage, Recto},
        PageDirection::{Ltr, Rtl},
        PageNumberPosition::{BottomCenter, BottomOuter, TopOuter},
    };

    let work = work_of(vec![chapter(1, "Dawn", 1)], AssetStore::default());
    for (position, direction, headers, title, start, expected) in [
        (TopOuter, Ltr, true, true, NextPage, Some(2)),
        (BottomOuter, Rtl, false, true, NextPage, Some(2)),
        (BottomCenter, Ltr, false, true, NextPage, Some(2)),
        (TopOuter, Rtl, true, true, Recto, Some(3)),
        (BottomOuter, Ltr, true, false, NextPage, Some(1)),
        (TopOuter, Ltr, true, true, NextPage, None),
    ] {
        let Some((doc, layout)) = compile(&work, |b| {
            b.toc.enabled = false;
            b.layout.include_title_page = title;
            b.layout.chapter_start = start;
            b.layout.page_number_position = position;
            b.layout.page_direction = direction;
            b.layout.running_headers = headers;
            if expected.is_none() {
                b.layout.trim_width_mm = 74.0;
                b.layout.trim_height_mm = 105.0;
                b.title = "A distant shore ".repeat(16);
                b.subtitle = Some("Along the coast ".repeat(16));
                b.author_line = Some("A travelling author ".repeat(12));
            }
        }) else {
            return;
        };
        let p = printed(&doc);
        let opening = p.find("Dawn", layout.chapter_title_size_pt).page;
        if let Some(page) = expected {
            assert_eq!(opening + 1, page);
        } else {
            assert!(
                opening >= 3,
                "exercise a title spanning at least three pages"
            );
        }
        let top = layout.margin_top_mm * MM;
        let bottom = (layout.trim_height_mm - layout.margin_bottom_mm) * MM;
        let mut margins = p
            .runs
            .iter()
            .filter(|r| r.page <= opening && (r.y < top || r.y > bottom));
        let folio = margins.next().expect("opening folio");
        assert_eq!(folio.page, opening, "{position:?} {start:?}");
        assert_eq!(folio.text, (opening + 1).to_string());
        assert!(folio.y > bottom && margins.next().is_none());
    }
}

#[test]
fn top_outer_folios_move_to_the_centered_footer_on_every_contents_page() {
    use quire_core::model::{ChapterStart, PageDirection, PageNumberPosition, TocStyle};

    let chapters = (1..=60)
        .map(|id| chapter(id, &format!("Section {id}"), 1))
        .collect();
    let work = work_of(chapters, AssetStore::default());
    for (direction, style, headers, title) in [
        (PageDirection::Ltr, TocStyle::Classic, true, true),
        (PageDirection::Rtl, TocStyle::Clean, false, false),
        (PageDirection::Rtl, TocStyle::Compact, true, false),
    ] {
        let folios = |position| {
            let (doc, layout) = compile(&work, |b| {
                b.toc.enabled = true;
                b.toc.style = style;
                b.layout.trim_width_mm = 105.0;
                b.layout.trim_height_mm = 148.0;
                b.layout.chapter_start = ChapterStart::NextPage;
                b.layout.include_title_page = title;
                b.layout.running_headers = headers;
                b.layout.page_direction = direction;
                b.layout.page_number_position = position;
            })?;
            let p = printed(&doc);
            let start = (0..p.pages())
                .find(|&i| p.page_text(i).contains("Contents"))
                .expect("contents");
            let end = p.find("Section 1", layout.chapter_title_size_pt).page;
            assert!(end > start + 1, "exercise continuation pages");
            let top = layout.margin_top_mm * MM;
            let bottom = (layout.trim_height_mm - layout.margin_bottom_mm) * MM;
            let mut points = Vec::new();
            for page in start..end {
                let mut margin = p
                    .runs
                    .iter()
                    .filter(|r| r.page == page && (r.y < top || r.y > bottom));
                let folio = margin
                    .next()
                    .unwrap_or_else(|| panic!("missing {position:?} folio on page {}", page + 1));
                assert_eq!(folio.text, (page + 1).to_string());
                assert!(folio.y > bottom && margin.next().is_none());
                points.push((folio.x, folio.y));
            }
            Some(points)
        };
        let Some(centered) = folios(PageNumberPosition::BottomCenter) else {
            return;
        };
        assert_eq!(
            folios(PageNumberPosition::TopOuter),
            Some(centered),
            "{direction:?} {style:?}"
        );
    }
}

/// True when the point `(x, y)` in page points lies inside `bounds` on a `layout` page,
/// within `tol` points.
fn contains(bounds: &LineBounds, layout: &LayoutSpec, x: f64, y: f64, tol: f64) -> bool {
    let (w, h) = (layout.trim_width_mm * MM, layout.trim_height_mm * MM);
    x >= bounds.left * w - tol
        && x <= (bounds.left + bounds.width) * w + tol
        && y >= bounds.top * h - tol
        && y <= (bounds.top + bounds.height) * h + tol
}

/// The first run printed above or below the text block that reads its own page number.
fn first_printed_folio<'a>(p: &'a Printed, layout: &LayoutSpec) -> Option<&'a Run> {
    let top = layout.margin_top_mm * MM;
    let bottom = (layout.trim_height_mm - layout.margin_bottom_mm) * MM;
    p.runs
        .iter()
        .filter(|r| (r.y < top || r.y > bottom) && r.text.trim() == (r.page + 1).to_string())
        .min_by_key(|r| r.page)
}

#[test]
fn first_folio_reports_the_page_and_box_of_the_first_printed_page_number() {
    use quire_core::model::{
        PageDirection::{Ltr, Rtl},
        PageNumberPosition::{BottomCenter, BottomOuter, TopOuter},
    };

    let work = work_of(vec![chapter(1, "Dawn", 6)], AssetStore::default());
    for position in [TopOuter, BottomOuter, BottomCenter] {
        for direction in [Ltr, Rtl] {
            for headers in [true, false] {
                for title in [true, false] {
                    let case = format!("{position:?} {direction:?} heads {headers} title {title}");
                    let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
                        b.toc.enabled = false;
                        b.layout.include_title_page = title;
                        b.layout.page_number_position = position;
                        b.layout.page_direction = direction;
                        b.layout.running_headers = headers;
                    }) else {
                        return;
                    };
                    let p = printed(&doc);
                    let oracle = first_printed_folio(&p, &layout).expect("a printed folio");
                    let folio = diag.first_folio.expect(&case);
                    assert_eq!(folio.page, oracle.page + 1, "{case}");
                    let b = &folio.bounds;
                    assert!(
                        contains(b, &layout, oracle.x, oracle.y, 1.0)
                            && contains(b, &layout, oracle.x + oracle.width, oracle.y, 1.0),
                        "{case}: {oracle:?} outside {b:?}"
                    );
                    assert!(b.width < 0.2 && b.height < 0.1, "{case}: {b:?}");
                }
            }
        }
    }
}

/// A contents page before the first chapter, and right-to-left text, move where the first folio
/// prints; the record still names the page and box that print it.
#[test]
fn first_folio_holds_with_a_contents_page_and_right_to_left_text() {
    use quire_core::model::{
        PageNumberPosition::{BottomCenter, BottomOuter, TopOuter},
        TextDirection,
    };

    let work = work_of(
        vec![chapter(1, "Dawn", 6), chapter(2, "Dusk", 4)],
        AssetStore::default(),
    );
    for position in [TopOuter, BottomOuter, BottomCenter] {
        for (toc, text) in [
            (true, TextDirection::Ltr),
            (false, TextDirection::Rtl),
            (true, TextDirection::Rtl),
        ] {
            let case = format!("{position:?} toc {toc} {text:?}");
            let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
                b.toc.enabled = toc;
                b.layout.include_title_page = true;
                b.layout.page_number_position = position;
                b.layout.text_direction = text;
                b.layout.running_headers = true;
            }) else {
                return;
            };
            let p = printed(&doc);
            let oracle = first_printed_folio(&p, &layout).expect("a printed folio");
            let folio = diag.first_folio.expect(&case);
            assert_eq!(folio.page, oracle.page + 1, "{case}");
            let b = &folio.bounds;
            assert!(
                contains(b, &layout, oracle.x, oracle.y, 1.0)
                    && contains(b, &layout, oracle.x + oracle.width, oracle.y, 1.0),
                "{case}: {oracle:?} outside {b:?}"
            );
        }
    }
}

/// Title, blank, plate, added and divider pages print no page number. A book with only such
/// pages, here an empty work with a title page, has no first folio to report.
#[test]
fn first_folio_is_none_when_only_unnumbered_pages_print() {
    use quire_core::model::PageNumberPosition::{BottomCenter, BottomOuter, TopOuter};

    let work = work_of(vec![], AssetStore::default());
    for position in [TopOuter, BottomOuter, BottomCenter] {
        let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
            b.layout.include_title_page = true;
            b.layout.page_number_position = position;
            b.layout.running_headers = true;
        }) else {
            return;
        };
        assert!(
            !doc.pages().is_empty(),
            "{position:?}: the title page prints"
        );
        assert!(
            first_printed_folio(&printed(&doc), &layout).is_none(),
            "{position:?}: no page number prints"
        );
        assert!(
            diag.first_folio.is_none(),
            "{position:?}: {:?}",
            diag.first_folio
        );
    }
}

/// The `<quire-folio>` record is invisible: the same book typeset with each folio as a bare
/// number lays out, prints and extracts exactly the same, in every page-number position.
#[test]
fn the_folio_record_changes_nothing_that_prints() {
    use quire_core::model::PageNumberPosition::{BottomCenter, BottomOuter, TopOuter};
    use quire_core::typeset::compile_typst_source_with_files;
    use typst_pdf::PdfOptions;

    const MARKED: &str = "#let quire-folio(p) = [#metadata(str(p))<quire-folio>#p]";
    const BARE: &str = "#let quire-folio(p) = [#p]";
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let work = work_of(
        vec![chapter(1, "Dawn", 6), chapter(2, "Dusk", 4)],
        AssetStore::default(),
    );
    for position in [TopOuter, BottomOuter, BottomCenter] {
        for headers in [true, false] {
            let case = format!("{position:?} heads {headers}");
            let marked = source_of(&work, |layout| {
                layout.font_family = BODY.into();
                layout.include_title_page = true;
                layout.page_number_position = position;
                layout.running_headers = headers;
            });
            assert_eq!(
                marked.matches(MARKED).count(),
                1,
                "{case}: one folio definition"
            );
            let bare = marked.replace(MARKED, BARE);
            let compile = |source: String| {
                let (doc, _) = compile_typst_source_with_files(source, &fonts, HashMap::new())
                    .expect("compile");
                let pdf = typst_pdf::pdf(&doc, &PdfOptions::default()).expect("pdf");
                (doc, pdf)
            };
            let (with_record, with_pdf) = compile(marked);
            let (without, without_pdf) = compile(bare);
            assert_eq!(
                with_record.pages().len(),
                without.pages().len(),
                "{case}: page count"
            );
            let (a, b) = (printed(&with_record), printed(&without));
            assert!(
                a.runs
                    .iter()
                    .any(|run| run.text.trim().parse::<u32>().is_ok()),
                "{case}: a folio prints"
            );
            assert_eq!(
                format!("{:?}", a.runs),
                format!("{:?}", b.runs),
                "{case}: text runs"
            );
            assert_eq!(
                format!("{:?}", a.rules),
                format!("{:?}", b.rules),
                "{case}: rules"
            );
            assert_eq!(a.pictures.len(), b.pictures.len(), "{case}: pictures");
            if let (Some(a), Some(b)) = (
                common::pdftotext(&with_pdf, &["-layout"]),
                common::pdftotext(&without_pdf, &["-layout"]),
            ) {
                assert_eq!(a, b, "{case}: extracted PDF text");
            }
        }
    }
}

#[test]
fn top_outer_first_folio_on_a_chapter_opening_is_the_centred_footer() {
    use quire_core::model::PageNumberPosition::TopOuter;

    let work = work_of(vec![chapter(1, "Dawn", 6)], AssetStore::default());
    let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
        b.toc.enabled = false;
        b.layout.page_number_position = TopOuter;
        b.layout.running_headers = true;
    }) else {
        return;
    };
    let opening = printed(&doc)
        .find("Dawn", layout.chapter_title_size_pt)
        .page;
    let folio = diag.first_folio.expect("first folio");
    assert_eq!(folio.page, opening + 1);
    let b = folio.bounds;
    assert!(b.top > 0.8, "{b:?}");
    assert!((b.left + b.width / 2.0 - 0.5).abs() < 0.05, "{b:?}");
}

/// A title page whose words take three small pages.
pub(super) fn three_page_title(b: &mut PhysicalBook) {
    b.toc.enabled = false;
    b.layout.include_title_page = true;
    b.layout.trim_width_mm = 74.0;
    b.layout.trim_height_mm = 105.0;
    b.title = "A distant shore ".repeat(16);
    b.subtitle = Some("Along the coast ".repeat(16));
    b.author_line = Some("A travelling author ".repeat(12));
}

#[test]
fn first_folio_follows_a_title_that_spans_several_pages() {
    let work = work_of(vec![chapter(1, "Dawn", 1)], AssetStore::default());
    let Some((doc, diag, layout)) = compile_with_diagnostics(&work, three_page_title) else {
        return;
    };
    let opening = printed(&doc)
        .find("Dawn", layout.chapter_title_size_pt)
        .page;
    assert!(
        opening >= 3,
        "exercise a title spanning at least three pages"
    );
    assert_eq!(diag.first_folio.expect("first folio").page, opening + 1);
}

#[test]
fn first_folio_skips_an_added_page_before_the_first_chapter() {
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::model::{AddedPage, AddedPageKind, AddedPagePosition};

    let work = work_of(vec![chapter(1, "Dawn", 2)], AssetStore::default());
    let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
        b.toc.enabled = false;
        b.layout.added_pages = vec![AddedPage {
            id: "ded-1".into(),
            name: "Dedication".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::BeforeTitle,
            heading: None,
            text: Some("For the binders".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            starts_on: Default::default(),
            list_in_contents: false,
            enabled: true,
        }];
    }) else {
        return;
    };
    let added = diag
        .special_pages
        .iter()
        .find(|m| m.kind == SpecialPageKind::AddedPage)
        .expect("added page")
        .page;
    let opening = printed(&doc)
        .find("Dawn", layout.chapter_title_size_pt)
        .page;
    assert!(added <= opening, "the added page precedes the chapter");
    assert_eq!(diag.first_folio.expect("first folio").page, opening + 1);
}

#[test]
fn imported_pdf_diagnostics_report_no_printed_positions() {
    use quire_core::diagnostics::analyze_pdf_document;
    use quire_core::model::PdfSourceInfo;

    let info: PdfSourceInfo = serde_json::from_value(serde_json::json!({
        "page_count": 12,
        "page_width_mm": 148.0,
        "page_height_mm": 210.0,
    }))
    .expect("pdf info");
    let work = work_of(vec![chapter(1, "Dawn", 1)], AssetStore::default());
    let book = Project::from_work(work).volumes[0].clone();
    let diag = analyze_pdf_document(&info, &book, &book.imposition, &[]);
    assert!(diag.first_folio.is_none());
    assert!(diag.short_trailing_pages.iter().all(|t| t.bounds.is_none()));
}

#[test]
fn short_trailing_page_bounds_enclose_exactly_the_trailing_lines() {
    use quire_core::model::ChapterStart;

    let chapters = (1..=10)
        .map(|id| chapter(id, &format!("Part {id}"), id as usize + 2))
        .collect();
    let work = work_of(chapters, AssetStore::default());
    let Some((doc, diag, layout)) = compile_with_diagnostics(&work, |b| {
        b.toc.enabled = false;
        b.layout.trim_width_mm = 105.0;
        b.layout.trim_height_mm = 148.0;
        b.layout.chapter_start = ChapterStart::NextPage;
    }) else {
        return;
    };
    let p = printed(&doc);
    let h = layout.trim_height_mm * MM;
    let top = layout.margin_top_mm * MM;
    let bottom = (layout.trim_height_mm - layout.margin_bottom_mm) * MM;
    let mut heights: Vec<(usize, f64)> = Vec::new();
    for tail in &diag.short_trailing_pages {
        let b = tail.bounds.expect("trailing bounds");
        let lines = p.body_lines(tail.page - 1, layout.font_size_pt, top - 1.5);
        let lines: Vec<_> = lines.iter().filter(|l| l.0 <= bottom + 3.0).collect();
        assert_eq!(lines.len(), tail.trailing_lines, "{tail:?}");
        for run in lines.iter().flat_map(|l| &l.2) {
            assert!(
                contains(&b, &layout, run.x, run.y, 1.0)
                    && contains(&b, &layout, run.x + run.width, run.y, 1.0),
                "{run:?} outside {b:?}"
            );
        }
        // The box starts at the first line's ascender, which may rise above the text block's
        // top edge by less than one body size.
        assert!(b.top * h >= top - layout.font_size_pt, "{b:?}");
        heights.push((tail.trailing_lines, b.height));
    }
    heights.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    assert!(
        heights.first().map(|f| f.0) != heights.last().map(|l| l.0),
        "exercise short endings of different lengths: {heights:?}"
    );
    for pair in heights.windows(2) {
        if pair[0].0 < pair[1].0 {
            assert!(pair[0].1 < pair[1].1, "{heights:?}");
        }
    }
}

#[test]
fn same_page_chapter_ranges_and_running_heads_follow_the_printed_breaks() {
    use quire_core::model::{ChapterStart, PageNumberPosition};

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let chapters = (1..=24)
        .map(|id| {
            let mut ch = chapter(
                id,
                &format!("Section {id}"),
                if id % 6 == 0 { 9 } else { 0 },
            );
            ch.blocks
                .push(Block::paragraph(vec![Inline::Text(format!("End{id}"))]));
            ch
        })
        .collect();
    let work = work_of(vec![part(100, "Book One", chapters)], AssetStore::default());
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.chapter_start = ChapterStart::SamePage;
    book.layout.running_headers = true;
    book.layout.running_head_recto = RunningHeadRecto::PartAndChapter;
    book.layout.page_number_position = PageNumberPosition::TopOuter;
    book.toc.enabled = true;
    let library = new_library();
    for (style, label) in [
        (ChapterHeadingStyle::Centered, ChapterLabelMode::None),
        (
            ChapterHeadingStyle::Ornamental,
            ChapterLabelMode::LabeledRoman,
        ),
    ] {
        book.layout.chapter_heading_style = style;
        book.layout.chapter_label_mode = label;
        let (doc, diag, _) = compile_document_with_library(
            &work,
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            &book.imposition,
        )
        .expect("compile");
        let p = printed(&doc);
        let heads = p.heads(&book.layout);
        let mut previous_end = 0;
        let mut fresh = 0;
        let mut shared = 0;
        for ch in &diag.chapters {
            let start = p.find(&ch.title, book.layout.chapter_title_size_pt).page + 1;
            let end = p
                .find(&format!("End{}", ch.node_id.0), book.layout.font_size_pt)
                .page
                + 1;
            assert_eq!(
                (ch.start_page, ch.end_page),
                (start, end),
                "{style:?}: {ch:?}"
            );
            assert!(ch.trailing_lines > 0, "{style:?}: {ch:?}");
            if start > previous_end {
                fresh += 1;
                assert!(
                    !heads.iter().any(|r| r.page + 1 == start),
                    "running head over {ch:?}"
                );
                let bottom = (book.layout.trim_height_mm - book.layout.margin_bottom_mm) * MM;
                assert!(
                    p.runs.iter().any(|r| r.page + 1 == start
                        && r.y > bottom
                        && r.text == start.to_string()),
                    "opening folio missing for {ch:?}"
                );
            } else {
                shared += 1;
            }
            for page in start + 1..=end {
                let expected = if page % 2 == 0 {
                    &book.title
                } else {
                    &ch.title
                };
                assert!(
                    heads
                        .iter()
                        .any(|r| r.page + 1 == page && r.text.contains(expected)),
                    "missing continuation head on {page} for {ch:?}"
                );
            }
            previous_end = end;
        }
        assert!(
            fresh > 1 && shared > 0,
            "exercise both flowing and page-top headings"
        );
    }
}

/// The recto head names the chapter, the part and chapter, or the book; the verso always names
/// the book; and size, case, slant, and tracking follow the layout.
#[test]
fn running_heads_follow_recto_mode_case_slant_size_and_tracking() {
    let work = work_of(
        vec![part(10, "Book One", vec![chapter(11, "Arrival", 30)])],
        AssetStore::default(),
    );
    for (recto, want) in [
        (RunningHeadRecto::Chapter, vec!["Arrival", "Craft Book"]),
        (
            RunningHeadRecto::PartAndChapter,
            vec!["Book One · Arrival", "Craft Book"],
        ),
        (RunningHeadRecto::Book, vec!["Craft Book"]),
    ] {
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.running_headers = true;
            b.layout.running_head_recto = recto;
        }) else {
            return;
        };
        let p = printed(&doc);
        assert_eq!(head_texts(&p, &layout), want, "{recto:?}");
        assert!(
            p.heads(&layout)
                .iter()
                .all(|r| r.italic && (r.size - 8.0).abs() < 0.01),
            "{recto:?}: heads print italic at the default 8pt"
        );
    }

    let styled = |tracking: f64| {
        compile(&work, |b| {
            b.layout.running_headers = true;
            b.layout.running_head_case = TextCase::Uppercase;
            b.layout.running_head_italic = false;
            b.layout.running_head_size_pt = 9.5;
            b.layout.running_head_tracking_em = tracking;
        })
    };
    let Some((doc, layout)) = styled(0.0) else {
        return;
    };
    let plain = printed(&doc);
    assert_eq!(head_texts(&plain, &layout), vec!["ARRIVAL", "CRAFT BOOK"]);
    for run in plain.heads(&layout) {
        assert!(!run.italic && (run.size - 9.5).abs() < 0.01, "{run:?}");
    }
    let (doc, layout) = styled(0.2).unwrap();
    let tracked = printed(&doc);
    let width = |p: &Printed| {
        p.heads(&layout)
            .iter()
            .find(|r| r.text.contains("ARRIVAL"))
            .map(|r| r.width)
            .unwrap()
    };
    let gain = width(&tracked) - width(&plain);
    let expected = 0.2 * 9.5 * ("ARRIVAL".len() as f64 - 1.0);
    assert!(
        gain >= expected * 0.9,
        "tracking widens the head: +{gain:.2}pt"
    );

    let long_title =
        "An Uncommonly Long Chapter Title That Could Never Fit Inside One Running Head";
    let long = work_of(vec![chapter(1, long_title, 30)], AssetStore::default());
    let (doc, layout) = compile(&long, |b| b.layout.running_headers = true).unwrap();
    let p = printed(&doc);
    let column_right =
        (layout.trim_width_mm - layout.margin_inner_mm.min(layout.margin_outer_mm)) * MM;
    let heads: Vec<&Run> = p
        .heads(&layout)
        .into_iter()
        .filter(|r| r.text.contains("Uncommonly"))
        .collect();
    assert!(!heads.is_empty());
    for run in heads {
        assert!(
            run.clipped || run.x + run.width - run.hanging <= column_right + 0.5,
            "a long head stays inside the text block: {run:?}"
        );
    }
}

/// The space after a chapter heading and the gap between the label and the title move the
/// printed text by exactly the amounts set.
#[test]
fn chapter_spacing_moves_the_opening_by_the_set_amounts() {
    let work = work_of(vec![chapter(1, "Opening", 3)], AssetStore::default());
    let measure = |after: f64, gap: f64| {
        let (doc, layout) = compile(&work, |b| {
            b.layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
            b.layout.chapter_after_space_mm = after;
            b.layout.chapter_ornament_gap_mm = gap;
        })?;
        let p = printed(&doc);
        let title = p.find("Opening", layout.chapter_title_size_pt).clone();
        let label = p
            .runs
            .iter()
            .find(|r| r.page == title.page && r.text.contains("CHAPTER"))
            .unwrap()
            .y;
        let body = p.body_lines(title.page, layout.font_size_pt, title.y)[0].0;
        Some((label, title.y, body))
    };
    let Some(base) = measure(8.0, 2.5) else {
        return;
    };
    let after = measure(18.0, 2.5).unwrap();
    let gap = measure(8.0, 12.5).unwrap();
    let ten_mm = 10.0 * MM;
    assert!(
        ((after.2 - after.1) - (base.2 - base.1) - ten_mm).abs() < 0.5,
        "after-space: {base:?} -> {after:?}"
    );
    assert!(
        ((gap.1 - gap.0) - (base.1 - base.0) - ten_mm).abs() < 0.5,
        "label gap: {base:?} -> {gap:?}"
    );
    assert!(
        ((gap.2 - gap.1) - (base.2 - base.1)).abs() < 0.5,
        "the label gap leaves the space after the title alone"
    );
}

/// The heading gap is the space printed between the parts of the heading, measured between their
/// edges: the art's edge and the line box of the title (0.72 em above its baseline, 0.28 em
/// below), the label's line box and the title's, the title's and the Ornamental rule.
#[test]
fn chapter_heading_gap_prints_the_set_space_between_art_label_title_and_rule() {
    let mut assets = AssetStore::default();
    let orn = assets.insert("orn", "image/png", common::make_png(400, 100));
    let work = work_of(vec![chapter(1, "Opening", 3)], assets);
    let tolerance = 0.25;
    for position in [
        ChapterHeadingOrnamentPosition::Above,
        ChapterHeadingOrnamentPosition::Below,
    ] {
        for gap_mm in [1.0, 6.0] {
            let Some((doc, layout)) = compile(&work, |b| {
                b.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
                b.layout.chapter_label_mode = ChapterLabelMode::Number;
                b.layout.chapter_heading_ornament_asset = Some(orn.clone());
                b.layout.chapter_heading_ornament_position = position;
                b.layout.chapter_heading_ornament_height_mm = 8.0;
                b.layout.chapter_ornament_gap_mm = gap_mm;
            }) else {
                return;
            };
            let p = printed(&doc);
            let title = p.find("Opening", layout.chapter_title_size_pt);
            let title_top = title.y - 0.72 * title.size;
            let title_bottom = title.y + 0.28 * title.size;
            let label = p
                .runs
                .iter()
                .find(|r| r.page == title.page && r.text == "1")
                .expect("label");
            let pic = p
                .pictures
                .iter()
                .find(|i| i.page == title.page)
                .expect("art");
            let want = gap_mm * MM;
            let mut gaps = vec![("label to title", title_top - (label.y + 0.28 * label.size))];
            match position {
                ChapterHeadingOrnamentPosition::Above => {
                    gaps.push((
                        "art to label",
                        label.y - 0.72 * label.size - (pic.y + pic.height),
                    ));
                    let rule = p
                        .rules
                        .iter()
                        .find(|r| r.page == title.page && r.y > title.y)
                        .expect("rule");
                    gaps.push(("title to rule", rule.y - title_bottom));
                }
                _ => gaps.push(("title to art", pic.y - title_bottom)),
            }
            for (what, got) in gaps {
                assert!(
                    (got - want).abs() < tolerance,
                    "{position:?}, gap {gap_mm} mm: {what} prints {:.2} mm",
                    got / MM
                );
            }
        }
    }
}

const WIDE_SVG: &str = r##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><rect width="200" height="100" fill="#2F5D3A"/></svg>"##;
const TALL_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200"><rect width="100" height="200" fill="#2F5D3A"/></svg>"##;

/// An ornament printed behind the heading sits centered behind the label and title at the set
/// height (up to 60 mm), prints at the set opacity in both raster and SVG form, keeps the
/// ornamental rule, and never reaches the opening text.
#[test]
fn behind_ornament_prints_faded_behind_the_heading_and_clear_of_the_text() {
    let cases: [(&str, &str, Vec<u8>, f64, f64); 5] = [
        ("png", "image/png", common::make_png(400, 200), 30.0, 0.4),
        (
            "png opaque",
            "image/png",
            common::make_png(400, 200),
            30.0,
            1.0,
        ),
        (
            "svg",
            "image/svg+xml",
            WIDE_SVG.as_bytes().to_vec(),
            30.0,
            0.4,
        ),
        (
            "svg opaque",
            "image/svg+xml",
            WIDE_SVG.as_bytes().to_vec(),
            30.0,
            1.0,
        ),
        (
            "tall svg",
            "image/svg+xml",
            TALL_SVG.as_bytes().to_vec(),
            60.0,
            0.25,
        ),
    ];
    for (name, mime, bytes, height_mm, opacity) in cases {
        let mut assets = AssetStore::default();
        let orn = assets.insert("orn", mime, bytes);
        let work = work_of(vec![chapter(1, "Opening", 3)], assets);
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
            b.layout.chapter_label_mode = ChapterLabelMode::Number;
            b.layout.chapter_heading_ornament_asset = Some(orn);
            b.layout.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Behind;
            b.layout.chapter_heading_ornament_height_mm = height_mm;
            b.layout.chapter_heading_ornament_opacity = opacity;
        }) else {
            return;
        };
        let p = printed(&doc);
        let title = p.find("Opening", layout.chapter_title_size_pt);
        let pictures: Vec<&Picture> = p.pictures.iter().filter(|i| i.page == title.page).collect();
        assert_eq!(pictures.len(), 1, "{name}");
        let pic = pictures[0];
        let bottom = pic.y + pic.height;
        assert!(
            (pic.height - height_mm * MM).abs() < 0.5,
            "{name}: {:.2}pt",
            pic.height
        );
        let label = p
            .runs
            .iter()
            .find(|r| r.page == title.page && r.text == "1")
            .expect("label");
        for (what, y) in [("title", title.y), ("label", label.y)] {
            assert!(
                y > pic.y && y < bottom,
                "{name}: the {what} sits on the ornament"
            );
        }
        let body = p.body_lines(title.page, layout.font_size_pt, title.y)[0].0;
        assert!(
            body - layout.font_size_pt >= bottom,
            "{name}: text starts below the ornament"
        );
        assert!(
            p.rules
                .iter()
                .any(|r| r.page == title.page && r.y > title.y && r.y < body),
            "{name}: the ornamental rule stays"
        );

        match &pic.kind {
            ImageKind::Raster(raster) => {
                let rgba = image::load_from_memory(raster.data()).unwrap().to_rgba8();
                let max_alpha = rgba.pixels().map(|px| px.0[3]).max().unwrap();
                assert_eq!(max_alpha, (opacity * 255.0).round() as u8, "{name}");
            }
            ImageKind::Svg(svg) => {
                let text = std::str::from_utf8(svg.data()).unwrap();
                assert_eq!(
                    text.contains(&format!("opacity=\"{opacity:.3}\"")),
                    opacity < 1.0,
                    "{name}: {text}"
                );
            }
            ImageKind::Pdf(_) => panic!("{name}: unexpected PDF ornament"),
        }
    }
}

/// The accent ink reaches exactly its targets: headings and labels, the typographic drop cap,
/// ornamental rules, and running heads. Body text stays black, and without an accent nothing
/// changes color.
#[test]
fn accent_ink_reaches_exactly_its_targets() {
    let work = work_of(vec![chapter(1, "Opening", 30)], AssetStore::default());
    let all = AccentTargets {
        headings: true,
        drop_cap: true,
        rules: true,
        running_head: true,
    };
    let none = AccentTargets {
        headings: false,
        drop_cap: false,
        rules: false,
        running_head: false,
    };
    let cases = [
        (Some(ACCENT), all),
        (Some(ACCENT), none),
        (Some(ACCENT), AccentTargets::default()),
        (
            Some(ACCENT),
            AccentTargets {
                drop_cap: false,
                running_head: true,
                ..none
            },
        ),
        (None, all),
    ];
    for (accent, targets) in cases {
        let Some((doc, layout)) = compile(&work, |b| {
            b.layout.accent_color = accent.map(str::to_string);
            b.layout.accent_targets = targets;
            b.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
            b.layout.chapter_label_mode = ChapterLabelMode::Number;
            b.layout.running_headers = true;
            b.layout.drop_cap = DropCapStyle::Typographic {
                font_family: None,
                lines: 3,
                gap_mm: 1.5,
            };
        }) else {
            return;
        };
        let p = printed(&doc);
        let inked = |on: bool| {
            if on && accent.is_some() {
                ACCENT
            } else {
                "#000000"
            }
        };
        let case = format!("{accent:?} {targets:?}");
        let title = p.find("Opening", layout.chapter_title_size_pt);
        assert_eq!(title.fill, inked(targets.headings), "{case}: title");
        let label = p
            .runs
            .iter()
            .find(|r| r.page == title.page && r.text == "1")
            .unwrap();
        assert_eq!(label.fill, inked(targets.headings), "{case}: label");
        let cap = p
            .runs
            .iter()
            .find(|r| r.size > layout.font_size_pt * 1.5 && r.text == "T")
            .unwrap();
        assert_eq!(cap.fill, inked(targets.drop_cap), "{case}: drop cap");
        let rule = p
            .rules
            .iter()
            .find(|r| r.page == title.page)
            .expect("ornamental rule");
        assert_eq!(rule.stroke, inked(targets.rules), "{case}: rule");
        let heads = p.heads(&layout);
        assert!(!heads.is_empty());
        for head in heads {
            assert_eq!(head.fill, inked(targets.running_head), "{case}: {head:?}");
        }
        let body = p.body_lines(title.page, layout.font_size_pt, title.y);
        for (_, text, runs) in &body {
            for run in runs {
                assert_eq!(run.fill, "#000000", "{case}: body text {text:?}");
            }
        }
    }
}

/// Preformatted text without a monospace font raises one informational note; choosing a
/// monospace font, or a book without preformatted text, raises none.
#[test]
fn preformatted_text_without_monospace_font_raises_one_informational_note() {
    use quire_core::diagnostics::WarningDetail;
    use quire_core::session::TypographyPatch;
    let code = Block::Preformatted {
        content: vec![Inline::Text("let x = 1;".into())],
        language: None,
    };
    for (blocks, mono, expected) in [
        (vec![code.clone()], None, 1),
        (vec![code], Some(BODY), 0),
        (prose(1), None, 0),
    ] {
        let work = work_of(
            vec![node(1, NodeKind::Chapter, "Opening", blocks)],
            AssetStore::default(),
        );
        let Some(mut session) = common::make_session(work, true) else {
            return;
        };
        if let Some(font) = mono {
            session
                .set_typography(
                    1,
                    TypographyPatch {
                        monospace_font: Some(Some(font.into())),
                        ..Default::default()
                    },
                )
                .unwrap();
        }
        let diag = session.compile_and_inspect(1).unwrap();
        let notes: Vec<_> = diag
            .structured_warnings
            .iter()
            .filter(|w| {
                matches!(
                    w.detail,
                    Some(WarningDetail::PreformattedWithoutMonospaceFont)
                )
            })
            .collect();
        assert_eq!(
            notes.len(),
            expected,
            "{mono:?}: {:?}",
            diag.structured_warnings
        );
        assert!(notes.iter().all(|w| w.is_informational()));
    }
}

#[test]
fn half_title_without_heading_prints_book_title_in_compile_and_preview() {
    use quire_core::model::{AddedPage, AddedPageKind, AddedPagePosition};
    use quire_core::typeset::{PreviewFormat, preview_added_page};

    let mut work = work_of(vec![chapter(1, "Opening", 2)], AssetStore::default());
    work.metadata.title = "The Golden Bough".into();
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.title = "The Golden Bough".into();
    let half_title = AddedPage {
        id: "ht-1".into(),
        name: "Half Title".into(),
        kind: AddedPageKind::HalfTitle,
        position: AddedPagePosition::BeforeTitle,
        heading: None,
        text: None,
        source: None,
        asset_id: None,
        framing: Default::default(),
        starts_on: Default::default(),
        list_in_contents: false,
        enabled: true,
    };
    book.layout.added_pages = vec![half_title.clone()];

    let (doc, _, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile with half-title");
    let p1_text: String = common::extract_frame_lines(&doc.pages()[0].frame, 0.0, 700.0)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        p1_text.contains("The Golden Bough") && !p1_text.contains("Half Title"),
        "half-title without heading must print book title, got: {p1_text:?}"
    );

    let prev = preview_added_page(
        &work,
        &book,
        &half_title,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        PreviewFormat::Svg,
        Default::default(),
    )
    .expect("preview half-title");
    let svg = prev.svgs.join("\n");
    assert!(
        !svg.contains("Half Title"),
        "preview_added_page must not print fallback label 'Half Title'"
    );
}

#[test]
fn running_head_truncation_emits_ellipsis_and_structured_warning() {
    use quire_core::diagnostics::WarningDetail;

    let long_title = "An Uncommonly Long Chapter Title That Could Never Fit Inside One Narrow Running Head Even After Shrinking";
    let work = work_of(vec![chapter(1, long_title, 30)], AssetStore::default());
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.include_title_page = false;
    book.layout.trim_width_mm = 115.0;
    book.layout.running_headers = true;
    book.layout.running_head_recto = RunningHeadRecto::Chapter;
    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile truncated head");

    let p = printed(&doc);
    let recto_heads: Vec<&Run> = p
        .heads(&book.layout)
        .into_iter()
        .filter(|r| r.text.contains("Uncommonly"))
        .collect();
    assert!(!recto_heads.is_empty());
    assert!(
        recto_heads.iter().all(|r| r.text.ends_with('…')),
        "truncated running head must end with ellipsis: {recto_heads:?}"
    );
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::RunningHeadTruncated { count, sample })
                if *count == 1 && sample.contains("Uncommonly")
        )),
        "expected RunningHeadTruncated warning: {:?}",
        diag.structured_warnings
    );
}

#[test]
fn chapter_running_heads_do_not_cross_into_the_next_part_introduction() {
    use quire_core::model::PageNumberPosition::{BottomCenter, TopOuter};

    let intro_part = LiteraryNode {
        id: NodeId(10),
        kind: NodeKind::Part,
        title: "Book Two".into(),
        blocks: prose(30),
        children: vec![chapter(11, "Arrival", 30)],
    };
    let work = work_of(
        vec![
            part(8, "Book One", vec![chapter(9, "Departure", 1)]),
            intro_part,
        ],
        AssetStore::default(),
    );
    for (mode, position, chapter_head) in [
        (RunningHeadRecto::Chapter, TopOuter, "Arrival"),
        (
            RunningHeadRecto::PartAndChapter,
            BottomCenter,
            "Book Two · Arrival",
        ),
        (RunningHeadRecto::Book, TopOuter, "Craft Book"),
    ] {
        let Some((doc, layout)) = compile(&work, |b| {
            b.toc.enabled = false;
            b.layout.running_headers = true;
            b.layout.running_head_recto = mode;
            b.layout.page_number_position = position;
        }) else {
            return;
        };
        let p = printed(&doc);
        let arrival = p.find("Arrival", layout.chapter_title_size_pt).page;
        let heads = p.heads(&layout);
        let intro: Vec<_> = heads.iter().filter(|r| r.page < arrival).collect();
        if mode == RunningHeadRecto::Book {
            assert!(intro.iter().any(|r| r.text.contains("Craft Book")));
        } else {
            assert!(
                intro.iter().all(|r| r.text == (r.page + 1).to_string()),
                "{mode:?}: {intro:?}"
            );
        }
        if position == TopOuter {
            assert!(intro.iter().any(|r| r.text == (r.page + 1).to_string()));
        }
        assert!(
            heads
                .iter()
                .any(|r| r.page > arrival && r.text.contains(chapter_head)),
            "missing {chapter_head:?} after chapter opens"
        );
    }
}

#[test]
fn first_line_lead_in_handles_styled_inlines_footnotes_and_cjk_without_splitting_early() {
    let styled_para = Block::paragraph(vec![
        Inline::Text("Opening ".into()),
        Inline::Emphasis(vec![Inline::Text("italic phrases".into())]),
        Inline::Text(" and ".into()),
        Inline::Strong(vec![Inline::Text("bold words".into())]),
        Inline::Footnote(vec![Inline::Text("lowercase note".into())]),
        Inline::Text(
            " continue smoothly across the first line and spill cleanly onto the second and third lines of prose in the chapter."
                .into(),
        ),
    ]);
    let work = work_of(
        vec![node(1, NodeKind::Chapter, "Styled", vec![styled_para])],
        AssetStore::default(),
    );
    let Some((doc, layout)) = compile(&work, |b| {
        b.layout.opening_lead_in = OpeningLeadIn::FirstLine;
        b.layout.opening_lead_in_style = OpeningLeadInStyle::Uppercase;
    }) else {
        return;
    };
    let p = printed(&doc);
    let title = p.find("Styled", layout.chapter_title_size_pt);
    let body = p.body_lines(title.page, layout.font_size_pt, title.y);
    assert!(body.len() >= 2, "expected wrapped lines: {body:#?}");
    let first_line = &body[0].1;
    assert!(
        first_line.contains("OPENING")
            && first_line.contains("ITALIC PHRASES")
            && first_line.contains("BOLD WORDS"),
        "FirstLine lead-in must style across italic and bold runs without stopping early: {first_line:?}"
    );
    // Footnote body must remain lowercase (not uppercased by `lead`).
    let all_text: String = p
        .runs
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        all_text.contains("lowercase note"),
        "footnote text must not be uppercased by lead-in: {all_text:?}"
    );

    // Unspaced Japanese prose under FirstLine + BoldUppercase must style ONLY line 1, not the
    // whole paragraph as a single word.
    let mut ja_work = work_of(
        vec![node(
            1,
            NodeKind::Chapter,
            "一",
            vec![Block::paragraph(vec![Inline::Text(
                "吾輩は猫である名前はまだ無いどこで生れたかとんと見当がつかぬ何でも薄暗いじめじめした所でニャーニャー泣いていた事だけは記憶している吾輩はここで始めて人間というものを見た。"
                    .into(),
            )])],
        )],
        AssetStore::default(),
    );
    ja_work.metadata.language = Some("ja".into());
    if let Some((ja_doc, ja_layout)) = compile(&ja_work, |b| {
        b.layout.opening_lead_in = OpeningLeadIn::FirstLine;
        b.layout.opening_lead_in_style = OpeningLeadInStyle::BoldUppercase;
    }) {
        let jp = printed(&ja_doc);
        let jtitle = jp.find("一", ja_layout.chapter_title_size_pt);
        let jbody = jp.body_lines(jtitle.page, ja_layout.font_size_pt, jtitle.y);
        assert!(jbody.len() >= 2, "expected wrapped CJK lines: {jbody:#?}");
        assert!(
            jbody[0].2.iter().all(|r| r.bold),
            "first CJK line should be bolded: {:?}",
            jbody[0]
        );
        assert!(
            jbody[1].2.iter().all(|r| !r.bold),
            "second CJK line must NOT be bolded as one giant word: {:?}",
            jbody[1]
        );
    }
}

#[test]
fn drawn_small_caps_and_oversized_wrapped_chapter_title_emit_structured_warnings() {
    use quire_core::diagnostics::WarningDetail;

    let work = work_of(
        vec![chapter(
            1,
            "An Extraordinarily Long Thirty Six Point Chapter Title Wrapping Past Sink",
            3,
        )],
        AssetStore::default(),
    );
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.layout.include_title_page = false;
    book.layout.chapter_title_size_pt = 36.0;
    book.layout.chapter_top_space_mm = 14.0;
    book.layout.chapter_title_case = TextCase::SmallCaps;
    let (_, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile large small-caps title");
    assert!(
        diag.structured_warnings.iter().any(|w| {
            w.is_informational()
                && matches!(&w.detail, Some(WarningDetail::DrawnSmallCaps { font_family }) if font_family == BODY)
        }),
        "expected informational DrawnSmallCaps notice: {:?}",
        diag.structured_warnings
    );
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ChapterTitleExceedsSink { count, .. }) if *count == 1
        )),
        "expected ChapterTitleExceedsSink warning: {:?}",
        diag.structured_warnings
    );
}

#[test]
fn authorless_title_page_does_not_repeat_book_title_and_default_toc_title_localizes() {
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Solitary Chronicle".into(),
            authors: Vec::new(),
            language: Some("pt-BR".into()),
            identifier: None,
        },
        tree: vec![chapter(1, "Abertura", 2)],
        ..Default::default()
    };
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let mut book = Project::from_work(work.clone()).volumes[0].clone();
    book.author_line = None;
    book.layout.include_title_page = true;
    book.toc.enabled = true;

    let lines = quire_core::typeset::resolve_title_page_lines(&work, &book);
    assert_eq!(lines.author, None);

    let (doc, _, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile authorless pt-BR book");
    let title_lines = common::extract_frame_lines(&doc.pages()[0].frame, 0.0, 700.0);
    let title_hits = title_lines
        .iter()
        .filter(|l| l.text.contains("Solitary Chronicle"))
        .count();
    assert_eq!(
        title_hits, 1,
        "authorless title page must print book title once, not twice: {title_lines:#?}"
    );
    let all_pages_text: String = doc
        .pages()
        .iter()
        .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 700.0))
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_pages_text.contains("Sumário"),
        "pt-BR default TOC title must localize to 'Sumário': {all_pages_text}"
    );

    // Explicitly customized TOC title must take precedence over language default.
    work.metadata.language = Some("pt-BR".into());
    book.toc.title = "Índice Especial".into();
    let (doc_custom, _, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile custom TOC title");
    let custom_text: String = doc_custom
        .pages()
        .iter()
        .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 700.0))
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(custom_text.contains("Índice Especial"));
}

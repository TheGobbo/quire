//! What opens the containers and chapters of a volume, and how the contents list them.

use super::*;
use crate::model::PhysicalBook;

/// A part whose own text is in the first volume and whose chapters are in the second.
fn part_split_after_its_introduction() -> Project {
    let prose = |s: &str| vec![Block::paragraph(text(s))];
    let tree = vec![
        node(
            10,
            NodeKind::Part,
            prose("The part begins."),
            vec![node(1, NodeKind::Chapter, prose("One."), Vec::new())],
        ),
        node(2, NodeKind::Chapter, prose("Two."), Vec::new()),
    ];
    let mut project = Project::from_work(Work {
        tree,
        ..Default::default()
    });
    let layout = &mut project.volumes[0].layout;
    layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
    layout.running_headers = true;
    layout.divider_ornament.show_rule = false;
    layout.added_pages = vec![added_page(
        AddedPageKind::Epigraph,
        AddedPagePosition::AfterDivider {
            node_id: NodeId(10),
        },
        "The epigraph",
    )];
    let second = PhysicalBook {
        id: project.volumes[0].id + 1,
        node_ids: vec![NodeId(1), NodeId(2)],
        ..project.volumes[0].clone()
    };
    project.volumes[0].node_ids = vec![NodeId(10)];
    project.volumes.push(second);
    project
}

#[test]
fn a_part_whose_chapters_are_in_the_next_volume_still_opens_with_its_divider() {
    let project = part_split_after_its_introduction();
    let shown = |volume: &PhysicalBook| -> Vec<Vec<(String, String)>> {
        let mut args = book_args();
        args.scope = ExportScope::Volume;
        args.volume_id = Some(volume.id);
        let parts = export_parts_with(&project, &args);
        assert_well_formed(&parts);
        let document = part(&parts, "word/document.xml");
        sections(&document)
            .iter()
            .map(|(content, _)| {
                let line = |p: &Node<'_, '_>| (style_of(*p).to_string(), words(*p));
                content.iter().map(line).collect()
            })
            .collect()
    };
    let page = |lines: &[(&str, &str)]| -> Vec<(String, String)> {
        let line = |(style, words): &(&str, &str)| (style.to_string(), words.to_string());
        lines.iter().map(line).collect()
    };

    let first = shown(&project.volumes[0]);
    let divider = page(&[("QuireChapterDivider", "Title: 10")]);
    let at = first.iter().position(|section| *section == divider);
    let at = at.unwrap_or_else(|| panic!("no divider page: {first:?}"));
    assert_eq!(
        first[at + 1],
        page(&[("QuireGeneratedAdded", "The epigraph")])
    );
    assert_eq!(first[at + 2], page(&[("Normal", "The part begins.")]));

    let second = shown(&project.volumes[1]);
    let lines: Vec<&(String, String)> = second.iter().flatten().collect();
    assert!(lines.iter().all(|(_, words)| words != "The epigraph"));
    // The part has no page here. Its title opens with the first chapter, for the manuscript.
    let chapter = second
        .iter()
        .find(|section| section.iter().any(|(_, words)| words == "Title: 1"))
        .expect("chapter");
    assert_eq!(chapter[0], page(&[("QuirePart", "Title: 10")])[0]);
}

/// The divider look is a setting of the book, and the style still says what the title belongs to.
#[test]
fn a_divider_without_chapters_keeps_the_kind_of_its_node() {
    for (kind, style_id) in [
        (NodeKind::Part, "QuireChapterDivider"),
        (NodeKind::FrontMatter, "QuireFrontMatterDivider"),
        (NodeKind::BackMatter, "QuireBackMatterDivider"),
    ] {
        let mut project = part_split_after_its_introduction();
        project.work_mut().expect("literary").tree[0].kind = kind;
        let mut args = book_args();
        args.scope = ExportScope::Volume;
        let parts = export_parts_with(&project, &args);
        let document = part(&parts, "word/document.xml");
        let title = w_all(document.root_element(), "p")
            .find(|p| words(*p) == "Title: 10")
            .expect("title");
        assert_eq!(style_of(title), style_id);
        let p_pr = w_child(title, "pPr").expect("pPr");
        assert!(w_child(p_pr, "jc").is_none(), "the style centers it");
        let styles = part(&parts, "word/styles.xml");
        let p_pr = w_child(style(&styles, style_id), "pPr").expect("pPr");
        assert_eq!(w_val(p_pr, "jc"), Some("center"));
    }
}

#[test]
fn contents_of_full_depth_list_every_chapter_however_deep() {
    for level in [2_usize, 7, 9, 10, 14] {
        let project = book_with_a_chapter_at(level, vec![Block::paragraph(text("Deep."))]);
        let parts = export(&project);
        assert_well_formed(&parts);
        let document = part(&parts, "word/document.xml");
        let entries: Vec<(String, String)> = w_all(document.root_element(), "p")
            .filter(|p| w_all(*p, "hyperlink").next().is_some())
            .map(|p| (style_of(p).to_string(), words(p)))
            .collect();
        // Word counts no deeper than 9.
        let expected: Vec<(String, String)> = (1..=level)
            .map(|id| {
                let style_id = format!("QuireGeneratedToc{}", id.min(9));
                (style_id, format!("Title: {id}"))
            })
            .collect();
        assert_eq!(entries, expected);

        // Print has three levels, and the third holds every chapter below it.
        let styles = part(&parts, "word/styles.xml");
        let indent = |level: usize| {
            let p_pr = w_child(style(&styles, &format!("QuireGeneratedToc{level}")), "pPr");
            let ind = w_child(p_pr.expect("pPr"), "ind").expect("ind");
            ind.attribute((W, "left")).map(str::to_string)
        };
        for deeper in 4..=level.min(9) {
            assert_eq!(indent(deeper), indent(3));
        }
    }
}

/// Every part has a running head of its own, so the file has as many headers as parts.
#[test]
fn headers_and_footers_are_numbered_apart_and_without_gaps() {
    let count = 3_000;
    let tree = (0..count)
        .map(|i| {
            let prose = vec![Block::paragraph(text("Prose."))];
            let chapter = node(2 * i + 2, NodeKind::Chapter, prose, Vec::new());
            node(2 * i + 1, NodeKind::Part, Vec::new(), vec![chapter])
        })
        .collect();
    let project = Project::from_work(Work {
        tree,
        ..Default::default()
    });
    let parts = export(&with_layout(&project, |l| {
        l.running_headers = true;
        l.running_head_recto = RunningHeadRecto::PartAndChapter;
    }));
    let named = |stem: &str| -> usize {
        let of_kind = |name: &&String| name.starts_with(&format!("word/{stem}"));
        let found = parts.keys().filter(of_kind).count();
        for number in 1..=found {
            assert!(parts.contains_key(&format!("word/{stem}{number}.xml")));
        }
        found
    };
    assert!(named("header") >= count as usize);
    assert!(named("footer") > 0);
    let rels = part(&parts, "word/_rels/document.xml.rels");
    let ids: Vec<_> = rels
        .root_element()
        .children()
        .filter_map(|n| n.attribute("Id"))
        .collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
}

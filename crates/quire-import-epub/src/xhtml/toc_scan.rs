//! The scan of a spine document before lowering that `crate::toc_structure` reads: where each
//! TOC anchor sits in the document's content, how much direct body text comes before it, and
//! which kind the target declares. The built document stays in the cross-file cache, so its
//! spine turn does not build it again.

use std::collections::{BTreeMap, HashSet};

use quire_core::importer::ImportError;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog};
use quire_core::importer::postprocess::is_text_scene_break;
use quire_core::model::NodeKind;

use super::align::BookCss;
use super::dom::{Dom, NodeId, ROOT};
use super::footnotes::{CrossFileFootnotes, ScannedDoc};
use super::tags::{Tag, explicit_section_kind, mark};

/// One TOC anchor in a scanned document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AnchorFacts {
    /// Content items (non-blank text runs and images) before the anchor element starts.
    pub(crate) offset: u32,
    /// The items among them that are direct body text.
    pub(crate) prose_before: u32,
    /// `chapter`, `part`, `volume` or `book`, declared by `epub:type` on the element or on an
    /// element around it that starts at the same place.
    pub(crate) kind: Option<NodeKind>,
}

#[derive(Debug, Default)]
pub(crate) struct ScannedAnchors {
    /// The requested ids found in the document.
    pub(crate) anchors: BTreeMap<String, AnchorFacts>,
    /// The kind declared by the elements around the document's first content.
    pub(crate) opening_kind: Option<NodeKind>,
    /// Direct body text items in the whole document.
    pub(crate) prose_total: u32,
}

/// Builds `xhtml`, measures the anchors named in `ids`, and caches the built document for its
/// spine turn. Also returns whether the cache kept it; either way the document is charged once
/// (see [`CrossFileFootnotes`]).
pub(crate) fn scan_toc_anchors(
    xhtml: &str,
    path: &str,
    ids: &HashSet<&str>,
    css: &mut BookCss<'_>,
    cross: &mut CrossFileFootnotes,
    budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<(ScannedAnchors, bool), ImportError> {
    let doc = ScannedDoc::build(xhtml, path, css, budget, warnings)?;
    let scanned = measure_anchors(&doc.built.dom, ids);
    let cached = cross.store(path.to_string(), doc);
    Ok((scanned, cached))
}

#[derive(Clone, Copy, Default)]
struct Context {
    /// Inside a heading, a figure, a blockquote, or a `<pre>` that lowers to a preformatted
    /// block: text there is not direct body text.
    exempt: bool,
    /// Inside an `<ol>` or `<ul>`.
    in_list: bool,
    /// Inside a list item or a table, whose text joins one run: a `<pre>` there adds its lines
    /// to that run instead of lowering to a preformatted block.
    in_run: bool,
}

struct Open {
    start: u32,
    kind: Option<NodeKind>,
}

fn structural_kind(dom: &Dom, n: NodeId) -> Option<NodeKind> {
    explicit_section_kind(dom, n).filter(|k| {
        matches!(
            k,
            NodeKind::Chapter | NodeKind::Part | NodeKind::Volume | NodeKind::Book
        )
    })
}

/// Walks the document in reading order the way lowering does (no `<head>`, no pruned
/// elements). Direct body text is any non-blank text outside headings, figures (with their
/// captions), blockquotes and preformatted `<pre>` blocks, that is not a scene-break
/// marker; images count as content but not as body text.
pub(super) fn measure_anchors(dom: &Dom, ids: &HashSet<&str>) -> ScannedAnchors {
    enum Step {
        Enter(NodeId, Context),
        Leave,
    }
    let mut out = ScannedAnchors::default();
    let mut offset = 0u32;
    let mut open: Vec<Open> = Vec::new();
    let mut stack = vec![Step::Enter(ROOT, Context::default())];
    let mut opening_seen = false;
    while let Some(step) = stack.pop() {
        let (n, ctx) = match step {
            Step::Enter(n, ctx) => (n, ctx),
            Step::Leave => {
                open.pop();
                continue;
            }
        };
        let mut item = None;
        let mut inner = ctx;
        if dom.is_text(n) {
            let text = dom.text(n).trim();
            if !text.is_empty() {
                item = Some(!ctx.exempt && !is_text_scene_break(text));
            }
        } else if n == ROOT || dom.is_element(n) {
            if n != ROOT {
                let tag = dom.tag(n);
                if tag == Tag::Head || dom.pruned(n) {
                    continue;
                }
                if let Some(id) = dom.attr(n, "id")
                    && ids.contains(id)
                    && !out.anchors.contains_key(id)
                {
                    let kind = structural_kind(dom, n).or_else(|| {
                        open.iter()
                            .rev()
                            .take_while(|o| o.start == offset)
                            .find_map(|o| o.kind)
                    });
                    out.anchors.insert(
                        id.to_string(),
                        AnchorFacts {
                            offset,
                            prose_before: out.prose_total,
                            kind,
                        },
                    );
                }
                if matches!(tag, Tag::Img | Tag::Image | Tag::Svg) {
                    item = Some(false);
                }
                inner.exempt |= tag.heading_level().is_some()
                    || tag == Tag::Blockquote
                    || (tag == Tag::Pre && !ctx.in_run)
                    || dom.marked(n, mark::FIGURE);
                inner.in_list |= matches!(tag, Tag::Ol | Tag::Ul);
                inner.in_run |= tag == Tag::Table || (tag == Tag::Li && ctx.in_list);
                if tag != Tag::Svg {
                    open.push(Open {
                        start: offset,
                        kind: structural_kind(dom, n),
                    });
                    stack.push(Step::Leave);
                    let first = stack.len();
                    for c in dom.children(n) {
                        stack.push(Step::Enter(c, inner));
                    }
                    stack[first..].reverse();
                }
            } else {
                let first = stack.len();
                for c in dom.children(n) {
                    stack.push(Step::Enter(c, inner));
                }
                stack[first..].reverse();
            }
        }
        if let Some(is_prose) = item {
            if !opening_seen {
                opening_seen = true;
                out.opening_kind = open
                    .iter()
                    .rev()
                    .filter(|o| o.start == 0)
                    .find_map(|o| o.kind);
            }
            offset = offset.saturating_add(1);
            if is_prose {
                out.prose_total = out.prose_total.saturating_add(1);
            }
        }
    }
    out
}

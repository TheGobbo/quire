//! The importer side of [`crate::toc_structure`]: gathers its input from the TOC, the reading
//! order, and a scan of the documents that host a nested entry, then turns the roles it
//! returns into the fragment splits and containers each spine document lowers with, and into
//! the `StructureDecision` record (`DA-12`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek};

use zip::ZipArchive;

use quire_core::diagnostics::ImportSplitRule;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog};
use quire_core::importer::postprocess::{classify_node, is_toc_title, names_story_matter};
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, decode_xml_bytes, is_xhtml_media_type, read_zip_into,
};
use quire_core::importer::{
    ImportError, PreambleDecision, StructureDecision, StructurePolicy, TocResolution,
};
use quire_core::model::{LiteraryNode, NodeKind};

use crate::opf::{MAX_CONTAINER_TITLE_BYTES, OpfData, TocEntry, TocLink, truncate_utf8_bytes};
use quire_core::policy::MAX_CONTAINER_DEPTH;

use crate::toc_structure::{Anchor, Place, Role, TocInput, TocNode, TocStructure, resolve};
use crate::xhtml::{BookCss, CrossFileFootnotes, ScannedAnchors, scan_toc_anchors};

/// A container the TOC opened, as the tree builder nests nodes in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerNode {
    pub(crate) parent: Option<usize>,
    pub(crate) kind: NodeKind,
    pub(crate) title: String,
}

/// What the TOC decided for one spine document.
#[derive(Default)]
pub(crate) struct FileToc<'t> {
    /// Fragment ids that start a node, with their titles.
    pub(crate) frag_splits: HashMap<&'t str, &'t str>,
    /// `(container_id, self_container_id)` of the node each fragment starts.
    pub(crate) frag_containers: HashMap<&'t str, (Option<usize>, Option<usize>)>,
    /// An entry that starts a node points at the whole document.
    pub(crate) has_unfragmented_toc: bool,
    pub(crate) default_title: &'t str,
    pub(crate) default_container_id: Option<usize>,
    pub(crate) default_self_container_id: Option<usize>,
}

impl FileToc<'_> {
    /// Some entry starts a node in this document. A document that only holds in-text entries
    /// starts none: it continues the node, and the container, before it.
    pub(crate) fn starts_nodes(&self) -> bool {
        self.has_unfragmented_toc || !self.frag_splits.is_empty()
    }
}

pub(crate) struct TocPlan<'t> {
    /// Every spine document that a node-starting or in-text TOC entry points into.
    pub(crate) files: HashMap<&'t str, FileToc<'t>>,
    pub(crate) containers: Vec<ContainerNode>,
    structure: Option<TocStructure>,
}

/// The spine index of each reading-order XHTML document present in the archive (its first
/// occurrence).
pub(crate) fn spine_file_indices<'o>(
    opf: &'o OpfData,
    zip_index: &ZipIndex,
) -> HashMap<&'o str, usize> {
    let mut files = HashMap::new();
    for (i, idref) in opf.spine.iter().enumerate() {
        if let Some(item) = opf.manifest.get(idref)
            && is_xhtml_media_type(&item.media_type)
            && zip_index.resolve(&item.path).is_some()
        {
            files.entry(item.path.as_str()).or_insert(i);
        }
    }
    files
}

/// Scans the documents that host an entry with children, a nested fragment entry, or both a
/// whole-file entry and a fragment entry, for the facts the structure rules read. The last case
/// tells whether the fragment opens the file, which makes it an alias of the whole-file entry.
/// A flat TOC that links each file one way needs no scan.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_toc_files<R: Read + Seek>(
    entries: &[TocEntry],
    spine_files: &HashMap<&str, usize>,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    css: &mut BookCss<'_>,
    zip_budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    cross: &mut CrossFileFootnotes,
    warnings: &mut ImportWarningLog,
) -> Result<HashMap<usize, ScannedAnchors>, ImportError> {
    let mut scans = HashMap::new();
    let mut has_children = vec![false; entries.len()];
    for e in entries {
        if let Some(p) = e.parent {
            has_children[p] = true;
        }
    }
    fn link_file<'e>(
        e: &'e TocEntry,
        spine_files: &HashMap<&str, usize>,
    ) -> Option<(usize, &'e TocLink)> {
        let link = e.link.as_ref()?;
        let &file = spine_files.get(link.file_path.as_str())?;
        Some((file, link))
    }
    let whole_files: HashSet<usize> = entries
        .iter()
        .filter_map(|e| link_file(e, spine_files))
        .filter(|(_, link)| link.fragment().is_none())
        .map(|(file, _)| file)
        .collect();
    let mut files: BTreeMap<usize, (&str, HashSet<&str>)> = BTreeMap::new();
    for (i, e) in entries.iter().enumerate() {
        if let Some((file, link)) = link_file(e, spine_files)
            && (has_children[i]
                || (link.fragment().is_some()
                    && (e.parent.is_some() || whole_files.contains(&file))))
        {
            files
                .entry(file)
                .or_insert_with(|| (link.file_path.as_str(), HashSet::new()));
        }
    }
    for e in entries {
        if let Some((file, link)) = link_file(e, spine_files)
            && let Some(frag) = link.fragment()
            && let Some((_, ids)) = files.get_mut(&file)
        {
            ids.insert(frag);
        }
    }
    let mut raw = Vec::new();
    for (file, (path, ids)) in files {
        raw.clear();
        // A document that cannot be read is reported at its spine turn.
        if read_zip_into(archive, zip_index, path, &mut raw, zip_budget).is_err() {
            continue;
        }
        let mut decode_warnings = ImportWarningLog::new();
        let xhtml = decode_xml_bytes(&raw, path, &mut decode_warnings);
        let (scanned, cached) =
            scan_toc_anchors(&xhtml, path, &ids, css, cross, content_budget, warnings)?;
        // An uncached document is decoded again at its spine turn, which warns again.
        if cached {
            warnings.merge_from(decode_warnings, None);
        }
        scans.insert(file, scanned);
    }
    Ok(scans)
}

/// Runs the structure rules over the TOC. A TOC that points into no reading-order document
/// leaves the plan empty, and every spine document becomes a node as it would without one.
pub(crate) fn plan_toc<'t>(
    entries: &'t [TocEntry],
    spine_files: &HashMap<&str, usize>,
    scans: &HashMap<usize, ScannedAnchors>,
    policy: StructurePolicy,
) -> TocPlan<'t> {
    let mut fragment_ids: HashMap<&str, u32> = HashMap::new();
    let nodes: Vec<TocNode> = entries
        .iter()
        .map(|e| {
            let (anchor, target_kind) = match &e.link {
                None => (Anchor::Label, None),
                Some(link) => match spine_files.get(link.file_path.as_str()) {
                    None => (Anchor::Dangling, None),
                    Some(&file) => {
                        let scan = scans.get(&file);
                        match (link.fragment(), scan) {
                            (None, scan) => (
                                Anchor::At {
                                    file,
                                    place: Place::Offset {
                                        offset: 0,
                                        prose_before: 0,
                                    },
                                },
                                scan.and_then(|s| s.opening_kind),
                            ),
                            (Some(frag), Some(scan)) => match scan.anchors.get(frag) {
                                Some(facts) => (
                                    Anchor::At {
                                        file,
                                        place: Place::Offset {
                                            offset: facts.offset,
                                            prose_before: facts.prose_before,
                                        },
                                    },
                                    facts.kind,
                                ),
                                None => (Anchor::Dangling, None),
                            },
                            (Some(frag), None) => {
                                let next = fragment_ids.len() as u32;
                                let id = *fragment_ids.entry(frag).or_insert(next);
                                (
                                    Anchor::At {
                                        file,
                                        place: Place::Fragment(id),
                                    },
                                    None,
                                )
                            }
                        }
                    }
                },
            };
            let matter = matches!(
                e.nav_kind,
                Some(NodeKind::FrontMatter | NodeKind::BackMatter)
            ) || e.link.as_ref().is_some_and(|link| {
                classify_node(&link.file_path, &e.label, false) != NodeKind::Chapter
                    && !names_story_matter(&e.label)
            });
            let boilerplate = is_boilerplate_toc_label(&e.label);
            let inferred_front_matter = is_inferred_front_matter_root(e);
            TocNode {
                parent: e.parent,
                anchor,
                nav_kind: e.nav_kind,
                target_kind,
                matter,
                boilerplate,
                inferred_front_matter,
            }
        })
        .collect();
    if !nodes.iter().any(|n| matches!(n.anchor, Anchor::At { .. })) {
        return TocPlan {
            files: HashMap::new(),
            containers: Vec::new(),
            structure: None,
        };
    }
    let file_prose: HashMap<usize, u32> = scans.iter().map(|(&f, s)| (f, s.prose_total)).collect();
    let structure = resolve(
        &TocInput {
            nodes: &nodes,
            file_prose: &file_prose,
        },
        policy,
    );
    let containers: Vec<ContainerNode> = structure
        .containers
        .iter()
        .map(|c| ContainerNode {
            parent: c.parent,
            kind: c.kind,
            title: truncate_utf8_bytes(entries[c.entry].title(), MAX_CONTAINER_TITLE_BYTES)
                .to_string(),
        })
        .collect();

    let mut files: HashMap<&'t str, FileToc<'t>> = HashMap::new();
    for (e, role) in entries.iter().zip(&structure.roles) {
        let Some(link) = &e.link else {
            continue;
        };
        if !spine_files.contains_key(link.file_path.as_str()) {
            continue;
        }
        // An in-text entry still marks its file as one the TOC points into, so a file that only
        // holds in-text entries continues the node before it.
        let (container, self_container) = match *role {
            Role::Split { container } => (container, None),
            Role::Container { id } => (containers[id].parent, Some(id)),
            Role::InText => {
                files.entry(link.file_path.as_str()).or_default();
                continue;
            }
            Role::Alias | Role::Dangling | Role::Label => continue,
        };
        let file = files.entry(link.file_path.as_str()).or_default();
        let label = e.title();
        match link.fragment() {
            None if !file.has_unfragmented_toc => {
                file.has_unfragmented_toc = true;
                file.default_title = label;
                file.default_container_id = container;
                file.default_self_container_id = self_container;
            }
            None => {}
            Some(frag) => {
                if file.frag_splits.is_empty() && !file.has_unfragmented_toc {
                    file.default_title = label;
                    file.default_container_id = container;
                    file.default_self_container_id = self_container;
                }
                file.frag_splits.entry(frag).or_insert(label);
                file.frag_containers
                    .entry(frag)
                    .or_insert((container, self_container));
            }
        }
    }
    TocPlan {
        files,
        containers,
        structure: Some(structure),
    }
}

impl TocPlan<'_> {
    /// The TOC points into the reading order, so its entries set the structure.
    pub(crate) fn has_structure(&self) -> bool {
        self.structure.is_some()
    }

    /// Entries per contents-list level, when the TOC set the structure.
    pub(crate) fn level_counts(&self) -> Option<&[usize; 6]> {
        self.structure.as_ref().map(|s| &s.depth_counts)
    }

    /// The TOC kept some headings in-text, which no heading-based split may undo.
    pub(crate) fn keeps_in_text_headings(&self) -> bool {
        self.structure
            .as_ref()
            .is_some_and(|s| s.count(Role::InText) > 0)
    }

    /// The decision record for the finished tree. `heading_split` is what splitting a lone
    /// chapter at its headings decided, when that ran: its split rule, levels, and heading
    /// counts replace what the TOC or the spine files would report.
    pub(crate) fn decision(
        &self,
        tree: &[LiteraryNode],
        heading_split: Option<&StructureDecision>,
        untitled_chapters: usize,
        untitled_parts: usize,
        mut toc: TocResolution,
    ) -> StructureDecision {
        let (part_count, chapter_count) = count_nodes(tree);
        let level = |depth: usize| Some(u8::try_from(depth).unwrap_or(u8::MAX));
        let (policy, mut split_rule, mut part_level, mut chapter_level, mut heading_counts) =
            match &self.structure {
                Some(s) => {
                    toc.in_text_entries = s.count(Role::InText);
                    toc.alias_entries = s.count(Role::Alias);
                    toc.dangling_entries += s.count(Role::Dangling);
                    toc.entries_over_limit += s.entries_over_limit;
                    toc.lone_chapter_unwrapped = s.lone_chapter_unwrapped;
                    let split_rule = if part_count > 0 {
                        ImportSplitRule::EpubTocPartsAndChapters
                    } else {
                        ImportSplitRule::EpubTocChapters
                    };
                    (
                        s.applied_policy,
                        split_rule,
                        s.part_depth.and_then(level),
                        level(s.chapter_depth),
                        s.depth_counts,
                    )
                }
                None => (
                    StructurePolicy::Auto,
                    ImportSplitRule::EpubSpineFiles,
                    None,
                    None,
                    [0; 6],
                ),
            };
        let (mut dropped_empty_subheadings, mut dropped_empty_sections, mut preamble) =
            (0, 0, PreambleDecision::None);
        if let Some(split) = heading_split {
            split_rule = split.split_rule;
            part_level = split.part_level;
            chapter_level = split.chapter_level;
            heading_counts = split.heading_counts;
            dropped_empty_subheadings = split.dropped_empty_subheadings;
            dropped_empty_sections = split.dropped_empty_sections;
            preamble = split.preamble;
        }
        StructureDecision {
            policy,
            split_rule,
            part_level,
            chapter_level,
            heading_counts,
            part_count,
            chapter_count,
            untitled_chapters,
            untitled_parts,
            dropped_empty_subheadings,
            dropped_empty_sections,
            preamble,
            toc: (toc != TocResolution::default()).then_some(toc),
        }
    }
}

/// Part/volume/book containers and `NodeKind::Chapter` leaves (matching `Work::chapter_nodes`
/// and `StructureReport.chapter_count`).
fn count_nodes(nodes: &[LiteraryNode]) -> (usize, usize) {
    let mut stack: Vec<&LiteraryNode> = nodes.iter().collect();
    let (mut parts, mut chapters) = (0, 0);
    while let Some(n) = stack.pop() {
        if n.children.is_empty() {
            if n.kind == NodeKind::Chapter {
                chapters += 1;
            }
        } else {
            if matches!(n.kind, NodeKind::Part | NodeKind::Volume | NodeKind::Book) {
                parts += 1;
            }
            stack.extend(&n.children);
        }
    }
    (parts, chapters)
}

/// Returns whether a TOC entry label names auto-excludable boilerplate (matching core
/// `auto_exclusion_reason` rules) that should split into its own node even when nested inside a
/// chapter's file.
fn is_boilerplate_toc_label(label: &str) -> bool {
    let low = label.trim().to_ascii_lowercase();
    low.contains("transcriber") || low.contains("gutenberg") || is_toc_title(label)
}

/// Returns whether a root TOC entry's label or path clearly identifies front matter rather than a
/// story Part.
fn is_inferred_front_matter_root(e: &TocEntry) -> bool {
    if e.parent.is_some() {
        return false;
    }
    if e.nav_kind == Some(NodeKind::FrontMatter) {
        return true;
    }
    let low = e.label.trim().to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "front" | "front matter" | "frontmatter" | "preliminaries" | "prelims"
    ) {
        return true;
    }
    e.link.as_ref().is_some_and(|link| {
        classify_node(&link.file_path, &e.label, false) == NodeKind::FrontMatter
            && !names_story_matter(&e.label)
    })
}

/// Fills `out` with the root-to-leaf ancestor container ids of `container_id`, at most
/// [`MAX_CONTAINER_DEPTH`] of them.
pub(crate) fn fill_container_chain(
    containers: &[ContainerNode],
    container_id: Option<usize>,
    out: &mut Vec<usize>,
) {
    out.clear();
    let mut cur = container_id;
    while let Some(id) = cur {
        if out.len() >= MAX_CONTAINER_DEPTH {
            break;
        }
        let Some(node) = containers.get(id) else {
            break;
        };
        out.push(id);
        cur = node.parent;
    }
    out.reverse();
}

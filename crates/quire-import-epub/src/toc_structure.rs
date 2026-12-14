//! Chapter boundaries from the table of contents.
//!
//! Before lowering any document, the importer decides what each NCX or nav entry becomes: a
//! node of its own, a container that holds the nodes of its children, an in-text heading of
//! the node it falls in, or nothing. [`resolve`] makes that decision from [`TocNode`]s that the
//! importer gathers first, so lowering only learns which fragments each file splits at. An
//! in-text entry is simply not a split: its heading stays where it is.
//!
//! Resolution comes first:
//! - Aliases. Entries that resolve to the same position are one entry: the same fragment of a
//!   file, two links to the same file, or a fragment whose anchor opens its file's content,
//!   which is where a link to the whole file points. The first in TOC order owns the title;
//!   the others make no node, and their children hang under the owner.
//! - Dangling entries, whose file is not in the reading order or whose fragment id is not in
//!   the file, are removed, and their children hang under their parent.
//! - A child that comes before its parent in reading order hangs beside its parent.
//!
//! Roles then follow one tier mapping, a chapter depth and an optional part depth, counted as
//! TOC depths after resolution:
//! - An entry without children is a node.
//! - At the part depth, an entry with children is a container (kind `Part`, or the `part`,
//!   `volume` or `book` its target declares) that holds its own content. Its children are the
//!   next level.
//! - Above the chapter depth, an entry with children is a wrapper: a node for its own content,
//!   with its children one level down beside it.
//! - At or below the chapter depth an entry is a chapter. Every descendant that points into the
//!   chapter's own file stays an in-text heading, at any depth. A descendant in another file is
//!   a chapter of its own.
//! - A descendant of a chapter whose anchor sits in the middle of a later file stays an
//!   in-text heading when no entry opens that file: the file continues the chapter. The rule
//!   does not touch entries at or above the chapter depth, such as the chapters of a part,
//!   whose anchor may follow an epigraph.
//! - A nav group label (an `<li><span>` with no link whose `epub:type` declares a part, volume,
//!   book, front matter or back matter) has no content. With children it is an empty container
//!   wherever its declared kind is honored (under `Auto`, at any depth, like any entry that
//!   declares a container) and at the part depth; anywhere else, and always without children,
//!   it makes no node, and its children take its place. A label without such a type is not an
//!   entry: its children hang under the enclosing entry.
//! - Once `MAX_TOC_CONTAINERS` containers are open, or nesting reaches `MAX_CONTAINER_DEPTH`
//!   (both in `quire_core::policy`), an entry that would be a container is a plain node. The
//!   decision record counts those entries.
//!
//! The explicit policies are fixed mappings that ignore declared kinds: `H1PartsH2Chapters` has
//! parts at depth 1 and chapters at 2, `H1Chapters` chapters at 1, and `H2Chapters` chapters at
//! 2 below depth-1 wrappers. `SingleChapter` does not apply to EPUB, which runs `Auto` instead.
//!
//! `Auto` picks the mapping top-down. It decides once for each set S of siblings that have
//! children, starting with the TOC roots:
//! 1. If a member of S declares a chapter (`epub:type="chapter"` on its target, on an element
//!    that opens at the same place, or on its nav link) or has direct body text, the chapter
//!    depth is S's depth.
//! 2. Otherwise, if S has two or more members, or one that declares a container, the part
//!    depth is S's depth and the chapter depth the one below.
//! 3. Otherwise S's one member is a wrapper, and its children are the next set.
//!
//! With no member that has children, the chapter depth is the set's depth. A wrapper chain only
//! goes deeper than one level when the TOC nests a lone entry over a lone entry, so `Auto`
//! output for a TOC without declared containers equals one explicit policy except below such a
//! chain. Under `Auto`, an entry with children that declares a container (nav `epub:type` of
//! `part`, `volume`, `book`, `frontmatter` or `backmatter`, or a target `epub:type` of `part`,
//! `volume` or `book`) is a container at any depth and gives no chapter evidence.
//!
//! `Auto` then makes one check: if the roles leave exactly one body chapter (an entry at or below the chapter
//! depth that is not front or back matter by its declared kind, label or file; a Prologue or an
//! Epilogue is part of the story and counts as a body chapter here) and it keeps some
//! of its own children as in-text headings, the decision is made again with the set holding
//! that chapter read under rule 3, that chapter as its one member: it becomes a wrapper, and
//! its children are the next set. A book whose contents list nests every chapter under one
//! entry with text of its own, such as a title page before the first chapter, so splits into
//! its chapters rather than importing as one. The decision record notes it.
//!
//! Direct body text is the one content fact the rules read. Between an entry's anchor and the
//! next TOC anchor in its file (or the file's end), it is any text that lowers to a block other
//! than a heading, an image or figure with its caption, a scene break, or a blockquote
//! (preformatted text lowers to one). The importer counts it per anchor ([`Place::Offset`])
//! with `xhtml::scan_toc_anchors`.

use std::collections::HashMap;

use quire_core::importer::StructurePolicy;
use quire_core::model::NodeKind;
use quire_core::policy::{MAX_CONTAINER_DEPTH, MAX_TOC_CONTAINERS};

/// One TOC entry, as the importer resolved its link before lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TocNode {
    /// The entry this one nests under in the TOC; it comes earlier in the list.
    pub(crate) parent: Option<usize>,
    pub(crate) anchor: Anchor,
    /// The kind the nav `epub:type` on the entry's link or label declares.
    pub(crate) nav_kind: Option<NodeKind>,
    /// The kind `epub:type` declares on the target element or on an element that opens at the
    /// same place.
    pub(crate) target_kind: Option<NodeKind>,
    /// The entry's label or file names front or back matter (a cover, contents, notes, ...)
    /// that is not part of the story (a Prologue or an Epilogue is).
    pub(crate) matter: bool,
    /// The entry's label names auto-excludable boilerplate (Transcriber's Note, Project Gutenberg
    /// boilerplate, HTML TOC) so a child TOC entry inside a chapter file splits into its own
    /// auto-excludable node instead of staying an in-text heading.
    pub(crate) boilerplate: bool,
    /// The entry is a TOC root whose label or path clearly identifies front matter (e.g. "Front",
    /// "Front Matter", "Preface"), so under `Auto` it becomes a `FrontMatter` container beside
    /// Parts rather than being promoted into a `Part`.
    pub(crate) inferred_front_matter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    /// A nav group label that links nowhere.
    Label,
    /// The file is not in the reading order, or the fragment id is not in the file.
    Dangling,
    /// A place in the reading-order document `file` (its spine index).
    At { file: usize, place: Place },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Place {
    /// A place the importer measured: `offset` content items (text runs and images) come
    /// before the anchor, `prose_before` of them direct body text. Offset 0 opens the file's
    /// content; a link to the whole file is always `Offset { offset: 0, prose_before: 0 }`.
    Offset { offset: u32, prose_before: u32 },
    /// A fragment in a file the importer did not scan. Equal ids are the same fragment.
    Fragment(u32),
}

/// The whole input: the entries in TOC order, and the direct body text each scanned file
/// holds in total, by spine index.
pub(crate) struct TocInput<'a> {
    pub(crate) nodes: &'a [TocNode],
    pub(crate) file_prose: &'a HashMap<usize, u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// Starts a node inside `container`.
    Split { container: Option<usize> },
    /// Starts a node that becomes container `id`, holding the entry's own content.
    Container { id: usize },
    /// Stays an in-text heading of the node it falls in.
    InText,
    /// Points where an earlier entry points; that entry owns the title.
    Alias,
    /// Removed: its file or fragment is missing.
    Dangling,
    /// A group label that makes no node; its children take its place.
    Label,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TocContainer {
    pub(crate) parent: Option<usize>,
    pub(crate) kind: NodeKind,
    /// The entry whose label titles the container.
    pub(crate) entry: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TocStructure {
    pub(crate) roles: Vec<Role>,
    pub(crate) containers: Vec<TocContainer>,
    /// The policy that ran: `Auto` when `SingleChapter` was asked for.
    pub(crate) applied_policy: StructurePolicy,
    /// The shallowest TOC depth that holds a container.
    pub(crate) part_depth: Option<usize>,
    /// The depth the tier mapping makes chapters at.
    pub(crate) chapter_depth: usize,
    /// Entries per TOC depth after resolution, the last slot counting depth 6 and below.
    pub(crate) depth_counts: [usize; 6],
    /// Entries with children kept as plain nodes because a container limit was reached.
    pub(crate) entries_over_limit: usize,
    /// `Auto` read the one body chapter as a wrapper (see the module doc).
    pub(crate) lone_chapter_unwrapped: bool,
}

impl TocStructure {
    pub(crate) fn count(&self, role: Role) -> usize {
        self.roles.iter().filter(|r| **r == role).count()
    }
}

#[derive(Debug, Clone, Copy)]
struct Tiers {
    part: Option<usize>,
    chapter: usize,
    honor_declared: bool,
}

/// Decides every entry's role under `policy`.
pub(crate) fn resolve(input: &TocInput<'_>, policy: StructurePolicy) -> TocStructure {
    let tree = Tree::build(input);
    let honor_declared = matches!(
        policy,
        StructurePolicy::Auto | StructurePolicy::SingleChapter
    );
    let fixed = |part, chapter| Tiers {
        part,
        chapter,
        honor_declared,
    };
    let (mut assign, applied_policy, lone_chapter_unwrapped) = match policy {
        StructurePolicy::H1PartsH2Chapters => (tree.assign(fixed(Some(1), 2)), policy, false),
        StructurePolicy::H1Chapters => (tree.assign(fixed(None, 1)), policy, false),
        StructurePolicy::H2Chapters => (tree.assign(fixed(None, 2)), policy, false),
        StructurePolicy::Auto | StructurePolicy::SingleChapter => {
            let tiers = tree.auto_tiers(None);
            let first = tree.assign(fixed(tiers.0, tiers.1));
            match first
                .lone_demoting_chapter()
                .map(|lone| tree.auto_tiers(Some(lone)))
                .filter(|&unwrapped| unwrapped != tiers)
            {
                Some((part, chapter)) => (
                    tree.assign(fixed(part, chapter)),
                    StructurePolicy::Auto,
                    true,
                ),
                None => (first, StructurePolicy::Auto, false),
            }
        }
    };
    let mut depth_counts = [0usize; 6];
    let mut part_depth: Option<usize> = None;
    for (i, role) in assign.roles.iter().enumerate() {
        if !matches!(role, Role::Alias | Role::Dangling) {
            depth_counts[tree.depth[i].clamp(1, 6) - 1] += 1;
        }
        if let Role::Container { id } = role
            && matches!(
                assign.containers[*id].kind,
                NodeKind::Part | NodeKind::Volume | NodeKind::Book
            )
        {
            part_depth = Some(part_depth.map_or(tree.depth[i], |d| d.min(tree.depth[i])));
        }
    }
    TocStructure {
        roles: std::mem::take(&mut assign.roles),
        containers: std::mem::take(&mut assign.containers),
        applied_policy,
        part_depth,
        chapter_depth: assign.tiers.chapter,
        depth_counts,
        entries_over_limit: assign.over_limit,
        lone_chapter_unwrapped,
    }
}

/// The TOC tree after resolution.
struct Tree<'a> {
    input: &'a TocInput<'a>,
    /// `Alias` or `Dangling` for resolved-away entries; `Split { container: None }` otherwise,
    /// which `Assign` overwrites.
    roles: Vec<Role>,
    parent: Vec<Option<usize>>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    depth: Vec<usize>,
    /// Per file, the measured anchors in content order: `(offset, prose_before)`.
    file_anchors: HashMap<usize, Vec<(u32, u32)>>,
}

impl<'a> Tree<'a> {
    fn build(input: &'a TocInput<'a>) -> Self {
        let nodes = input.nodes;
        let n = nodes.len();
        let mut roles = vec![Role::Split { container: None }; n];
        // Where the children of each entry hang: the entry itself, its alias's owner, or, for
        // a removed entry, the place its own parent's children hang (`None` is the root level).
        let mut host: Vec<Option<usize>> = vec![None; n];
        let mut parent: Vec<Option<usize>> = vec![None; n];
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots = Vec::new();
        let mut depth = vec![1usize; n];
        let mut owners: HashMap<(usize, Place), usize> = HashMap::new();
        let mut file_anchors: HashMap<usize, Vec<(u32, u32)>> = HashMap::new();
        let mut ancestors = Ancestors::new(n);

        for i in 0..n {
            let toc_parent = nodes[i].parent.filter(|&p| p < i).and_then(|p| host[p]);
            match nodes[i].anchor {
                Anchor::Dangling => {
                    roles[i] = Role::Dangling;
                    host[i] = toc_parent;
                    continue;
                }
                Anchor::At { file, place } => {
                    if let Some(&owner) = owners.get(&(file, place)) {
                        roles[i] = Role::Alias;
                        host[i] = Some(owner);
                        continue;
                    }
                    owners.insert((file, place), i);
                    if let Place::Offset {
                        offset,
                        prose_before,
                    } = place
                    {
                        file_anchors
                            .entry(file)
                            .or_default()
                            .push((offset, prose_before));
                    }
                }
                Anchor::Label => {}
            }
            let p = ancestors.first_not_after(toc_parent, nodes[i].anchor);
            ancestors.attach(i, p, nodes[i].anchor);
            parent[i] = p;
            host[i] = Some(i);
            match p {
                Some(p) => {
                    children[p].push(i);
                    depth[i] = depth[p] + 1;
                }
                None => roots.push(i),
            }
        }
        for anchors in file_anchors.values_mut() {
            anchors.sort_unstable();
        }
        Self {
            input,
            roles,
            parent,
            children,
            roots,
            depth,
            file_anchors,
        }
    }

    fn file(&self, i: usize) -> Option<usize> {
        match self.input.nodes[i].anchor {
            Anchor::At { file, .. } => Some(file),
            _ => None,
        }
    }

    fn is_label(&self, i: usize) -> bool {
        self.input.nodes[i].anchor == Anchor::Label
    }

    /// The container kind an entry declares, honored under `Auto` only.
    fn declared_container(&self, i: usize) -> Option<NodeKind> {
        let node = &self.input.nodes[i];
        match (node.nav_kind, node.target_kind) {
            (
                Some(
                    k @ (NodeKind::Part
                    | NodeKind::Volume
                    | NodeKind::Book
                    | NodeKind::FrontMatter
                    | NodeKind::BackMatter),
                ),
                _,
            ) => Some(k),
            (_, Some(k @ (NodeKind::Part | NodeKind::Volume | NodeKind::Book))) => Some(k),
            _ => None,
        }
    }

    fn declares_chapter(&self, i: usize) -> bool {
        let node = &self.input.nodes[i];
        node.nav_kind == Some(NodeKind::Chapter) || node.target_kind == Some(NodeKind::Chapter)
    }

    /// Direct body text between the entry's anchor and the next TOC anchor in its file.
    fn has_direct_text(&self, i: usize) -> bool {
        let Anchor::At {
            file,
            place:
                Place::Offset {
                    offset,
                    prose_before,
                },
        } = self.input.nodes[i].anchor
        else {
            return false;
        };
        let anchors = self.file_anchors.get(&file).map_or(&[][..], Vec::as_slice);
        let next = anchors.partition_point(|&(o, _)| o <= offset);
        let prose_at_end = match anchors.get(next) {
            Some(&(_, prose)) => prose,
            None => match self.input.file_prose.get(&file) {
                Some(&total) => total,
                None => return false,
            },
        };
        prose_at_end > prose_before
    }

    /// Decides every entry's role under `tiers`.
    fn assign(&self, tiers: Tiers) -> Assign<'_, 'a> {
        let mut assign = Assign {
            tree: self,
            tiers,
            roles: self.roles.clone(),
            containers: Vec::new(),
            over_limit: 0,
        };
        assign.run();
        assign
    }

    /// `Auto`: the part and chapter depths, decided once per sibling set top-down. The set
    /// holding `wrapper` is read under rule 3 with `wrapper` as its one member.
    fn auto_tiers(&self, wrapper: Option<usize>) -> (Option<usize>, usize) {
        let mut set: &[usize] = &self.roots;
        let mut depth = 1usize;
        loop {
            if let Some(w) = wrapper.filter(|w| set.contains(w)) {
                set = &self.children[w];
                depth += 1;
                continue;
            }
            let parents: Vec<usize> = set
                .iter()
                .copied()
                .filter(|&m| !self.children[m].is_empty())
                .collect();
            if parents.is_empty() {
                return (None, depth);
            }
            let chapter_evidence = parents.iter().any(|&m| {
                self.declared_container(m).is_none()
                    && (self.declares_chapter(m) || self.has_direct_text(m))
            });
            if chapter_evidence {
                return (None, depth);
            }
            if parents.len() >= 2 || self.declared_container(parents[0]).is_some() {
                return (Some(depth), depth + 1);
            }
            set = &self.children[parents[0]];
            depth += 1;
        }
    }

    /// The file of the nearest ancestor that has one.
    fn ancestor_file(&self, i: usize) -> Option<usize> {
        let mut p = self.parent[i];
        while let Some(pp) = p {
            if let Some(file) = self.file(pp) {
                return Some(file);
            }
            p = self.parent[pp];
        }
        None
    }

    /// A descendant anchored in the middle of a later file that no entry opens: that file
    /// continues the chapter before it.
    fn continues_earlier_file(&self, i: usize) -> bool {
        let Anchor::At {
            file,
            place: Place::Offset { offset, .. },
        } = self.input.nodes[i].anchor
        else {
            return false;
        };
        offset > 0
            && self.ancestor_file(i).is_some_and(|f| f < file)
            && self
                .file_anchors
                .get(&file)
                .and_then(|a| a.first())
                .is_none_or(|&(first, _)| first > 0)
    }
}

/// Bits below the file index in a position key: room for every `u32` offset plus two ends.
const KEY_FILE_SHIFT: u32 = 33;

/// The position key of `anchor` as an entry that may come before another. A child "precedes"
/// a parent only when both places are known: in an earlier file, or earlier in the same file
/// with both places measured. `child_key(c) < parent_key(p)` says exactly that.
fn child_key(anchor: Anchor) -> u64 {
    match anchor {
        Anchor::At { file, place } => {
            let low = match place {
                Place::Offset { offset, .. } => u64::from(offset) + 1,
                Place::Fragment(_) => (1 << KEY_FILE_SHIFT) - 1,
            };
            ((file as u64) << KEY_FILE_SHIFT) | low
        }
        Anchor::Label | Anchor::Dangling => u64::MAX,
    }
}

/// The position key of `anchor` as an entry another may come before; see [`child_key`].
fn parent_key(anchor: Anchor) -> u64 {
    match anchor {
        Anchor::At { file, place } => {
            let low = match place {
                Place::Offset { offset, .. } => u64::from(offset) + 1,
                Place::Fragment(_) => 0,
            };
            ((file as u64) << KEY_FILE_SHIFT) | low
        }
        Anchor::Label | Anchor::Dangling => 0,
    }
}

/// Jump tables over the resolved tree as `Tree::build` grows it, so the ancestor a child that
/// comes before its parent hangs under is found in `O(log depth)` steps, not by walking every
/// ancestor it precedes. `up[k][x]` is the `2^k`-th ancestor of `x`, and `low[k][x]` the
/// smallest parent key among `x` and its next `2^k - 1` ancestors.
struct Ancestors {
    up: Vec<Vec<u32>>,
    low: Vec<Vec<u64>>,
}

const NO_NODE: u32 = u32::MAX;

impl Ancestors {
    fn new(n: usize) -> Self {
        let levels = (usize::BITS - n.leading_zeros()).max(1) as usize;
        Self {
            up: vec![vec![NO_NODE; n]; levels],
            low: vec![vec![0; n]; levels],
        }
    }

    /// Records that `node`, placed at `anchor`, hangs under `parent`.
    fn attach(&mut self, node: usize, parent: Option<usize>, anchor: Anchor) {
        self.up[0][node] = parent.map_or(NO_NODE, |p| p as u32);
        self.low[0][node] = parent_key(anchor);
        for k in 1..self.up.len() {
            let mid = self.up[k - 1][node];
            let (up, low) = if mid == NO_NODE {
                (NO_NODE, self.low[k - 1][node])
            } else {
                let mid = mid as usize;
                (
                    self.up[k - 1][mid],
                    self.low[k - 1][node].min(self.low[k - 1][mid]),
                )
            };
            self.up[k][node] = up;
            self.low[k][node] = low;
        }
    }

    /// The nearest of `start` and its ancestors that `anchor` does not come before.
    fn first_not_after(&self, start: Option<usize>, anchor: Anchor) -> Option<usize> {
        let key = child_key(anchor);
        let mut x = start?;
        for k in (0..self.up.len()).rev() {
            // Every entry in the next `2^k` comes after `anchor`: skip them all.
            if self.low[k][x] > key {
                let next = self.up[k][x];
                if next == NO_NODE {
                    return None;
                }
                x = next as usize;
            }
        }
        // The skipped entries are the longest run that comes after `anchor`, read as binary
        // digits from the largest jump down, so `x` is the first entry that does not.
        Some(x)
    }
}

enum Task {
    /// Decide `node`, which sits at `depth` inside `container`.
    Assign {
        node: usize,
        depth: usize,
        container: Option<usize>,
    },
    /// `node` belongs to a chapter in `file` (or to an in-text continuation): its children in
    /// that file stay in-text, the others are chapters.
    Descend {
        node: usize,
        file: Option<usize>,
        depth: usize,
        container: Option<usize>,
    },
}

struct Assign<'t, 'a> {
    tree: &'t Tree<'a>,
    tiers: Tiers,
    roles: Vec<Role>,
    containers: Vec<TocContainer>,
    /// Entries a container limit kept as plain nodes.
    over_limit: usize,
}

impl Assign<'_, '_> {
    /// The one body chapter the roles make, when there is exactly one and it kept some of its
    /// own entries as in-text headings. Wrappers above the chapter depth, labels, and front or
    /// back matter are not body chapters.
    fn lone_demoting_chapter(&self) -> Option<usize> {
        let tree = self.tree;
        let mut chapters = self.roles.iter().enumerate().filter(|&(i, role)| {
            matches!(role, Role::Split { .. })
                && tree.depth[i] >= self.tiers.chapter
                && !tree.input.nodes[i].matter
        });
        let (lone, _) = chapters.next()?;
        if chapters.next().is_some() {
            return None;
        }
        tree.children[lone]
            .iter()
            .any(|&c| self.roles[c] == Role::InText)
            .then_some(lone)
    }

    fn run(&mut self) {
        let mut stack: Vec<Task> = self
            .tree
            .roots
            .iter()
            .rev()
            .map(|&node| Task::Assign {
                node,
                depth: 1,
                container: None,
            })
            .collect();
        while let Some(task) = stack.pop() {
            match task {
                Task::Assign {
                    node,
                    depth,
                    container,
                } => self.assign(node, depth, container, &mut stack),
                Task::Descend {
                    node,
                    file,
                    depth,
                    container,
                } => {
                    for &c in self.tree.children[node].iter().rev() {
                        let same_file = file.is_some() && self.tree.file(c) == file;
                        if (same_file || self.tree.continues_earlier_file(c))
                            && !self.tree.input.nodes[c].boilerplate
                        {
                            self.roles[c] = Role::InText;
                            stack.push(Task::Descend {
                                node: c,
                                file: self.tree.file(c),
                                depth: depth + 1,
                                container,
                            });
                        } else {
                            stack.push(Task::Assign {
                                node: c,
                                depth: depth + 1,
                                container,
                            });
                        }
                    }
                }
            }
        }
    }

    fn node_role(&self, node: usize, container: Option<usize>) -> Role {
        if self.tree.is_label(node) {
            Role::Label
        } else {
            Role::Split { container }
        }
    }

    fn push_children(
        &self,
        node: usize,
        depth: usize,
        container: Option<usize>,
        stack: &mut Vec<Task>,
    ) {
        for &c in self.tree.children[node].iter().rev() {
            stack.push(Task::Assign {
                node: c,
                depth: depth + 1,
                container,
            });
        }
    }

    fn assign(
        &mut self,
        node: usize,
        depth: usize,
        container: Option<usize>,
        stack: &mut Vec<Task>,
    ) {
        let tree = self.tree;
        if tree.children[node].is_empty() {
            self.roles[node] = self.node_role(node, container);
            return;
        }
        let declared = if self.tiers.honor_declared {
            tree.declared_container(node)
        } else {
            None
        };
        if declared.is_some() || self.tiers.part == Some(depth) {
            let kind = declared.unwrap_or_else(|| {
                match tree.input.nodes[node]
                    .target_kind
                    .or(tree.input.nodes[node].nav_kind)
                {
                    Some(k @ (NodeKind::Part | NodeKind::Volume | NodeKind::Book)) => k,
                    _ if self.tiers.honor_declared
                        && depth == 1
                        && tree.input.nodes[node].inferred_front_matter =>
                    {
                        NodeKind::FrontMatter
                    }
                    _ => NodeKind::Part,
                }
            });
            if let Some(id) = self.open_container(node, kind, container) {
                self.roles[node] = Role::Container { id };
                self.push_children(node, depth, Some(id), stack);
                return;
            }
            self.over_limit += 1;
        }
        self.roles[node] = self.node_role(node, container);
        if depth < self.tiers.chapter {
            self.push_children(node, depth, container, stack);
        } else {
            stack.push(Task::Descend {
                node,
                file: tree.file(node),
                depth,
                container,
            });
        }
    }

    /// Opens a container unless the arena or the nesting is full.
    fn open_container(
        &mut self,
        entry: usize,
        kind: NodeKind,
        parent: Option<usize>,
    ) -> Option<usize> {
        if self.containers.len() >= MAX_TOC_CONTAINERS {
            return None;
        }
        let mut nesting = 1usize;
        let mut cur = parent;
        while let Some(id) = cur {
            nesting += 1;
            cur = self.containers[id].parent;
        }
        if nesting > MAX_CONTAINER_DEPTH {
            return None;
        }
        self.containers.push(TocContainer {
            parent,
            kind,
            entry,
        });
        Some(self.containers.len() - 1)
    }
}

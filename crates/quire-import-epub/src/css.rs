//! CSS `text-align`, `font-style`, `font-weight`, `white-space`, `display`, and `direction`
//! parsing for manifest stylesheets and chapter `<style>` blocks.
//!
//! The output is `CssRules`. For `text-align`: simple `.class` and `tag.class` tables. For
//! `font-style`, `font-weight`, `white-space`, and `display`: `tag`, `.class`, and `tag.class`
//! tables (`PropRules`). Alignment and the two font properties also have complex rules
//! (multi-class, descendant, child) whose class names are interned to `u32` IDs. Matching and
//! its caches live in `xhtml/align.rs`, which relies on two contracts kept here:
//! - `complex_revision` changes whenever the complex rule set changes, so a chapter `<style>`
//!   that adds none leaves the import-wide match cache valid.
//! - Each table is capped (`MAX_SIMPLE_CSS_RULES`, `MAX_COMPLEX_CSS_RULES`). A rule dropped
//!   at a cap sets a flag that the caller takes after each source (`take_rule_cap_reached`) and
//!   routes through `ImportContentBudget::note_css_rule_cap_reached` so at most one book-level
//!   summary warning emits naming the first source that hit the cap.

use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use zip::ZipArchive;

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog, short_path};
use quire_core::importer::postprocess::collapse_ws;
use quire_core::importer::zip_io::{ZipBudget, ZipIndex, read_zip_string};
use quire_core::model::{OrderedListStyle, TextDirection};

use crate::opf::ManifestItem;

mod font;

pub(crate) use font::{FontDecl, FontDecls, parse_font_decls};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssAlignValue {
    Left,
    Center,
    Right,
    End,
    Justify,
    Inherit,
}

/// CSS `white-space`, reduced to what the importer keeps of a text run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum WhiteSpace {
    /// `normal`, `nowrap`: every whitespace run collapses to one space.
    #[default]
    Collapse,
    /// `pre-line`: newlines stay, other whitespace collapses.
    PreserveBreaks,
    /// `pre-wrap`, `break-spaces`: newlines and spaces stay in prose.
    Preserve,
    /// `preserve-spaces`: spaces stay, and each newline or tab is one.
    PreserveSpaces,
    /// `pre` (or `<pre>`): preformatted block in the flow; newlines and spaces stay.
    Pre,
}

impl WhiteSpace {
    pub(crate) const fn preserves_spaces(self) -> bool {
        matches!(self, Self::Preserve | Self::PreserveSpaces | Self::Pre)
    }

    /// Reads the keywords of a `white-space` value: one of CSS 2, or how whitespace collapses and
    /// how lines wrap, each at most once and in any order. `None` when it is not one.
    fn from_css(value: &str) -> Option<Self> {
        match value {
            "normal" | "initial" => return Some(Self::Collapse),
            "pre" => return Some(Self::Pre),
            "pre-wrap" => return Some(Self::Preserve),
            "pre-line" => return Some(Self::PreserveBreaks),
            _ => {}
        }
        let (mut collapse, mut wrap) = (None, None);
        for word in value.split(' ') {
            let part = match word {
                "collapse" | "preserve" | "preserve-breaks" | "preserve-spaces"
                | "break-spaces" => &mut collapse,
                "wrap" | "nowrap" | "balance" | "pretty" | "stable" => &mut wrap,
                _ => return None,
            };
            if part.replace(word).is_some() {
                return None;
            }
        }
        Some(match (collapse, wrap) {
            (Some("preserve"), Some("nowrap")) => Self::Pre,
            (Some("preserve" | "break-spaces"), _) => Self::Preserve,
            (Some("preserve-breaks"), _) => Self::PreserveBreaks,
            (Some("preserve-spaces"), _) => Self::PreserveSpaces,
            _ => Self::Collapse,
        })
    }
}

/// CSS `display`, reduced to whether an element generates a block-level box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssDisplay {
    Block,
    Inline,
}

/// What decides between two rules of one table: `!important`, the classes the selector names, a
/// repeated one (`.x.x`) counted each time, and the source order.
pub(crate) type Rank = (bool, u16, u32);

/// The rank of a rule and its value, where a `None` value is `inherit`.
pub(crate) type PropRule<V> = (Rank, Option<V>);

/// Stylesheet rules of one property for compound selectors without combinators: `pre`,
/// `.verse`, `p.verse`.
#[derive(Debug)]
pub(crate) struct PropRules<V> {
    pub(crate) tags: BTreeMap<String, PropRule<V>>,
    pub(crate) classes: BTreeMap<String, PropRule<V>>,
    /// `class` -> (`tag` -> rule), as `CssRules::tag_classes`.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, PropRule<V>>>,
}

impl<V> Default for PropRules<V> {
    fn default() -> Self {
        Self {
            tags: BTreeMap::new(),
            classes: BTreeMap::new(),
            tag_classes: BTreeMap::new(),
        }
    }
}

/// What became of a rule offered to a `PropRules` table.
enum Inserted {
    /// It opened an entry, which counts toward `MAX_SIMPLE_CSS_RULES`.
    New,
    /// The selector had an entry, which it replaced unless that entry outranks it.
    Existing,
    /// It needed an entry and the tables are full.
    Dropped,
}

impl<V> PropRules<V> {
    pub(crate) fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.classes.is_empty() && self.tag_classes.is_empty()
    }

    fn insert(&mut self, subject: &CssSimpleSelector, rule: PropRule<V>, room: bool) -> Inserted {
        let class = subject.classes.first().cloned();
        let slot = match (subject.tag.clone(), class) {
            (Some(tag), None) => self.tags.entry(tag),
            (None, Some(cls)) => self.classes.entry(cls),
            (Some(_), Some(cls)) if !room && !self.tag_classes.contains_key(&cls) => {
                return Inserted::Dropped;
            }
            (Some(tag), Some(cls)) => self.tag_classes.entry(cls).or_default().entry(tag),
            (None, None) => return Inserted::Existing,
        };
        match slot {
            Entry::Occupied(mut existing) => {
                if rule.0 >= existing.get().0 {
                    existing.insert(rule);
                }
                Inserted::Existing
            }
            Entry::Vacant(vacant) if room => {
                vacant.insert(rule);
                Inserted::New
            }
            Entry::Vacant(_) => Inserted::Dropped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CssSimpleSelector {
    pub(crate) tag: Option<String>,
    /// The distinct classes an element needs to match.
    pub(crate) classes: Vec<String>,
    /// The classes as written, for the specificity: 2 for `.x.x`.
    pub(crate) class_count: u16,
}

impl CssSimpleSelector {
    fn canonical_str(&self) -> String {
        let mut s = String::new();
        if let Some(ref t) = self.tag {
            s.push_str(t);
        }
        for c in &self.classes {
            s.push('.');
            for ch in c.chars() {
                if matches!(ch, '\\' | '.' | ' ' | '>') {
                    s.push('\\');
                }
                s.push(ch);
            }
        }
        // A repeated class ranks the selector higher, so it is another selector.
        for _ in self.classes.len()..usize::from(self.class_count) {
            s.push('.');
        }
        s
    }
}

/// Complex-rule selector segment with stylesheet class names interned to `u32` IDs so matching
/// never hashes or compares variable-length class strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InternedSimpleSelector {
    pub(crate) tag: Option<String>,
    /// Sorted, deduplicated interned class IDs.
    pub(crate) classes: Vec<u32>,
}

impl InternedSimpleSelector {
    /// Matches this selector against `tag` and a **sorted** slice of interned element class IDs.
    pub(crate) fn matches(&self, tag: &str, sorted_elem_class_ids: &[u32]) -> bool {
        if let Some(ref req_tag) = self.tag
            && req_tag != tag
        {
            return false;
        }
        self.classes
            .iter()
            .all(|req| sorted_elem_class_ids.binary_search(req).is_ok())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssCombinator {
    Descendant,
    Child,
}

/// Compact integer identifier for an alignment origin (CSS rule, inline style, or HTML `align`
/// attribute), replacing string-hashed keys so book-wide start-edge suppression indexes a dense
/// `Vec<usize>` in O(1) with zero hashing and zero collision risk on both Native and WASM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct OriginId(pub(crate) u32);

impl OriginId {
    pub(crate) const STYLE: Self = Self(0);
    pub(crate) const ALIGN_ATTR: Self = Self(1);
    /// Dedicated overflow bucket when distinct local `<style>` selectors exceed the cap, so
    /// capped local origins never alias `OriginId::STYLE`.
    const LOCAL_OVERFLOW: Self = Self(2);
    const FIRST_RULE_ID: u32 = 3;
}

/// Allocates sequential `OriginId`s across manifest and per-chapter `<style>` rules.
#[derive(Debug)]
pub(crate) struct OriginAllocator {
    next_id: u32,
    /// Interns local `<style>` selectors not present in the manifest stylesheet across chapters
    /// using a `BTreeMap` (guaranteed O(log N) worst-case, zero hash-collision exposure on WASM).
    local_ids: BTreeMap<String, OriginId>,
}

impl Default for OriginAllocator {
    fn default() -> Self {
        Self::new()
    }
}

impl OriginAllocator {
    pub(crate) fn new() -> Self {
        Self {
            next_id: OriginId::FIRST_RULE_ID,
            local_ids: BTreeMap::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.next_id as usize
    }

    fn alloc_fresh(&mut self) -> OriginId {
        let id = OriginId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn intern_local(&mut self, key: String) -> OriginId {
        if let Some(&id) = self.local_ids.get(&key) {
            return id;
        }
        if self.local_ids.len() >= MAX_SIMPLE_CSS_RULES {
            return OriginId::LOCAL_OVERFLOW;
        }
        let id = self.alloc_fresh();
        self.local_ids.insert(key, id);
        id
    }
}

/// One property of a complex rule: its place in the source order, whether it is `!important`,
/// and its value.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ComplexDecl<V> {
    pub(crate) order: u32,
    pub(crate) important: bool,
    pub(crate) value: V,
}

impl<V> ComplexDecl<V> {
    /// Puts a later declaration for the same selector in `slot`, unless only the earlier one is
    /// `!important`. Returns whether it changed `slot`.
    fn replace(slot: &mut Option<Self>, later: Option<(V, bool)>, order: u32) -> bool {
        let Some((value, important)) = later else {
            return false;
        };
        if !important && slot.as_ref().is_some_and(|earlier| earlier.important) {
            return false;
        }
        *slot = Some(Self {
            order,
            important,
            value,
        });
        true
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CssComplexRule {
    /// Maximal contiguous `Child` (`>`) runs in the ancestor chain, separated by `Descendant` gaps.
    /// Splitting on `Descendant` makes right-to-left matching greedy-optimal with zero backtracking.
    pub(crate) child_runs: Vec<Vec<InternedSimpleSelector>>,
    /// True when the last ancestor segment is linked to `subject` by `>` (direct child).
    pub(crate) subject_is_direct_child: bool,
    /// Deduplicated interned class IDs required somewhere in the ancestor chain.
    pub(crate) required_ancestor_classes: Vec<u32>,
    pub(crate) subject: InternedSimpleSelector,
    pub(crate) class_count: u16,
    pub(crate) tag_count: u16,
    pub(crate) align: Option<ComplexDecl<CssAlignValue>>,
    pub(crate) italic: Option<ComplexDecl<Option<bool>>>,
    pub(crate) bold: Option<ComplexDecl<Option<bool>>>,
    pub(crate) origin_id: OriginId,
}

pub(crate) const MAX_SIMPLE_CSS_RULES: usize = 65_536;
pub(crate) const MAX_COMPLEX_CSS_RULES: usize = 1024;
const MAX_SELECTOR_SEGMENTS: usize = 8;
const MAX_CLASSES_PER_SELECTOR: usize = 16;
/// Maximum byte length of a CSS tag name (HTML/SVG/MathML tags are <= 14 bytes).
pub(crate) const MAX_CSS_TAG_BYTES: usize = 64;
/// Maximum byte length of a CSS class token tracked for rules.
const MAX_CSS_CLASS_BYTES: usize = 128;

pub(crate) type SimpleAlignRule = (Rank, CssAlignValue, OriginId);

#[derive(Debug, Default)]
pub(crate) struct CssRules {
    next_order: u32,
    next_class_id: u32,
    simple_rule_count: usize,
    /// Set when a rule is dropped because `MAX_SIMPLE_CSS_RULES` or `MAX_COMPLEX_CSS_RULES`
    /// was reached. Cleared by `take_rule_cap_reached`.
    rule_cap_reached: bool,
    /// Incremented whenever a complex rule is added or modified, so per-document `<style>` closes
    /// only refresh `<html>` and invalidate complex caches when the complex rule set actually changes.
    pub(crate) complex_revision: u32,
    /// `.class` -> its rule (case-sensitive class).
    pub(crate) classes: BTreeMap<String, SimpleAlignRule>,
    /// `class` -> (`tag` -> `SimpleAlignRule`) for O(log C + log T) lookups with zero key cloning.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, SimpleAlignRule>>,
    /// Multi-class (`.a.b`, `p.a.b`) and descendant/child (`.poem p`, `div.poem > p`) rules. One
    /// without a class (`blockquote p`) holds font declarations only.
    pub(crate) complex_rules: Vec<CssComplexRule>,
    /// Some complex rule sets `font-style` or `font-weight`, so inline elements match too.
    pub(crate) has_complex_font: bool,
    /// O(log N) lookup from canonical selector string to index in `complex_rules`.
    complex_index_by_key: BTreeMap<String, usize>,
    /// Intern table mapping complex-rule class names to compact `u32` IDs.
    class_intern: BTreeMap<String, u32>,
    /// Interned IDs for classes appearing in `complex_rules` subject segments.
    pub(crate) complex_subject_class_ids: BTreeMap<String, u32>,
    /// Interned IDs for classes appearing in `complex_rules` ancestor segments only; `AncestorStack`
    /// ignores classes outside this map so simple `.class` rules never bloat ancestor lookups.
    pub(crate) complex_ancestor_class_ids: BTreeMap<String, u32>,
    /// Complex rules whose subject has at least one class, indexed by `subject.classes[0]`.
    pub(crate) complex_by_subject_class: BTreeMap<u32, Vec<usize>>,
    /// Complex rules whose subject has no class, indexed by `required_ancestor_classes[0]`.
    pub(crate) complex_by_ancestor_class: BTreeMap<u32, Vec<usize>>,
    /// Complex rules without any class (`blockquote p`), indexed by the subject's tag.
    pub(crate) complex_by_subject_tag: BTreeMap<String, Vec<usize>>,
    pub(crate) white_space: PropRules<WhiteSpace>,
    pub(crate) display: PropRules<CssDisplay>,
    /// `font-style`: whether it is italic.
    pub(crate) italic: PropRules<bool>,
    /// `font-weight`: whether it is bold.
    pub(crate) bold: PropRules<bool>,
}

impl CssRules {
    pub(crate) fn new_local_overlay(manifest: &CssRules) -> Self {
        Self {
            next_order: manifest.next_order,
            // Reserve the high bit so local interned class IDs never collide with manifest IDs.
            next_class_id: 1u32 << 31,
            ..Self::default()
        }
    }

    /// Whether a rule was dropped at a cap since the last call. Several sources feed one rule
    /// set, so the caller asks after each source to learn whether that source lost rules.
    pub(crate) fn take_rule_cap_reached(&mut self) -> bool {
        std::mem::take(&mut self.rule_cap_reached)
    }

    pub(crate) fn has_simple_rules(&self) -> bool {
        !self.classes.is_empty() || !self.tag_classes.is_empty()
    }

    pub(crate) fn lookup_tag_class(&self, tag: &str, cls: &str) -> Option<SimpleAlignRule> {
        self.tag_classes.get(cls)?.get(tag).copied()
    }

    fn intern_class(&mut self, cls: &str) -> u32 {
        if let Some(&id) = self.class_intern.get(cls) {
            return id;
        }
        let id = self.next_class_id;
        self.next_class_id = self.next_class_id.wrapping_add(1);
        self.class_intern.insert(cls.to_string(), id);
        id
    }

    /// The rank of a rule whose selector has `class_count` classes, next in the source order.
    fn next_rank(&mut self, class_count: u16, important: bool) -> Rank {
        self.next_order = self.next_order.saturating_add(1);
        (important, class_count, self.next_order)
    }

    fn insert_class(
        &mut self,
        cls: String,
        val: CssAlignValue,
        rank: Rank,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        if let Some(existing) = self.classes.get_mut(&cls) {
            if rank >= existing.0 {
                *existing = (rank, val, existing.2);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_CSS_RULES {
            self.rule_cap_reached = true;
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.classes
                .get(&cls)
                .map(|r| r.2)
                .unwrap_or_else(|| origins.intern_local(format!("s:{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.classes.insert(cls, (rank, val, origin_id));
    }

    pub(crate) fn insert_tag_class(
        &mut self,
        tag: String,
        cls: String,
        val: CssAlignValue,
        rank: Rank,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        if let Some(existing) = self.tag_classes.get_mut(&cls).and_then(|m| m.get_mut(&tag)) {
            if rank >= existing.0 {
                *existing = (rank, val, existing.2);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_CSS_RULES {
            self.rule_cap_reached = true;
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.lookup_tag_class(&tag, &cls)
                .map(|r| r.2)
                .unwrap_or_else(|| origins.intern_local(format!("t:{tag}.{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.tag_classes
            .entry(cls)
            .or_default()
            .insert(tag, (rank, val, origin_id));
    }

    /// Adds the rule of one property for `tag`, `.class`, or `tag.class` to `table`. A later rule
    /// for the same element replaces an earlier one unless the earlier one outranks it.
    fn insert_prop<V>(
        &mut self,
        table: fn(&mut Self) -> &mut PropRules<V>,
        subject: &CssSimpleSelector,
        (val, important): (Option<V>, bool),
    ) {
        let rule = (self.next_rank(subject.class_count, important), val);
        let room = self.simple_rule_count < MAX_SIMPLE_CSS_RULES;
        match table(self).insert(subject, rule, room) {
            Inserted::New => self.simple_rule_count += 1,
            Inserted::Existing => {}
            Inserted::Dropped => self.rule_cap_reached = true,
        }
    }

    pub(crate) fn insert_complex(
        &mut self,
        ancestors: Vec<(CssSimpleSelector, CssCombinator)>,
        subject: CssSimpleSelector,
        align: Option<(CssAlignValue, bool)>,
        font: FontDecls,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let order = self.next_order;
        let mut class_count = subject.class_count;
        let mut tag_count = u16::from(subject.tag.is_some());
        let mut selector_key = String::new();
        for (sel, comb) in &ancestors {
            class_count = class_count.saturating_add(sel.class_count);
            tag_count = tag_count.saturating_add(u16::from(sel.tag.is_some()));
            selector_key.push_str(&sel.canonical_str());
            match comb {
                CssCombinator::Descendant => selector_key.push(' '),
                CssCombinator::Child => selector_key.push_str(" > "),
            }
        }
        selector_key.push_str(&subject.canonical_str());

        if let Some(&existing_idx) = self.complex_index_by_key.get(&selector_key) {
            let existing = &mut self.complex_rules[existing_idx];
            let align_changed = ComplexDecl::replace(&mut existing.align, align, order);
            let italic_changed = ComplexDecl::replace(&mut existing.italic, font.italic, order);
            let bold_changed = ComplexDecl::replace(&mut existing.bold, font.bold, order);
            self.has_complex_font |= italic_changed || bold_changed;
            if align_changed || italic_changed || bold_changed {
                self.complex_revision = self.complex_revision.wrapping_add(1);
            }
            return;
        }
        if self.complex_rules.len() >= MAX_COMPLEX_CSS_RULES {
            self.rule_cap_reached = true;
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.complex_index_by_key
                .get(&selector_key)
                .map(|&idx| m.complex_rules[idx].origin_id)
                .unwrap_or_else(|| origins.intern_local(format!("c:{selector_key}")))
        } else {
            origins.alloc_fresh()
        };
        let subject_is_direct_child = ancestors
            .last()
            .is_some_and(|(_, comb)| *comb == CssCombinator::Child);
        let mut subject_ids = Vec::with_capacity(subject.classes.len());
        for cls in &subject.classes {
            let id = self.intern_class(cls);
            self.complex_subject_class_ids.insert(cls.clone(), id);
            subject_ids.push(id);
        }
        subject_ids.sort_unstable();
        subject_ids.dedup();
        let interned_subject = InternedSimpleSelector {
            tag: subject.tag,
            classes: subject_ids,
        };

        let mut required_ancestor_classes: Vec<u32> = Vec::new();
        let mut child_runs: Vec<Vec<InternedSimpleSelector>> = Vec::new();
        let mut current_run: Vec<InternedSimpleSelector> = Vec::new();
        for (sel, comb) in ancestors {
            let mut seg_ids = Vec::with_capacity(sel.classes.len());
            for cls in &sel.classes {
                let id = self.intern_class(cls);
                self.complex_ancestor_class_ids.insert(cls.clone(), id);
                seg_ids.push(id);
                if !required_ancestor_classes.contains(&id) {
                    required_ancestor_classes.push(id);
                }
            }
            seg_ids.sort_unstable();
            seg_ids.dedup();
            current_run.push(InternedSimpleSelector {
                tag: sel.tag,
                classes: seg_ids,
            });
            if comb == CssCombinator::Descendant {
                child_runs.push(std::mem::take(&mut current_run));
            }
        }
        if !current_run.is_empty() {
            child_runs.push(current_run);
        }
        let idx = self.complex_rules.len();
        if let Some(&anchor) = interned_subject.classes.first() {
            self.complex_by_subject_class
                .entry(anchor)
                .or_default()
                .push(idx);
        } else if let Some(&anchor) = required_ancestor_classes.first() {
            self.complex_by_ancestor_class
                .entry(anchor)
                .or_default()
                .push(idx);
        } else if let Some(tag) = &interned_subject.tag {
            self.complex_by_subject_tag
                .entry(tag.clone())
                .or_default()
                .push(idx);
        }
        self.complex_index_by_key.insert(selector_key, idx);
        let decl = |value: Option<FontDecl>| {
            value.map(|(value, important)| ComplexDecl {
                order,
                important,
                value,
            })
        };
        self.has_complex_font |= font.italic.is_some() || font.bold.is_some();
        self.complex_rules.push(CssComplexRule {
            child_runs,
            subject_is_direct_child,
            required_ancestor_classes,
            subject: interned_subject,
            class_count,
            tag_count,
            align: align.map(|(value, important)| ComplexDecl {
                order,
                important,
                value,
            }),
            italic: decl(font.italic),
            bold: decl(font.bold),
            origin_id,
        });
        self.complex_revision = self.complex_revision.wrapping_add(1);
    }
}

#[derive(Debug, Default)]
pub(crate) struct CssStyleSummary {
    pub(crate) has_vertical_rl: bool,
    pub(crate) rules: CssRules,
}

pub(crate) fn scan_css_styles<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    manifest: &HashMap<String, ManifestItem>,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    origins: &mut OriginAllocator,
    warnings: &mut ImportWarningLog,
) -> CssStyleSummary {
    let mut summary = CssStyleSummary::default();
    let mut css_paths: Vec<&str> = manifest
        .values()
        .filter(|m| {
            m.media_type.eq_ignore_ascii_case("text/css")
                || m.path.to_ascii_lowercase().ends_with(".css")
        })
        .map(|m| m.path.as_str())
        .collect();
    css_paths.sort_unstable();
    css_paths.dedup();
    for path in css_paths {
        if let Ok(css) = read_zip_string(archive, zip_index, path, budget, warnings) {
            if !summary.has_vertical_rl && css_declares_vertical_rl(&css) {
                summary.has_vertical_rl = true;
            }
            parse_css_rules(&css, &mut summary.rules, None, origins);
            if summary.rules.take_rule_cap_reached() && content_budget.note_css_rule_cap_reached() {
                warnings.push_structured_summary(css_rule_limit_warning(path));
            }
        }
    }
    summary
}

/// Warning for a stylesheet or chapter `<style>` that lost rules to the rule caps.
pub(crate) fn css_rule_limit_warning(source_path: &str) -> StructuredWarning {
    StructuredWarning::from(WarningDetail::EpubCssRuleLimitReached {
        path: short_path(source_path).into_owned(),
    })
}

/// The keywords of a declaration value, lowercased with one space between them, and whether it is
/// `!important`. `None` when anything else follows a `!`, as a reader drops such a declaration.
fn decl_keywords(raw: &str) -> Option<(String, bool)> {
    let value = raw.to_ascii_lowercase().replace(EMPTY_COMMENT, " ");
    let (value, important) = match value.split_once('!') {
        Some((value, priority)) if priority.trim() == "important" => (value, true),
        Some(_) => return None,
        None => (value.as_str(), false),
    };
    Some((collapse_ws(value), important))
}

/// The winning declaration of `prop` in a declaration list: a later one replaces an earlier
/// one unless only the earlier one is `!important`.
fn find_decl<T>(
    style: &str,
    prop: &str,
    parse: impl Fn(&str) -> Option<(T, bool)>,
) -> Option<(T, bool)> {
    let stripped = strip_css_comments(style);
    let mut found: Option<(T, bool)> = None;
    for (name, val) in declarations(&stripped) {
        if name.eq_ignore_ascii_case(prop)
            && let Some((parsed, imp)) = parse(val)
            && found.as_ref().is_none_or(|(_, prev_imp)| imp || !prev_imp)
        {
            found = Some((parsed, imp));
        }
    }
    found
}

pub(crate) fn parse_css_align_decl(raw: &str) -> Option<(CssAlignValue, bool)> {
    let (value, important) = decl_keywords(raw)?;
    let val = match value.as_str() {
        "left" | "-webkit-left" | "-moz-left" => CssAlignValue::Left,
        "center" | "-webkit-center" | "-moz-center" => CssAlignValue::Center,
        "right" | "-webkit-right" | "-moz-right" => CssAlignValue::Right,
        "end" => CssAlignValue::End,
        "justify" | "justify-all" | "start" | "initial" | "unset" => CssAlignValue::Justify,
        "inherit" => CssAlignValue::Inherit,
        _ => return None,
    };
    Some((val, important))
}

pub(crate) fn parse_css_align_value(raw: &str) -> Option<CssAlignValue> {
    parse_css_align_decl(raw).map(|(v, _)| v)
}

pub(crate) fn parse_inline_style_text_align_decl(style: &str) -> Option<(CssAlignValue, bool)> {
    find_decl(style, "text-align", parse_css_align_decl)
}

/// The `white-space` a declaration list sets, with its `!important` flag. A `None` value is
/// `inherit` (or `unset`, the same for an inherited property).
pub(crate) fn parse_white_space_decl(declarations: &str) -> Option<(Option<WhiteSpace>, bool)> {
    find_decl(declarations, "white-space", |raw| {
        let (value, important) = decl_keywords(raw)?;
        let val = match value.as_str() {
            "inherit" | "unset" => None,
            value => Some(WhiteSpace::from_css(value)?),
        };
        Some((val, important))
    })
}

/// The `display` box kind a declaration list sets, with its `!important` flag.
/// Floated elements (`float: left` / `float: right`, such as EPUB dropcaps styled with
/// `float: left; display: block`) stay inline so they never split a word.
pub(crate) fn parse_display_decl(declarations: &str) -> Option<(Option<CssDisplay>, bool)> {
    let is_floated = find_decl(declarations, "float", |raw| {
        let (value, important) = decl_keywords(raw)?;
        match value.as_str() {
            "left" | "right" | "inline-start" | "inline-end" => Some((true, important)),
            "none" | "initial" | "unset" => Some((false, important)),
            _ => None,
        }
    })
    .is_some_and(|(floated, _)| floated);
    find_decl(declarations, "display", |raw| {
        let (value, important) = decl_keywords(raw)?;
        let val = match display_box(&value)? {
            DisplayBox::Block if !is_floated => Some(CssDisplay::Block),
            DisplayBox::Block | DisplayBox::Inline => Some(CssDisplay::Inline),
            DisplayBox::Inherited => None,
            DisplayBox::None | DisplayBox::Other => return None,
        };
        Some((val, important))
    })
}

/// Whether a declaration list hides its element: the `display` that wins in it is `none`.
pub(crate) fn declares_display_none(style: &str) -> bool {
    let display = find_decl(style, "display", |raw| {
        let (value, important) = decl_keywords(raw)?;
        Some((display_box(&value)?, important))
    });
    matches!(display, Some((DisplayBox::None, _)))
}

/// What a `display` value makes of an element.
enum DisplayBox {
    None,
    Block,
    Inline,
    Inherited,
    /// A box that is neither, such as a table cell, or one that only the reader can tell.
    Other,
}

/// Reads the keywords of a `display` value. `None` when it is not one, as a reader keeps the
/// declaration that won before it.
fn display_box(value: &str) -> Option<DisplayBox> {
    Some(match value {
        "none" => DisplayBox::None,
        "block" | "list-item" | "flow-root" | "flex" | "grid" | "table" => DisplayBox::Block,
        "inline" | "inline-block" | "inline-flex" | "inline-grid" | "inline-table" | "contents"
        | "initial" => DisplayBox::Inline,
        "inherit" | "unset" => DisplayBox::Inherited,
        "table-row-group"
        | "table-header-group"
        | "table-footer-group"
        | "table-row"
        | "table-cell"
        | "table-column-group"
        | "table-column"
        | "table-caption"
        | "ruby-base"
        | "ruby-text"
        | "ruby-base-container"
        | "ruby-text-container"
        | "-webkit-box"
        | "-webkit-flex"
        | "-webkit-inline-box"
        | "-webkit-inline-flex"
        | "revert"
        | "revert-layer" => DisplayBox::Other,
        _ if has_css_function(value, "var") => DisplayBox::Other,
        _ => return display_pair(value),
    })
}

/// The box of a `display` value that names its outer kind, its inner kind, or both, as in `run-in`,
/// `block flow-root`, or `inline flow list-item`, each at most once and in any order. The outer kind
/// says how it stands in the text around it. `None` when `value` is no such pair.
fn display_pair(value: &str) -> Option<DisplayBox> {
    let (mut outer, mut inner, mut is_item) = (None, None, false);
    let is_new = |word| match word {
        "block" | "inline" | "run-in" => outer.replace(word).is_none(),
        "flow" | "flow-root" | "table" | "flex" | "grid" | "ruby" | "math" => {
            inner.replace(word).is_none()
        }
        "list-item" => !std::mem::replace(&mut is_item, true),
        _ => false,
    };
    let is_pair = !value.is_empty()
        && value.split(' ').all(is_new)
        && (!is_item || matches!(inner, None | Some("flow" | "flow-root")));
    is_pair.then_some(match (outer, inner) {
        (Some("block"), _) => DisplayBox::Block,
        (Some("inline"), _) => DisplayBox::Inline,
        (None, Some("flow-root" | "flex" | "grid" | "table")) => DisplayBox::Block,
        (None, _) if is_item => DisplayBox::Block,
        _ => DisplayBox::Other,
    })
}

/// Whether `value` calls the function `name`, by its whole name and outside of any string.
fn has_css_function(value: &str, name: &str) -> bool {
    let mut at = 0;
    while at < value.len() {
        let end = css_unit_end(value, at);
        if value[at..end].eq_ignore_ascii_case(name) && value[end..].starts_with('(') {
            return true;
        }
        at = end;
    }
    false
}

/// The numbering a declaration list gives an ordered list.
pub(crate) fn parse_list_style_type(style: &str) -> Option<OrderedListStyle> {
    let found = find_decl(style, "list-style-type", |raw| {
        let (value, important) = decl_keywords(raw)?;
        let numbering = OrderedListStyle::from_css_list_style_type(&value)?;
        Some((numbering, important))
    });
    found.map(|(numbering, _)| numbering)
}

/// The direction a declaration list sets.
pub(crate) fn parse_inline_style_direction(style: &str) -> Option<TextDirection> {
    let found = find_decl(style, "direction", |raw| {
        let (value, important) = decl_keywords(raw)?;
        let dir = match value.as_str() {
            "rtl" => TextDirection::Rtl,
            "ltr" => TextDirection::Ltr,
            _ => return None,
        };
        Some((dir, important))
    });
    found.map(|(dir, _)| dir)
}

/// Extracts `.class`, `tag.class`, multi-class, and descendant/child `text-align`, `font-style`,
/// and `font-weight` rules (such as `.poem p` or `div.poem > p`), and `tag`, `.class`, and
/// `tag.class` `white-space` and `display` rules, from top-level CSS rules.
/// Skips `@`-rules (`@media`, `@page`, `@font-face`) and pseudo/attribute/sibling/ID selectors.
/// For `text-align` it also skips selectors with no class anywhere (`body`, `p`, `div p`), so
/// global rules never override Quire's book typography; `white-space` decides what text a run
/// holds and a font rule which words are emphasised, so `pre { white-space: pre-wrap }` and
/// `cite { font-style: italic }` count. Single dominant start-edge selectors (>50% of
/// paragraphs) are stripped book-wide during post-processing.
pub(crate) fn parse_css_rules(
    css: &str,
    out: &mut CssRules,
    manifest: Option<&CssRules>,
    origins: &mut OriginAllocator,
) {
    let stripped = strip_css_comments(css);
    let bytes = stripped.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let sel_start = i;
        while i < bytes.len() && !matches!(bytes[i], b'{' | b';') {
            i = css_unit_end(&stripped, i);
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b';' {
            // Top-level @import / @charset / @namespace statement.
            i += 1;
            continue;
        }
        let selector_list = stripped[sel_start..i].trim();
        // Advance through the matching `{ ... }` block.
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        while i < bytes.len() && depth > 0 {
            match bytes[i] {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i = css_unit_end(&stripped, i);
        }
        if depth != 0 || selector_list.starts_with('@') {
            continue;
        }
        let body_end = i - 1;
        let body = &stripped[body_start..body_end];
        let align = parse_inline_style_text_align_decl(body);
        let white_space = parse_white_space_decl(body);
        let display = parse_display_decl(body);
        let font = parse_font_decls(body);
        let has_font = font != FontDecls::default();
        if align.is_none() && white_space.is_none() && display.is_none() && !has_font {
            continue;
        }

        for raw_sel in split_selector_list(selector_list) {
            let Some((ancestors, subject)) = parse_selector(raw_sel) else {
                continue;
            };
            let is_simple = ancestors.is_empty() && subject.classes.len() <= 1;
            if is_simple {
                if let Some(decl) = white_space {
                    out.insert_prop(|r| &mut r.white_space, &subject, decl);
                }
                if let Some(decl) = display {
                    out.insert_prop(|r| &mut r.display, &subject, decl);
                }
                if let Some(decl) = font.italic {
                    out.insert_prop(|r| &mut r.italic, &subject, decl);
                }
                if let Some(decl) = font.bold {
                    out.insert_prop(|r| &mut r.bold, &subject, decl);
                }
            }
            // Global tag-only rules (`body`, `p`, `div p`, `body > p`) never override Quire's
            // alignment.
            let has_class =
                !subject.classes.is_empty() || ancestors.iter().any(|(a, _)| !a.classes.is_empty());
            let align = align.filter(|_| has_class);
            if !is_simple {
                if align.is_some() || has_font {
                    out.insert_complex(ancestors, subject, align, font, manifest, origins);
                }
            } else if let Some((align_val, important)) = align
                && let Some(cls) = subject.classes.into_iter().next()
            {
                let rank = out.next_rank(subject.class_count, important);
                match subject.tag {
                    None => out.insert_class(cls, align_val, rank, manifest, origins),
                    Some(tag) => out.insert_tag_class(tag, cls, align_val, rank, manifest, origins),
                }
            }
        }
    }
}

/// Splits a CSS selector list on its `,` separators, which an escape (`.a\,b`) or a string holds
/// none of.
fn split_selector_list(selector_list: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < selector_list.len() {
        let end = css_unit_end(selector_list, i);
        if selector_list.as_bytes()[i] == b',' {
            out.push(&selector_list[start..i]);
            start = end;
        }
        i = end;
    }
    out.push(&selector_list[start..]);
    out
}

/// Decodes a CSS backslash escape sequence starting immediately after `\` per CSS Syntax Level 3
/// §4.3.7. Returns `(decoded_char, next_byte_index)`, or `None` on EOF, newline, or NUL/invalid
/// scalar value.
fn decode_css_escape(s: &str, start: usize) -> Option<(char, usize)> {
    let rest = s.get(start..)?;
    let first = rest.chars().next()?;
    if matches!(first, '\n' | '\r' | '\x0C') {
        return None;
    }
    if first.is_ascii_hexdigit() {
        let bytes = rest.as_bytes();
        let mut hex_len = 0usize;
        let mut val = 0u32;
        while hex_len < 6 && hex_len < bytes.len() && bytes[hex_len].is_ascii_hexdigit() {
            let d = match bytes[hex_len] {
                b'0'..=b'9' => u32::from(bytes[hex_len] - b'0'),
                b'a'..=b'f' => u32::from(bytes[hex_len] - b'a' + 10),
                b'A'..=b'F' => u32::from(bytes[hex_len] - b'A' + 10),
                _ => unreachable!(),
            };
            val = (val << 4) | d;
            hex_len += 1;
        }
        // CSS allows at most one optional whitespace delimiter after a hex escape.
        let mut consumed = hex_len;
        if consumed < bytes.len() {
            match bytes[consumed] {
                b'\r' => {
                    consumed += 1;
                    if consumed < bytes.len() && bytes[consumed] == b'\n' {
                        consumed += 1;
                    }
                }
                b' ' | b'\t' | b'\n' | b'\x0C' => consumed += 1,
                _ => {}
            }
        }
        if val == 0 {
            return None;
        }
        let ch = char::from_u32(val)?;
        Some((ch, start + consumed))
    } else {
        Some((first, start + first.len_utf8()))
    }
}

/// Parses one compound simple selector (`tag`, `.cls`, `tag.a.b`, `.foo\.bar`, `.\31 st`) starting
/// at `pos` inside `sel`, advancing `pos` to the next unescaped whitespace or `>` boundary.
fn parse_simple_selector_at(sel: &str, pos: &mut usize) -> Option<CssSimpleSelector> {
    let bytes = sel.as_bytes();
    let mut i = *pos;
    if i >= bytes.len() {
        return None;
    }

    let mut tag = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() || b == b'>' || b == b'.' {
            break;
        }
        if b == b'\\' {
            let (ch, next_i) = decode_css_escape(sel, i + 1)?;
            if !ch.is_ascii_alphanumeric() {
                return None;
            }
            tag.push(ch.to_ascii_lowercase());
            if tag.len() > MAX_CSS_TAG_BYTES {
                return None;
            }
            i = next_i;
            continue;
        }
        if b.is_ascii_alphanumeric() {
            tag.push((b as char).to_ascii_lowercase());
            if tag.len() > MAX_CSS_TAG_BYTES {
                return None;
            }
            i += 1;
        } else {
            return None;
        }
    }

    let mut classes = Vec::new();
    let mut class_count = 0u16;
    while i < bytes.len() && bytes[i] == b'.' {
        i += 1; // consume unescaped '.'
        class_count += 1;
        if usize::from(class_count) > MAX_CLASSES_PER_SELECTOR {
            return None;
        }
        let mut cls = String::new();
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_whitespace() || b == b'>' || b == b'.' {
                break;
            }
            if b == b'\\' {
                let (ch, next_i) = decode_css_escape(sel, i + 1)?;
                cls.push(ch);
                if cls.len() > MAX_CSS_CLASS_BYTES {
                    return None;
                }
                i = next_i;
                continue;
            }
            if matches!(
                b,
                b'+' | b'~'
                    | b':'
                    | b'['
                    | b']'
                    | b'#'
                    | b'*'
                    | b'('
                    | b')'
                    | b'@'
                    | b'"'
                    | b'\''
                    | b'{'
                    | b'}'
                    | b';'
                    | b','
                    | b'!'
                    | b'/'
                    | b'='
            ) {
                return None;
            }
            let ch = sel[i..].chars().next()?;
            cls.push(ch);
            if cls.len() > MAX_CSS_CLASS_BYTES {
                return None;
            }
            i += ch.len_utf8();
        }
        if cls.is_empty() {
            return None;
        }
        classes.push(cls);
    }

    // Must end at selector boundary (EOF, whitespace, or child combinator).
    if i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
        return None;
    }

    let tag_opt = if tag.is_empty() { None } else { Some(tag) };
    classes.sort();
    classes.dedup();
    if tag_opt.is_none() && classes.is_empty() {
        return None;
    }
    *pos = i;
    Some(CssSimpleSelector {
        tag: tag_opt,
        classes,
        class_count,
    })
}

fn parse_selector(
    raw: &str,
) -> Option<(Vec<(CssSimpleSelector, CssCombinator)>, CssSimpleSelector)> {
    let sel = raw.trim();
    if sel.is_empty() {
        return None;
    }

    let bytes = sel.as_bytes();
    let mut i = 0usize;
    let mut segments: Vec<CssSimpleSelector> = Vec::new();
    let mut combinators: Vec<CssCombinator> = Vec::new();

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if !segments.is_empty() {
            let comb = if bytes[i] == b'>' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= bytes.len() || bytes[i] == b'>' {
                    return None;
                }
                CssCombinator::Child
            } else {
                CssCombinator::Descendant
            };
            combinators.push(comb);
        } else if bytes[i] == b'>' {
            return None;
        }

        let parsed = parse_simple_selector_at(sel, &mut i)?;
        segments.push(parsed);
        if segments.len() > MAX_SELECTOR_SEGMENTS {
            return None;
        }
    }

    if segments.is_empty() || combinators.len() + 1 != segments.len() {
        return None;
    }
    let subject = segments.pop()?;
    let ancestors = segments.into_iter().zip(combinators).collect();
    Some((ancestors, subject))
}

/// Whether `css`, a stylesheet or a declaration list, sets vertical text anywhere, inside `@media`
/// too.
pub(crate) fn css_declares_vertical_rl(css: &str) -> bool {
    const PROPERTIES: &[&str] = &["writing-mode", "-epub-writing-mode", "-webkit-writing-mode"];
    let stripped = strip_css_comments(css);
    let every_rule = Declarations {
        rest: &stripped,
        in_blocks: true,
    };
    every_rule.into_iter().any(|(name, value)| {
        PROPERTIES.iter().any(|p| name.eq_ignore_ascii_case(p))
            && decl_keywords(value)
                .is_some_and(|(value, _)| matches!(value.as_str(), "vertical-rl" | "tb-rl"))
    })
}

/// The declarations of a list, such as a `style` attribute or the block of a rule, each as its name
/// and its value.
///
/// A `;` ends a declaration unless it is inside a string, a `url()`, or brackets. The text comes
/// from `strip_css_comments`, so the only comments in a value are the empty ones between two tokens.
fn declarations(list: &str) -> Declarations<'_> {
    Declarations {
        rest: list,
        in_blocks: false,
    }
}

struct Declarations<'c> {
    rest: &'c str,
    /// The text is a whole stylesheet, where the braces of a rule end a declaration too.
    in_blocks: bool,
}

impl<'c> Iterator for Declarations<'c> {
    type Item = (&'c str, &'c str);

    fn next(&mut self) -> Option<Self::Item> {
        while !self.rest.is_empty() {
            let text = self.rest;
            let (mut at, mut depth, mut colon) = (0, 0usize, None);
            while let Some(&b) = text.as_bytes().get(at) {
                match b {
                    b'{' | b'}' if self.in_blocks => break,
                    b';' if depth == 0 => break,
                    b':' if depth == 0 && colon.is_none() => colon = Some(at),
                    b'(' | b'[' | b'{' => depth += 1,
                    b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                at = css_unit_end(text, at);
            }
            self.rest = text.get(at + 1..).unwrap_or_default();
            if let Some(colon) = colon {
                return Some((text[..colon].trim(), &text[colon + 1..at]));
            }
        }
        None
    }
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_') || !b.is_ascii()
}

/// The end of the piece of `css` that starts at `at`: a whole string, comment, name with its
/// escapes, or unquoted `url()`, or else one character. Punctuation inside one of those ends
/// nothing around it.
fn css_unit_end(css: &str, at: usize) -> usize {
    let bytes = css.as_bytes();
    let escape_end = |at: usize| decode_css_escape(css, at + 1).map_or(at + 1, |(_, end)| end);
    match bytes[at] {
        quote @ (b'"' | b'\'') => {
            let mut i = at + 1;
            while let Some(&b) = bytes.get(i) {
                i = match b {
                    b'\\' if css[i + 1..].starts_with("\r\n") => i + 3,
                    b'\\' if css[i + 1..].starts_with(['\n', '\r', '\x0C']) => i + 2,
                    b'\\' => escape_end(i),
                    // A string without its closing quote ends with its line.
                    b'\n' | b'\r' | b'\x0C' => return i,
                    b if b == quote => return i + 1,
                    _ => i + 1,
                };
            }
            i
        }
        b'/' if css[at..].starts_with("/*") => {
            let end = css[at + 2..].find("*/");
            end.map_or(css.len(), |len| at + 2 + len + 2)
        }
        b if b == b'\\' || is_name_byte(b) => {
            let mut i = at;
            while let Some(&b) = bytes.get(i) {
                i = match b {
                    b'\\' => escape_end(i),
                    b if is_name_byte(b) => i + 1,
                    _ => break,
                };
            }
            let is_url = css[at..i].eq_ignore_ascii_case("url") && bytes.get(i) == Some(&b'(');
            let holds_string = || css[i + 1..].trim_start().starts_with(['"', '\'']);
            if is_url && !holds_string() {
                while let Some(&b) = bytes.get(i) {
                    match b {
                        b')' => return i + 1,
                        b'\\' => i = escape_end(i),
                        _ => i += 1,
                    }
                }
            }
            i
        }
        _ => at + 1,
    }
}

/// `css` without its comments, copied only when it has one.
///
/// A comment separates the tokens around it: `nor/**/mal` is two names, not one, and
/// `.a/**/.b` is still one selector, as a comment is not a space. So one stays, as `/**/`, where
/// its two sides would otherwise read as a single token.
fn strip_css_comments(css: &str) -> Cow<'_, str> {
    if !css.contains("/*") {
        return Cow::Borrowed(css);
    }
    let mut out = String::with_capacity(css.len());
    let (mut at, mut after_name) = (0, false);
    while at < css.len() {
        let mut end = css_unit_end(css, at);
        if css[at..].starts_with("/*") {
            while css[end..].starts_with("/*") {
                end = css_unit_end(css, end);
            }
            if joins_token(&out, after_name, &css.as_bytes()[end..]) {
                out.push_str(EMPTY_COMMENT);
                after_name = false;
            }
        } else {
            out.push_str(&css[at..end]);
            let first = css.as_bytes()[at];
            after_name = first == b'\\' || is_name_byte(first);
        }
        at = end;
    }
    Cow::Owned(out)
}

/// What `strip_css_comments` leaves of a comment between two tokens.
const EMPTY_COMMENT: &str = "/**/";

/// Whether `after` would go on with the last token of `before`, which is a name or a number when
/// `after_name` says so.
fn joins_token(before: &str, after_name: bool, after: &[u8]) -> bool {
    let is_number = match after {
        [b'.', next, ..] => next.is_ascii_digit(),
        [next, ..] => next.is_ascii_digit(),
        [] => false,
    };
    match after.first() {
        None => false,
        Some(b'*') => before.ends_with('/'),
        Some(&next) if after_name => {
            is_number || is_name_byte(next) || matches!(next, b'\\' | b'%' | b'(' | b'+')
        }
        Some(_) => is_number && before.ends_with(['+', '.']),
    }
}

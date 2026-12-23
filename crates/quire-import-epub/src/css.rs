//! CSS `text-align`, `white-space`, and `direction` parsing for manifest stylesheets and chapter
//! `<style>` blocks.
//!
//! The output is `CssRules`. For `text-align`: simple `.class` and `tag.class` tables, plus
//! complex rules (multi-class, descendant, child) whose class names are interned to `u32` IDs.
//! For `white-space`: `tag`, `.class`, and `tag.class` tables only (`WhiteSpaceRules`). Matching
//! and its caches live in `xhtml/align.rs`, which relies on two contracts kept here:
//! - `complex_revision` changes whenever the complex rule set changes, so a chapter `<style>`
//!   that adds none leaves the import-wide match cache valid.
//! - Each table is capped (`MAX_SIMPLE_ALIGN_RULES`, `MAX_COMPLEX_ALIGN_RULES`). A rule dropped
//!   at a cap sets a flag that the caller takes after each source (`take_rule_cap_reached`) and
//!   routes through `ImportContentBudget::note_css_rule_cap_reached` so at most one book-level
//!   summary warning emits naming the first source that hit the cap.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog, short_path};
use quire_core::importer::zip_io::{ZipBudget, ZipIndex, read_zip_string};
use quire_core::model::TextDirection;

use crate::opf::ManifestItem;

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
    /// `pre` (or `<pre>`): preformatted block in the flow; newlines and spaces stay.
    Pre,
}

impl WhiteSpace {
    pub(crate) const fn preserves_spaces(self) -> bool {
        matches!(self, Self::Preserve | Self::Pre)
    }
}

/// `(cascade_order, important, value)`, where a `None` value is `inherit`.
pub(crate) type WhiteSpaceRule = (u32, bool, Option<WhiteSpace>);

/// Stylesheet `white-space` rules. Only compound selectors without combinators are read:
/// `pre`, `.verse`, `p.verse`.
#[derive(Debug, Default)]
pub(crate) struct WhiteSpaceRules {
    pub(crate) tags: BTreeMap<String, WhiteSpaceRule>,
    pub(crate) classes: BTreeMap<String, WhiteSpaceRule>,
    /// `class` -> (`tag` -> rule), as `CssRules::tag_classes`.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, WhiteSpaceRule>>,
}

impl WhiteSpaceRules {
    pub(crate) fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.classes.is_empty() && self.tag_classes.is_empty()
    }
}

/// CSS `display`, reduced to whether an element generates a block-level box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssDisplay {
    Block,
    Inline,
}

/// `(cascade_order, important, value)`, where a `None` value is `inherit`.
pub(crate) type DisplayRule = (u32, bool, Option<CssDisplay>);

/// Stylesheet `display` rules for `tag`, `.class`, and `tag.class` selectors.
#[derive(Debug, Default)]
pub(crate) struct DisplayRules {
    pub(crate) tags: BTreeMap<String, DisplayRule>,
    pub(crate) classes: BTreeMap<String, DisplayRule>,
    /// `class` -> (`tag` -> rule), as `CssRules::tag_classes`.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, DisplayRule>>,
}

impl DisplayRules {
    pub(crate) fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.classes.is_empty() && self.tag_classes.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CssSimpleSelector {
    pub(crate) tag: Option<String>,
    pub(crate) classes: Vec<String>,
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
        if self.local_ids.len() >= MAX_SIMPLE_ALIGN_RULES {
            return OriginId::LOCAL_OVERFLOW;
        }
        let id = self.alloc_fresh();
        self.local_ids.insert(key, id);
        id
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
    pub(crate) order: u32,
    pub(crate) important: bool,
    pub(crate) value: CssAlignValue,
    pub(crate) origin_id: OriginId,
}

pub(crate) const MAX_SIMPLE_ALIGN_RULES: usize = 65_536;
pub(crate) const MAX_COMPLEX_ALIGN_RULES: usize = 1024;
const MAX_SELECTOR_SEGMENTS: usize = 8;
const MAX_CLASSES_PER_SELECTOR: usize = 16;
/// Maximum byte length of a CSS tag name (HTML/SVG/MathML tags are <= 14 bytes).
pub(crate) const MAX_CSS_TAG_BYTES: usize = 64;
/// Maximum byte length of a CSS class token tracked for alignment rules.
const MAX_CSS_CLASS_BYTES: usize = 128;

pub(crate) type SimpleAlignRule = (u32, bool, CssAlignValue, OriginId);

#[derive(Debug, Default)]
pub(crate) struct CssRules {
    next_order: u32,
    next_class_id: u32,
    simple_rule_count: usize,
    /// Set when a rule is dropped because `MAX_SIMPLE_ALIGN_RULES` or `MAX_COMPLEX_ALIGN_RULES`
    /// was reached. Cleared by `take_rule_cap_reached`.
    rule_cap_reached: bool,
    /// Incremented whenever a complex rule is added or modified, so per-document `<style>` closes
    /// only refresh `<html>` and invalidate complex caches when the complex rule set actually changes.
    pub(crate) complex_revision: u32,
    /// `.class` -> `(cascade_order, important, CssAlignValue, origin_id)` (case-sensitive class).
    pub(crate) classes: BTreeMap<String, SimpleAlignRule>,
    /// `class` -> (`tag` -> `SimpleAlignRule`) for O(log C + log T) lookups with zero key cloning.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, SimpleAlignRule>>,
    /// Multi-class (`.a.b`, `p.a.b`) and descendant/child (`.poem p`, `div.poem > p`) rules
    /// containing at least one class selector.
    pub(crate) complex_rules: Vec<CssComplexRule>,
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
    pub(crate) white_space: WhiteSpaceRules,
    pub(crate) display: DisplayRules,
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

    pub(crate) fn insert_class(
        &mut self,
        cls: String,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        if let Some(existing) = self.classes.get_mut(&cls) {
            if important || !existing.1 {
                *existing = (self.next_order, important, val, existing.3);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
            self.rule_cap_reached = true;
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.classes
                .get(&cls)
                .map(|r| r.3)
                .unwrap_or_else(|| origins.intern_local(format!("s:{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.classes
            .insert(cls, (self.next_order, important, val, origin_id));
    }

    pub(crate) fn insert_tag_class(
        &mut self,
        tag: String,
        cls: String,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        if let Some(existing) = self.tag_classes.get_mut(&cls).and_then(|m| m.get_mut(&tag)) {
            if important || !existing.1 {
                *existing = (self.next_order, important, val, existing.3);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
            self.rule_cap_reached = true;
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.lookup_tag_class(&tag, &cls)
                .map(|r| r.3)
                .unwrap_or_else(|| origins.intern_local(format!("t:{tag}.{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.tag_classes
            .entry(cls)
            .or_default()
            .insert(tag, (self.next_order, important, val, origin_id));
    }

    /// Adds a `white-space` rule for `tag`, `.class`, or `tag.class`. A later rule for the same
    /// selector replaces an earlier one unless only the earlier one is `!important`.
    fn insert_white_space(
        &mut self,
        tag: Option<String>,
        class: Option<String>,
        val: Option<WhiteSpace>,
        important: bool,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let rule = (self.next_order, important, val);
        let rules = &mut self.white_space;
        let slot = match (tag, class) {
            (Some(tag), None) => rules.tags.entry(tag),
            (None, Some(cls)) => rules.classes.entry(cls),
            (Some(tag), Some(cls)) => rules.tag_classes.entry(cls).or_default().entry(tag),
            (None, None) => return,
        };
        match slot {
            std::collections::btree_map::Entry::Occupied(mut existing) => {
                if important || !existing.get().1 {
                    existing.insert(rule);
                }
            }
            std::collections::btree_map::Entry::Vacant(vacant) => {
                if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
                    self.rule_cap_reached = true;
                    return;
                }
                self.simple_rule_count += 1;
                vacant.insert(rule);
            }
        }
    }

    /// Adds a `display` rule for `tag`, `.class`, or `tag.class`.
    fn insert_display(
        &mut self,
        tag: Option<String>,
        class: Option<String>,
        val: Option<CssDisplay>,
        important: bool,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let rule = (self.next_order, important, val);
        let rules = &mut self.display;
        let slot = match (tag, class) {
            (Some(tag), None) => rules.tags.entry(tag),
            (None, Some(cls)) => rules.classes.entry(cls),
            (Some(tag), Some(cls)) => rules.tag_classes.entry(cls).or_default().entry(tag),
            (None, None) => return,
        };
        match slot {
            std::collections::btree_map::Entry::Occupied(mut existing) => {
                if important || !existing.get().1 {
                    existing.insert(rule);
                }
            }
            std::collections::btree_map::Entry::Vacant(vacant) => {
                if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
                    self.rule_cap_reached = true;
                    return;
                }
                self.simple_rule_count += 1;
                vacant.insert(rule);
            }
        }
    }

    pub(crate) fn insert_complex(
        &mut self,
        ancestors: Vec<(CssSimpleSelector, CssCombinator)>,
        subject: CssSimpleSelector,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let mut class_count = u16::try_from(subject.classes.len()).unwrap_or(u16::MAX);
        let mut tag_count = u16::from(subject.tag.is_some());
        let mut selector_key = String::new();
        for (sel, comb) in &ancestors {
            class_count =
                class_count.saturating_add(u16::try_from(sel.classes.len()).unwrap_or(u16::MAX));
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
            if important || !existing.important {
                existing.order = self.next_order;
                existing.important = important;
                existing.value = val;
                self.complex_revision = self.complex_revision.wrapping_add(1);
            }
            return;
        }
        if self.complex_rules.len() >= MAX_COMPLEX_ALIGN_RULES {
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
        }
        self.complex_index_by_key.insert(selector_key, idx);
        self.complex_rules.push(CssComplexRule {
            child_runs,
            subject_is_direct_child,
            required_ancestor_classes,
            subject: interned_subject,
            class_count,
            tag_count,
            order: self.next_order,
            important,
            value: val,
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
    StructuredWarning::epub_css_rule_limit_reached(short_path(source_path).into_owned())
}

/// The first token of a declaration value (unallocated slice) and whether it is `!important`.
fn decl_value_token(raw: &str) -> (&str, bool) {
    let trimmed = raw.trim();
    let (val_part, important) = match trimmed.split_once('!') {
        Some((v, rest)) => (
            v.trim(),
            rest.split_whitespace()
                .next()
                .is_some_and(|w| w.eq_ignore_ascii_case("important")),
        ),
        None => (trimmed, false),
    };
    let first_tok = val_part.split_whitespace().next().unwrap_or("");
    (first_tok, important)
}

/// The winning declaration of `prop` in an already comment-stripped declaration list: a later one
/// replaces an earlier one unless only the earlier one is `!important`.
fn find_decl_stripped<T>(
    declarations: &str,
    prop: &str,
    parse: impl Fn(&str) -> Option<(T, bool)>,
) -> Option<(T, bool)> {
    let mut found: Option<(T, bool)> = None;
    for decl in declarations.split(';') {
        if let Some((name, val)) = decl.split_once(':')
            && name.trim().eq_ignore_ascii_case(prop)
            && let Some((parsed, imp)) = parse(val)
            && found.as_ref().is_none_or(|(_, prev_imp)| imp || !prev_imp)
        {
            found = Some((parsed, imp));
        }
    }
    found
}

/// The winning declaration of `prop` in a declaration list: a later one replaces an earlier
/// one unless only the earlier one is `!important`.
fn find_decl<T>(
    declarations: &str,
    prop: &str,
    parse: impl Fn(&str) -> Option<(T, bool)>,
) -> Option<(T, bool)> {
    let stripped = strip_css_comments(declarations);
    find_decl_stripped(&stripped, prop, parse)
}

pub(crate) fn parse_css_align_decl(raw: &str) -> Option<(CssAlignValue, bool)> {
    let (first_tok, important) = decl_value_token(raw);
    let val = if first_tok.eq_ignore_ascii_case("left")
        || first_tok.eq_ignore_ascii_case("-webkit-left")
        || first_tok.eq_ignore_ascii_case("-moz-left")
    {
        CssAlignValue::Left
    } else if first_tok.eq_ignore_ascii_case("center")
        || first_tok.eq_ignore_ascii_case("-webkit-center")
        || first_tok.eq_ignore_ascii_case("-moz-center")
    {
        CssAlignValue::Center
    } else if first_tok.eq_ignore_ascii_case("right")
        || first_tok.eq_ignore_ascii_case("-webkit-right")
        || first_tok.eq_ignore_ascii_case("-moz-right")
    {
        CssAlignValue::Right
    } else if first_tok.eq_ignore_ascii_case("end") {
        CssAlignValue::End
    } else if first_tok.eq_ignore_ascii_case("justify")
        || first_tok.eq_ignore_ascii_case("justify-all")
        || first_tok.eq_ignore_ascii_case("start")
        || first_tok.eq_ignore_ascii_case("initial")
        || first_tok.eq_ignore_ascii_case("unset")
    {
        CssAlignValue::Justify
    } else if first_tok.eq_ignore_ascii_case("inherit") {
        CssAlignValue::Inherit
    } else {
        return None;
    };
    Some((val, important))
}

pub(crate) fn parse_css_align_value(raw: &str) -> Option<CssAlignValue> {
    parse_css_align_decl(raw).map(|(v, _)| v)
}

pub(crate) fn parse_inline_style_text_align_decl(style: &str) -> Option<(CssAlignValue, bool)> {
    find_decl(style, "text-align", parse_css_align_decl)
}

fn parse_white_space_val(raw: &str) -> Option<(Option<WhiteSpace>, bool)> {
    let (first_tok, important) = decl_value_token(raw);
    let val = if first_tok.eq_ignore_ascii_case("normal")
        || first_tok.eq_ignore_ascii_case("nowrap")
        || first_tok.eq_ignore_ascii_case("initial")
    {
        Some(WhiteSpace::Collapse)
    } else if first_tok.eq_ignore_ascii_case("pre-line") {
        Some(WhiteSpace::PreserveBreaks)
    } else if first_tok.eq_ignore_ascii_case("pre-wrap")
        || first_tok.eq_ignore_ascii_case("break-spaces")
    {
        Some(WhiteSpace::Preserve)
    } else if first_tok.eq_ignore_ascii_case("pre") {
        Some(WhiteSpace::Pre)
    } else if first_tok.eq_ignore_ascii_case("inherit") || first_tok.eq_ignore_ascii_case("unset") {
        None
    } else {
        return None;
    };
    Some((val, important))
}

/// The `white-space` a declaration list sets, with its `!important` flag. A `None` value is
/// `inherit` (or `unset`, the same for an inherited property).
pub(crate) fn parse_white_space_decl(declarations: &str) -> Option<(Option<WhiteSpace>, bool)> {
    find_decl(declarations, "white-space", parse_white_space_val)
}

fn parse_display_decl_stripped(declarations: &str) -> Option<(Option<CssDisplay>, bool)> {
    let is_floated = find_decl_stripped(declarations, "float", |raw| {
        let (first_tok, important) = decl_value_token(raw);
        if first_tok.eq_ignore_ascii_case("left")
            || first_tok.eq_ignore_ascii_case("right")
            || first_tok.eq_ignore_ascii_case("inline-start")
            || first_tok.eq_ignore_ascii_case("inline-end")
        {
            Some((true, important))
        } else if first_tok.eq_ignore_ascii_case("none")
            || first_tok.eq_ignore_ascii_case("initial")
            || first_tok.eq_ignore_ascii_case("unset")
        {
            Some((false, important))
        } else {
            None
        }
    })
    .is_some_and(|(floated, _)| floated);
    find_decl_stripped(declarations, "display", |raw| {
        let (first_tok, important) = decl_value_token(raw);
        let val = if first_tok.eq_ignore_ascii_case("block")
            || first_tok.eq_ignore_ascii_case("list-item")
            || first_tok.eq_ignore_ascii_case("flow-root")
            || first_tok.eq_ignore_ascii_case("flex")
            || first_tok.eq_ignore_ascii_case("grid")
            || first_tok.eq_ignore_ascii_case("table")
        {
            if is_floated {
                Some(CssDisplay::Inline)
            } else {
                Some(CssDisplay::Block)
            }
        } else if first_tok.eq_ignore_ascii_case("inline")
            || first_tok.eq_ignore_ascii_case("inline-block")
            || first_tok.eq_ignore_ascii_case("inline-flex")
            || first_tok.eq_ignore_ascii_case("inline-grid")
            || first_tok.eq_ignore_ascii_case("inline-table")
            || first_tok.eq_ignore_ascii_case("contents")
            || first_tok.eq_ignore_ascii_case("initial")
        {
            Some(CssDisplay::Inline)
        } else if first_tok.eq_ignore_ascii_case("inherit")
            || first_tok.eq_ignore_ascii_case("unset")
        {
            None
        } else {
            return None;
        };
        Some((val, important))
    })
}

/// The `display` box kind a declaration list sets, with its `!important` flag.
/// Floated elements (`float: left` / `float: right`, such as EPUB dropcaps styled with
/// `float: left; display: block`) stay inline so they never split a word.
pub(crate) fn parse_display_decl(declarations: &str) -> Option<(Option<CssDisplay>, bool)> {
    let stripped = strip_css_comments(declarations);
    parse_display_decl_stripped(&stripped)
}

/// Parses CSS inline `style="direction: rtl | ltr"` respecting `!important` cascade precedence.
pub(crate) fn parse_inline_style_direction(style: &str) -> Option<TextDirection> {
    find_decl(style, "direction", |raw| {
        let (first_tok, imp) = decl_value_token(raw);
        if first_tok.eq_ignore_ascii_case("rtl") {
            Some((TextDirection::Rtl, imp))
        } else if first_tok.eq_ignore_ascii_case("ltr") {
            Some((TextDirection::Ltr, imp))
        } else {
            None
        }
    })
    .map(|(dir, _)| dir)
}

/// Extracts `.class`, `tag.class`, multi-class, and descendant/child `text-align` rules (such as
/// `.poem p` or `div.poem > p`), and `tag`, `.class`, and `tag.class` `white-space` rules, from
/// top-level CSS rules.
/// Skips `@`-rules (`@media`, `@page`, `@font-face`) and pseudo/attribute/sibling/ID selectors.
/// For `text-align` it also skips selectors with no class anywhere (`body`, `p`, `div p`), so
/// global rules never override Quire's book typography; `white-space` decides what text a run
/// holds, so `pre { white-space: pre-wrap }` counts. Single dominant start-edge selectors (>50%
/// of paragraphs) are stripped book-wide during post-processing.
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
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'\\' {
                if let Some((_, next_i)) = decode_css_escape(&stripped, i + 1) {
                    i = next_i;
                } else {
                    i = (i + 1).min(bytes.len());
                }
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                i += 1;
                continue;
            }
            if b == b'{' || b == b';' {
                break;
            }
            i += 1;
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
        // Advance through the matching `{ ... }` block tracking nested braces and quoted strings.
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        let mut body_quote: Option<u8> = None;
        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if let Some(q) = body_quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    body_quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => body_quote = Some(b),
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 || selector_list.starts_with('@') {
            continue;
        }
        let body_end = i - 1;
        let body = &stripped[body_start..body_end];
        let align = find_decl_stripped(body, "text-align", parse_css_align_decl);
        let white_space = find_decl_stripped(body, "white-space", parse_white_space_val);
        let display = parse_display_decl_stripped(body);
        if align.is_none() && white_space.is_none() && display.is_none() {
            continue;
        }

        for raw_sel in split_selector_list(selector_list) {
            let Some((ancestors, subject)) = parse_selector(raw_sel) else {
                continue;
            };
            if let Some((ws, important)) = white_space
                && ancestors.is_empty()
                && subject.classes.len() <= 1
            {
                let class = subject.classes.first().cloned();
                out.insert_white_space(subject.tag.clone(), class, ws, important);
            }
            if let Some((disp, important)) = display
                && ancestors.is_empty()
                && subject.classes.len() <= 1
            {
                let class = subject.classes.first().cloned();
                out.insert_display(subject.tag.clone(), class, disp, important);
            }
            let Some((align_val, important)) = align else {
                continue;
            };
            // Global tag-only rules (`body`, `p`, `div p`, `body > p`) never override Quire's
            // book typography.
            if subject.classes.is_empty() && ancestors.iter().all(|(a, _)| a.classes.is_empty()) {
                continue;
            }
            if ancestors.is_empty() && subject.classes.len() == 1 {
                let cls = subject.classes.into_iter().next().unwrap();
                match subject.tag {
                    None => out.insert_class(cls, align_val, important, manifest, origins),
                    Some(tag) => {
                        out.insert_tag_class(tag, cls, align_val, important, manifest, origins)
                    }
                }
            } else {
                out.insert_complex(ancestors, subject, align_val, important, manifest, origins);
            }
        }
    }
}

/// Splits a CSS selector list on unescaped top-level `,` separators while honoring `\` escapes
/// and quoted strings (e.g., `.a\,b, .c` -> `[".a\\,b", " .c"]`).
fn split_selector_list(selector_list: &str) -> Vec<&str> {
    let bytes = selector_list.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'\\' {
            if let Some((_, next_i)) = decode_css_escape(selector_list, i + 1) {
                i = next_i;
            } else {
                i += 1;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == b',' {
            out.push(&selector_list[start..i]);
            i += 1;
            start = i;
            continue;
        }
        i += 1;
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
    let mut raw_count = 0usize;
    while i < bytes.len() && bytes[i] == b'.' {
        i += 1; // consume unescaped '.'
        raw_count += 1;
        if raw_count > MAX_CLASSES_PER_SELECTOR {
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

pub(crate) fn css_declares_vertical_rl(css: &str) -> bool {
    let stripped = strip_css_comments(css);
    for decl in stripped.split([';', '{', '}']) {
        if let Some((prop, val)) = decl.split_once(':') {
            let p = prop.trim();
            if p.eq_ignore_ascii_case("writing-mode")
                || p.eq_ignore_ascii_case("-epub-writing-mode")
                || p.eq_ignore_ascii_case("-webkit-writing-mode")
            {
                let first_tok = val.split_whitespace().next().unwrap_or("");
                let clean = first_tok
                    .split_once('!')
                    .map_or(first_tok, |(prefix, _)| prefix);
                if clean.eq_ignore_ascii_case("vertical-rl") || clean.eq_ignore_ascii_case("tb-rl")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_css_comments(css: &str) -> Cow<'_, str> {
    let Some(first) = css.find("/*") else {
        return Cow::Borrowed(css);
    };
    let mut out = String::with_capacity(css.len());
    out.push_str(&css[..first]);
    let mut rest = match css[first + 2..].find("*/") {
        Some(end) => &css[first + 2 + end + 2..],
        None => return Cow::Owned(out),
    };
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return Cow::Owned(out);
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

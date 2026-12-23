//! Element alignment from CSS and HTML attributes, with cached complex-CSS rule evaluation, and
//! element `font-style`, `font-weight`, `white-space`, and `display` from CSS.
//!
//! Invariants maintained across spine documents:
//! - **One match per element:** `match_complex_rules` finds the winning complex rule of every
//!   property in one scan, before the element joins its own ancestor stack.
//! - **Shared vs local rule cache:** When a chapter's `<head><style>` adds no complex rules,
//!   `match_complex_rules` reuses the import-wide `ComplexCssRuleCache` keyed by the 128-bit
//!   ancestor `StackHash`. A document whose own `<style>` adds complex rules evaluates them
//!   against its own `AncestorStack` cache instead.
//! - **Depth bounds:** `AncestorStack` caps live frames at `MAX_NESTING_DEPTH` (256) and counts
//!   deeper elements in `overflow_depth`, so lowering pushes and pops it in step with its own
//!   recursion.
//! - **Metering:** Every ancestor push, hash rebuild, bucket scan, and selector probe charges the
//!   shared `ImportContentBudget` complex-CSS budget; once exhausted, `AncestorStack` clears its
//!   state immediately and falls back to simple `.class` / `tag.class` rules.

use std::collections::{BTreeMap, HashMap};

use quire_core::importer::budget::ImportContentBudget;
use quire_core::model::{Block, TextAlign};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::dom::{Dom, NodeId};
use super::tags::Tag;
use super::{BlockAlignOrigin, TextStyle};
use crate::css::{
    ComplexDecl, CssAlignValue, CssComplexRule, CssDisplay, CssRules, FontDecls,
    InternedSimpleSelector, MAX_CSS_TAG_BYTES, OriginId, PropRule, PropRules, WhiteSpace,
    parse_css_align_value, parse_display_decl, parse_font_decls,
    parse_inline_style_text_align_decl, parse_white_space_decl,
};

/// Maximum number of stylesheet-referenced distinct classes tracked on a single element.
const MAX_ELEMENT_CLASSES: usize = 64;
/// Maximum cached entries per rule cache before evicting the cache.
const MAX_ANCESTOR_CACHE_ENTRIES: usize = 4096;
/// Fixed placeholder for document tags longer than `MAX_CSS_TAG_BYTES` (which cannot match any
/// parsed CSS selector tag), bounding tag cloning and hashing on push/pop/remove paths.
const LONG_TAG_PLACEHOLDER: &str = "__long__";

fn normalize_tracked_tag(tag: &str) -> &str {
    if tag.len() <= MAX_CSS_TAG_BYTES {
        tag
    } else {
        LONG_TAG_PLACEHOLDER
    }
}

/// The stylesheets in force in one document.
#[derive(Clone, Copy)]
pub(super) struct Sheets<'a> {
    pub(super) manifest: &'a CssRules,
    /// Rules of the document's own `<style>` elements.
    pub(super) local: Option<&'a CssRules>,
}

impl<'a> Sheets<'a> {
    fn iter(self) -> impl Iterator<Item = &'a CssRules> {
        std::iter::once(self.manifest).chain(self.local)
    }

    pub(super) fn has_complex_rules(self) -> bool {
        self.iter().any(|s| !s.complex_rules.is_empty())
    }

    /// Whether complex rules decide the italics or boldness of some elements, so that every
    /// element is matched against them and not only the alignment containers.
    pub(super) fn has_complex_font(self) -> bool {
        self.iter().any(|s| s.has_complex_font)
    }
}

/// The book's stylesheets, with the matches of their complex rules that documents share.
pub(crate) struct BookCss<'a> {
    pub(crate) rules: &'a CssRules,
    pub(crate) cache: &'a mut ComplexCssRuleCache,
}

/// CSS cascade rank of a rule: `(important, classes, tags, source order)`.
type CascadeKey = (bool, u16, u16, u32);
type RuleCandidate = (CascadeKey, CssAlignValue, OriginId);
type StackHash = (u64, u64);

/// The complex rule that wins each property of one element.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ComplexMatch {
    align: Option<RuleCandidate>,
    italic: Option<(CascadeKey, Option<bool>)>,
    bold: Option<(CascadeKey, Option<bool>)>,
}

impl ComplexMatch {
    /// The rank `decl` would win its property with: `None` when `rule` does not set the
    /// property, or the winner so far (`best`) outranks it.
    fn winning_key<V>(
        rule: &CssComplexRule,
        decl: Option<&ComplexDecl<V>>,
        best: Option<CascadeKey>,
    ) -> Option<CascadeKey> {
        let decl = decl?;
        let key = (decl.important, rule.class_count, rule.tag_count, decl.order);
        best.is_none_or(|best| key >= best).then_some(key)
    }

    /// Whether `rule` would win some property of an element it matches.
    fn may_take(&self, rule: &CssComplexRule) -> bool {
        Self::winning_key(rule, rule.align.as_ref(), self.align.map(|a| a.0)).is_some()
            || Self::winning_key(rule, rule.italic.as_ref(), self.italic.map(|i| i.0)).is_some()
            || Self::winning_key(rule, rule.bold.as_ref(), self.bold.map(|b| b.0)).is_some()
    }

    /// Takes the properties that `rule`, which matches the element, wins.
    fn take(&mut self, rule: &CssComplexRule) {
        if let Some(decl) = &rule.align
            && let Some(key) = Self::winning_key(rule, Some(decl), self.align.map(|a| a.0))
        {
            self.align = Some((key, decl.value, rule.origin_id));
        }
        for (decl, best) in [
            (&rule.italic, &mut self.italic),
            (&rule.bold, &mut self.bold),
        ] {
            if let Some(decl) = decl
                && let Some(key) = Self::winning_key(rule, Some(decl), best.map(|b| b.0))
            {
                *best = Some((key, decl.value));
            }
        }
    }

    /// The winners among the rules of both matches.
    fn merged(self, other: Self) -> Self {
        fn higher<T>(a: Option<T>, b: Option<T>, key: impl Fn(&T) -> CascadeKey) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(if key(&b) >= key(&a) { b } else { a }),
                (a, b) => a.or(b),
            }
        }
        Self {
            align: higher(self.align, other.align, |a| a.0),
            italic: higher(self.italic, other.italic, |i| i.0),
            bold: higher(self.bold, other.bold, |b| b.0),
        }
    }
}

/// Reusable complex-CSS rule evaluation caches (shared across spine files when no per-document
/// `<style>` adds complex rules, or owned per document when a local overlay adds complex rules).
#[derive(Debug, Default)]
pub(crate) struct ComplexCssRuleCache {
    ancestor_rule_cache: BTreeMap<(StackHash, String), ComplexMatch>,
    subject_rule_cache: BTreeMap<(StackHash, String, Vec<u32>), ComplexMatch>,
}

impl ComplexCssRuleCache {
    pub(super) fn clear(&mut self) {
        self.ancestor_rule_cache.clear();
        self.subject_rule_cache.clear();
    }
}

fn mix_u64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn hash_str_pair(seed: StackHash, s: &str) -> StackHash {
    let (mut h1, mut h2) = seed;
    for &b in s.as_bytes() {
        h1 = h1.wrapping_mul(0x100_0000_01b3) ^ u64::from(b);
        h2 = h2.wrapping_mul(0x517c_c1b7_2722_0a95).rotate_left(7) ^ u64::from(b);
    }
    (
        mix_u64(h1 ^ 0x9e37_79b9_7f4a_7c15),
        mix_u64(h2 ^ 0xd6e8_feb8_6659_fd93),
    )
}

fn hash_frame(prev: StackHash, tag: &str, class_ids: &[u32]) -> StackHash {
    let mut h = hash_str_pair(prev, tag);
    h = (mix_u64(h.0 ^ 0xff), mix_u64(h.1 ^ (class_ids.len() as u64)));
    for &id in class_ids {
        h = (
            mix_u64(h.0.wrapping_mul(0x100_0000_01b3) ^ u64::from(id)),
            mix_u64(h.1.rotate_left(13) ^ u64::from(id).wrapping_mul(0x9e37_79b9)),
        );
    }
    h
}

/// Collects up to `MAX_ELEMENT_CLASSES` distinct interned class IDs in sorted order across the
/// active stylesheets (manifest plus optional per-document `<style>` overlay) without cloning rules.
fn collect_sheet_class_ids(
    raw: &str,
    sheets: Sheets<'_>,
    map_of: impl Fn(&CssRules) -> &BTreeMap<String, u32>,
) -> Vec<u32> {
    if sheets.iter().all(|s| map_of(s).is_empty()) {
        return Vec::new();
    }
    let mut out: Vec<u32> = Vec::new();
    'tokens: for tok in raw.split_whitespace() {
        for sheet in sheets.iter() {
            if let Some(&id) = map_of(sheet).get(tok)
                && let Err(pos) = out.binary_search(&id)
            {
                if out.len() >= MAX_ELEMENT_CLASSES {
                    break 'tokens;
                }
                out.insert(pos, id);
            }
        }
    }
    out
}

/// The interned classes of `n` that the ancestor selectors of the document name.
pub(super) fn ancestor_class_ids(dom: &Dom, n: NodeId, sheets: Sheets<'_>) -> Vec<u32> {
    dom.attr(n, "class").map_or_else(Vec::new, |raw| {
        collect_sheet_class_ids(raw, sheets, |s| &s.complex_ancestor_class_ids)
    })
}

fn collect_relevant_class_refs<'a>(raw: &'a str, css_rules: &CssRules) -> Vec<&'a str> {
    if !css_rules.has_simple_rules() {
        return Vec::new();
    }
    let mut out: Vec<&'a str> = Vec::new();
    for tok in raw.split_whitespace() {
        if !css_rules.classes.contains_key(tok) && !css_rules.tag_classes.contains_key(tok) {
            continue;
        }
        if let Err(pos) = out.binary_search(&tok) {
            if out.len() >= MAX_ELEMENT_CLASSES {
                break;
            }
            out.insert(pos, tok);
        }
    }
    out
}

#[derive(Debug, Clone)]
struct ElementContext {
    tag: String,
    /// Sorted, deduplicated interned complex-ancestor class IDs (at most `MAX_ELEMENT_CLASSES`).
    classes: Vec<u32>,
}

/// Depth-bounded indexed stack of open ancestor elements with interned `u32` class IDs,
/// state-hashed caching for both ancestor-only and subject-class rules across sibling elements,
/// and metering against the shared import-wide `ImportContentBudget`.
#[derive(Debug, Default)]
pub(super) struct AncestorStack {
    stack: Vec<ElementContext>,
    frame_hashes: Vec<StackHash>,
    overflow_depth: usize,
    class_positions: BTreeMap<u32, Vec<usize>>,
    tag_positions: BTreeMap<String, Vec<usize>>,
    local_cache: ComplexCssRuleCache,
}

impl AncestorStack {
    fn clear_all(&mut self) {
        self.stack.clear();
        self.frame_hashes.clear();
        self.overflow_depth = 0;
        self.class_positions.clear();
        self.tag_positions.clear();
        self.local_cache.clear();
    }

    fn meter(&mut self, budget: &mut ImportContentBudget, units: usize) -> bool {
        if budget.meter_complex_css(units) {
            return true;
        }
        if !self.stack.is_empty()
            || !self.local_cache.ancestor_rule_cache.is_empty()
            || !self.local_cache.subject_rule_cache.is_empty()
        {
            self.clear_all();
        }
        false
    }

    fn state_hash(&self) -> StackHash {
        let base = self
            .frame_hashes
            .last()
            .copied()
            .unwrap_or((0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4));
        if self.overflow_depth > 0 {
            (base.0 ^ 0x5555_5555_5555_5555, base.1 ^ 1)
        } else {
            base
        }
    }

    fn push_ctx(&mut self, ctx: ElementContext) {
        if self.stack.len() >= MAX_NESTING_DEPTH {
            self.overflow_depth += 1;
            return;
        }
        let idx = self.stack.len();
        let prev = self
            .frame_hashes
            .last()
            .copied()
            .unwrap_or((0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4));
        self.frame_hashes
            .push(hash_frame(prev, &ctx.tag, &ctx.classes));
        self.tag_positions
            .entry(ctx.tag.clone())
            .or_default()
            .push(idx);
        for &cls_id in &ctx.classes {
            self.class_positions.entry(cls_id).or_default().push(idx);
        }
        self.stack.push(ctx);
    }

    /// Opens a frame for an element, or counts it past the depth cap. Returns whether the
    /// element took a frame or an overflow slot, which its `pop` must then release.
    pub(super) fn push(
        &mut self,
        tag: &str,
        sorted_class_ids: Vec<u32>,
        budget: &mut ImportContentBudget,
    ) -> bool {
        if budget.is_complex_css_exhausted() {
            return false;
        }
        if !sorted_class_ids.is_empty() && !self.meter(budget, sorted_class_ids.len()) {
            return false;
        }
        self.push_ctx(ElementContext {
            tag: normalize_tracked_tag(tag).to_string(),
            classes: sorted_class_ids,
        });
        true
    }

    /// Closes the frame (or overflow slot) that the matching `push` opened.
    pub(super) fn pop(&mut self) {
        if self.overflow_depth > 0 {
            self.overflow_depth -= 1;
        } else {
            self.pop_one();
        }
    }

    fn pop_one(&mut self) -> Option<ElementContext> {
        let ctx = self.stack.pop()?;
        self.frame_hashes.pop();
        if let Some(pos) = self.tag_positions.get_mut(&ctx.tag) {
            pos.pop();
            if pos.is_empty() {
                self.tag_positions.remove(&ctx.tag);
            }
        }
        for &cls_id in &ctx.classes {
            if let Some(pos) = self.class_positions.get_mut(&cls_id) {
                pos.pop();
                if pos.is_empty() {
                    self.class_positions.remove(&cls_id);
                }
            }
        }
        Some(ctx)
    }

    fn matches_run_at(&self, run: &[InternedSimpleSelector], start: usize) -> bool {
        run.iter().enumerate().all(|(offset, sel)| {
            let ctx = &self.stack[start + offset];
            sel.matches(&ctx.tag, &ctx.classes)
        })
    }

    /// Finds the rightmost `start` such that `start + run.len() <= limit` and
    /// `self.stack[start..start + run.len()]` matches `run` contiguously, metering every probe.
    fn find_rightmost_run(
        &mut self,
        run: &[InternedSimpleSelector],
        limit: usize,
        budget: &mut ImportContentBudget,
    ) -> Option<usize> {
        let len = run.len();
        if len == 0 || limit < len || budget.is_complex_css_exhausted() {
            return None;
        }
        let probe_cost: usize = run
            .iter()
            .map(|sel| sel.classes.len() + usize::from(sel.tag.is_some()))
            .sum();
        if !self.meter(budget, probe_cost.max(1)) {
            return None;
        }
        let mut best_anchor: Option<(usize, &[usize])> = None;
        for (offset, sel) in run.iter().enumerate() {
            for &cls_id in &sel.classes {
                let slice = self
                    .class_positions
                    .get(&cls_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if slice.is_empty() {
                    return None;
                }
                if best_anchor
                    .as_ref()
                    .is_none_or(|(_, prev)| slice.len() < prev.len())
                {
                    best_anchor = Some((offset, slice));
                }
            }
            if let Some(ref tag) = sel.tag {
                let slice = self
                    .tag_positions
                    .get(tag)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                if slice.is_empty() {
                    return None;
                }
                if best_anchor
                    .as_ref()
                    .is_none_or(|(_, prev)| slice.len() < prev.len())
                {
                    best_anchor = Some((offset, slice));
                }
            }
        }
        let (anchor_offset, slice) = best_anchor?;
        let mut pos_buf = [0usize; MAX_NESTING_DEPTH];
        let pos_len = slice.len();
        pos_buf[..pos_len].copy_from_slice(slice);
        let positions = &pos_buf[..pos_len];
        let max_anchor_pos = limit - len + anchor_offset;
        let hi = positions.partition_point(|&p| p <= max_anchor_pos);
        for &anchor_pos in positions[..hi].iter().rev() {
            if anchor_pos < anchor_offset {
                break;
            }
            if !self.meter(budget, len) {
                return None;
            }
            let start = anchor_pos - anchor_offset;
            if self.matches_run_at(run, start) {
                return Some(start);
            }
        }
        None
    }

    /// Matches the rules at `indices` against an element with `tag`, whose own classes
    /// `subject_ids` hold. Returns `false` once the budget is exhausted.
    fn eval_bucket(
        &mut self,
        indices: &[usize],
        (tag, subject_ids): (&str, &[u32]),
        css_rules: &CssRules,
        budget: &mut ImportContentBudget,
        best: &mut ComplexMatch,
    ) -> bool {
        for &idx in indices {
            if !self.meter(budget, 1) {
                return false;
            }
            let rule = &css_rules.complex_rules[idx];
            if rule.subject.matches(tag, subject_ids)
                && best.may_take(rule)
                && match_complex_ancestors(rule, self, budget)
            {
                best.take(rule);
            }
            if budget.is_complex_css_exhausted() {
                return false;
            }
        }
        true
    }

    /// The winners among the complex rules whose subject has no class.
    fn best_ancestor_only_rule(
        &mut self,
        tag: &str,
        sheets: Sheets<'_>,
        shared_cache: Option<&mut ComplexCssRuleCache>,
        budget: &mut ImportContentBudget,
    ) -> ComplexMatch {
        let none = ComplexMatch::default();
        if budget.is_complex_css_exhausted()
            || sheets.iter().all(|s| {
                (self.class_positions.is_empty() || s.complex_by_ancestor_class.is_empty())
                    && !s.complex_by_subject_tag.contains_key(tag)
            })
        {
            return none;
        }
        let cache_key = (self.state_hash(), tag.to_string());
        if let Some(shared) = shared_cache.as_deref() {
            if let Some(&cached) = shared.ancestor_rule_cache.get(&cache_key) {
                return cached;
            }
        } else if let Some(&cached) = self.local_cache.ancestor_rule_cache.get(&cache_key) {
            return cached;
        }
        let mut best = none;
        for css_rules in sheets.iter() {
            if let Some(indices) = css_rules.complex_by_subject_tag.get(tag)
                && !self.eval_bucket(indices, (tag, &[]), css_rules, budget, &mut best)
            {
                return none;
            }
            if css_rules.complex_by_ancestor_class.is_empty() || self.class_positions.is_empty() {
                continue;
            }
            let scan_cost = self
                .class_positions
                .len()
                .min(css_rules.complex_by_ancestor_class.len());
            if !self.meter(budget, scan_cost.max(1)) {
                return none;
            }
            // Both `class_positions` and `complex_by_ancestor_class` are `BTreeMap`s, so keys
            // iterate in deterministic sorted order with zero hash-seed dependence.
            let active_ids: Vec<u32> =
                if self.class_positions.len() <= css_rules.complex_by_ancestor_class.len() {
                    self.class_positions.keys().copied().collect()
                } else {
                    css_rules
                        .complex_by_ancestor_class
                        .keys()
                        .copied()
                        .filter(|id| self.class_positions.contains_key(id))
                        .collect()
                };
            for cls_id in active_ids {
                if !self.meter(budget, 1) {
                    return none;
                }
                let Some(indices) = css_rules.complex_by_ancestor_class.get(&cls_id) else {
                    continue;
                };
                if !self.eval_bucket(indices, (tag, &[]), css_rules, budget, &mut best) {
                    return none;
                }
            }
        }
        let target_cache = match shared_cache {
            Some(shared) => &mut shared.ancestor_rule_cache,
            None => &mut self.local_cache.ancestor_rule_cache,
        };
        if target_cache.len() >= MAX_ANCESTOR_CACHE_ENTRIES {
            target_cache.clear();
        }
        target_cache.insert(cache_key, best);
        best
    }

    /// The winners among the complex rules whose subject has a class of the element.
    fn best_subject_rule(
        &mut self,
        tag: &str,
        elem_subject_ids: Vec<u32>,
        sheets: Sheets<'_>,
        shared_cache: Option<&mut ComplexCssRuleCache>,
        budget: &mut ImportContentBudget,
    ) -> ComplexMatch {
        let none = ComplexMatch::default();
        if budget.is_complex_css_exhausted()
            || elem_subject_ids.is_empty()
            || sheets.iter().all(|s| s.complex_by_subject_class.is_empty())
        {
            return none;
        }
        let cache_key = (self.state_hash(), tag.to_string(), elem_subject_ids);
        if let Some(shared) = shared_cache.as_deref() {
            if let Some(&cached) = shared.subject_rule_cache.get(&cache_key) {
                return cached;
            }
        } else if let Some(&cached) = self.local_cache.subject_rule_cache.get(&cache_key) {
            return cached;
        }
        let mut best = none;
        let subject_ids = &cache_key.2;
        for css_rules in sheets.iter() {
            if css_rules.complex_by_subject_class.is_empty() {
                continue;
            }
            for &cls_id in subject_ids {
                if !self.meter(budget, 1) {
                    return none;
                }
                let Some(indices) = css_rules.complex_by_subject_class.get(&cls_id) else {
                    continue;
                };
                if !self.eval_bucket(indices, (tag, subject_ids), css_rules, budget, &mut best) {
                    return none;
                }
            }
        }
        let target_cache = match shared_cache {
            Some(shared) => &mut shared.subject_rule_cache,
            None => &mut self.local_cache.subject_rule_cache,
        };
        if target_cache.len() >= MAX_ANCESTOR_CACHE_ENTRIES {
            target_cache.clear();
        }
        target_cache.insert(cache_key, best);
        best
    }
}

/// The complex rules that win each property of element `n`, whose ancestors `ancestors` holds.
pub(super) fn match_complex_rules(
    dom: &Dom,
    n: NodeId,
    ancestors: &mut AncestorStack,
    sheets: Sheets<'_>,
    shared_css_cache: &mut ComplexCssRuleCache,
    budget: &mut ImportContentBudget,
) -> ComplexMatch {
    if !sheets.has_complex_rules() {
        return ComplexMatch::default();
    }
    let tag = dom.name(n);
    let use_shared_cache = sheets.local.is_none_or(|l| l.complex_rules.is_empty());
    let mut shared = use_shared_cache.then_some(shared_css_cache);
    let matched = ancestors.best_ancestor_only_rule(tag, sheets, shared.as_deref_mut(), budget);
    // A spent budget reads no more classes: every element left would cost their bytes again.
    if budget.is_complex_css_exhausted() {
        return matched;
    }
    let Some(raw_attr) = dom.attr(n, "class") else {
        return matched;
    };
    let subject_ids = collect_sheet_class_ids(raw_attr, sheets, |s| &s.complex_subject_class_ids);
    matched.merged(ancestors.best_subject_rule(tag, subject_ids, sheets, shared, budget))
}

fn match_complex_ancestors(
    rule: &CssComplexRule,
    ancestors: &mut AncestorStack,
    budget: &mut ImportContentBudget,
) -> bool {
    if rule.child_runs.is_empty() {
        return true;
    }
    if budget.is_complex_css_exhausted()
        || (rule.subject_is_direct_child && ancestors.overflow_depth > 0)
    {
        return false;
    }
    for &cls_id in &rule.required_ancestor_classes {
        if !ancestors.meter(budget, 1) || !ancestors.class_positions.contains_key(&cls_id) {
            return false;
        }
    }
    let mut limit = ancestors.stack.len();
    let last_run_idx = rule.child_runs.len() - 1;
    for (run_idx, run) in rule.child_runs.iter().enumerate().rev() {
        let len = run.len();
        if limit < len {
            return false;
        }
        if run_idx == last_run_idx && rule.subject_is_direct_child {
            if !ancestors.meter(budget, len) {
                return false;
            }
            let start = limit - len;
            if !ancestors.matches_run_at(run, start) {
                return false;
            }
            limit = start;
        } else {
            let Some(start) = ancestors.find_rightmost_run(run, limit, budget) else {
                return false;
            };
            limit = start;
        }
    }
    true
}

#[derive(Debug, Clone, Copy)]
pub(super) struct AlignSource {
    pub(super) align: TextAlign,
    pub(super) css_class: Option<OriginId>,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum AlignEntry {
    Inherit,
    Clear,
    Set(AlignSource),
}

fn css_align_to_entry(
    val: CssAlignValue,
    is_rtl: bool,
    is_doc_root: bool,
    start_edge: TextAlign,
    css_class: Option<OriginId>,
) -> AlignEntry {
    match val {
        CssAlignValue::Inherit => AlignEntry::Inherit,
        CssAlignValue::Justify => AlignEntry::Clear,
        CssAlignValue::Left | CssAlignValue::Center | CssAlignValue::Right | CssAlignValue::End => {
            let align = match val {
                CssAlignValue::Left => TextAlign::Left,
                CssAlignValue::Center => TextAlign::Center,
                CssAlignValue::Right => TextAlign::Right,
                CssAlignValue::End => {
                    if is_rtl {
                        TextAlign::Left
                    } else {
                        TextAlign::Right
                    }
                }
                CssAlignValue::Justify | CssAlignValue::Inherit => unreachable!(),
            };
            if is_doc_root && align == start_edge {
                AlignEntry::Inherit
            } else {
                AlignEntry::Set(AlignSource { align, css_class })
            }
        }
    }
}

/// The alignment that `n` sets for its content. `matched` holds its winning complex rules.
pub(super) fn resolve_element_align(
    dom: &Dom,
    n: NodeId,
    matched: &ComplexMatch,
    sheets: Sheets<'_>,
    is_rtl: bool,
) -> AlignEntry {
    let tag = dom.name(n);
    let is_doc_root = matches!(dom.tag(n), Tag::Html | Tag::Body);
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    // Parse inline `style="text-align: ..."` with its `!important` flag.
    let inline_decl = dom
        .attr(n, "style")
        .and_then(parse_inline_style_text_align_decl);

    // Find best stylesheet rule across `.class`, `tag.class`, and complex (multi-class /
    // descendant / child) selectors using standard CSS specificity `(important, classes, tags, order)`.
    let class_attr = dom.attr(n, "class");

    // Explicit local-evidence Quire alignment classes represent deliberate author overrides
    // and bypass stylesheet OriginId tracking so dominant start-edge suppression never strips them.
    if inline_decl.is_none()
        && let Some(raw_attr) = class_attr
    {
        for tok in raw_attr.split_whitespace() {
            let explicit = match tok {
                "quire-align-left" => Some(TextAlign::Left),
                "quire-align-center" => Some(TextAlign::Center),
                "quire-align-right" => Some(TextAlign::Right),
                _ => None,
            };
            if let Some(align) = explicit {
                return AlignEntry::Set(AlignSource {
                    align,
                    css_class: None,
                });
            }
        }
    }

    let mut best_rule: Option<RuleCandidate> = matched.align;

    for css_rules in sheets.iter() {
        if css_rules.has_simple_rules()
            && let Some(raw_attr) = class_attr
        {
            let elem_classes = collect_relevant_class_refs(raw_attr, css_rules);
            for &raw_cls in &elem_classes {
                if !css_rules.tag_classes.is_empty()
                    && let Some(((imp, classes, order), val, origin_id)) =
                        css_rules.lookup_tag_class(tag, raw_cls)
                {
                    let key = (imp, classes, 1, order);
                    if best_rule.as_ref().is_none_or(|(prev, _, _)| key >= *prev) {
                        best_rule = Some((key, val, origin_id));
                    }
                }
                if !css_rules.classes.is_empty()
                    && let Some(&((imp, classes, order), val, origin_id)) =
                        css_rules.classes.get(raw_cls)
                {
                    let key = (imp, classes, 0, order);
                    if best_rule.as_ref().is_none_or(|(prev, _, _)| key >= *prev) {
                        best_rule = Some((key, val, origin_id));
                    }
                }
            }
        }
    }

    // CSS cascade priority:
    // 1. Inline `!important`
    if let Some((val, true)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(OriginId::STYLE));
    }
    // 2. Stylesheet rule `!important` (beats non-important inline style)
    if let Some(((true, _, _, _), val, origin_id)) = best_rule {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(origin_id));
    }
    // 3. Inline normal `style="text-align: ..."`
    if let Some((val, false)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(OriginId::STYLE));
    }
    // 4. Stylesheet normal rule (beats legacy HTML presentational hints)
    if let Some(((false, _, _, _), val, origin_id)) = best_rule {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(origin_id));
    }
    // 5. Legacy HTML `align="..."` presentational attribute (specificity 0)
    if let Some(raw_align) = dom.attr(n, "align")
        && let Some(val) = parse_css_align_value(raw_align)
    {
        return css_align_to_entry(
            val,
            is_rtl,
            is_doc_root,
            start_edge,
            Some(OriginId::ALIGN_ATTR),
        );
    }
    // 6. Legacy `<center>` element
    if dom.tag(n) == Tag::Center {
        return AlignEntry::Set(AlignSource {
            align: TextAlign::Center,
            css_class: None,
        });
    }

    AlignEntry::Inherit
}

/// The best `tag`, `.class`, or `tag.class` rule of one property for element `n`.
fn best_simple_rule<V: Copy>(
    dom: &Dom,
    n: NodeId,
    sheets: Sheets<'_>,
    table: impl Fn(&CssRules) -> &PropRules<V>,
) -> Option<(CascadeKey, Option<V>)> {
    if sheets.iter().all(|s| table(s).is_empty()) {
        return None;
    }
    let tag = super::tags::ascii_lowercase(dom.name(n));
    let mut best: Option<(CascadeKey, Option<V>)> = None;
    let mut consider = |rule: Option<&PropRule<V>>, tags: u16| {
        if let Some(&((important, classes, order), val)) = rule {
            let key = (important, classes, tags, order);
            if best.as_ref().is_none_or(|(prev, _)| key >= *prev) {
                best = Some((key, val));
            }
        }
    };
    for css_rules in sheets.iter() {
        let rules = table(css_rules);
        consider(rules.tags.get(&*tag), 1);
        if let Some(raw_attr) = dom.attr(n, "class") {
            for cls in raw_attr.split_whitespace() {
                consider(rules.classes.get(cls), 0);
                consider(rules.tag_classes.get(cls).and_then(|m| m.get(&*tag)), 1);
            }
        }
    }
    best
}

/// The declaration that wins the cascade `resolve_element_align` applies: inline `!important`,
/// stylesheet `!important`, inline, then the stylesheet rule `rule`. `Some(None)` is `inherit`,
/// `None` when nothing sets the property.
fn cascade<V>(
    inline: Option<(Option<V>, bool)>,
    rule: Option<(CascadeKey, Option<V>)>,
) -> Option<Option<V>> {
    match (inline, rule) {
        (Some((val, true)), _) => Some(val),
        (_, Some(((true, ..), val))) => Some(val),
        (Some((val, false)), _) => Some(val),
        (None, Some((_, val))) => Some(val),
        (None, None) => None,
    }
}

/// The `white-space` that element `n` sets for its content, or `None` when it inherits. Last in
/// the cascade comes `<pre>`, which the user-agent stylesheet makes `pre`.
pub(super) fn resolve_element_white_space(
    dom: &Dom,
    n: NodeId,
    sheets: Sheets<'_>,
) -> Option<WhiteSpace> {
    let inline = dom.attr(n, "style").and_then(parse_white_space_decl);
    let rule = best_simple_rule(dom, n, sheets, |s| &s.white_space);
    cascade(inline, rule).unwrap_or_else(|| (dom.tag(n) == Tag::Pre).then_some(WhiteSpace::Pre))
}

/// Whether CSS `display` (inline `style` or stylesheet rule) makes `n` generate a block-level
/// box.
pub(super) fn resolve_element_is_display_block(dom: &Dom, n: NodeId, sheets: Sheets<'_>) -> bool {
    let inline = dom.attr(n, "style").and_then(parse_display_decl);
    let rule = best_simple_rule(dom, n, sheets, |s| &s.display);
    cascade(inline, rule).flatten() == Some(CssDisplay::Block)
}

/// Whether CSS turns italics and bold on or off for one element: `Some(None)` is `inherit`,
/// `None` when no declaration sets the property.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ElementFont {
    italic: Option<Option<bool>>,
    bold: Option<Option<bool>>,
}

/// The `font-style` and `font-weight` that element `n` sets. `matched` holds its winning
/// complex rules.
pub(super) fn resolve_element_font(
    dom: &Dom,
    n: NodeId,
    matched: &ComplexMatch,
    sheets: Sheets<'_>,
) -> ElementFont {
    type Winner = Option<(CascadeKey, Option<bool>)>;
    let inline = dom
        .attr(n, "style")
        .map_or_else(FontDecls::default, parse_font_decls);
    let higher = |a: Winner, b: Winner| match (a, b) {
        (Some(a), Some(b)) => Some(if b.0 >= a.0 { b } else { a }),
        (a, b) => a.or(b),
    };
    let italic = best_simple_rule(dom, n, sheets, |s| &s.italic);
    let bold = best_simple_rule(dom, n, sheets, |s| &s.bold);
    ElementFont {
        italic: cascade(inline.italic, higher(italic, matched.italic)),
        bold: cascade(inline.bold, higher(bold, matched.bold)),
    }
}

/// The text styling an element hands down to its children.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FontScope {
    /// The styling of the text, from tags and CSS.
    pub(super) style: TextStyle,
    /// The styling that tags alone give, less what CSS turned off. Headings and the other
    /// elements whose face Quire sets start from it.
    from_tags: TextStyle,
}

impl FontScope {
    /// The styling inside an element with `tag` whose CSS sets `font`.
    ///
    /// Quire sets headings, header cells, and captions in the face of the page style, and the
    /// text around them in its base face. So the CSS face of those elements, and the one they
    /// inherit, is not emphasis, and neither is an italic or bold `<html>` or `<body>`.
    pub(super) fn enter(self, tag: Tag, font: ElementFont) -> Self {
        let titled = tag.heading_level().is_some()
            || matches!(tag, Tag::Figcaption | Tag::Caption | Tag::Th);
        let is_root = matches!(tag, Tag::Html | Tag::Body);
        let resolve =
            |from_css: bool, from_tags: bool, by_tag: bool, set: Option<Option<bool>>| match set {
                Some(Some(true)) if !is_root => (true, from_tags || by_tag),
                Some(Some(false)) => (false, false),
                Some(None) => (from_css, from_tags),
                Some(Some(true)) | None => (from_css || by_tag, from_tags || by_tag),
            };
        let mut inner = self;
        (inner.style.em, inner.from_tags.em) = if titled {
            (self.from_tags.em, self.from_tags.em)
        } else {
            let by_tag = matches!(tag, Tag::Em | Tag::I);
            resolve(self.style.em, self.from_tags.em, by_tag, font.italic)
        };
        (inner.style.strong, inner.from_tags.strong) = if titled {
            (self.from_tags.strong, self.from_tags.strong)
        } else {
            let by_tag = matches!(tag, Tag::Strong | Tag::B);
            resolve(self.style.strong, self.from_tags.strong, by_tag, font.bold)
        };
        inner.style.sup |= tag == Tag::Sup;
        inner.style.sub |= tag == Tag::Sub;
        inner
    }

    /// The part of this styling that CSS gives the elements around a note, which the text of
    /// the note takes. The tags open around the note style the text it interrupts.
    pub(super) fn around_note(self) -> Self {
        Self {
            style: TextStyle {
                em: self.style.em && !self.from_tags.em,
                strong: self.style.strong && !self.from_tags.strong,
                ..TextStyle::default()
            },
            from_tags: TextStyle::default(),
        }
    }
}

/// Resolves the text styling of the elements of one document for a pass that visits them in
/// order, entering each before its children and leaving it after them.
pub(super) struct FontWalk<'a> {
    sheets: Sheets<'a>,
    cache: &'a mut ComplexCssRuleCache,
    ancestors: AncestorStack,
    has_complex_font: bool,
    /// What the attributes of an element give the copies of it, which have none.
    copied: HashMap<NodeId, CopiedFont>,
}

/// What the copies of a reopened element take from its attributes, read once however many copies
/// stand for it.
struct CopiedFont {
    /// Matched where the first copy stands.
    font: ElementFont,
    /// The classes that ancestor selectors of the document name, at most `MAX_ELEMENT_CLASSES`.
    classes: Vec<u32>,
}

impl<'a> FontWalk<'a> {
    pub(super) fn new(sheets: Sheets<'a>, cache: &'a mut ComplexCssRuleCache) -> Self {
        Self {
            sheets,
            cache,
            ancestors: AncestorStack::default(),
            has_complex_font: sheets.has_complex_font(),
            copied: HashMap::new(),
        }
    }

    /// The styling inside element `n`, which stands in `outer`, and whether `leave` must follow.
    pub(super) fn enter(
        &mut self,
        dom: &Dom,
        n: NodeId,
        outer: FontScope,
        budget: &mut ImportContentBudget,
    ) -> (FontScope, bool) {
        let (font, classes) = match dom.copy_of(n) {
            None => (
                self.resolve(dom, n, budget),
                self.ancestor_classes(dom, n, budget),
            ),
            Some(source) => {
                if !self.copied.contains_key(&source) {
                    let copied = CopiedFont {
                        font: self.resolve(dom, source, budget),
                        classes: self.ancestor_classes(dom, source, budget),
                    };
                    self.copied.insert(source, copied);
                }
                let copied = &self.copied[&source];
                (copied.font, copied.classes.clone())
            }
        };
        let pushed = self.has_complex_font && self.ancestors.push(dom.name(n), classes, budget);
        (outer.enter(dom.tag(n), font), pushed)
    }

    fn resolve(&mut self, dom: &Dom, n: NodeId, budget: &mut ImportContentBudget) -> ElementFont {
        let matched = if self.has_complex_font {
            let ancestors = &mut self.ancestors;
            match_complex_rules(dom, n, ancestors, self.sheets, self.cache, budget)
        } else {
            ComplexMatch::default()
        };
        resolve_element_font(dom, n, &matched, self.sheets)
    }

    /// The classes of `n` for the selectors that match against ancestors. None once the budget of
    /// those selectors is spent, as nothing reads them then.
    fn ancestor_classes(&self, dom: &Dom, n: NodeId, budget: &ImportContentBudget) -> Vec<u32> {
        if !self.has_complex_font || budget.is_complex_css_exhausted() {
            return Vec::new();
        }
        ancestor_class_ids(dom, n, self.sheets)
    }

    pub(super) fn leave(&mut self, pushed: bool) {
        if pushed {
            self.ancestors.pop();
        }
    }
}

pub(super) fn sync_origins(blocks: &[Block], origins: &mut Vec<BlockAlignOrigin>) {
    if origins.len() < blocks.len() {
        origins.resize(blocks.len(), BlockAlignOrigin::None);
    } else if origins.len() > blocks.len() {
        origins.truncate(blocks.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An element nested past `MAX_NESTING_DEPTH` takes an overflow slot instead of a frame,
    /// and each pop releases the slot of the element it closes before any frame.
    #[test]
    fn ancestor_stack_stays_bounded_under_deep_nesting() {
        const FLOOD: usize = 10_000;
        let overflow = FLOOD + 1 - MAX_NESTING_DEPTH;

        let mut budget = ImportContentBudget::new();
        let mut ancestors = AncestorStack::default();
        for _ in 0..=FLOOD {
            assert!(ancestors.push("span", Vec::new(), &mut budget));
        }
        assert_eq!(ancestors.stack.len(), MAX_NESTING_DEPTH);
        assert_eq!(ancestors.frame_hashes.len(), MAX_NESTING_DEPTH);
        assert_eq!(ancestors.overflow_depth, overflow);
        for _ in 0..overflow {
            ancestors.pop();
        }
        assert_eq!(ancestors.stack.len(), MAX_NESTING_DEPTH);
        assert_eq!(ancestors.overflow_depth, 0);
        ancestors.pop();
        assert_eq!(ancestors.stack.len(), MAX_NESTING_DEPTH - 1);
        for _ in 1..MAX_NESTING_DEPTH {
            ancestors.pop();
        }
        assert_eq!(ancestors.stack.len(), 0);
        assert!(ancestors.tag_positions.is_empty() && ancestors.class_positions.is_empty());
    }
}

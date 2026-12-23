//! Element alignment from CSS and HTML attributes, with cached complex-CSS rule evaluation, and
//! element `white-space` from CSS.
//!
//! Invariants maintained across spine documents:
//! - **Shared vs local rule cache:** When a chapter's `<head><style>` adds no complex rules,
//!   `resolve_element_align` reuses the import-wide `ComplexCssRuleCache` keyed by the 128-bit
//!   ancestor `StackHash`. A document whose own `<style>` adds complex rules evaluates them
//!   against its own `AncestorStack` cache instead.
//! - **Depth bounds:** `AncestorStack` caps live frames at `MAX_NESTING_DEPTH` (256) and counts
//!   deeper elements in `overflow_depth`, so lowering pushes and pops it in step with its own
//!   recursion.
//! - **Metering:** Every ancestor push, hash rebuild, bucket scan, and selector probe charges the
//!   shared `ImportContentBudget` complex-CSS budget; once exhausted, `AncestorStack` clears its
//!   state immediately and falls back to simple `.class` / `tag.class` rules.

use std::borrow::Cow;
use std::collections::BTreeMap;

use quire_core::importer::budget::ImportContentBudget;
use quire_core::model::{Block, TextAlign};
use quire_core::policy::MAX_NESTING_DEPTH;

use super::BlockAlignOrigin;
use super::dom::{Dom, NodeId};
use super::tags::Tag;
use crate::css::{
    CssAlignValue, CssComplexRule, CssDisplay, CssRules, DisplayRule, InternedSimpleSelector,
    MAX_CSS_TAG_BYTES, OriginId, WhiteSpace, WhiteSpaceRule, parse_css_align_value,
    parse_display_decl, parse_inline_style_text_align_decl, parse_white_space_decl,
};

/// Maximum number of stylesheet-referenced distinct classes tracked on a single element.
const MAX_ELEMENT_CLASSES: usize = 64;
/// Maximum cached entries per rule cache before evicting the cache.
const MAX_ANCESTOR_CACHE_ENTRIES: usize = 4096;
/// Fixed placeholder for document tags longer than `MAX_CSS_TAG_BYTES` (which cannot match any
/// parsed CSS selector tag), bounding tag cloning and hashing on push/pop/remove paths.
const LONG_TAG_PLACEHOLDER: &str = "__long__";

fn normalize_tracked_tag(tag: Tag, raw_name: &str) -> Cow<'static, str> {
    if tag != Tag::Other {
        Cow::Borrowed(tag.name())
    } else if raw_name.len() <= MAX_CSS_TAG_BYTES {
        Cow::Owned(raw_name.to_string())
    } else {
        Cow::Borrowed(LONG_TAG_PLACEHOLDER)
    }
}

/// CSS cascade rank of a rule: `(important, classes, tags, source order)`.
type CascadeKey = (bool, u16, u16, u32);
type RuleCandidate = (CascadeKey, CssAlignValue, OriginId);
type StackHash = (u64, u64);

/// Reusable complex-CSS rule evaluation caches (shared across spine files when no per-document
/// `<style>` adds complex rules, or owned per document when a local overlay adds complex rules).
#[derive(Debug, Default)]
pub(crate) struct ComplexCssRuleCache {
    ancestor_rule_cache: BTreeMap<(StackHash, Cow<'static, str>), Option<RuleCandidate>>,
    subject_rule_cache: BTreeMap<(StackHash, Cow<'static, str>, Vec<u32>), Option<RuleCandidate>>,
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
    sheets: &[&CssRules],
    map_of: impl Fn(&CssRules) -> &BTreeMap<String, u32>,
) -> Vec<u32> {
    if sheets.iter().all(|s| map_of(s).is_empty()) {
        return Vec::new();
    }
    let mut out: Vec<u32> = Vec::new();
    'tokens: for tok in raw.split_whitespace() {
        for &sheet in sheets {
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

pub(super) fn collect_relevant_ancestor_class_ids(
    raw: &str,
    manifest: &CssRules,
    local: Option<&CssRules>,
) -> Vec<u32> {
    let sheets_buf = [manifest, local.unwrap_or(manifest)];
    let sheets = if local.is_some() {
        &sheets_buf[..2]
    } else {
        &sheets_buf[..1]
    };
    collect_sheet_class_ids(raw, sheets, |s| &s.complex_ancestor_class_ids)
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
    tag: Cow<'static, str>,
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
    tag_positions: BTreeMap<Cow<'static, str>, Vec<usize>>,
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
        tag_kind: Tag,
        tag_name: &str,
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
            tag: normalize_tracked_tag(tag_kind, tag_name),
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
                    .get(tag.as_str())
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

    fn eval_ancestor_bucket(
        &mut self,
        indices: &[usize],
        tag: &str,
        css_rules: &CssRules,
        budget: &mut ImportContentBudget,
        best: &mut Option<RuleCandidate>,
    ) -> bool {
        for &idx in indices {
            if !self.meter(budget, 1) {
                return false;
            }
            let rule = &css_rules.complex_rules[idx];
            if rule.subject.tag.as_deref().is_some_and(|t| t != tag) {
                continue;
            }
            let key = (rule.important, rule.class_count, rule.tag_count, rule.order);
            if best.as_ref().is_some_and(|(prev, _, _)| key < *prev) {
                continue;
            }
            if match_complex_ancestors(rule, self, budget) {
                *best = Some((key, rule.value, rule.origin_id));
            }
            if budget.is_complex_css_exhausted() {
                return false;
            }
        }
        true
    }

    fn best_ancestor_only_rule(
        &mut self,
        tag_kind: Tag,
        tag: &str,
        sheets: &[&CssRules],
        shared_cache: Option<&mut ComplexCssRuleCache>,
        budget: &mut ImportContentBudget,
    ) -> Option<RuleCandidate> {
        if budget.is_complex_css_exhausted()
            || self.class_positions.is_empty()
            || sheets
                .iter()
                .all(|s| s.complex_by_ancestor_class.is_empty())
        {
            return None;
        }
        let cache_key = (self.state_hash(), normalize_tracked_tag(tag_kind, tag));
        if let Some(shared) = shared_cache.as_deref() {
            if let Some(&cached) = shared.ancestor_rule_cache.get(&cache_key) {
                return cached;
            }
        } else if let Some(&cached) = self.local_cache.ancestor_rule_cache.get(&cache_key) {
            return cached;
        }
        let mut best: Option<RuleCandidate> = None;
        for &css_rules in sheets {
            if css_rules.complex_by_ancestor_class.is_empty() {
                continue;
            }
            let scan_cost = self
                .class_positions
                .len()
                .min(css_rules.complex_by_ancestor_class.len());
            if !self.meter(budget, scan_cost.max(1)) {
                return None;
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
                    return None;
                }
                let Some(indices) = css_rules.complex_by_ancestor_class.get(&cls_id) else {
                    continue;
                };
                if !self.eval_ancestor_bucket(indices, tag, css_rules, budget, &mut best) {
                    return None;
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

    fn best_subject_rule(
        &mut self,
        tag_kind: Tag,
        tag: &str,
        elem_subject_ids: Vec<u32>,
        sheets: &[&CssRules],
        shared_cache: Option<&mut ComplexCssRuleCache>,
        budget: &mut ImportContentBudget,
    ) -> Option<RuleCandidate> {
        if budget.is_complex_css_exhausted()
            || elem_subject_ids.is_empty()
            || sheets.iter().all(|s| s.complex_by_subject_class.is_empty())
        {
            return None;
        }
        let cache_key = (
            self.state_hash(),
            normalize_tracked_tag(tag_kind, tag),
            elem_subject_ids,
        );
        if let Some(shared) = shared_cache.as_deref() {
            if let Some(&cached) = shared.subject_rule_cache.get(&cache_key) {
                return cached;
            }
        } else if let Some(&cached) = self.local_cache.subject_rule_cache.get(&cache_key) {
            return cached;
        }
        let mut best: Option<RuleCandidate> = None;
        let subject_ids = &cache_key.2;
        for &css_rules in sheets {
            if css_rules.complex_by_subject_class.is_empty() {
                continue;
            }
            for &cls_id in subject_ids {
                if !self.meter(budget, 1) {
                    return None;
                }
                let Some(indices) = css_rules.complex_by_subject_class.get(&cls_id) else {
                    continue;
                };
                for &idx in indices {
                    if !self.meter(budget, 1) {
                        return None;
                    }
                    let rule = &css_rules.complex_rules[idx];
                    let key = (rule.important, rule.class_count, rule.tag_count, rule.order);
                    if best.as_ref().is_some_and(|(prev, _, _)| key < *prev) {
                        continue;
                    }
                    if rule.subject.matches(tag, subject_ids)
                        && match_complex_ancestors(rule, self, budget)
                    {
                        best = Some((key, rule.value, rule.origin_id));
                    }
                    if budget.is_complex_css_exhausted() {
                        return None;
                    }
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

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_element_align(
    dom: &Dom,
    n: NodeId,
    style_attr: Option<&str>,
    class_attr: Option<&str>,
    align_attr: Option<&str>,
    ancestors: &mut AncestorStack,
    manifest_css: &CssRules,
    local_css: Option<&CssRules>,
    shared_css_cache: &mut ComplexCssRuleCache,
    budget: &mut ImportContentBudget,
    is_rtl: bool,
) -> AlignEntry {
    let tag_kind = dom.tag(n);
    let tag = dom.name(n);
    let is_doc_root = matches!(tag_kind, Tag::Html | Tag::Body);
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    // Parse inline `style="text-align: ..."` with its `!important` flag.
    let inline_decl = style_attr.and_then(parse_inline_style_text_align_decl);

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

    let sheets_buf: [&CssRules; 2] = [manifest_css, local_css.unwrap_or(manifest_css)];
    let sheets: &[&CssRules] = if local_css.is_some() {
        &sheets_buf[..2]
    } else {
        &sheets_buf[..1]
    };
    let use_shared_cache = local_css.is_none_or(|l| l.complex_rules.is_empty());

    let mut best_rule: Option<RuleCandidate> = ancestors.best_ancestor_only_rule(
        tag_kind,
        tag,
        sheets,
        if use_shared_cache {
            Some(&mut *shared_css_cache)
        } else {
            None
        },
        budget,
    );

    for &css_rules in sheets {
        if css_rules.has_simple_rules()
            && let Some(raw_attr) = class_attr
        {
            let elem_classes = collect_relevant_class_refs(raw_attr, css_rules);
            for &raw_cls in &elem_classes {
                if !css_rules.tag_classes.is_empty()
                    && let Some((order, imp, val, origin_id)) =
                        css_rules.lookup_tag_class(tag, raw_cls)
                {
                    let key = (imp, 1, 1, order);
                    if best_rule.as_ref().is_none_or(|(prev, _, _)| key >= *prev) {
                        best_rule = Some((key, val, origin_id));
                    }
                }
                if !css_rules.classes.is_empty()
                    && let Some(&(order, imp, val, origin_id)) = css_rules.classes.get(raw_cls)
                {
                    let key = (imp, 1, 0, order);
                    if best_rule.as_ref().is_none_or(|(prev, _, _)| key >= *prev) {
                        best_rule = Some((key, val, origin_id));
                    }
                }
            }
        }
    }

    if !budget.is_complex_css_exhausted()
        && let Some(raw_attr) = class_attr
    {
        let elem_subject_ids =
            collect_sheet_class_ids(raw_attr, sheets, |s| &s.complex_subject_class_ids);
        if let Some(sub) = ancestors.best_subject_rule(
            tag_kind,
            tag,
            elem_subject_ids,
            sheets,
            if use_shared_cache {
                Some(&mut *shared_css_cache)
            } else {
                None
            },
            budget,
        ) && best_rule.as_ref().is_none_or(|(prev, _, _)| sub.0 >= *prev)
        {
            best_rule = Some(sub);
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
    if let Some(raw_align) = align_attr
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
    if tag_kind == Tag::Center {
        return AlignEntry::Set(AlignSource {
            align: TextAlign::Center,
            css_class: None,
        });
    }

    AlignEntry::Inherit
}

/// The `white-space` that element `n` sets for its content, or `None` when it inherits. The
/// cascade is the one `resolve_element_align` applies: inline `!important`, stylesheet
/// `!important`, inline, stylesheet by specificity then order, and last `<pre>`, which the
/// user-agent stylesheet makes `pre`.
pub(super) fn resolve_element_white_space(
    dom: &Dom,
    n: NodeId,
    style_attr: Option<&str>,
    class_attr: Option<&str>,
    manifest_css: &CssRules,
    local_css: Option<&CssRules>,
) -> Option<WhiteSpace> {
    let has_sheet_rules = !manifest_css.white_space.is_empty()
        || local_css.is_some_and(|l| !l.white_space.is_empty());
    if style_attr.is_none() && !has_sheet_rules {
        return (dom.tag(n) == Tag::Pre).then_some(WhiteSpace::Pre);
    }
    let inline_decl = style_attr.and_then(parse_white_space_decl);
    let mut best: Option<(CascadeKey, Option<WhiteSpace>)> = None;
    if has_sheet_rules {
        let sheets_buf: [&CssRules; 2] = [manifest_css, local_css.unwrap_or(manifest_css)];
        let sheets: &[&CssRules] = if local_css.is_some() {
            &sheets_buf[..2]
        } else {
            &sheets_buf[..1]
        };
        let tag = super::tags::ascii_lowercase(dom.name(n));
        let mut consider = |rule: Option<&WhiteSpaceRule>, classes: u16, tags: u16| {
            if let Some(&(order, important, val)) = rule {
                let key = (important, classes, tags, order);
                if best.as_ref().is_none_or(|(prev, _)| key >= *prev) {
                    best = Some((key, val));
                }
            }
        };
        for &css_rules in sheets {
            let rules = &css_rules.white_space;
            consider(rules.tags.get(&*tag), 0, 1);
            if let Some(raw_attr) = class_attr {
                for cls in raw_attr.split_whitespace() {
                    consider(rules.classes.get(cls), 1, 0);
                    consider(rules.tag_classes.get(cls).and_then(|m| m.get(&*tag)), 1, 1);
                }
            }
        }
    }
    if let Some((val, true)) = inline_decl {
        return val;
    }
    if let Some(((true, ..), val)) = best {
        return val;
    }
    if let Some((val, false)) = inline_decl {
        return val;
    }
    if let Some((_, val)) = best {
        return val;
    }
    (dom.tag(n) == Tag::Pre).then_some(WhiteSpace::Pre)
}

/// Whether CSS `display` (inline `style` or stylesheet rule) makes `n` generate a block-level
/// box, using the same cascade precedence as `resolve_element_white_space`.
pub(super) fn resolve_element_is_display_block(
    dom: &Dom,
    n: NodeId,
    style_attr: Option<&str>,
    class_attr: Option<&str>,
    manifest_css: &CssRules,
    local_css: Option<&CssRules>,
) -> bool {
    let has_sheet_rules =
        !manifest_css.display.is_empty() || local_css.is_some_and(|l| !l.display.is_empty());
    if style_attr.is_none() && !has_sheet_rules {
        return false;
    }
    let inline_decl = style_attr.and_then(parse_display_decl);
    let mut best: Option<(CascadeKey, Option<CssDisplay>)> = None;
    if has_sheet_rules {
        let sheets_buf: [&CssRules; 2] = [manifest_css, local_css.unwrap_or(manifest_css)];
        let sheets: &[&CssRules] = if local_css.is_some() {
            &sheets_buf[..2]
        } else {
            &sheets_buf[..1]
        };
        let tag = super::tags::ascii_lowercase(dom.name(n));
        let mut consider = |rule: Option<&DisplayRule>, classes: u16, tags: u16| {
            if let Some(&(order, important, val)) = rule {
                let key = (important, classes, tags, order);
                if best.as_ref().is_none_or(|(prev, _)| key >= *prev) {
                    best = Some((key, val));
                }
            }
        };
        for &css_rules in sheets {
            let rules = &css_rules.display;
            consider(rules.tags.get(&*tag), 0, 1);
            if let Some(raw_attr) = class_attr {
                for cls in raw_attr.split_whitespace() {
                    consider(rules.classes.get(cls), 1, 0);
                    consider(rules.tag_classes.get(cls).and_then(|m| m.get(&*tag)), 1, 1);
                }
            }
        }
    }
    let resolved = if let Some((val, true)) = inline_decl {
        val
    } else if let Some(((true, ..), val)) = best {
        val
    } else if let Some((val, false)) = inline_decl {
        val
    } else if let Some((_, val)) = best {
        val
    } else {
        None
    };
    resolved == Some(CssDisplay::Block)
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
            assert!(ancestors.push(Tag::Span, "span", Vec::new(), &mut budget));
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

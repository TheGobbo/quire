//! Alignment, direction, and ancestor stacks plus cached complex-CSS rule evaluation.
//!
//! Invariants maintained across spine documents:
//! - **Shared vs local rule cache:** When a chapter's `<head><style>` adds no complex rules,
//!   `resolve_element_align` reuses the import-wide `ComplexCssRuleCache` keyed by the 128-bit
//!   ancestor `StackHash`. Whenever a local `<style>` adds or updates a complex rule,
//!   `CssAlignRules::complex_revision` increments so `SectionParser` clears `AncestorStack`'s
//!   document-local cache and refreshes the root `<html>` frame before evaluating body elements.
//! - **Depth & scan bounds:** `AncestorStack`, `AlignStack`, and `DirStack` all cap live frames at
//!   `MAX_ANCESTOR_DEPTH` (256), track deeper nesting via `overflow_depth`, and maintain per-tag
//!   position indices so mismatched closing tags reject without linear 256-frame scans.
//! - **Metering:** Every ancestor push, hash rebuild, bucket scan, and selector probe charges the
//!   shared `ImportContentBudget` complex-CSS budget; once exhausted, `AncestorStack` clears its
//!   state immediately and falls back to simple `.class` / `tag.class` rules.

use std::collections::BTreeMap;

use quick_xml::events::BytesStart;

use quire_core::importer::budget::ImportContentBudget;
use quire_core::model::{Block, TextAlign, TextDirection};

use crate::css::{
    CssAlignRules, CssAlignValue, CssComplexRule, InternedSimpleSelector, MAX_CSS_TAG_BYTES,
    OriginId, parse_css_align_value, parse_inline_style_text_align_decl,
};
use crate::opf::attr_value;

use super::BlockAlignOrigin;

/// Maximum open element nesting depth tracked for CSS alignment inheritance and selector matching.
pub(super) const MAX_ANCESTOR_DEPTH: usize = 256;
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

type RuleCandidate = ((bool, u16, u16, u32), CssAlignValue, OriginId);
type StackHash = (u64, u64);

/// Reusable complex-CSS rule evaluation caches (shared across spine files when no per-document
/// `<style>` adds complex rules, or owned per document when a local overlay adds complex rules).
#[derive(Debug, Default)]
pub(crate) struct ComplexCssRuleCache {
    ancestor_rule_cache: BTreeMap<(StackHash, String), Option<RuleCandidate>>,
    subject_rule_cache: BTreeMap<(StackHash, String, Vec<u32>), Option<RuleCandidate>>,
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
    sheets: &[&CssAlignRules],
    map_of: impl Fn(&CssAlignRules) -> &BTreeMap<String, u32>,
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
    manifest: &CssAlignRules,
    local: Option<&CssAlignRules>,
) -> Vec<u32> {
    let sheets_buf = [manifest, local.unwrap_or(manifest)];
    let sheets = if local.is_some() {
        &sheets_buf[..2]
    } else {
        &sheets_buf[..1]
    };
    collect_sheet_class_ids(raw, sheets, |s| &s.complex_ancestor_class_ids)
}

fn collect_relevant_class_refs<'a>(raw: &'a str, css_rules: &CssAlignRules) -> Vec<&'a str> {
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

    pub(super) fn depth(&self) -> usize {
        self.stack.len()
    }

    pub(super) fn clear_local_caches(&mut self) {
        self.local_cache.clear();
    }

    /// Refreshes (or inserts) the root `<html>` ancestor frame's tracked classes after a
    /// per-document `<head><style>` adds complex rules that reference `<html class="...">`,
    /// charging any stack rehash against the complex-CSS budget.
    pub(super) fn refresh_html_frame(
        &mut self,
        sorted_class_ids: Vec<u32>,
        budget: &mut ImportContentBudget,
    ) {
        if budget.is_complex_css_exhausted() {
            return;
        }
        if self.stack.is_empty() {
            if !sorted_class_ids.is_empty() && !self.meter(budget, sorted_class_ids.len()) {
                return;
            }
            self.push_ctx(ElementContext {
                tag: "html".to_string(),
                classes: sorted_class_ids,
            });
            return;
        }
        if self.stack[0].tag != "html" || self.stack[0].classes == sorted_class_ids {
            return;
        }
        let rehash_units = self
            .stack
            .iter()
            .map(|c| c.classes.len().saturating_add(4))
            .sum::<usize>()
            .max(1);
        if !self.meter(budget, rehash_units) {
            return;
        }
        let old_classes = std::mem::replace(&mut self.stack[0].classes, sorted_class_ids);
        for cls_id in old_classes {
            if let Some(pos) = self.class_positions.get_mut(&cls_id) {
                pos.retain(|&idx| idx != 0);
                if pos.is_empty() {
                    self.class_positions.remove(&cls_id);
                }
            }
        }
        for &cls_id in &self.stack[0].classes {
            let entry = self.class_positions.entry(cls_id).or_default();
            if entry.first() != Some(&0) {
                entry.insert(0, 0);
            }
        }
        self.frame_hashes.clear();
        let mut prev = (0xcbf2_9ce4_8422_2325, 0x8422_2325_cbf2_9ce4);
        for ctx in &self.stack {
            prev = hash_frame(prev, &ctx.tag, &ctx.classes);
            self.frame_hashes.push(prev);
        }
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
        if self.stack.len() >= MAX_ANCESTOR_DEPTH {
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

    pub(super) fn push(
        &mut self,
        tag: &str,
        sorted_class_ids: Vec<u32>,
        budget: &mut ImportContentBudget,
    ) {
        if budget.is_complex_css_exhausted() {
            return;
        }
        if !sorted_class_ids.is_empty() && !self.meter(budget, sorted_class_ids.len()) {
            return;
        }
        self.push_ctx(ElementContext {
            tag: normalize_tracked_tag(tag).to_string(),
            classes: sorted_class_ids,
        });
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

    pub(super) fn truncate_to_last_tag(&mut self, tag: &str, budget: &ImportContentBudget) {
        if budget.is_complex_css_exhausted() {
            return;
        }
        let tag = normalize_tracked_tag(tag);
        if self.overflow_depth > 0 {
            if matches!(tag, "body" | "html") {
                self.overflow_depth = 0;
            } else {
                self.overflow_depth -= 1;
                return;
            }
        }
        if let Some(pos) = self.tag_positions.get(tag).and_then(|v| v.last().copied()) {
            while self.stack.len() > pos {
                self.pop_one();
            }
        }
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
        let mut pos_buf = [0usize; MAX_ANCESTOR_DEPTH];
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
        css_rules: &CssAlignRules,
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
        tag: &str,
        sheets: &[&CssAlignRules],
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
        let cache_key = (self.state_hash(), tag.to_string());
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
        tag: &str,
        elem_subject_ids: Vec<u32>,
        sheets: &[&CssAlignRules],
        shared_cache: Option<&mut ComplexCssRuleCache>,
        budget: &mut ImportContentBudget,
    ) -> Option<RuleCandidate> {
        if budget.is_complex_css_exhausted()
            || elem_subject_ids.is_empty()
            || sheets.iter().all(|s| s.complex_by_subject_class.is_empty())
        {
            return None;
        }
        let cache_key = (self.state_hash(), tag.to_string(), elem_subject_ids);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum AlignTag {
    Body = 0,
    Div,
    Section,
    Article,
    Aside,
    Header,
    Footer,
    Main,
    Blockquote,
    Center,
    Caption,
    P,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
}

const ALIGN_TAG_COUNT: usize = AlignTag::H6 as usize + 1;

impl AlignTag {
    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "body" => Some(Self::Body),
            "div" => Some(Self::Div),
            "section" => Some(Self::Section),
            "article" => Some(Self::Article),
            "aside" => Some(Self::Aside),
            "header" => Some(Self::Header),
            "footer" => Some(Self::Footer),
            "main" => Some(Self::Main),
            "blockquote" => Some(Self::Blockquote),
            "center" => Some(Self::Center),
            "caption" => Some(Self::Caption),
            "p" => Some(Self::P),
            "h1" => Some(Self::H1),
            "h2" => Some(Self::H2),
            "h3" => Some(Self::H3),
            "h4" => Some(Self::H4),
            "h5" => Some(Self::H5),
            "h6" => Some(Self::H6),
            _ => None,
        }
    }
}

/// Depth-bounded alignment container stack that caches the resolved inherited alignment per frame
/// and indexes open positions by `AlignTag` so `current()`, `push()`, and mismatched closes are O(1)
/// with zero 256-frame linear scans and zero tag string allocations.
#[derive(Debug, Default)]
pub(super) struct AlignStack {
    frames: Vec<(AlignTag, AlignEntry, Option<AlignSource>)>,
    tag_positions: [Vec<usize>; ALIGN_TAG_COUNT],
    overflow_depth: usize,
}

impl AlignStack {
    pub(super) fn push(&mut self, tag: &str, entry: AlignEntry) -> Option<AlignSource> {
        let eff = match entry {
            AlignEntry::Inherit => self.frames.last().and_then(|(_, _, e)| *e),
            AlignEntry::Clear => None,
            AlignEntry::Set(src) => Some(src),
        };
        let Some(align_tag) = AlignTag::from_tag(tag) else {
            return eff;
        };
        if self.frames.len() >= MAX_ANCESTOR_DEPTH {
            self.overflow_depth += 1;
            return eff;
        }
        let idx = self.frames.len();
        self.tag_positions[align_tag as usize].push(idx);
        self.frames.push((align_tag, entry, eff));
        eff
    }

    pub(super) fn current(&self) -> Option<AlignSource> {
        self.frames.last().and_then(|(_, _, eff)| *eff)
    }

    fn pop_one(&mut self) {
        if let Some((tag, _, _)) = self.frames.pop() {
            self.tag_positions[tag as usize].pop();
        }
    }

    pub(super) fn truncate_to_last_tag(&mut self, tag: &str) {
        if self.overflow_depth > 0 {
            if matches!(tag, "body" | "html") {
                self.overflow_depth = 0;
            } else {
                self.overflow_depth -= 1;
                return;
            }
        }
        let Some(align_tag) = AlignTag::from_tag(tag) else {
            return;
        };
        if let Some(&pos) = self.tag_positions[align_tag as usize].last() {
            while self.frames.len() > pos {
                self.pop_one();
            }
        }
    }
}

/// Depth-bounded `dir="rtl"|"ltr"` (and inline `direction`) stack with the same
/// `MAX_ANCESTOR_DEPTH` overflow contract as `AncestorStack` and `AlignStack`, indexed by tag name
/// so mismatched closing tags reject in O(log D) without scanning 256 frames. Stays empty (zero
/// work per tag) until a `dir` or `direction` override is active in scope.
#[derive(Debug, Default)]
pub(super) struct DirStack {
    frames: Vec<(String, Option<TextDirection>, Option<TextDirection>)>,
    tag_positions: BTreeMap<String, Vec<usize>>,
    overflow_depth: usize,
}

impl DirStack {
    pub(super) fn push(&mut self, tag: &str, dir: Option<TextDirection>) {
        if self.frames.is_empty() && dir.is_none() {
            return;
        }
        if self.frames.len() >= MAX_ANCESTOR_DEPTH {
            self.overflow_depth += 1;
            return;
        }
        let norm = normalize_tracked_tag(tag).to_string();
        let idx = self.frames.len();
        self.tag_positions
            .entry(norm.clone())
            .or_default()
            .push(idx);
        let eff = dir.or_else(|| self.frames.last().and_then(|(_, _, e)| *e));
        self.frames.push((norm, dir, eff));
    }

    pub(super) fn current(&self) -> Option<TextDirection> {
        self.frames.last().and_then(|(_, _, eff)| *eff)
    }

    fn pop_one(&mut self) {
        if let Some((tag, _, _)) = self.frames.pop()
            && let Some(pos) = self.tag_positions.get_mut(&tag)
        {
            pos.pop();
            if pos.is_empty() {
                self.tag_positions.remove(&tag);
            }
        }
    }

    pub(super) fn truncate_to_last_tag(&mut self, tag: &str) {
        if self.frames.is_empty() {
            return;
        }
        let tag = normalize_tracked_tag(tag);
        if self.overflow_depth > 0 {
            if matches!(tag, "body" | "html") {
                self.overflow_depth = 0;
            } else {
                self.overflow_depth -= 1;
                return;
            }
        }
        if self.frames.last().is_some_and(|(t, _, _)| t == tag) {
            self.pop_one();
        } else if let Some(pos) = self.tag_positions.get(tag).and_then(|v| v.last().copied()) {
            while self.frames.len() > pos {
                self.pop_one();
            }
        }
    }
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
    tag: &str,
    e: &BytesStart<'_>,
    ancestors: &mut AncestorStack,
    manifest_css: &CssAlignRules,
    local_css: Option<&CssAlignRules>,
    shared_css_cache: &mut ComplexCssRuleCache,
    budget: &mut ImportContentBudget,
    is_rtl: bool,
) -> AlignEntry {
    let is_doc_root = matches!(tag, "html" | "body");
    let start_edge = if is_rtl {
        TextAlign::Right
    } else {
        TextAlign::Left
    };

    // Parse inline `style="text-align: ..."` with its `!important` flag.
    let inline_decl = attr_value(e, "style").and_then(|s| parse_inline_style_text_align_decl(&s));

    // Find best stylesheet rule across `.class`, `tag.class`, and complex (multi-class /
    // descendant / child) selectors using standard CSS specificity `(important, classes, tags, order)`.
    let class_attr = attr_value(e, "class");

    // Explicit local-evidence Quire alignment classes represent deliberate author overrides
    // and bypass stylesheet OriginId tracking so dominant start-edge suppression never strips them.
    if inline_decl.is_none()
        && let Some(raw_attr) = class_attr.as_deref()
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

    let sheets_buf: [&CssAlignRules; 2] = [manifest_css, local_css.unwrap_or(manifest_css)];
    let sheets: &[&CssAlignRules] = if local_css.is_some() {
        &sheets_buf[..2]
    } else {
        &sheets_buf[..1]
    };
    let use_shared_cache = local_css.is_none_or(|l| l.complex_rules.is_empty());

    let mut best_rule: Option<RuleCandidate> = ancestors.best_ancestor_only_rule(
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
            && let Some(raw_attr) = class_attr.as_deref()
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
        && let Some(raw_attr) = class_attr.as_deref()
    {
        let elem_subject_ids =
            collect_sheet_class_ids(raw_attr, sheets, |s| &s.complex_subject_class_ids);
        if let Some(sub) = ancestors.best_subject_rule(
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
    if let Some(raw_align) = attr_value(e, "align")
        && let Some(val) = parse_css_align_value(&raw_align)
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
    if tag == "center" {
        return AlignEntry::Set(AlignSource {
            align: TextAlign::Center,
            css_class: None,
        });
    }

    AlignEntry::Inherit
}

pub(super) fn sync_origins(blocks: &[Block], origins: &mut Vec<BlockAlignOrigin>) {
    if origins.len() < blocks.len() {
        origins.resize(blocks.len(), BlockAlignOrigin::None);
    } else if origins.len() > blocks.len() {
        origins.truncate(blocks.len());
    }
}

pub(super) fn is_align_container_tag(tag: &str) -> bool {
    AlignTag::from_tag(tag).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Start tags that are never closed, and end tags that name no open element, are both
    /// free for an EPUB to send by the million. Each stack stops growing at
    /// `MAX_ANCESTOR_DEPTH`, counts what it could not hold, and still unwinds to empty.
    #[test]
    fn stacks_stay_bounded_under_unclosed_and_mismatched_tags() {
        const FLOOD: usize = 10_000;
        let overflow = FLOOD + 1 - MAX_ANCESTOR_DEPTH;

        let mut dirs = DirStack::default();
        dirs.push("div", Some(TextDirection::Rtl));
        for _ in 0..FLOOD {
            dirs.push("span", None);
            dirs.truncate_to_last_tag("section");
        }
        assert_eq!(dirs.frames.len(), MAX_ANCESTOR_DEPTH);
        assert_eq!(
            dirs.tag_positions.values().map(Vec::len).sum::<usize>(),
            MAX_ANCESTOR_DEPTH
        );
        // Each mismatched close released one overflow slot instead of a frame.
        assert_eq!(dirs.overflow_depth, 0);
        assert_eq!(dirs.current(), Some(TextDirection::Rtl));
        for _ in 0..FLOOD {
            dirs.push("span", None);
        }
        assert_eq!(dirs.frames.len(), MAX_ANCESTOR_DEPTH);
        assert_eq!(dirs.overflow_depth, FLOOD);
        dirs.truncate_to_last_tag("body");
        dirs.truncate_to_last_tag("div");
        assert!(dirs.frames.is_empty() && dirs.tag_positions.is_empty());

        let mut aligns = AlignStack::default();
        for _ in 0..=FLOOD {
            aligns.push("div", AlignEntry::Inherit);
            aligns.truncate_to_last_tag("section");
        }
        assert_eq!(aligns.frames.len(), MAX_ANCESTOR_DEPTH);
        assert_eq!(aligns.overflow_depth, 0);
        for _ in 0..FLOOD {
            aligns.push("div", AlignEntry::Inherit);
        }
        assert_eq!(aligns.frames.len(), MAX_ANCESTOR_DEPTH);
        assert_eq!(
            aligns.tag_positions.iter().map(Vec::len).sum::<usize>(),
            MAX_ANCESTOR_DEPTH
        );
        assert_eq!(aligns.overflow_depth, FLOOD);

        let mut budget = ImportContentBudget::new();
        let mut ancestors = AncestorStack::default();
        for _ in 0..=FLOOD {
            ancestors.push("span", Vec::new(), &mut budget);
        }
        assert_eq!(ancestors.depth(), MAX_ANCESTOR_DEPTH);
        assert_eq!(ancestors.frame_hashes.len(), MAX_ANCESTOR_DEPTH);
        assert_eq!(ancestors.overflow_depth, overflow);
        for _ in 0..overflow {
            ancestors.truncate_to_last_tag("section", &budget);
        }
        assert_eq!(ancestors.depth(), MAX_ANCESTOR_DEPTH);
        assert_eq!(ancestors.overflow_depth, 0);
        ancestors.truncate_to_last_tag("span", &budget);
        assert_eq!(ancestors.depth(), MAX_ANCESTOR_DEPTH - 1);
    }
}

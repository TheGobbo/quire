use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::archive::json_bytes;
use crate::model::{
    AssetId, Block, ImageSpec, Inline, LiteraryNode, NodeId, Work, primary_lang_subtag,
};
use crate::policy::MAX_COUNTED_TITLE_BYTES;

use super::EditError;
use super::capacity::{EditBudget, EditGrowth};
use super::replace::{
    ChangeOccurrence, DiffMark, SampleLocationKind, SampleWindow, SelectionFilter,
    TypographyDiffSample, nodes_in_scope, sample_location_kind_for_block,
};
use super::samples::{
    CaptionTrim, ListedChange, SampleCursor, SampleText, counted_title, room_for_samples,
};
use super::scoped_captions::CaptionScope;
use super::{
    EditableImageCaption, ImageCaptionState, image_caption_state, masked_paired_image_at,
    resolve_editable_image_caption,
};

/// One rule of the smart-typography pass. Each substitution belongs to exactly one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schemars", schemars(description = ""))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SmartRule {
    /// Exact `...` → `…` (4+ dot leaders stay).
    Ellipsis,
    /// `--` / `---` → `—`.
    Dashes,
    /// `"` and doubled `''` → the language's double quotes.
    DoubleQuotes,
    /// `'` → `‘` `’`, leading elisions (`’tis`), stray curly quotes in contractions.
    SingleQuotes,
    /// `"` / `'` after a digit → `″` / `′`.
    Primes,
    /// Hebrew gershayim (`״`) and geresh (`׳`).
    Hebrew,
    /// Runs of spaces collapse to one.
    Spaces,
}

impl SmartRule {
    pub const ALL: [SmartRule; 7] = [
        SmartRule::Ellipsis,
        SmartRule::Dashes,
        SmartRule::DoubleQuotes,
        SmartRule::SingleQuotes,
        SmartRule::Primes,
        SmartRule::Hebrew,
        SmartRule::Spaces,
    ];

    pub(super) fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

/// First before/after example observed for a smart-typography rule during a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct RuleSamplePair {
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS), ts(optional_fields))]
#[serde(deny_unknown_fields)]
pub struct SmartTypographyOptions {
    /// Rules to run; `None` runs every rule.
    #[serde(default)]
    pub rules: Option<Vec<SmartRule>>,
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub samples: SampleWindow,
    /// Match each placement of a shared image caption independently.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub caption_placements: bool,
    /// Read the title and blocks of the nodes in scope and nothing below them. A container without
    /// blocks of its own otherwise stands for everything below it.
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub own_only: bool,
    /// Specific change occurrences to exclude from this run.
    #[serde(default)]
    pub skip: Option<Vec<ChangeOccurrence>>,
    /// Apply ONLY these specific change occurrences (mutually exclusive with `skip`).
    #[serde(default)]
    pub only: Option<Vec<ChangeOccurrence>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct TypographyCleanReport {
    pub dry_run: bool,
    pub blocks_modified: usize,
    pub titles_modified: usize,
    /// Every substitution the run makes (or would make), titles included.
    #[serde(default)]
    pub substitutions: usize,
    /// Substitutions per rule that ran.
    #[serde(default)]
    pub by_rule: BTreeMap<SmartRule, usize>,
    /// First before/after substitution observed per active rule across the entire scope.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub first_sample_by_rule: BTreeMap<SmartRule, RuleSamplePair>,
    /// Changed nodes (including container subtree sums when `is_container == true`) in reading order.
    #[serde(default)]
    pub by_node: Vec<NodeTypographyCount>,
    /// Changed items (titles and blocks) the sample window selects from.
    #[serde(default)]
    pub samples_total: usize,
    /// The changed items of the window. A report that grows too large ends before `limit`, and the
    /// next window starts right after its last sample.
    pub samples: Vec<TypographyDiffSample>,
    /// Monotonic session state version at the time this report was produced.
    #[serde(default)]
    pub state_version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NodeTypographyCount {
    pub node_id: NodeId,
    /// The title as it reads before this run. One that is long for the report ends in `…`.
    pub title: String,
    /// Blocks changed (the title is not counted here).
    pub blocks: usize,
    pub substitutions: usize,
    /// `true` when this entry aggregates a literary container's subtree.
    /// In that case, `own_count` excludes descendants and counts only this node's title and blocks.
    #[serde(default)]
    pub is_container: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional))]
    pub own_count: Option<usize>,
}

/// Applies (or previews when `dry_run = true`) smart typography across text blocks, titles, and
/// active `caption_override` entries for visible images appearing in scope.
pub fn apply_smart_typography(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    dry_run: bool,
    opts: &SmartTypographyOptions,
) -> Result<TypographyCleanReport, String> {
    apply_smart_typography_with_budget(
        work,
        image_overrides,
        scope,
        dry_run,
        opts,
        EditBudget::manuscript(work, image_overrides),
    )
    .map_err(EditError::into_message)
}

pub(crate) fn apply_smart_typography_with_budget(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    dry_run: bool,
    opts: &SmartTypographyOptions,
    budget: EditBudget<'_>,
) -> Result<TypographyCleanReport, EditError> {
    opts.samples.check()?;
    // The first pass counts every change and checks what they leave. The second one lists changes in
    // the room that the counts leave, and is the one that writes.
    let mut report = smart_pass(work, image_overrides, scope, true, opts, budget, None)?;
    let mut window = opts.samples;
    window.limit = (window.limit).min(report.samples_total.saturating_sub(window.offset));
    let counts = json_bytes(&report);
    let titles = report.by_node.iter_mut().map(|node| &mut node.title);
    let room = room_for_samples(counts, titles, window.limit > 0)?;
    if !dry_run || window.limit > 0 {
        let page = SampleCursor::new(window, room);
        let pass = smart_pass(
            work,
            image_overrides,
            scope,
            dry_run,
            opts,
            budget,
            Some(page),
        )?;
        report.samples = pass.samples;
    }
    report.dry_run = dry_run;
    Ok(report)
}

/// Goes through everything in scope. Without a `page` of samples it only counts, and refuses changes
/// that do not fit. With one, a dry run ends where the page does, so its counts are not whole.
fn smart_pass(
    work: &mut Work,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    scope: Option<&[NodeId]>,
    dry_run: bool,
    opts: &SmartTypographyOptions,
    budget: EditBudget<'_>,
    page: Option<SampleCursor>,
) -> Result<TypographyCleanReport, EditError> {
    let filter = SelectionFilter::new(opts.skip.as_deref(), opts.only.as_deref())?;
    let expanded_scope: Option<HashSet<NodeId>> =
        nodes_in_scope(work, scope, opts.own_only)?.map(|ids| ids.into_iter().collect());

    let mut captions = CaptionScope::new(
        work,
        image_overrides,
        expanded_scope.as_ref(),
        &filter,
        opts.caption_placements,
    );
    let mut report = TypographyCleanReport {
        dry_run,
        blocks_modified: 0,
        titles_modified: 0,
        substitutions: 0,
        by_rule: BTreeMap::new(),
        first_sample_by_rule: BTreeMap::new(),
        by_node: Vec::new(),
        samples_total: 0,
        samples: Vec::new(),
        state_version: 0,
    };

    let lang = work.effective_language().map(str::to_string);
    let overrides = work.language_overrides(budget.books);
    let mut pass = SmartPass::new_with_filter(
        lang.as_deref(),
        RuleMask::from_rules(opts.rules.as_deref()),
        filter,
    );
    pass.write = !dry_run;
    let counting = page.is_none();
    let mut cursor = page.unwrap_or_else(|| SampleCursor::counting(opts.samples));

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nodes: &mut [LiteraryNode],
        scope: Option<&HashSet<NodeId>>,
        languages: (Option<&str>, &HashMap<NodeId, &str>),
        image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
        captions: &mut CaptionScope,
        pass: &mut SmartPass,
        cursor: &mut SampleCursor,
        report: &mut TypographyCleanReport,
    ) -> (usize, usize) {
        let mut subtree_blocks = 0usize;
        let mut subtree_subs = 0usize;
        for node in nodes {
            if !pass.write && cursor.is_done() {
                break;
            }
            let is_container = !node.children.is_empty();
            let in_scope = scope.map(|s| s.contains(&node.id)).unwrap_or(true);
            let title_before = counted_title(&node.title, MAX_COUNTED_TITLE_BYTES);
            let mut node_subs = 0usize;
            let mut node_blocks = 0usize;

            if in_scope && pass.filter.allows_node(node.id) {
                let (book, overrides) = languages;
                pass.set_language(overrides.get(&node.id).copied().or(book));
                pass.begin(node.id, None, cursor.open(node.id, None));
                let n = if !pass.write && !node.children.is_empty() {
                    let mut candidate = String::new();
                    let n = pass.smarten(&node.title, &mut candidate);
                    if n > 0 && !candidate.trim().is_empty() {
                        pass.growth.titles.insert(node.id, candidate);
                    }
                    n
                } else {
                    pass.leaf(&mut node.title)
                };
                if n > 0 {
                    let (rules, sample) = pass.finish();
                    if let Some(sample) = sample {
                        let kind = SampleLocationKind::Title;
                        let sample = sample.into_sample(node.id, None, kind, n, rules);
                        cursor.add(&mut report.samples, sample);
                    }
                    cursor.count(node.id, None);
                    report.titles_modified += 1;
                    node_subs += n;
                }

                for bidx in 0..node.blocks.len() {
                    if !pass.write && cursor.is_done() {
                        break;
                    }
                    if masked_paired_image_at(node.id, &[], &node.blocks, bidx, image_overrides)
                        .is_some()
                    {
                        continue;
                    }
                    let loc_kind = sample_location_kind_for_block(
                        node.id,
                        bidx,
                        &node.blocks[bidx],
                        image_overrides,
                    );
                    pass.begin(node.id, Some(bidx), cursor.open(node.id, Some(bidx)));
                    let n = smarten_block(
                        node.id,
                        &[bidx],
                        &mut node.blocks[bidx],
                        image_overrides,
                        captions,
                        pass,
                    );
                    if n == 0 {
                        continue;
                    }
                    let (rules, sample) = pass.finish();
                    if let Some(sample) = sample {
                        let sample = sample.into_sample(node.id, Some(bidx), loc_kind, n, rules);
                        cursor.add(&mut report.samples, sample);
                    }
                    cursor.count(node.id, Some(bidx));
                    node_blocks += 1;
                    node_subs += n;
                }

                if node_subs > 0 {
                    report.blocks_modified += node_blocks;
                    report.substitutions += node_subs;
                }
            }

            let slot_idx = report.by_node.len();
            report.by_node.push(NodeTypographyCount {
                node_id: node.id,
                title: title_before,
                blocks: node_blocks,
                substitutions: node_subs,
                is_container,
                own_count: is_container.then_some(node_subs),
            });

            let (child_blocks, child_subs) = walk(
                &mut node.children,
                scope,
                languages,
                image_overrides,
                captions,
                pass,
                cursor,
                report,
            );
            let total_blocks = node_blocks + child_blocks;
            let total_subs = node_subs + child_subs;
            if total_subs == 0 {
                report.by_node.pop();
                continue;
            }
            report.by_node[slot_idx].blocks = total_blocks;
            report.by_node[slot_idx].substitutions = total_subs;
            subtree_blocks += total_blocks;
            subtree_subs += total_subs;
        }
        (subtree_blocks, subtree_subs)
    }

    walk(
        &mut work.tree,
        expanded_scope.as_ref(),
        (lang.as_deref(), &overrides),
        image_overrides,
        &mut captions,
        &mut pass,
        &mut cursor,
        &mut report,
    );
    if let Some(error) = pass.validation_error {
        return Err(error);
    }
    if counting {
        pass.growth.bytes += captions.placement_bytes(image_overrides)?;
        budget.check(work, pass.growth)?;
    } else if !dry_run {
        captions.commit(image_overrides);
    }
    report.samples_total = cursor.seen;
    for rule in SmartRule::ALL {
        let n = pass.by_rule[rule as usize];
        if n > 0 {
            report.by_rule.insert(rule, n);
        }
        if let Some(pair) = pass.first_by_rule[rule as usize].take() {
            report.first_sample_by_rule.insert(rule, pair);
        }
    }
    Ok(report)
}

/// The set of rules a pass runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RuleMask(u8);

impl RuleMask {
    pub(super) const ALL: RuleMask = RuleMask(0x7f);

    pub(super) fn from_rules(rules: Option<&[SmartRule]>) -> Self {
        match rules {
            None => Self::ALL,
            Some(list) => RuleMask(list.iter().fold(0, |m, r| m | r.bit())),
        }
    }

    fn has(self, rule: SmartRule) -> bool {
        self.0 & rule.bit() != 0
    }
}

/// One smart-typography walk over text leaves: counts substitutions per rule, writes the result
/// back when `write` is set, and records the current block's changes when tracing.
pub(super) struct SmartPass {
    open_dq: char,
    close_dq: char,
    rules: RuleMask,
    pub(super) write: bool,
    by_rule: [usize; SmartRule::ALL.len()],
    first_by_rule: [Option<RuleSamplePair>; SmartRule::ALL.len()],
    /// Rules that changed the current block.
    block_rules: u8,
    /// The current block's text and changes, when it may become a sample.
    trace: Option<SampleText>,
    filter: SelectionFilter,
    validation_error: Option<EditError>,
    markup_delta: i64,
    growth: EditGrowth,
    current_node_id: NodeId,
    current_block_index: Option<usize>,
    item_ordinal: usize,
    plain_utf16_pos: usize,
    leaf_path: Vec<usize>,
    leaf_utf16_pos: usize,
}

impl SmartPass {
    pub(super) fn new(lang: Option<&str>, rules: RuleMask) -> Self {
        Self::new_with_filter(
            lang,
            rules,
            SelectionFilter::new(None, None).expect("empty filter"),
        )
    }

    fn new_with_filter(lang: Option<&str>, rules: RuleMask, filter: SelectionFilter) -> Self {
        let (open_dq, close_dq) = quote_pair_for_lang(lang);
        Self {
            open_dq,
            close_dq,
            rules,
            write: true,
            by_rule: [0; SmartRule::ALL.len()],
            first_by_rule: std::array::from_fn(|_| None),
            block_rules: 0,
            trace: None,
            filter,
            validation_error: None,
            markup_delta: 0,
            growth: EditGrowth::default(),
            current_node_id: NodeId(0),
            current_block_index: None,
            item_ordinal: 0,
            plain_utf16_pos: 0,
            leaf_path: Vec::new(),
            leaf_utf16_pos: 0,
        }
    }

    /// Curls quotes in the style of `lang` from here on.
    fn set_language(&mut self, lang: Option<&str>) {
        (self.open_dq, self.close_dq) = quote_pair_for_lang(lang);
    }

    /// Starts a new block (or title), tracing its text into `sample` when it may become one.
    pub(super) fn begin(
        &mut self,
        node_id: NodeId,
        block_index: Option<usize>,
        sample: Option<SampleText>,
    ) {
        self.current_node_id = node_id;
        self.current_block_index = block_index;
        self.item_ordinal = 0;
        self.plain_utf16_pos = 0;
        self.leaf_path.clear();
        self.leaf_utf16_pos = 0;
        self.block_rules = 0;
        self.trace = sample;
    }

    /// The rules and traced text of the block started by the last `begin`.
    pub(super) fn finish(&mut self) -> (Vec<SmartRule>, Option<SampleText>) {
        let rules = SmartRule::ALL
            .into_iter()
            .filter(|r| self.block_rules & r.bit() != 0)
            .collect();
        (rules, self.trace.take())
    }

    /// Text shown in a sample but never changed (separators, ruby bases, alt text).
    fn literal(&mut self, text: &str) {
        self.plain_utf16_pos += text.encode_utf16().count();
        self.show(text);
    }

    /// Adds text that stays as it is to the sample.
    fn show(&mut self, text: &str) {
        if let Some(trace) = self.trace.as_mut() {
            trace.same(text);
        }
    }

    fn caption_header(&mut self, id: &AssetId, path: &[usize], text: &str) {
        self.literal(&format!("[Image: {}]: ", id.0));
        if path.len() == 1
            && let Some(trace) = self.trace.as_mut()
        {
            trace.trim_caption(CaptionTrim::for_text(text, self.plain_utf16_pos));
        }
    }

    /// Smartens one text leaf in place (when writing) and returns its substitution count.
    pub(super) fn leaf(&mut self, s: &mut String) -> usize {
        let mut st = LeafState::default();
        self.leaf_with_context(s, &mut st, None)
    }

    fn leaf_with_context(
        &mut self,
        s: &mut String,
        st: &mut LeafState,
        next_after: Option<char>,
    ) -> usize {
        self.leaf_utf16_pos = 0;
        if self.write {
            let mut out = String::with_capacity(s.len() + 8);
            let n = self.smarten_with_context(s, Some(&mut out), st, next_after);
            if n > 0 {
                *s = out;
            }
            n
        } else {
            // Avoid allocating a replacement String on unchanged or dry-run leaves.
            self.smarten_with_context(s, None, st, next_after)
        }
    }

    fn check_block_size<'a>(&mut self, runs: impl Iterator<Item = &'a Vec<Inline>>, before: i64) {
        if let Err(error) = super::markup::check_markup_growth(runs, self.markup_delta - before) {
            self.validation_error = Some(error.into());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record(
        &mut self,
        src: &str,
        emitted: &str,
        rule: SmartRule,
        ordinal: usize,
        plain_start: usize,
        plain_end: usize,
        leaf_start: usize,
        leaf_end: usize,
    ) {
        if !self.write {
            self.growth.text(src, emitted);
            // No typography rule consumes or emits an escaped markup character.
            self.markup_delta += emitted.len() as i64 - src.len() as i64;
        }
        self.by_rule[rule as usize] += 1;
        self.block_rules |= rule.bit();
        if self.first_by_rule[rule as usize].is_none() {
            self.first_by_rule[rule as usize] = Some(RuleSamplePair {
                before: src.to_string(),
                after: emitted.to_string(),
            });
        }
        if let Some(trace) = self.trace.as_mut().filter(|trace| !trace.is_full()) {
            let mark = DiffMark {
                leaf: self.leaf_path.clone(),
                start: leaf_start,
                end: leaf_end,
            };
            trace.change(ListedChange {
                text: src,
                after: Some(std::iter::once(emitted)),
                runs: std::iter::empty(),
                marks: std::iter::once((0, mark)),
                rule: Some(rule),
                ordinal,
                plain: plain_start..plain_end,
            });
        }
    }

    /// Runs the language-aware normalizer over `input` into `out`, returning substitutions.
    pub(super) fn smarten(&mut self, input: &str, out: &mut String) -> usize {
        let mut st = LeafState::default();
        self.leaf_utf16_pos = 0;
        self.smarten_with_context(input, Some(out), &mut st, None)
    }

    fn smarten_with_context(
        &mut self,
        input: &str,
        mut out: Option<&mut String>,
        st: &mut LeafState,
        trailing_next: Option<char>,
    ) -> usize {
        let mut subs = 0usize;
        let mut pos = 0usize;
        while pos < input.len() {
            // URL spans (`http://...`, `https://...`, `www....`) are copied untouched so dashes,
            // ellipses, and apostrophes inside links are never corrupted.
            let (prose_end, url) = match find_next_url_span(input, pos) {
                Some((start, end)) => (start, Some((start, end))),
                None => (input.len(), None),
            };
            if prose_end > pos {
                let next_after = url
                    .and_then(|(start, _)| input[start..].chars().next())
                    .or(trailing_next);
                subs += self.prose(&input[pos..prose_end], next_after, out.as_deref_mut(), st);
            }
            match url {
                Some((start, end)) => {
                    let link = &input[start..end];
                    if let Some(buf) = out.as_deref_mut() {
                        buf.push_str(link);
                    }
                    let u16_len = link.encode_utf16().count();
                    self.leaf_utf16_pos += u16_len;
                    self.literal(link);
                    st.last = link.chars().next_back();
                    st.last_was_url = true;
                    pos = end;
                }
                None => break,
            }
        }
        subs
    }

    fn prose(
        &mut self,
        input: &str,
        next_after: Option<char>,
        mut out: Option<&mut String>,
        st: &mut LeafState,
    ) -> usize {
        let units = pre_pass_units(input);
        let chars: Vec<char> = units.iter().map(|u| u.ch).collect();
        let (open_dq, close_dq) = (self.open_dq, self.close_dq);
        let mut subs = 0usize;

        for (i, unit) in units.iter().enumerate() {
            let ch = chars[i];
            let prev = st.last;
            let prev_is_url = st.last_was_url;
            let next = chars.get(i + 1).copied().or(next_after);
            let rest = &chars[i + 1..];

            let outcome = match ch {
                // Fix stray curly quote trapped inside an English contraction (e.g. `Person“s` ->
                // `Person’s`), ONLY when not closing an open double quote (so `"A"s` -> `“A”s`)
                // and ONLY when the trailing word is a real contraction suffix (`s`, `t`, `d`, `m`,
                // `re`, `ve`, `ll`), so malformed titles like `Mysterious”Philosopher”` stay
                // idempotent instead of degrading.
                '“' | '”'
                    if !prev_is_url
                        && !st.double_open
                        && prev.is_some_and(|c| c.is_ascii_alphabetic())
                        && is_contraction_suffix(rest)
                        && !(ch == open_dq
                            && has_paired_closing_double_quote(
                                rest, next_after, open_dq, close_dq,
                            )) =>
                {
                    st.single_open = false;
                    Outcome::Sub(SmartRule::SingleQuotes, '’')
                }
                '“' => {
                    st.double_open = close_dq != '“';
                    Outcome::Keep
                }
                '”' | '»' => {
                    st.double_open = false;
                    Outcome::Keep
                }
                '«' | '„' => {
                    st.double_open = true;
                    Outcome::Keep
                }
                '‘' => {
                    st.single_open = true;
                    Outcome::Keep
                }
                '’' => {
                    st.single_open = false;
                    Outcome::Keep
                }
                '"' => {
                    if !prev_is_url
                        && prev.is_some_and(is_hebrew_letter)
                        && next.is_some_and(is_hebrew_letter)
                    {
                        // Hebrew acronym gershayim (e.g. צה"ל -> צה״ל).
                        Outcome::Sub(SmartRule::Hebrew, '\u{05F4}')
                    } else if !prev_is_url
                        && !st.double_open
                        && matches!(close_dq, '“' | '”')
                        && prev.is_some_and(|c| c.is_ascii_alphabetic())
                        && is_contraction_suffix(rest)
                        && !has_paired_closing_double_quote(rest, next_after, open_dq, close_dq)
                    {
                        // Matches the stray-curly-quote contraction rule above so `Person"s` is
                        // idempotent and subset-commutative while `"A"s` closes as `“A”s` and
                        // paired quotes like `x"s"` stay balanced as `x“s”`.
                        st.single_open = false;
                        Outcome::Sub(SmartRule::SingleQuotes, '’')
                    } else if !prev_is_url
                        && !st.double_open
                        && is_measurement_base(prev)
                        && !next.is_some_and(char::is_alphanumeric)
                    {
                        Outcome::Sub(SmartRule::Primes, '″')
                    } else {
                        let after_next = if rest.len() > 1 {
                            Some(rest[1])
                        } else if rest.len() == 1 {
                            next_after
                        } else {
                            None
                        };
                        let next_closes = is_quote_close_boundary(next)
                            || (st.double_open
                                && next.is_some_and(|n| matches!(n, '\'' | '‘' | '’'))
                                && is_quote_close_boundary(after_next));
                        let open = !prev_is_url
                            && !next_closes
                            && prev.is_none_or(|p| {
                                p.is_whitespace()
                                    || is_cjk_open_boundary(p)
                                    || matches!(
                                        p,
                                        '(' | '[' | '{' | '—' | '–' | '‘' | ':' | '=' | '/'
                                    )
                                    || (!st.double_open
                                        && p.is_alphanumeric()
                                        && has_paired_closing_double_quote(
                                            rest, next_after, open_dq, close_dq,
                                        ))
                                    || (!p.is_alphanumeric()
                                        && p != close_dq
                                        && !matches!(
                                            p,
                                            '.' | ','
                                                | ';'
                                                | '!'
                                                | '?'
                                                | ')'
                                                | ']'
                                                | '}'
                                                | '’'
                                                | '”'
                                                | '»'
                                        ))
                            });
                        st.double_open = open;
                        Outcome::Sub(
                            SmartRule::DoubleQuotes,
                            if open { open_dq } else { close_dq },
                        )
                    }
                }
                '\'' => {
                    let is_compound_measurement = !prev_is_url
                        && is_measurement_base(prev)
                        && next.is_some_and(|n| n.is_ascii_digit())
                        && rest
                            .iter()
                            .find(|c| !c.is_ascii_digit())
                            .is_some_and(|&c| matches!(c, '"' | '″') || c == close_dq);
                    if !prev_is_url
                        && is_measurement_base(prev)
                        && ((!st.single_open && !next.is_some_and(char::is_alphanumeric))
                            || is_compound_measurement)
                    {
                        Outcome::Sub(SmartRule::Primes, '′')
                    } else if !prev_is_url && !st.single_open && prev.is_some_and(is_hebrew_letter)
                    {
                        // Hebrew abbreviation / letter geresh (e.g. ר' -> ר׳, ג' -> ג׳).
                        Outcome::Sub(SmartRule::Hebrew, '\u{05F3}')
                    } else {
                        let open_pos = !prev_is_url
                            && !(st.single_open && is_quote_close_boundary(next))
                            && prev.is_none_or(|p| {
                                p.is_whitespace()
                                    || is_cjk_open_boundary(p)
                                    || matches!(p, '(' | '[' | '{' | '—' | '–' | '«' | '„')
                                    || (p == '“' && close_dq != '“')
                            });
                        if open_pos && is_leading_elision(rest, next_after) {
                            st.single_open = false;
                            Outcome::Sub(SmartRule::SingleQuotes, '’')
                        } else if open_pos {
                            st.single_open = true;
                            Outcome::Sub(SmartRule::SingleQuotes, '‘')
                        } else {
                            st.single_open = false;
                            Outcome::Sub(SmartRule::SingleQuotes, '’')
                        }
                    }
                }
                ' ' if st.last == Some(' ') => Outcome::Drop(SmartRule::Spaces),
                _ => Outcome::Keep,
            };

            // What the full pass emits, which drives the next decisions.
            match outcome {
                Outcome::Sub(_, c) => {
                    st.last = Some(c);
                    st.last_was_url = false;
                }
                Outcome::Keep => {
                    st.last = Some(ch);
                    st.last_was_url = false;
                }
                Outcome::Drop(_) => {}
            }

            // What this pass emits: the latest enabled stage, else the source characters.
            let src = &input[unit.src.clone()];
            let mut buf = [0u8; 4];
            let emitted: Option<(&str, SmartRule)> = match outcome {
                Outcome::Sub(rule, c) if self.rules.has(rule) => {
                    Some((c.encode_utf8(&mut buf), rule))
                }
                Outcome::Drop(rule) if self.rules.has(rule) => Some(("", rule)),
                _ => match unit.pre {
                    Some(rule) if self.rules.has(rule) => Some((ch.encode_utf8(&mut buf), rule)),
                    _ => None,
                },
            };
            let src_u16 = src.encode_utf16().count();
            let plain_start = self.plain_utf16_pos;
            let plain_end = plain_start + src_u16;
            let leaf_start = self.leaf_utf16_pos;
            let leaf_end = leaf_start + src_u16;
            self.plain_utf16_pos = plain_end;
            self.leaf_utf16_pos = leaf_end;

            match emitted {
                Some((text, rule)) if text != src => {
                    let ord = self.item_ordinal;
                    self.item_ordinal += 1;
                    if self
                        .filter
                        .allows(self.current_node_id, self.current_block_index, ord)
                    {
                        if let Some(buf) = out.as_deref_mut() {
                            buf.push_str(text);
                        }
                        self.record(
                            src,
                            text,
                            rule,
                            ord,
                            plain_start,
                            plain_end,
                            leaf_start,
                            leaf_end,
                        );
                        subs += 1;
                    } else {
                        if let Some(buf) = out.as_deref_mut() {
                            buf.push_str(src);
                        }
                        self.show(src);
                    }
                }
                _ => {
                    if let Some(buf) = out.as_deref_mut() {
                        buf.push_str(src);
                    }
                    self.show(src);
                }
            }
        }
        subs
    }
}

#[derive(Default)]
struct LeafState {
    double_open: bool,
    single_open: bool,
    /// Last character the full pass emitted in this leaf.
    last: Option<char>,
    /// True immediately after a copied URL span so a quote touching the URL's
    /// end closes even if the URL ends with `/`, a digit, or a letter.
    last_was_url: bool,
}

enum Outcome {
    Keep,
    Sub(SmartRule, char),
    Drop(SmartRule),
}

/// A character of the text as the character pass sees it, with the source bytes it came from
/// and the rule of the pre-pass that produced it (`...`, `--`, `---`, `''`).
struct Unit {
    src: std::ops::Range<usize>,
    ch: char,
    pre: Option<SmartRule>,
}

fn pre_pass_units(input: &str) -> Vec<Unit> {
    let cs: Vec<(usize, char)> = input.char_indices().collect();
    let end_of = |k: usize| cs.get(k).map_or(input.len(), |&(b, _)| b);
    let mut units = Vec::with_capacity(cs.len());
    let mut k = 0usize;
    while k < cs.len() {
        let (b, c) = cs[k];
        let at = |o: usize| cs.get(k + o).map(|&(_, c)| c);
        let (len, ch, pre) = match c {
            '.' => {
                let run = cs[k..].iter().take_while(|&&(_, c)| c == '.').count();
                if run == 3 {
                    (3, '…', Some(SmartRule::Ellipsis))
                } else {
                    // Keep 4+ dot leaders (e.g. Arabic poetry dividers) as plain dots.
                    for j in 0..run {
                        units.push(Unit {
                            src: cs[k + j].0..end_of(k + j + 1),
                            ch: '.',
                            pre: None,
                        });
                    }
                    k += run;
                    continue;
                }
            }
            '-' if at(1) == Some('-') && at(2) == Some('-') => (3, '—', Some(SmartRule::Dashes)),
            '-' if at(1) == Some('-') => (2, '—', Some(SmartRule::Dashes)),
            '\'' if at(1) == Some('\'') => (2, '"', Some(SmartRule::DoubleQuotes)),
            _ => (1, c, None),
        };
        units.push(Unit {
            src: b..end_of(k + len),
            ch,
            pre,
        });
        k += len;
    }
    units
}

/// Smartens every text leaf of `block`, visiting them in `Block::plain_text` order so a traced
/// sample reads like the Text view. Returns the substitution count.
fn smarten_block(
    node_id: NodeId,
    path: &[usize],
    block: &mut Block,
    image_overrides: &mut BTreeMap<AssetId, ImageSpec>,
    captions: &mut CaptionScope,
    pass: &mut SmartPass,
) -> usize {
    let before = pass.markup_delta;
    match block {
        Block::Paragraph {
            content: inlines, ..
        }
        | Block::Heading {
            content: inlines, ..
        } => {
            let n = smarten_inlines(inlines, pass);
            pass.check_block_size(std::iter::once(&*inlines), before);
            n
        }
        // Code keeps its straight quotes and literal dashes: advance the sample cursor only.
        Block::Preformatted { content, .. } => {
            let mut text = String::new();
            for inline in content.iter() {
                inline.plain_text(&mut text);
            }
            pass.literal(&text);
            0
        }
        Block::SceneBreak => {
            pass.literal("* * *");
            0
        }
        Block::BlockQuote(blocks) => {
            let mut n = 0;
            let mut emitted_any = false;
            for idx in 0..blocks.len() {
                if masked_paired_image_at(node_id, path, blocks, idx, image_overrides).is_some() {
                    // The suppressed paragraph is still present in the chapter read.
                    pass.plain_utf16_pos += 1 + blocks[idx].plain_text().encode_utf16().count();
                    continue;
                }
                if emitted_any {
                    pass.literal("\n");
                }
                let mut child_path = Vec::with_capacity(path.len() + 1);
                child_path.extend_from_slice(path);
                child_path.push(idx);
                pass.leaf_path.push(idx);
                n += smarten_block(
                    node_id,
                    &child_path,
                    &mut blocks[idx],
                    image_overrides,
                    captions,
                    pass,
                );
                pass.leaf_path.pop();
                emitted_any = true;
            }
            n
        }
        Block::List {
            ordered,
            items,
            start,
            list_style,
        } => {
            let mut n = 0;
            for (idx, item) in items.iter_mut().enumerate() {
                if idx > 0 {
                    pass.literal("\n");
                }
                pass.literal(&Block::list_item_prefix(*ordered, *start, *list_style, idx));
                pass.leaf_path.push(idx);
                n += smarten_inlines(item, pass);
                pass.leaf_path.pop();
            }
            pass.check_block_size(items.iter(), before);
            n
        }
        Block::Table { headers, rows } => {
            let row_n = |row: usize, cells: &mut [Vec<Inline>], pass: &mut SmartPass| {
                pass.leaf_path.push(row);
                let mut n = 0;
                for (ci, cell) in cells.iter_mut().enumerate() {
                    if ci > 0 {
                        pass.literal(" | ");
                    }
                    pass.leaf_path.push(ci);
                    n += smarten_inlines(cell, pass);
                    pass.leaf_path.pop();
                }
                pass.leaf_path.pop();
                n
            };
            let mut n = 0;
            if !headers.is_empty() {
                n += row_n(0, headers, pass);
                if !rows.is_empty() {
                    pass.literal("\n");
                }
            }
            for (ri, row) in rows.iter_mut().enumerate() {
                if ri > 0 {
                    pass.literal("\n");
                }
                n += row_n(ri + 1, row, pass);
            }
            pass.check_block_size(headers.iter().chain(rows.iter().flatten()), before);
            n
        }
        Block::Image {
            asset_id,
            alt,
            caption,
        } => {
            let occ_key = ImageSpec::occurrence_key_path(node_id, path);
            let state = image_caption_state(image_overrides, asset_id, &occ_key);
            if let ImageCaptionState::Override(text) = state
                && captions.by_placement(asset_id)
            {
                pass.caption_header(asset_id, path, text);
                let before = pass.growth.bytes;
                let mut edited = String::new();
                let count = pass.smarten(text, &mut edited);
                // Charge the final caption fields once, after comparing all placements.
                pass.growth.bytes = before;
                captions.record(asset_id, occ_key, text, edited);
                return count;
            }
            let shared = matches!(state, ImageCaptionState::Override(_));
            match resolve_editable_image_caption(
                asset_id,
                &occ_key,
                caption,
                image_overrides,
                &mut captions.seen,
            ) {
                EditableImageCaption::Override(target) | EditableImageCaption::Source(target) => {
                    pass.caption_header(asset_id, path, target);
                    if !pass.write && shared && captions.split(asset_id) {
                        let before = pass.growth.bytes;
                        let mut preview = String::new();
                        let changed = pass.smarten(target, &mut preview);
                        if changed > 0 {
                            // The shared value stays put. Charge only the new copies.
                            match captions.copy_bytes(
                                asset_id,
                                &image_overrides[asset_id],
                                &preview,
                            ) {
                                Ok(bytes) => pass.growth.bytes = before + bytes,
                                Err(error) => pass.validation_error = Some(error.into()),
                            }
                        }
                        changed
                    } else {
                        pass.leaf(target)
                    }
                }
                EditableImageCaption::Skip => {
                    pass.literal(&super::image_review_text(
                        image_overrides,
                        asset_id,
                        &occ_key,
                        caption.as_deref(),
                        alt,
                    ));
                    0
                }
            }
        }
    }
}

fn first_visible_inline_char(inlines: &[Inline]) -> Option<char> {
    for inline in inlines {
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                if let Some(ch) = s.chars().next() {
                    return Some(ch);
                }
            }
            Inline::Emphasis(children) | Inline::Strong(children) => {
                if let Some(ch) = first_visible_inline_char(children) {
                    return Some(ch);
                }
            }
            Inline::Ruby { base, .. } => {
                if let Some(ch) = base.chars().next() {
                    return Some(ch);
                }
            }
            // Footnotes and line breaks act as closing/whitespace boundaries for preceding quotes.
            Inline::Footnote(_) | Inline::LineBreak => return Some(' '),
        }
    }
    None
}

fn smarten_inlines(inlines: &mut [Inline], pass: &mut SmartPass) -> usize {
    let mut st = LeafState::default();
    smarten_inlines_with_context(inlines, pass, &mut st, None)
}

fn smarten_inlines_with_context(
    inlines: &mut [Inline],
    pass: &mut SmartPass,
    st: &mut LeafState,
    trailing_next: Option<char>,
) -> usize {
    let mut total = 0usize;
    for i in 0..inlines.len() {
        let next_after = first_visible_inline_char(&inlines[i + 1..]).or(trailing_next);
        pass.leaf_path.push(i);
        total += match &mut inlines[i] {
            Inline::Text(s) => pass.leaf_with_context(s, st, next_after),
            Inline::Superscript(s) | Inline::Subscript(s) => {
                // A single-quoted superscript/subscript (e.g. `E=mc<sup>'2'</sup>`) starts a
                // visually distinct span; keep `st.last` for unquoted suffixes/primes
                // (`foo<sup>'s</sup>`, `5<sup>'</sup>`).
                if !st.single_open && has_paired_closing_single_quote_in_span(s) {
                    st.last = None;
                    st.last_was_url = false;
                }
                pass.leaf_with_context(s, st, next_after)
            }
            Inline::Emphasis(children) | Inline::Strong(children) => {
                smarten_inlines_with_context(children, pass, st, next_after)
            }
            Inline::Footnote(children) => {
                pass.literal(" [");
                let mut fn_st = LeafState::default();
                let n = smarten_inlines_with_context(children, pass, &mut fn_st, None);
                pass.literal("]");
                // Reset `last` to `None` (not `Some(' ')`) so a following opening quote still
                // opens cleanly while a legitimate single word space after `</fn>` is preserved.
                st.last = None;
                st.last_was_url = false;
                n
            }
            Inline::Ruby { base, .. } => {
                pass.literal(base);
                if let Some(ch) = base.chars().next_back() {
                    st.last = Some(ch);
                    st.last_was_url = false;
                }
                0
            }
            Inline::LineBreak => {
                pass.literal(" ");
                st.last = Some(' ');
                st.last_was_url = false;
                0
            }
        };
        pass.leaf_path.pop();
    }
    total
}

fn quote_pair_for_lang(lang: Option<&str>) -> (char, char) {
    let primary = lang.map(primary_lang_subtag).unwrap_or_default();
    match primary.as_str() {
        "el" | "ar" | "fa" | "fr" | "ru" => ('«', '»'),
        "pl" => ('„', '”'),
        "de" | "cs" | "sk" => ('„', '“'),
        _ => ('“', '”'),
    }
}

fn is_hebrew_letter(ch: char) -> bool {
    matches!(ch as u32, 0x05D0..=0x05EA)
}

fn is_cjk_open_boundary(ch: char) -> bool {
    matches!(
        ch,
        '「' | '『' | '（' | '【' | '〈' | '《' | '〔' | '、' | '。' | '：' | '；' | '・'
    )
}

/// Craft smart-typography normalizer (default English/Latin quote style).
/// - Converts `--`/`---` → `—` and exact `...` → `…` (leaving URLs and 4+ dot leaders untouched)
/// - Converts doubled ASCII apostrophes `''` → `"` before curling
/// - Preserves measurements after digits (`12"` → `12″`, `5'` → `5′`, `5'11"` → `5′11″`)
/// - Converts Hebrew acronym quotes (`צה"ל` → `צה״ל`) and geresh (`ר'` → `ר׳`) cleanly
/// - Recognizes leading elision apostrophes (`'90s`, `'tis`, `'twas`, `'twixt`, `'em`, `'n'`, `'til`, `'cause`)
/// - Fixes stray curly quotes inside contractions (`Person“s` → `Person’s`)
/// - Guaranteed idempotent: `smarten_text(&smarten_text(s)) == smarten_text(s)`
pub fn smarten_text(input: &str) -> String {
    smarten_text_for_lang(input, None)
}

/// Language-aware craft smart-typography normalizer (`«»` for Greek/Arabic/French/Russian,
/// `„”` for Polish, `„“` for German/Czech/Slovak, `“”` default, Hebrew gershayim/geresh).
pub fn smarten_text_for_lang(input: &str, lang: Option<&str>) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    SmartPass::new(lang, RuleMask::ALL).smarten(input, &mut out);
    out
}

fn find_next_url_span(s: &str, from: usize) -> Option<(usize, usize)> {
    let tail = &s[from..];
    let mut best: Option<usize> = None;
    for prefix in ["https://", "http://", "www."] {
        if let Some(rel) = tail.find(prefix) {
            let abs = from + rel;
            // Require start of string or non-alphanumeric boundary before URL prefix.
            let boundary_ok = abs == 0
                || s[..abs]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_alphanumeric());
            if boundary_ok && best.is_none_or(|b| abs < b) {
                best = Some(abs);
            }
        }
    }
    let start = best?;
    let mut end = start;
    for (rel, ch) in s[start..].char_indices() {
        if ch.is_whitespace()
            || matches!(
                ch,
                '<' | '>' | '"' | '“' | '”' | '«' | '»' | '„' | ')' | ']' | '}' | '」' | '』'
            )
        {
            break;
        }
        end = start + rel + ch.len_utf8();
    }
    // Trim trailing sentence punctuation and closing single quotes outside the URL.
    while end > start {
        let last = s[start..end].chars().next_back()?;
        if matches!(
            last,
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '‘' | '’' | '…'
        ) {
            end -= last.len_utf8();
        } else {
            break;
        }
    }
    (end > start).then_some((start, end))
}

fn is_quote_close_boundary(c: Option<char>) -> bool {
    c.is_none_or(|n| {
        n.is_whitespace()
            || matches!(
                n,
                '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '」' | '』' | '、' | '。'
            )
    })
}

fn is_measurement_base(prev: Option<char>) -> bool {
    prev.is_some_and(|c| {
        c.is_ascii_digit() || matches!(c, '½' | '¼' | '¾' | '⅓' | '⅔' | '⅛' | '⅜' | '⅝' | '⅞')
    })
}

/// Returns `true` when `rest` begins a non-empty, whitespace-free token that closes with a
/// matching double quote (`"` or `close_dq`) before any whitespace or another double quote, so
/// paired quotes glued to a preceding letter or inline tag (e.g. `x"s"`, `<i>x</i>"s"`,
/// `x<sup>"s"</sup>`, `E=mc<sup>"2"</sup>`) open as a balanced pair instead of turning into an
/// OCR apostrophe or an unbalanced closing quote.
fn has_paired_closing_double_quote(
    rest: &[char],
    next_after: Option<char>,
    open_dq: char,
    close_dq: char,
) -> bool {
    let mut prev_c: Option<char> = None;
    for (idx, &c) in rest.iter().enumerate() {
        if c.is_whitespace() {
            return false;
        }
        if c == '"' || c == close_dq {
            let Some(p) = prev_c else {
                return false;
            };
            let next_c = rest.get(idx + 1).copied().or(next_after);
            if c == '"' && is_hebrew_letter(p) && next_c.is_some_and(is_hebrew_letter) {
                prev_c = Some(c);
                continue;
            }
            return true;
        }
        if c == open_dq || matches!(c, '«' | '„' | '“' | '”' | '»') {
            return false;
        }
        prev_c = Some(c);
    }
    prev_c.is_some_and(|p| !is_hebrew_letter(p))
        && next_after.is_some_and(|c| c == '"' || c == close_dq)
}

fn is_contraction_suffix(rest: &[char]) -> bool {
    let word: String = rest.iter().take_while(|c| c.is_alphabetic()).collect();
    matches!(
        word.to_ascii_lowercase().as_str(),
        "s" | "t" | "d" | "m" | "re" | "ve" | "ll"
    )
}

fn has_paired_closing_single_quote_in_span(s: &str) -> bool {
    let units = pre_pass_units(s);
    let Some(first) = units.first() else {
        return false;
    };
    if !matches!(first.ch, '\'' | '‘') {
        return false;
    }
    let mut prev_c: Option<char> = None;
    for (idx, u) in units.iter().enumerate().skip(1) {
        if matches!(u.ch, '\'' | '’') {
            let Some(p) = prev_c else {
                return false;
            };
            let next_c = units.get(idx + 1).map(|n| n.ch);
            return !is_hebrew_letter(p) && !next_c.is_some_and(char::is_alphanumeric);
        }
        if u.ch == '‘' {
            return false;
        }
        prev_c = Some(u.ch);
    }
    false
}

fn is_leading_elision(rest: &[char], next_after: Option<char>) -> bool {
    let char_at = |idx: usize| {
        rest.get(idx)
            .copied()
            .or_else(|| (idx == rest.len()).then_some(next_after).flatten())
    };
    // Two-digit year/decade elisions: `'90s`, `'05`, `'68` (never 4-digit years like `'1984'`
    // or quoted two-digit numbers like `'42'`).
    if char_at(0).is_some_and(|c| c.is_ascii_digit())
        && char_at(1).is_some_and(|c| c.is_ascii_digit())
    {
        if matches!(char_at(2), Some('\'' | '’')) && !char_at(3).is_some_and(char::is_alphanumeric)
        {
            return false;
        }
        let after_digits = match char_at(2) {
            Some('s' | 'S') => char_at(3),
            other => other,
        };
        return !after_digits.is_some_and(char::is_alphanumeric);
    }
    // Common English leading-apostrophe elisions: `'tis`, `'twas`, `'twixt`, `'em`, `'til`, `'cause`, `'round`, `'n'`
    let word: String = rest.iter().take_while(|c| c.is_alphabetic()).collect();
    let low = word.to_ascii_lowercase();
    if low == "n" && matches!(rest.get(1), Some('\'' | '’')) {
        return true;
    }
    matches!(
        low.as_str(),
        "tis"
            | "twas"
            | "twere"
            | "twill"
            | "twould"
            | "twixt"
            | "gainst"
            | "mongst"
            | "bove"
            | "fore"
            | "mid"
            | "midst"
            | "scuse"
            | "spec"
            | "em"
            | "til"
            | "cause"
            | "round"
            | "neath"
    )
}

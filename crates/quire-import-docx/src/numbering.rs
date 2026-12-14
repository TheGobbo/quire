use std::collections::{BTreeMap, HashMap};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::importer::budget::{ImportContentBudget, format_bounded_display};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::opc::{attr_value_capped, attr_value_trimmed_capped, local_name};

/// Maximum OOXML outline/list level index (`0..=8`, 9 levels total).
pub(crate) const MAX_ILVL: u8 = 8;
/// Number of OOXML numbering levels (`0..9`).
const NUM_LEVELS: usize = 9;
/// Maximum distinct numbering definitions parsed or tracked per document (`L8`).
const MAX_NUMBERING_DEFS: usize = 4_096;
/// Maximum UTF-8 bytes retained for a numbering definition ID (`w:numId` / `w:abstractNumId`, `L5`/`L8`).
pub(crate) const MAX_NUM_ID_BYTES: usize = 16;
/// Maximum UTF-8 bytes retained for `w:numFmt` (`L5`/`L8`).
const MAX_NUM_FMT_BYTES: usize = 32;
/// Maximum UTF-8 bytes retained for `w:lvlText` (`L5`/`L8`).
const MAX_LVL_TEXT_BYTES: usize = 256;
/// Maximum UTF-8 bytes emitted by a single expanded heading prefix (`L5`/`L8`).
const MAX_EXPANDED_PREFIX_BYTES: usize = 512;

#[derive(Debug, Clone)]
pub(crate) struct NumberingLevel {
    pub(crate) start: u32,
    pub(crate) num_fmt: String,
    pub(crate) lvl_text: String,
    /// Optional OOXML `w:lvlRestart` (`0` = never restart; `k >= 1` = restart after 1-based level
    /// `<= k`). `None` uses the default OOXML restart semantics (restart after any shallower level).
    pub(crate) lvl_restart: Option<u8>,
}

impl Default for NumberingLevel {
    fn default() -> Self {
        Self {
            start: 1,
            num_fmt: String::new(),
            lvl_text: String::new(),
            lvl_restart: None,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct LevelOverride {
    pub(crate) start_override: Option<u32>,
    pub(crate) lvl: Option<NumberingLevel>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct NumInstance {
    pub(crate) abstract_num_id: String,
    pub(crate) overrides: BTreeMap<u8, LevelOverride>,
}

#[derive(Debug, Default)]
pub(crate) struct NumberingTable {
    pub(crate) abstract_nums: HashMap<String, BTreeMap<u8, NumberingLevel>>,
    pub(crate) nums: HashMap<String, NumInstance>,
}

impl NumberingTable {
    /// Resolves `(num_id, ilvl)` without cloning [`NumberingLevel`], returning the borrowed level
    /// definition alongside any `w:startOverride` (`H-1`).
    pub(crate) fn resolve_level(
        &self,
        num_id: &str,
        ilvl: u8,
    ) -> Option<(&NumberingLevel, Option<u32>)> {
        let inst = self.nums.get(num_id)?;
        let base = self
            .abstract_nums
            .get(&inst.abstract_num_id)
            .and_then(|lvls| lvls.get(&ilvl));
        let ov = inst.overrides.get(&ilvl);

        let lvl = ov.and_then(|o| o.lvl.as_ref()).or(base)?;
        let start_override = ov.and_then(|o| o.start_override);
        Some((lvl, start_override))
    }

    pub(crate) fn list_level_spec(
        &self,
        num_id: &str,
        ilvl: u8,
    ) -> (bool, u32, Option<quire_core::model::OrderedListStyle>, u8) {
        let Some((lvl, start_override)) = self.resolve_level(num_id, ilvl) else {
            return (false, 1, None, ilvl);
        };
        let restart_threshold = match lvl.lvl_restart {
            Some(0) => 0,
            Some(k) => k.min(ilvl),
            None => ilvl,
        };
        let Some(style) = quire_core::model::OrderedListStyle::from_docx_num_fmt(&lvl.num_fmt)
        else {
            return (false, 1, None, restart_threshold);
        };
        let initial_start = start_override.unwrap_or(lvl.start);
        (true, initial_start, Some(style), restart_threshold)
    }
}

/// Tracks running heading/outline counters for auto-numbered headings (`w:numPr` on heading styles).
#[derive(Debug, Default)]
pub(crate) struct HeadingNumberingTracker {
    /// Active counters per `num_id`, indexed by `ilvl` (`0..9`) for O(1) level resets (`W4D-11`).
    counters: HashMap<String, [Option<u32>; NUM_LEVELS]>,
    fallback_seq: u32,
}

impl HeadingNumberingTracker {
    /// Advances the counter for `(num_id, ilvl)` and returns the formatted heading prefix
    /// (e.g. `"Chapter 1"` or `"I."`), or falls back to `"Chapter N"` if `numbering.xml` is absent
    /// and the heading paragraph text is blank.
    pub(crate) fn next_prefix(
        &mut self,
        table: &NumberingTable,
        num_id: &str,
        ilvl: u8,
        paragraph_text_empty: bool,
    ) -> Option<String> {
        let ilvl = ilvl.min(MAX_ILVL);
        let idx = usize::from(ilvl);
        if let Some((lvl, start_override)) = table.resolve_level(num_id, ilvl) {
            let slots = if let Some(existing) = self.counters.get_mut(num_id) {
                existing
            } else {
                if self.counters.len() >= MAX_NUMBERING_DEFS {
                    if paragraph_text_empty {
                        self.fallback_seq = self.fallback_seq.saturating_add(1);
                        return Some(format!("Chapter {}", self.fallback_seq));
                    }
                    return None;
                }
                self.counters
                    .entry(num_id.to_string())
                    .or_insert([None; NUM_LEVELS])
            };
            // O(1) reset of deeper levels (> ilvl) under the same num_id.
            for slot in &mut slots[idx + 1..] {
                *slot = None;
            }
            let start = start_override.unwrap_or(lvl.start);
            let next_val = match slots[idx] {
                Some(prev) => prev.saturating_add(1),
                None => start,
            };
            slots[idx] = Some(next_val);

            if lvl.num_fmt == "none" || lvl.num_fmt == "bullet" {
                return None;
            }
            let default_template;
            let template: &str = if lvl.lvl_text.is_empty() {
                default_template = format!("%{}", ilvl + 1);
                &default_template
            } else {
                lvl.lvl_text.as_str()
            };
            let slots_copy = *slots;
            let formatted = expand_lvl_text(template, num_id, table, &slots_copy);
            let trimmed = formatted.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if paragraph_text_empty {
            self.fallback_seq = self.fallback_seq.saturating_add(1);
            return Some(format!("Chapter {}", self.fallback_seq));
        }
        None
    }
}

fn expand_lvl_text(
    template: &str,
    num_id: &str,
    table: &NumberingTable,
    slots: &[Option<u32>; NUM_LEVELS],
) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len().min(MAX_EXPANDED_PREFIX_BYTES) + 8);
    let mut i = 0usize;
    while i < bytes.len() && out.len() < MAX_EXPANDED_PREFIX_BYTES {
        if bytes[i] == b'%' && i + 1 < bytes.len() && (b'1'..=b'9').contains(&bytes[i + 1]) {
            let target_ilvl = bytes[i + 1] - b'1';
            let resolved = table.resolve_level(num_id, target_ilvl);
            let val = slots[usize::from(target_ilvl)]
                .unwrap_or_else(|| resolved.map_or(1, |(l, ov)| ov.unwrap_or(l.start)));
            let fmt = resolved.map_or("decimal", |(l, _)| l.num_fmt.as_str());
            let piece = format_counter(val, fmt);
            let rem = MAX_EXPANDED_PREFIX_BYTES.saturating_sub(out.len());
            out.push_str(crate::opc::truncate_str_bytes(&piece, rem));
            i += 2;
        } else {
            let ch = template[i..].chars().next().unwrap_or(' ');
            if out.len() + ch.len_utf8() > MAX_EXPANDED_PREFIX_BYTES {
                break;
            }
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn format_counter(val: u32, num_fmt: &str) -> String {
    match num_fmt {
        "upperRoman" => to_roman(val, true),
        "lowerRoman" => to_roman(val, false),
        "upperLetter" => to_alpha(val, true),
        "lowerLetter" => to_alpha(val, false),
        "decimalZero" => format!("{val:02}"),
        _ => val.to_string(),
    }
}

fn to_roman(mut n: u32, upper: bool) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const TABLE: &[(u32, &str)] = &[
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for &(v, sym) in TABLE {
        while n >= v {
            out.push_str(sym);
            n -= v;
        }
    }
    if upper { out } else { out.to_ascii_lowercase() }
}

fn to_alpha(n: u32, upper: bool) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let idx = ((n - 1) % 26) as u8;
    let base = if upper { b'A' } else { b'a' };
    let repeat = ((n - 1) / 26 + 1).min(4) as usize;
    std::iter::repeat_n((base + idx) as char, repeat).collect()
}

/// Parses `word/numbering.xml` into a [`NumberingTable`].
pub(crate) fn parse_numbering_xml(
    xml: &str,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<NumberingTable, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut table = NumberingTable::default();
    let mut depth = 0usize;

    let mut cur_abstract_id: Option<String> = None;
    let mut cur_abstract_lvls: BTreeMap<u8, NumberingLevel> = BTreeMap::new();

    let mut cur_num_id: Option<String> = None;
    let mut cur_num: Option<NumInstance> = None;
    let mut cur_override_ilvl: Option<u8> = None;
    let mut cur_override: Option<LevelOverride> = None;

    let mut cur_lvl_ilvl: Option<u8> = None;
    let mut cur_lvl: Option<NumberingLevel> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                let loc = local_name(e.name().into_inner());
                match loc {
                    b"abstractNum" => {
                        cur_abstract_id =
                            attr_value_trimmed_capped(&e, b"abstractNumId", MAX_NUM_ID_BYTES)?
                                .filter(|s| !s.is_empty());
                        cur_abstract_lvls.clear();
                    }
                    b"num" => {
                        cur_num_id = attr_value_trimmed_capped(&e, b"numId", MAX_NUM_ID_BYTES)?
                            .filter(|s| !s.is_empty());
                        cur_num = Some(NumInstance::default());
                    }
                    b"lvlOverride" if cur_num.is_some() => {
                        cur_override_ilvl = attr_value_trimmed_capped(&e, b"ilvl", 16)?
                            .and_then(|s| s.parse::<u8>().ok())
                            .filter(|&l| l <= MAX_ILVL);
                        cur_override = Some(LevelOverride::default());
                    }
                    b"lvl" if cur_abstract_id.is_some() || cur_override.is_some() => {
                        cur_lvl_ilvl = attr_value_trimmed_capped(&e, b"ilvl", 16)?
                            .and_then(|s| s.parse::<u8>().ok())
                            .filter(|&l| l <= MAX_ILVL);
                        cur_lvl = Some(NumberingLevel::default());
                    }
                    _ => {
                        apply_numbering_leaf(
                            &e,
                            cur_lvl.as_mut(),
                            cur_override.as_mut(),
                            cur_num.as_mut(),
                        )?;
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                apply_numbering_leaf(
                    &e,
                    cur_lvl.as_mut(),
                    cur_override.as_mut(),
                    cur_num.as_mut(),
                )?;
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                match local_name(e.name().into_inner()) {
                    b"lvl" => {
                        if let (Some(ilvl), Some(lvl)) = (cur_lvl_ilvl.take(), cur_lvl.take()) {
                            if let Some(ref mut ov) = cur_override {
                                ov.lvl = Some(lvl);
                            } else if cur_abstract_id.is_some() {
                                cur_abstract_lvls.insert(ilvl, lvl);
                            }
                        }
                    }
                    b"lvlOverride" => {
                        if let (Some(ilvl), Some(ov)) =
                            (cur_override_ilvl.take(), cur_override.take())
                            && let Some(ref mut num) = cur_num
                        {
                            num.overrides.insert(ilvl, ov);
                        }
                    }
                    b"abstractNum" => {
                        if let Some(id) = cur_abstract_id.take()
                            && (table.abstract_nums.contains_key(&id)
                                || table.abstract_nums.len() < MAX_NUMBERING_DEFS)
                        {
                            table
                                .abstract_nums
                                .insert(id, std::mem::take(&mut cur_abstract_lvls));
                        } else {
                            cur_abstract_lvls.clear();
                        }
                    }
                    b"num" => {
                        if let (Some(id), Some(num)) = (cur_num_id.take(), cur_num.take())
                            && (table.nums.contains_key(&id)
                                || table.nums.len() < MAX_NUMBERING_DEFS)
                        {
                            table.nums.insert(id, num);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(part_path, &err)));
            }
            _ => {}
        }
    }
    Ok(table)
}

fn apply_numbering_leaf(
    e: &BytesStart<'_>,
    cur_lvl: Option<&mut NumberingLevel>,
    cur_override: Option<&mut LevelOverride>,
    cur_num: Option<&mut NumInstance>,
) -> Result<(), ImportError> {
    let loc = local_name(e.name().into_inner());
    if let Some(lvl) = cur_lvl {
        match loc {
            b"start" => {
                if let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
                    && let Ok(n) = v.parse::<u32>()
                {
                    lvl.start = n;
                }
            }
            b"numFmt" => {
                if let Some(v) = attr_value_trimmed_capped(e, b"val", MAX_NUM_FMT_BYTES)? {
                    lvl.num_fmt = v;
                }
            }
            b"lvlText" => {
                if let Some(v) = attr_value_capped(e, b"val", MAX_LVL_TEXT_BYTES)? {
                    lvl.lvl_text = v;
                }
            }
            b"lvlRestart" => {
                if let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
                    && let Ok(n) = v.parse::<u8>()
                {
                    lvl.lvl_restart = Some(n);
                }
            }
            _ => {}
        }
    } else if let Some(ov) = cur_override {
        if loc == b"startOverride"
            && let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
            && let Ok(n) = v.parse::<u32>()
        {
            ov.start_override = Some(n);
        }
    } else if let Some(num) = cur_num
        && loc == b"abstractNumId"
        && let Some(v) = attr_value_trimmed_capped(e, b"val", MAX_NUM_ID_BYTES)?
    {
        num.abstract_num_id = v;
    }
    Ok(())
}

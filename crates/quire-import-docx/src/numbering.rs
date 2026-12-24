use std::collections::{BTreeMap, HashMap};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use quire_core::importer::budget::{ImportContentBudget, format_bounded_display};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::model::OrderedListStyle;
use quire_core::policy::MAX_NESTING_DEPTH;

use crate::opc::{
    attr_id, attr_id_trimmed, attr_value_capped, attr_value_trimmed_capped, local_name,
    skip_subtree,
};
use crate::styles::{MAX_STYLE_ID_BYTES, StyleSheet};

/// Maximum OOXML outline/list level index (`0..=8`, 9 levels total).
pub(crate) const MAX_ILVL: u8 = 8;
/// Number of OOXML numbering levels (`0..9`).
const NUM_LEVELS: usize = 9;
/// Maximum distinct numbering definitions parsed per document (`L8`).
const MAX_NUMBERING_DEFS: usize = 4_096;
/// Longest numbering definition ID kept, in UTF-8 bytes (`w:numId` / `w:abstractNumId`, `L5`/`L8`).
pub(crate) const MAX_NUM_ID_BYTES: usize = 16;
/// Maximum UTF-8 bytes retained for `w:numFmt` (`L5`/`L8`).
const MAX_NUM_FMT_BYTES: usize = 32;
/// Maximum UTF-8 bytes retained for `w:lvlText` (`L5`/`L8`).
const MAX_LVL_TEXT_BYTES: usize = 256;
/// Maximum UTF-8 bytes emitted by a single expanded heading prefix (`L5`/`L8`).
const MAX_EXPANDED_PREFIX_BYTES: usize = 512;
/// Maximum list styles (`w:numStyleLink`) followed to reach a level (`L5`). Word writes one between a
/// list and its levels, so only a cyclic or malformed file reaches the cap.
const MAX_STYLE_LINK_DEPTH: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct NumberingLevel {
    pub(crate) start: u32,
    pub(crate) num_fmt: String,
    pub(crate) lvl_text: String,
    /// Optional OOXML `w:lvlRestart` (`0` = never restart; `k >= 1` = restart after 1-based level
    /// `<= k`). `None` uses the default OOXML restart semantics (restart after any shallower level).
    pub(crate) lvl_restart: Option<u8>,
    /// The paragraph style whose paragraphs are on this level (`w:pStyle`).
    pub(crate) p_style: Option<String>,
}

impl Default for NumberingLevel {
    fn default() -> Self {
        Self {
            start: 1,
            num_fmt: String::new(),
            lvl_text: String::new(),
            lvl_restart: None,
            p_style: None,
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
    /// The definition that has the levels, once [`parse_numbering_xml`] followed its style links.
    pub(crate) abstract_num_id: String,
    pub(crate) overrides: BTreeMap<u8, LevelOverride>,
}

/// A `w:abstractNum`: levels of its own, or a link to the named list style that has them.
#[derive(Debug, Default)]
pub(crate) struct AbstractNum {
    pub(crate) levels: BTreeMap<u8, NumberingLevel>,
    /// The list style that has the levels in place of this definition (`w:numStyleLink`).
    pub(crate) num_style_link: Option<String>,
    /// The list style whose levels these are (`w:styleLink`).
    pub(crate) style_link: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct NumberingTable {
    pub(crate) abstract_nums: HashMap<String, AbstractNum>,
    pub(crate) nums: HashMap<String, NumInstance>,
    /// The `w:num` that each linked list style applies in `styles.xml`.
    pub(crate) style_nums: HashMap<String, String>,
    /// The first `w:abstractNum` with the levels of each list style, by its `w:styleLink`.
    pub(crate) style_bases: HashMap<String, String>,
}

impl NumberingTable {
    /// Resolves `(num_id, ilvl)` without cloning [`NumberingLevel`], returning the borrowed level
    /// definition alongside any `w:startOverride`.
    pub(crate) fn resolve_level(
        &self,
        num_id: &str,
        ilvl: u8,
    ) -> Option<(&NumberingLevel, Option<u32>)> {
        let inst = self.nums.get(num_id)?;
        let base = self
            .abstract_nums
            .get(&inst.abstract_num_id)
            .and_then(|def| def.levels.get(&ilvl));
        let ov = inst.overrides.get(&ilvl);

        let lvl = ov.and_then(|o| o.lvl.as_ref()).or(base)?;
        let start_override = ov.and_then(|o| o.start_override);
        Some((lvl, start_override))
    }

    /// The level that a paragraph style gives its paragraphs in the list `num_id`, from the style
    /// or the nearest one it is based on. A level that names the style (`w:pStyle`) goes before the
    /// `w:ilvl` of the style, which ECMA-376 §17.9.23 then ignores.
    pub(crate) fn style_level(
        &self,
        num_id: &str,
        style_id: Option<&str>,
        styles: &StyleSheet,
    ) -> Option<u8> {
        let style_id = style_id.or(styles.default_para_style_id.as_deref())?;
        let chain = styles.collect_chain(style_id);
        if chain.is_empty() {
            // A file can use a style that it does not define.
            return self.level_naming(num_id, style_id);
        }
        chain.iter().rev().find_map(|style| {
            self.level_naming(num_id, &style.style_id)
                .or(style.p_pr.ilvl)
        })
    }

    /// The level of `num_id` whose `w:pStyle` is `style_id`. An override that names no style leaves
    /// the one that the definition names.
    fn level_naming(&self, num_id: &str, style_id: &str) -> Option<u8> {
        let inst = self.nums.get(num_id)?;
        let def = self.abstract_nums.get(&inst.abstract_num_id);
        (0..=MAX_ILVL).find(|ilvl| {
            let own = inst.overrides.get(ilvl).and_then(|o| o.lvl.as_ref());
            let base = def.and_then(|def| def.levels.get(ilvl));
            let named = own
                .and_then(|lvl| lvl.p_style.as_ref())
                .or_else(|| base?.p_style.as_ref());
            named.is_some_and(|named| named == style_id)
        })
    }

    /// Whether a paragraph on `ilvl` makes the deeper level `deeper` count from its start again
    /// (`w:lvlRestart`).
    fn restarts(&self, num_id: &str, ilvl: u8, deeper: u8) -> bool {
        self.resolve_level(num_id, deeper)
            .and_then(|(lvl, _)| lvl.lvl_restart)
            .is_none_or(|last| ilvl < last)
    }

    /// The ID of the definition with the levels of `requested`. One that links to a list style
    /// leaves them to the definition of the `w:num` that the style applies.
    fn definition_with_levels<'a>(&'a self, requested: &'a str) -> Option<&'a str> {
        let mut id = requested;
        let mut visited: Vec<&str> = Vec::new();
        while let Some(next) = self.linked_definition(id) {
            visited.push(id);
            if visited.contains(&next) || visited.len() > MAX_STYLE_LINK_DEPTH {
                // The links go in a circle or on past the cap. The definitions on the way are other
                // lists, so only `requested` itself is left to ask.
                id = requested;
                break;
            }
            id = next;
        }
        self.own_levels(id).or_else(|| self.own_levels(requested))
    }

    /// The definition that the list style of `id` leads to.
    fn linked_definition(&self, id: &str) -> Option<&str> {
        let style = self.abstract_nums.get(id)?.num_style_link.as_ref()?;
        let num = self.nums.get(self.style_nums.get(style)?)?;
        let (next, _) = self.abstract_nums.get_key_value(&num.abstract_num_id)?;
        Some(next)
    }

    /// The definition with levels that `id` has without its link: the one that names the same list
    /// style as its own, or `id` itself.
    fn own_levels<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        let style = self.abstract_nums.get(id)?.num_style_link.as_ref();
        let base = style.and_then(|style| self.style_bases.get(style));
        [base.map(String::as_str), Some(id)]
            .into_iter()
            .flatten()
            .find(|id| {
                let def = self.abstract_nums.get(*id);
                def.is_some_and(|def| !def.levels.is_empty())
            })
    }

    /// Points each list at the definition with its levels, so that a paragraph finds its level
    /// without the style links.
    fn follow_style_links(&mut self) {
        let found: Vec<(String, String)> = self
            .nums
            .iter()
            .map(|(num_id, num)| {
                let def = self.definition_with_levels(&num.abstract_num_id);
                (num_id.clone(), def.unwrap_or_default().to_string())
            })
            .collect();
        for (num_id, abstract_num_id) in found {
            if let Some(num) = self.nums.get_mut(&num_id) {
                num.abstract_num_id = abstract_num_id;
            }
        }
    }
}

/// The number that each level of each list has reached. Headings and list paragraphs of one list
/// count together, in document order, as they do in Word.
#[derive(Debug, Default)]
pub(crate) struct NumberingTracker {
    /// Per `w:num` of the table, by `ilvl`.
    counters: HashMap<String, [Option<u32>; NUM_LEVELS]>,
}

impl NumberingTracker {
    /// Gives the next paragraph on `(num_id, ilvl)` its number, and restarts the deeper levels.
    /// `None` when the list has no such level.
    pub(crate) fn advance<'t>(
        &mut self,
        table: &'t NumberingTable,
        num_id: &str,
        ilvl: u8,
    ) -> Option<(u32, &'t NumberingLevel)> {
        let slots = if let Some(slots) = self.counters.get_mut(num_id) {
            slots
        } else {
            let (num_id, _) = table.nums.get_key_value(num_id)?;
            self.counters.entry(num_id.clone()).or_default()
        };
        for deeper in ilvl + 1..=MAX_ILVL {
            let slot = &mut slots[usize::from(deeper)];
            if slot.is_some() && table.restarts(num_id, ilvl, deeper) {
                *slot = None;
            }
        }
        let (lvl, start_override) = table.resolve_level(num_id, ilvl)?;
        let slot = &mut slots[usize::from(ilvl)];
        let number = slot.map_or(start_override.unwrap_or(lvl.start), |n| n.saturating_add(1));
        *slot = Some(number);
        Some((number, lvl))
    }

    /// Numbers a heading and returns the text that its level puts before it, such as "Chapter 1"
    /// or "1.2".
    pub(crate) fn heading_prefix(
        &mut self,
        table: &NumberingTable,
        num_id: &str,
        ilvl: u8,
    ) -> Option<String> {
        let (_, lvl) = self.advance(table, num_id, ilvl)?;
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
        let formatted = expand_lvl_text(template, num_id, table, self.counters.get(num_id)?);
        let trimmed = formatted.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    /// Numbers a list paragraph and returns its number and how it is written, or `None` for a
    /// bullet.
    pub(crate) fn list_number(
        &mut self,
        table: &NumberingTable,
        num_id: &str,
        ilvl: u8,
    ) -> Option<(u32, OrderedListStyle)> {
        let (number, lvl) = self.advance(table, num_id, ilvl)?;
        OrderedListStyle::from_docx_num_fmt(&lvl.num_fmt).map(|style| (number, style))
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

/// Parses `word/numbering.xml` into a [`NumberingTable`], with the list styles of `styles` that its
/// definitions link to.
pub(crate) fn parse_numbering_xml(
    xml: &str,
    part_path: &str,
    styles: &StyleSheet,
    content_budget: &mut ImportContentBudget,
) -> Result<NumberingTable, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut table = NumberingTable::default();
    let mut depth = 0usize;

    let mut cur_abstract_id: Option<String> = None;
    let mut cur_abstract = AbstractNum::default();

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
                        cur_abstract_id = attr_id_trimmed(&e, b"abstractNumId", MAX_NUM_ID_BYTES)?;
                        cur_abstract = AbstractNum::default();
                    }
                    b"num" => {
                        cur_num_id = attr_id_trimmed(&e, b"numId", MAX_NUM_ID_BYTES)?;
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
                    // The paragraph properties of a level can hold a `w:pStyle` that is not its own.
                    b"pPr" if cur_lvl.is_some() => {
                        skip_subtree(&mut reader, &mut depth, part_path, content_budget)?;
                    }
                    _ => {
                        apply_numbering_leaf(
                            &e,
                            cur_lvl.as_mut(),
                            cur_override.as_mut(),
                            cur_num.as_mut(),
                            cur_abstract_id.is_some().then_some(&mut cur_abstract),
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
                    cur_abstract_id.is_some().then_some(&mut cur_abstract),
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
                                cur_abstract.levels.insert(ilvl, lvl);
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
                        let def = std::mem::take(&mut cur_abstract);
                        if let Some(id) = cur_abstract_id.take()
                            && (table.abstract_nums.contains_key(&id)
                                || table.abstract_nums.len() < MAX_NUMBERING_DEFS)
                        {
                            if let Some(style) = &def.style_link
                                && table.style_bases.len() < MAX_NUMBERING_DEFS
                            {
                                table
                                    .style_bases
                                    .entry(style.clone())
                                    .or_insert_with(|| id.clone());
                            }
                            table.abstract_nums.insert(id, def);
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
    for def in table.abstract_nums.values() {
        if let Some(style) = &def.num_style_link
            && let Some(num_id) = styles.list_style_num_id(style)
        {
            table.style_nums.insert(style.clone(), num_id.to_string());
        }
    }
    table.follow_style_links();
    Ok(table)
}

fn apply_numbering_leaf(
    e: &BytesStart<'_>,
    cur_lvl: Option<&mut NumberingLevel>,
    cur_override: Option<&mut LevelOverride>,
    cur_num: Option<&mut NumInstance>,
    cur_abstract: Option<&mut AbstractNum>,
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
            b"pStyle" => lvl.p_style = attr_id(e, b"val", MAX_STYLE_ID_BYTES)?,
            _ => {}
        }
    } else if let Some(ov) = cur_override {
        if loc == b"startOverride"
            && let Some(v) = attr_value_trimmed_capped(e, b"val", 16)?
            && let Ok(n) = v.parse::<u32>()
        {
            ov.start_override = Some(n);
        }
    } else if let Some(num) = cur_num {
        if loc == b"abstractNumId"
            && let Some(v) = attr_id_trimmed(e, b"val", MAX_NUM_ID_BYTES)?
        {
            num.abstract_num_id = v;
        }
    } else if let Some(def) = cur_abstract {
        let link = match loc {
            b"numStyleLink" => &mut def.num_style_link,
            b"styleLink" => &mut def.style_link,
            _ => return Ok(()),
        };
        *link = attr_id(e, b"val", MAX_STYLE_ID_BYTES)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::styles::parse_styles_xml;

    const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";

    fn parse_both(styles: &str, numbering: &str) -> (StyleSheet, NumberingTable) {
        let mut budget = ImportContentBudget::new();
        let styles = format!("<w:styles {W}>{styles}</w:styles>");
        let styles = parse_styles_xml(&styles, "word/styles.xml", &mut budget).expect("styles");
        let numbering = format!("<w:numbering {W}>{numbering}</w:numbering>");
        let table = parse_numbering_xml(&numbering, "word/numbering.xml", &styles, &mut budget)
            .expect("numbering");
        (styles, table)
    }

    fn parse(styles: &str, numbering: &str) -> NumberingTable {
        parse_both(styles, numbering).1
    }

    /// A first level that counts from `start`.
    fn level(start: usize) -> String {
        format!(
            "<w:lvl w:ilvl=\"0\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"decimal\"/>\
             <w:lvlText w:val=\"Part %1\"/></w:lvl>"
        )
    }

    fn list_style(id: usize, num_id: usize) -> String {
        format!(
            "<w:style w:type=\"numbering\" w:styleId=\"S{id}\"><w:pPr><w:numPr>\
             <w:numId w:val=\"{num_id}\"/></w:numPr></w:pPr></w:style>"
        )
    }

    /// `w:num` `id`, whose definition has the same number and holds `definition`.
    fn list(id: usize, definition: &str, overrides: &str) -> String {
        format!(
            "<w:abstractNum w:abstractNumId=\"{id}\">{definition}</w:abstractNum>\
             <w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"{id}\"/>{overrides}</w:num>"
        )
    }

    fn linked(style: usize) -> String {
        format!("<w:numStyleLink w:val=\"S{style}\"/>")
    }

    /// List `id`, whose definition has the levels that style `style` names as its own.
    fn base(id: usize, style: usize, start: usize) -> String {
        let definition = format!("<w:styleLink w:val=\"S{style}\"/>{}", level(start));
        list(id, &definition, "")
    }

    /// The number of the first paragraph in list `num_id`, or `None` when the list has no levels. A
    /// heading there has the same number.
    fn first_number(table: &NumberingTable, num_id: usize) -> Option<usize> {
        let id = num_id.to_string();
        let number = NumberingTracker::default().list_number(table, &id, 0);
        let number = number.map(|(number, _)| number as usize);
        let heading = NumberingTracker::default().heading_prefix(table, &id, 0);
        assert_eq!(heading, number.map(|number| format!("Part {number}")));
        number
    }

    #[test]
    fn a_level_is_found_through_as_many_list_styles_as_the_cap_allows() {
        for styles in 0..=MAX_STYLE_LINK_DEPTH + 2 {
            // List `n` links to style `n`, which applies list `n + 1`; the last one has the level.
            let sheet: String = (0..styles).map(|n| list_style(n, n + 1)).collect();
            let mut numbering: String = (0..styles).map(|n| list(n, &linked(n), "")).collect();
            numbering.push_str(&list(styles, &level(3), ""));
            let table = parse(&sheet, &numbering);
            // A list too far from the last one still has the levels that its own style names.
            let bases: String = (0..styles).map(|n| base(100 + n, n, 100 + n)).collect();
            let with_bases = parse(&sheet, &format!("{numbering}{bases}"));
            for from in 0..=styles {
                let reached = styles - from <= MAX_STYLE_LINK_DEPTH;
                let context = format!("list {from} of {styles}");
                assert_eq!(
                    first_number(&table, from),
                    reached.then_some(3),
                    "{context}"
                );
                let expected = if reached { 3 } else { 100 + from };
                assert_eq!(first_number(&with_bases, from), Some(expected), "{context}");
                assert!(table.resolve_level(&from.to_string(), 1).is_none());
            }
        }
    }

    #[test]
    fn a_list_has_the_levels_it_leads_to_or_else_its_own_however_the_links_run() {
        const LISTS: usize = 3;
        const LEVELS: usize = LISTS;
        for links in 0..(LISTS + 1).pow(LISTS as u32) {
            // The list that the style of list `n` applies, or `LEVELS` when list `n` has no link.
            let next = |n: usize| links / (LISTS + 1).pow(n as u32) % (LISTS + 1);
            let sheet: String = (0..LISTS)
                .filter(|&n| next(n) != LEVELS)
                .map(|n| list_style(n, next(n)))
                .collect();
            let lists: String = (0..LISTS)
                .map(|n| {
                    let definition = match next(n) {
                        LEVELS => level(10 + n),
                        _ => linked(n),
                    };
                    list(n, &definition, "")
                })
                .collect();
            for owners in 0..1usize << LISTS {
                let has_base = |n: usize| owners >> n & 1 == 1;
                let bases: String = (0..LISTS)
                    .filter(|&n| has_base(n))
                    .map(|n| base(20 + n, n, 20 + n))
                    .collect();
                let table = parse(&sheet, &format!("{lists}{bases}"));
                for from in 0..LISTS {
                    // Fewer steps than there are lists reach the levels, or the links are a circle.
                    let end = (0..LISTS).fold(from, |at, _| match next(at) {
                        LEVELS => at,
                        linked => linked,
                    });
                    let expected = if next(end) == LEVELS {
                        Some(10 + end)
                    } else {
                        has_base(from).then_some(20 + from)
                    };
                    let links: Vec<usize> = (0..LISTS).map(next).collect();
                    assert_eq!(
                        first_number(&table, from),
                        expected,
                        "list {from}, links {links:?}, bases {owners:b}"
                    );
                }
            }
        }
    }

    #[test]
    fn list_styles_in_a_circle_of_any_length_leave_a_list_only_its_own_levels() {
        for styles in 1..=MAX_STYLE_LINK_DEPTH + 2 {
            let sheet: String = (0..styles)
                .map(|n| list_style(n, (n + 1) % styles))
                .collect();
            let mut owners: Vec<Vec<usize>> = (0..styles).map(|n| vec![n]).collect();
            owners.extend([Vec::new(), (0..styles).collect()]);
            for owners in owners {
                // The levels are in the linked definition itself, or in one that names the style.
                for in_definition in [false, true] {
                    let numbering: String = (0..styles)
                        .map(|n| match (owners.contains(&n), in_definition) {
                            (true, true) => list(n, &(linked(n) + &level(100 + n)), ""),
                            (true, false) => list(n, &linked(n), "") + &base(100 + n, n, 100 + n),
                            (false, _) => list(n, &linked(n), ""),
                        })
                        .collect();
                    let table = parse(&sheet, &numbering);
                    for from in 0..styles {
                        assert_eq!(
                            first_number(&table, from),
                            owners.contains(&from).then_some(100 + from),
                            "list {from} of {styles}, levels in {owners:?}, {in_definition}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_list_style_that_leads_nowhere_leaves_the_levels_the_numbering_part_has() {
        // Two definitions name the style as their own. The first one counts.
        let bases = base(3, 0, 3) + &base(4, 0, 4);
        // `w:num` 6 has no definition, there is no `w:num` 7, and only a list style may lead to 8.
        let others = format!(
            "<w:num w:numId=\"6\"><w:abstractNumId w:val=\"66\"/></w:num>{}",
            list(8, &level(8), "")
        );
        let paragraph_style = list_style(0, 8).replace("numbering", "paragraph");
        for sheet in [
            String::new(),
            paragraph_style,
            list_style(0, 6),
            list_style(0, 7),
        ] {
            for (with_bases, definition, start) in [
                (true, linked(0), Some(3)),
                (true, linked(0) + &level(9), Some(3)),
                (false, linked(0) + &level(9), Some(9)),
                (false, linked(0), None),
            ] {
                let bases = if with_bases { bases.as_str() } else { "" };
                let table = parse(
                    &sheet,
                    &format!("{bases}{}{others}", list(1, &definition, "")),
                );
                assert_eq!(
                    first_number(&table, 1),
                    start,
                    "{sheet} {definition} {with_bases}"
                );
            }
        }
    }

    #[test]
    fn a_list_overrides_the_levels_of_its_style_and_no_other_list_does() {
        let start = |n: usize| format!("<w:startOverride w:val=\"{n}\"/>");
        let over = |inner: String| format!("<w:lvlOverride w:ilvl=\"0\">{inner}</w:lvlOverride>");
        for (own, expected) in [
            (String::new(), (3, None)),
            (over(start(7)), (3, Some(7))),
            (over(level(10)), (10, None)),
            (over(start(7) + &level(10)), (10, Some(7))),
        ] {
            // The `w:num` that the style applies restarts a list of its own.
            for of_style in [String::new(), over(start(8)), over(start(8) + &level(20))] {
                let numbering = format!(
                    "{}{}",
                    list(1, &linked(0), &own),
                    list(2, &level(3), &of_style)
                );
                let table = parse(&list_style(0, 2), &numbering);
                let found = table.resolve_level("1", 0).map(|(lvl, s)| (lvl.start, s));
                assert_eq!(found, Some(expected), "own {own:?} of style {of_style:?}");
            }
        }
    }

    #[test]
    fn the_level_that_names_a_style_goes_before_the_level_that_the_style_sets() {
        let style = |id: &str, based_on: &str, ilvl: &str| {
            format!(
                "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:basedOn w:val=\"{based_on}\"/>\
                 <w:pPr><w:numPr>{ilvl}</w:numPr></w:pPr></w:style>"
            )
        };
        let ilvl = |n: u8| format!("<w:ilvl w:val=\"{n}\"/>");
        let sheet = [
            style("Zero", "", ""),
            style("One", "Zero", ""),
            style("OnOne", "One", ""),
            style("Sets2", "One", &ilvl(2)),
            style("OnSets2", "Sets2", ""),
            style("SetsNamed", "One", &ilvl(2)),
            style("InProperties", "", ""),
            style("Default", "", "").replace("w:styleId", "w:default=\"1\" w:styleId"),
        ];
        let named = |n: u8, inner: &str| format!("<w:lvl w:ilvl=\"{n}\">{inner}</w:lvl>");
        let name = |id: &str| format!("<w:pStyle w:val=\"{id}\"/>");
        let too_long = "W".repeat(MAX_STYLE_ID_BYTES + 1);
        let definition = [
            named(0, &name("Zero")),
            named(1, &name("One")),
            named(3, &name("SetsNamed")),
            named(4, &name("NotInStyles")),
            named(5, &name("Default")),
            named(6, &format!("<w:pPr>{}</w:pPr>", name("InProperties"))),
            named(7, &name(&too_long)),
        ];
        let over = |n: u8, inner: &str| {
            let level = named(n, inner);
            format!("<w:lvlOverride w:ilvl=\"{n}\">{level}</w:lvlOverride>")
        };
        let overrides = over(0, "<w:start w:val=\"5\"/>") + &over(1, &name("InProperties"));
        let numbering = [
            list(1, &definition.concat(), ""),
            list(2, &definition.concat(), &overrides),
        ];
        let (styles, table) = parse_both(&sheet.concat(), &numbering.concat());
        for (num_id, style_id, expected) in [
            ("1", Some("Zero"), Some(0)),
            ("1", Some("One"), Some(1)),
            ("1", Some("OnOne"), Some(1)),
            ("1", Some("Sets2"), Some(2)),
            ("1", Some("OnSets2"), Some(2)),
            ("1", Some("SetsNamed"), Some(3)),
            ("1", Some("NotInStyles"), Some(4)),
            ("1", None, Some(5)),
            ("1", Some("InProperties"), None),
            ("1", Some(too_long.as_str()), None),
            ("1", Some(&too_long[1..]), None),
            // An override that names no style keeps the name in the definition.
            ("2", Some("Zero"), Some(0)),
            ("2", Some("InProperties"), Some(1)),
            ("2", Some("One"), Some(0)),
            // A list that is not in the numbering part leaves the level that the style sets.
            ("9", Some("OnSets2"), Some(2)),
            ("9", Some("One"), None),
        ] {
            assert_eq!(
                table.style_level(num_id, style_id, &styles),
                expected,
                "list {num_id}, style {style_id:?}"
            );
        }
    }

    #[test]
    fn repeated_definitions_do_not_grow_the_table_past_its_cap() {
        let numbering: String = (0..MAX_NUMBERING_DEFS + 5)
            .map(|n| {
                format!(
                    "<w:abstractNum w:abstractNumId=\"1\"><w:styleLink w:val=\"S{n}\"/>\
                     <w:numStyleLink w:val=\"S{n}\"/></w:abstractNum>"
                )
            })
            .collect();
        let table = parse("", &numbering);
        assert_eq!(table.abstract_nums.len(), 1);
        assert_eq!(table.style_bases.len(), MAX_NUMBERING_DEFS);
        assert!(table.style_nums.is_empty());
    }

    #[test]
    fn only_the_lists_of_the_numbering_part_are_counted() {
        let table = parse("", &list(1, &level(3), ""));
        let mut tracker = NumberingTracker::default();
        for num_id in 0..10 {
            let expected = (num_id == 1).then_some((3, OrderedListStyle::Decimal));
            assert_eq!(
                tracker.list_number(&table, &num_id.to_string(), 0),
                expected
            );
        }
        assert_eq!(tracker.counters.len(), 1);
    }
}

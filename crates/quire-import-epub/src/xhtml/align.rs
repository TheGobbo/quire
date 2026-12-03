use quick_xml::events::BytesStart;

use quire_core::model::{Block, TextAlign};

use crate::opf::{
    CssAlignRules, CssAlignValue, attr_value, parse_css_align_value,
    parse_inline_style_text_align_decl,
};

use super::BlockAlignOrigin;

#[derive(Debug, Clone)]
pub(super) struct AlignSource {
    pub(super) align: TextAlign,
    pub(super) css_class: Option<String>,
}

#[derive(Debug, Clone)]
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
    css_class: Option<String>,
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

pub(super) fn resolve_element_align(
    tag: &str,
    e: &BytesStart<'_>,
    css_rules: &CssAlignRules,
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

    // Find best CSS class rule (`!important` outranks normal; `tag.class` outranks `.class`;
    // stylesheet cascade order breaks ties).
    let class_decl = attr_value(e, "class").and_then(|class_attr| {
        let mut best_tag_cls: Option<(bool, u32, CssAlignValue, String)> = None;
        let mut best_cls: Option<(bool, u32, CssAlignValue, String)> = None;
        for raw_cls in class_attr.split_whitespace() {
            if let Some(&(order, imp, val)) = css_rules
                .tag_classes
                .get(&(tag.to_string(), raw_cls.to_string()))
                && best_tag_cls
                    .as_ref()
                    .is_none_or(|&(prev_imp, o, _, _)| (imp, order) >= (prev_imp, o))
            {
                best_tag_cls = Some((imp, order, val, format!("{tag}.{raw_cls}")));
            }
            if let Some(&(order, imp, val)) = css_rules.classes.get(raw_cls)
                && best_cls
                    .as_ref()
                    .is_none_or(|&(prev_imp, o, _, _)| (imp, order) >= (prev_imp, o))
            {
                best_cls = Some((imp, order, val, format!(".{raw_cls}")));
            }
        }
        match (best_tag_cls, best_cls) {
            (Some(t), Some(c)) => {
                if c.0 && !t.0 {
                    Some(c)
                } else {
                    Some(t)
                }
            }
            (t, c) => t.or(c),
        }
    });

    // CSS cascade priority:
    // 1. Inline `!important`
    if let Some((val, true)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("style".into()));
    }
    // 2. Stylesheet class `!important` (beats non-important inline style)
    if let Some((true, _, val, key)) = class_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(key));
    }
    // 3. Inline normal `style="text-align: ..."`
    if let Some((val, false)) = inline_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("style".into()));
    }
    // 4. Stylesheet normal class rule (beats legacy HTML presentational hints)
    if let Some((false, _, val, key)) = class_decl {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some(key));
    }
    // 5. Legacy HTML `align="..."` presentational attribute (specificity 0)
    if let Some(raw_align) = attr_value(e, "align")
        && let Some(val) = parse_css_align_value(&raw_align)
    {
        return css_align_to_entry(val, is_rtl, is_doc_root, start_edge, Some("align".into()));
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

pub(super) fn current_align(stack: &[(String, AlignEntry)]) -> Option<AlignSource> {
    for (_, entry) in stack.iter().rev() {
        match entry {
            AlignEntry::Inherit => continue,
            AlignEntry::Clear => return None,
            AlignEntry::Set(src) => return Some(src.clone()),
        }
    }
    None
}

pub(super) fn sync_origins(blocks: &[Block], origins: &mut Vec<BlockAlignOrigin>) {
    if origins.len() < blocks.len() {
        origins.resize(blocks.len(), BlockAlignOrigin::None);
    } else if origins.len() > blocks.len() {
        origins.truncate(blocks.len());
    }
}

pub(super) fn is_align_container_tag(tag: &str) -> bool {
    matches!(
        tag,
        "body"
            | "div"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "main"
            | "blockquote"
            | "center"
            | "p"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

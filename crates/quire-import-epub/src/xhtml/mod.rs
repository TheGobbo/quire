mod align;
mod figures;
mod footnotes;
mod parser;
mod ruby;
mod tags;

use std::collections::{HashMap, HashSet};
use std::io::Read;

use quick_xml::escape::unescape;
use zip::ZipArchive;

use quire_core::importer::ImportError;
use quire_core::importer::postprocess::collapse_inline_ws;
use quire_core::model::{AssetId, Block, Inline, TextDirection};

use crate::budget::{ImportContentBudget, ImportWarningLog};
use crate::css::{CssAlignRules, OriginAllocator, OriginId};
use crate::zip_io::{ZipBudget, ZipIndex};

use figures::ImageImporter;
use footnotes::prescan_xhtml;
use parser::{SectionInput, SectionParser};

pub(crate) use align::ComplexCssRuleCache;
pub(crate) use figures::upgrade_lightbox_thumbnails;

#[derive(Debug, Default)]
pub(crate) struct XhtmlDocMeta {
    pub(crate) dir: Option<TextDirection>,
    pub(crate) lang: Option<String>,
    pub(crate) has_vertical_style: bool,
}

/// What the parser knows about an emitted block that the block itself cannot carry. One entry
/// per block, kept in step with the block list.
///
/// `CssClass` and `Quote` record that an alignment came from a CSS class rule, so dominant
/// body-class boilerplate can be suppressed book-wide without discarding explicit inline/HTML
/// overrides. `HeadingLeadImage` marks an image that sits inside the heading right after it
/// (`<h2><img/>Title</h2>`), so a chapter split at that heading takes the image along.
#[derive(Debug, Clone)]
pub(crate) enum BlockAlignOrigin {
    None,
    CssClass(OriginId),
    Quote(Vec<Option<OriginId>>),
    HeadingLeadImage,
}

pub(crate) struct ParsedSection {
    pub(crate) title: String,
    pub(crate) blocks: Vec<Block>,
    pub(crate) align_origins: Vec<BlockAlignOrigin>,
    pub(crate) is_continuation: bool,
    pub(crate) is_lightbox_wrapper: bool,
    pub(crate) used_html_title_fallback: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_xhtml_sections<R: Read + std::io::Seek>(
    xhtml: &str,
    source_path: &str,
    file_dir: &str,
    default_title: &str,
    fragment_splits: Option<&HashMap<&str, &str>>,
    allow_leading_continuation: bool,
    manifest_css_rules: &CssAlignRules,
    origin_alloc: &mut OriginAllocator,
    shared_css_cache: &mut ComplexCssRuleCache,
    book_is_rtl: bool,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    failed_assets: &mut HashSet<String>,
    data_uri_seq: &mut usize,
    linked_image_targets: &mut HashMap<AssetId, String>,
    import_warnings: &mut ImportWarningLog,
) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
    let prescan = prescan_xhtml(xhtml, content_budget)?;
    SectionParser::new(
        SectionInput {
            source_path,
            file_dir,
            default_title,
            fragment_splits,
            allow_leading_continuation,
            manifest_css_rules,
            book_is_rtl,
        },
        ImageImporter {
            source_path,
            file_dir,
            archive,
            zip_index,
            zip_budget: budget,
            manifest_by_path,
            assets,
            seen_assets,
            failed_assets,
            data_uri_seq,
            linked_image_targets,
        },
        prescan,
        origin_alloc,
        shared_css_cache,
        content_budget,
        import_warnings,
    )
    .parse(xhtml)
}

fn push_styled_text(
    inlines: &mut Vec<Inline>,
    raw: &str,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    content_budget.add_text_words(raw)?;
    let text = collapse_inline_ws(raw);
    if text.is_empty() {
        return Ok(());
    }
    push_styled_inlines(
        inlines,
        text,
        em_depth,
        strong_depth,
        sup_depth,
        sub_depth,
        content_budget,
    )
}

fn push_styled_inlines(
    inlines: &mut Vec<Inline>,
    text: String,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if sup_depth > 0 {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Superscript(text));
    } else if sub_depth > 0 {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Subscript(text));
    } else if strong_depth > 0 && em_depth > 0 {
        content_budget.add_inlines(3)?;
        inlines.push(Inline::Strong(vec![Inline::Emphasis(vec![Inline::Text(
            text,
        )])]));
    } else if strong_depth > 0 {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Strong(vec![Inline::Text(text)]));
    } else if em_depth > 0 {
        content_budget.add_inlines(2)?;
        inlines.push(Inline::Emphasis(vec![Inline::Text(text)]));
    } else if let Some(Inline::Text(prev)) = inlines.last_mut() {
        if !(prev.ends_with(' ') && text.starts_with(' ')) {
            prev.push_str(&text);
        } else {
            prev.push_str(text.trim_start());
        }
    } else {
        content_budget.add_inlines(1)?;
        inlines.push(Inline::Text(text));
    }
    Ok(())
}

pub(crate) fn push_entity_ref(raw: &str, out: &mut String) {
    let wrapped = format!("&{raw};");
    if let Ok(resolved) = unescape(&wrapped) {
        out.push_str(&resolved);
    } else {
        out.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write as _};

    /// Parses `body` as a chapter file next to a one-image archive and returns its blocks.
    fn parse_body(body: &str) -> Vec<Block> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            zw.start_file("OEBPS/img.svg", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
                .unwrap();
            zw.finish().unwrap();
        }
        let mut archive = ZipArchive::new(Cursor::new(buf.into_inner())).unwrap();
        let mut warnings = ImportWarningLog::new();
        let zip_index = ZipIndex::build(&archive, &mut warnings).unwrap();
        let xhtml = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body>{body}</body></html>"#
        );
        let css_rules = CssAlignRules::default();
        let mut origin_alloc = OriginAllocator::new();
        let mut shared_css_cache = ComplexCssRuleCache::default();
        let (sections, _) = parse_xhtml_sections(
            &xhtml,
            "OEBPS/ch1.xhtml",
            "OEBPS",
            "Chapter 1",
            None,
            false,
            &css_rules,
            &mut origin_alloc,
            &mut shared_css_cache,
            false,
            &mut archive,
            &zip_index,
            &mut ZipBudget::new(),
            &mut ImportContentBudget::new(),
            &HashMap::new(),
            &mut quire_core::model::AssetStore::default(),
            &mut HashMap::new(),
            &mut HashSet::new(),
            &mut 0,
            &mut HashMap::new(),
            &mut warnings,
        )
        .unwrap();
        sections.into_iter().flat_map(|s| s.blocks).collect()
    }

    fn image_caption(blocks: &[Block]) -> Option<&str> {
        blocks.iter().find_map(|b| match b {
            Block::Image { caption, .. } => Some(caption.as_deref()),
            _ => None,
        })?
    }

    #[test]
    fn figcaption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<p>Before.</p><figure><img src="img.svg" alt="Press"/><figcaption>Fig. 1. The <em>standing</em> press.</figcaption></figure><p>After.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("Fig. 1. The standing press."));
        assert_eq!(blocks.len(), 3, "caption must not stay a loose paragraph");
        assert_eq!(blocks[2].plain_text(), "After.");
    }

    #[test]
    fn gutenberg_figure_wrapper_caption_becomes_the_image_caption() {
        let blocks = parse_body(
            r#"<div class="figcenter" style="width: 300px;"><img src="img.svg" alt=""/><div class="caption"><p>FIG. 3.—Sewing frame.</p></div></div><p>Body text.</p>"#,
        );
        assert_eq!(image_caption(&blocks), Some("FIG. 3.—Sewing frame."));
        assert_eq!(blocks.len(), 2, "caption must not stay a loose paragraph");
    }

    #[test]
    fn chapter_div_keeps_its_prose() {
        // A chapter wrapper is not a figure container, so its `.caption`-looking prose stays.
        let blocks = parse_body(
            r#"<div class="chapter"><img src="img.svg" alt=""/><p class="caption">A long opening paragraph.</p><p>More prose.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert_eq!(blocks.len(), 3);

        // A figure container with two images cannot tell which one the caption belongs to.
        let blocks = parse_body(
            r#"<div class="figure"><img src="img.svg" alt="a"/><img src="img.svg" alt="b"/><p class="caption">Plates I and II.</p></div>"#,
        );
        assert_eq!(image_caption(&blocks), None);
        assert!(blocks.iter().any(|b| b.plain_text() == "Plates I and II."));
    }
}

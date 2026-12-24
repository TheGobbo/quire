use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::Event;

use quire_core::diagnostics::{ImportSplitRule, StructuredWarning, WarningDetail};
use quire_core::importer::budget::{ImportContentBudget, short_path};
use quire_core::importer::outline::{
    OutlineItem, OutlineMeta, PreambleDecision, StructureDecision, build_outline_tree,
    emit_structure_decision_warnings,
};
use quire_core::importer::postprocess::classify_node;
use quire_core::importer::zip_io::{
    decode_html_text_bytes, has_zip_magic, is_decodable_text_bytes, sanitized_filename_stem,
};
use quire_core::importer::{ImportContext, ImportError, Importer, looks_like_html_bytes};
use quire_core::model::{
    AssetId, LiteraryNode, NodeId, NodeKind, PageDirection, SourceFormat, SourceWritingMode,
    TextDirection, Work, WorkMetadata, is_rtl_language,
};
use quire_core::pdf::is_pdf_bytes;
use quire_core::policy::{MAX_NESTING_DEPTH, MAX_TITLE_CHARS, truncate_title};

use crate::css::{CssRules, OriginAllocator};
use crate::opf::{format_xml_error, local_name};
use crate::xhtml::{
    ComplexCssRuleCache, DocBase, ImageSource, PendingNode, SectionToc, SpineDoc,
    finalize_pending_nodes_with_alignment, parse_xhtml_sections, push_outline_items,
    strip_duplicate_leading_headings,
};

const MAX_ECHOED_TAG_CHARS: usize = 32;

/// Standalone XHTML and clean HTML importer (`.html`, `.xhtml`, `.htm`), specifically targeting
/// well-formed XHTML, AO3 ("Archive of Our Own") single-file downloads, and clean Pandoc/Word
/// filtered HTML while failing loud on broken HTML5 tag soup.
///
/// Reuses `quire-import-epub`'s streaming `SectionParser` pinned to `Cursor<&[u8]>` (`ImageSource::Standalone`)
/// with zero generic monomorphisation bloat (`L8`) and zero host filesystem image reads (`L4`, `L5`).
pub struct HtmlImporter;

impl Importer for HtmlImporter {
    fn format_id(&self) -> &'static str {
        "html"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["html", "xhtml", "htm"]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        let lower = filename.to_ascii_lowercase();
        let has_ext =
            lower.ends_with(".html") || lower.ends_with(".xhtml") || lower.ends_with(".htm");
        if has_ext {
            !has_zip_magic(head) && !is_pdf_bytes(head) && is_decodable_text_bytes(head)
        } else {
            looks_like_html_bytes(head)
        }
    }

    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        let html = decode_html_text_bytes(bytes)?;
        let source_label = ctx
            .filename
            .map(|f| short_path(f).into_owned())
            .unwrap_or_else(|| "document.html".to_string());
        let fallback_title =
            sanitized_filename_stem(ctx.filename).unwrap_or_else(|| "Untitled".to_string());

        // Reject broken HTML5 tag soup and non-HTML text clearly before parsing.
        validate_clean_html_structure(&html, &source_label)?;

        let manifest_css_rules = CssRules::default();
        let mut origin_alloc = OriginAllocator::new();
        let mut shared_css_cache = ComplexCssRuleCache::default();
        let mut assets = quire_core::model::AssetStore::default();
        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut failed_assets: HashSet<String> = HashSet::new();
        let mut data_uri_seq = 0usize;
        let mut linked_image_targets: HashMap<AssetId, String> = HashMap::new();

        let (sections, doc_meta) = parse_xhtml_sections(
            SpineDoc::Text(html),
            DocBase::standalone(&source_label),
            SectionToc::default(),
            None,
            true,
            &manifest_css_rules,
            &mut origin_alloc,
            &mut shared_css_cache,
            false,
            ImageSource::Standalone,
            None,
            ctx.content_budget,
            &mut assets,
            &mut seen_assets,
            &mut failed_assets,
            &mut data_uri_seq,
            &mut linked_image_targets,
            ctx.warnings,
        )?;

        let explicit_doc_title = doc_meta.title.clone().filter(|t| !t.trim().is_empty());

        let is_rtl = doc_meta.dir == Some(TextDirection::Rtl)
            || doc_meta.lang.as_deref().is_some_and(is_rtl_language);

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum HtmlSectionSlot {
            Prefix,
            Body,
            Suffix,
        }

        let mut pending_nodes: Vec<PendingNode> = Vec::new();
        let mut section_slots: Vec<HtmlSectionSlot> = Vec::new();
        for (sec_idx, sec) in sections.into_iter().enumerate() {
            if sec.blocks.is_empty() && sec.title.is_empty() {
                continue;
            }
            let is_pg_header = sec.title == "Project Gutenberg Header";
            let is_pg_footer = sec.title == "Project Gutenberg Footer";
            let slot = if sec.is_explicit_frontmatter || is_pg_header {
                HtmlSectionSlot::Prefix
            } else if is_pg_footer || sec.is_endnotes_section {
                HtmlSectionSlot::Suffix
            } else {
                HtmlSectionSlot::Body
            };
            let sec_title = if !sec.title.is_empty() {
                sec.title
            } else if sec.is_explicit_frontmatter {
                "Preface".to_string()
            } else {
                String::new()
            };
            let kind = if sec.is_explicit_frontmatter || is_pg_header {
                NodeKind::FrontMatter
            } else if is_pg_footer || sec.is_endnotes_section {
                NodeKind::BackMatter
            } else {
                classify_node(
                    &source_label,
                    &sec_title,
                    sec_idx == 0 && pending_nodes.is_empty(),
                )
            };
            pending_nodes.push(PendingNode {
                kind,
                title: sec_title,
                blocks: sec.blocks,
                align_origins: sec.align_origins,
                has_quire_chapter_title: sec.has_quire_chapter_title,
                container_id: None,
                self_container_id: None,
                toc_entry: false,
            });
            section_slots.push(slot);
        }

        // Only strip duplicate leading headings on standalone wrapper sections (preface / PG
        // boilerplate); body sections retain their headings so the shared Outline IR splits them.
        for (pn, &slot) in pending_nodes.iter_mut().zip(&section_slots) {
            if slot != HtmlSectionSlot::Body {
                strip_duplicate_leading_headings(std::slice::from_mut(pn), ctx.warnings);
            }
        }

        let mut aligned_nodes: Vec<LiteraryNode> = Vec::new();
        let heading_lead_images = finalize_pending_nodes_with_alignment(
            pending_nodes,
            origin_alloc.len(),
            is_rtl,
            &mut aligned_nodes,
        );

        let mut prefix_nodes: Vec<LiteraryNode> = Vec::new();
        let mut suffix_nodes: Vec<LiteraryNode> = Vec::new();
        let mut body_items: Vec<OutlineItem> = Vec::new();

        for ((node, slot), lead_indices) in aligned_nodes
            .into_iter()
            .zip(section_slots)
            .zip(heading_lead_images)
        {
            match slot {
                HtmlSectionSlot::Prefix => {
                    ctx.content_budget.add_nodes(1)?;
                    prefix_nodes.push(node);
                }
                HtmlSectionSlot::Suffix => {
                    ctx.content_budget.add_nodes(1)?;
                    suffix_nodes.push(node);
                }
                HtmlSectionSlot::Body => {
                    push_outline_items(node.blocks, &lead_indices, &mut body_items);
                }
            }
        }

        if body_items.is_empty() && prefix_nodes.is_empty() && suffix_nodes.is_empty() {
            return Err(ImportError::NoContent(
                "HTML file contains no readable chapters or body content".into(),
            ));
        }

        let (body_tree, decision, no_headings, inferred_title) = if !body_items.is_empty() {
            let built = build_outline_tree(
                body_items,
                OutlineMeta {
                    source_format: SourceFormat::Html,
                    explicit_title: explicit_doc_title.as_deref(),
                    fallback_title: &fallback_title,
                    format_policy_hint: None,
                },
                ctx.structure_policy,
                ctx.content_budget,
            )?;
            (
                built.tree,
                built.decision,
                built.no_headings,
                built.inferred_title,
            )
        } else {
            (
                Vec::new(),
                StructureDecision {
                    policy: ctx.structure_policy,
                    split_rule: ImportSplitRule::SingleChapter,
                    part_level: None,
                    chapter_level: None,
                    heading_counts: [0; 6],
                    part_count: 0,
                    chapter_count: 0,
                    untitled_chapters: 0,
                    untitled_parts: 0,
                    dropped_empty_subheadings: 0,
                    dropped_empty_sections: 0,
                    preamble: PreambleDecision::None,
                    toc: None,
                },
                true,
                None,
            )
        };

        let mut title = explicit_doc_title
            .or(inferred_title)
            .unwrap_or(fallback_title);
        if let Some((truncated, orig_len)) = truncate_title(&title) {
            title = truncated;
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::EpubTitleTruncated {
                        original_len: orig_len,
                        max_len: MAX_TITLE_CHARS,
                    },
                ));
        }

        let mut tree =
            Vec::with_capacity(prefix_nodes.len() + body_tree.len() + suffix_nodes.len());
        tree.extend(prefix_nodes);
        tree.extend(body_tree);
        tree.extend(suffix_nodes);

        fn assign_preorder_ids(nodes: &mut [LiteraryNode], next_id: &mut u32) -> usize {
            let mut count = 0usize;
            for node in nodes {
                node.id = NodeId(*next_id);
                *next_id = next_id.saturating_add(1);
                count += 1 + assign_preorder_ids(&mut node.children, next_id);
            }
            count
        }
        let mut next_id = 1u32;
        let total_nodes = assign_preorder_ids(&mut tree, &mut next_id);
        ImportContentBudget::check_node_total(total_nodes)?;

        if tree.is_empty() {
            return Err(ImportError::NoContent(
                "HTML file contains no readable chapters or body content".into(),
            ));
        }

        if doc_meta.has_vertical_style {
            ctx.warnings.push_structured_summary(
                StructuredWarning::import_vertical_writing_fallback(false, "HTML file"),
            );
        }
        if doc_meta.images_moved_out_of_text > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::ImportInlineImagesMoved {
                        count: doc_meta.images_moved_out_of_text,
                    },
                ));
        }
        doc_meta.notes.report(ctx.warnings);
        if doc_meta.reopened_formatting_count > 0 {
            let msg = if doc_meta.reopened_formatting_count == 1 {
                "Recovered 1 inline formatting tag reopened across a block boundary.".to_string()
            } else {
                format!(
                    "Recovered {} inline formatting tags reopened across block boundaries.",
                    doc_meta.reopened_formatting_count
                )
            };
            ctx.warnings
                .push_structured_summary(StructuredWarning::general(msg));
        }
        if doc_meta.unclosed_note_defs_at_eof > 0 {
            let msg = if doc_meta.unclosed_note_defs_at_eof == 1 {
                "Skipped indexing 1 unclosed note definition that reached end-of-file; its text remains in place."
                    .to_string()
            } else {
                format!(
                    "Skipped indexing {} unclosed note definitions that reached end-of-file; their text remains in place.",
                    doc_meta.unclosed_note_defs_at_eof
                )
            };
            ctx.warnings
                .push_structured_summary(StructuredWarning::general(msg));
        }

        emit_structure_decision_warnings(SourceFormat::Html, &decision, no_headings, ctx.warnings);

        let work = Work {
            metadata: WorkMetadata {
                title,
                authors: doc_meta.authors,
                language: doc_meta.lang,
                identifier: None,
            },
            tree,
            assets,
            source_format: Some(SourceFormat::Html),
            source_page_direction: is_rtl.then_some(PageDirection::Rtl),
            source_writing_mode: if doc_meta.has_vertical_style {
                Some(SourceWritingMode::VerticalRl)
            } else if is_rtl {
                Some(SourceWritingMode::HorizontalRtl)
            } else if doc_meta.dir == Some(TextDirection::Ltr) {
                Some(SourceWritingMode::HorizontalLtr)
            } else {
                None
            },
            structure_decision: Some(Box::new(decision)),
            ..Work::default()
        };

        Ok(work)
    }
}

fn is_html_void(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn is_html_optional_close(tag: &str) -> bool {
    matches!(
        tag,
        "p" | "li"
            | "dt"
            | "dd"
            | "tr"
            | "td"
            | "th"
            | "thead"
            | "tbody"
            | "tfoot"
            | "option"
            | "colgroup"
    )
}

fn truncate_tag_name(tag: &str) -> String {
    let mut chars = tag.chars();
    let head: String = chars.by_ref().take(MAX_ECHOED_TAG_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

fn html_tag_lower(raw: &str) -> Cow<'_, str> {
    if raw.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(raw.to_ascii_lowercase())
    } else {
        Cow::Borrowed(raw)
    }
}

/// Validates that standalone HTML/XHTML input is clean, structurally well-formed XHTML or
/// AO3-grade HTML5 rather than broken HTML5 tag soup or plain prose renamed `.html`.
fn validate_clean_html_structure(html: &str, source_label: &str) -> Result<(), ImportError> {
    let mut reader = Reader::from_str(html);
    reader.config_mut().check_end_names = false;
    let mut stack: Vec<Cow<'_, str>> = Vec::with_capacity(32);
    let mut saw_html_element = false;
    let mut raw_text_tag: Option<Cow<'_, str>> = None;
    let mut element_count = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                element_count += 1;
                if element_count > quire_core::importer::budget::MAX_IMPORT_XML_ELEMENTS {
                    return Err(ImportError::ContentLimit(format!(
                        "source exceeds import content limit (maximum {} XML/HTML elements); split or simplify the source file first",
                        quire_core::importer::budget::MAX_IMPORT_XML_ELEMENTS
                    )));
                }
                if raw_text_tag.is_some() {
                    continue;
                }
                let qname = e.name();
                let raw_name = local_name(qname.as_ref());
                let tag_cow = html_tag_lower(raw_name);
                let tag: &str = &tag_cow;
                saw_html_element = true;
                if is_html_void(tag) {
                    continue;
                }
                if tag == "script" || tag == "style" {
                    let owned: Cow<'static, str> = if tag == "script" {
                        Cow::Borrowed("script")
                    } else {
                        Cow::Borrowed("style")
                    };
                    raw_text_tag = Some(owned.clone());
                    stack.push(owned);
                    continue;
                }
                // Standard HTML5 implicit closing of optional-close siblings (`<p><p>`, `<li><li>`,
                // `<dt><dd>`, `<td><td>`, `<tr><tr>`).
                let should_pop_prev = (matches!(
                    tag,
                    "p" | "div"
                        | "section"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "blockquote"
                        | "ul"
                        | "ol"
                        | "dl"
                        | "table"
                        | "hr"
                ) && stack.last().is_some_and(|top| &**top == "p"))
                    || (tag == "li" && stack.last().is_some_and(|top| &**top == "li"))
                    || (matches!(tag, "dt" | "dd")
                        && stack
                            .last()
                            .is_some_and(|top| &**top == "dt" || &**top == "dd"))
                    || (matches!(tag, "td" | "th")
                        && stack
                            .last()
                            .is_some_and(|top| &**top == "td" || &**top == "th"));
                if should_pop_prev {
                    stack.pop();
                } else if tag == "tr" {
                    while stack
                        .last()
                        .is_some_and(|top| matches!(&**top, "td" | "th" | "tr"))
                    {
                        stack.pop();
                    }
                }
                if stack.len() >= MAX_NESTING_DEPTH {
                    return Err(ImportError::TagSoup(format!(
                        "{}: HTML nesting exceeds maximum depth ({MAX_NESTING_DEPTH}); simplify or convert via .epub first",
                        short_path(source_label)
                    )));
                }
                stack.push(match tag {
                    "html" => Cow::Borrowed("html"),
                    "head" => Cow::Borrowed("head"),
                    "body" => Cow::Borrowed("body"),
                    "div" => Cow::Borrowed("div"),
                    "p" => Cow::Borrowed("p"),
                    "span" => Cow::Borrowed("span"),
                    "a" => Cow::Borrowed("a"),
                    "em" => Cow::Borrowed("em"),
                    "strong" => Cow::Borrowed("strong"),
                    "i" => Cow::Borrowed("i"),
                    "b" => Cow::Borrowed("b"),
                    "section" => Cow::Borrowed("section"),
                    "article" => Cow::Borrowed("article"),
                    "blockquote" => Cow::Borrowed("blockquote"),
                    "figure" => Cow::Borrowed("figure"),
                    "figcaption" => Cow::Borrowed("figcaption"),
                    "ul" => Cow::Borrowed("ul"),
                    "ol" => Cow::Borrowed("ol"),
                    "li" => Cow::Borrowed("li"),
                    "h1" => Cow::Borrowed("h1"),
                    "h2" => Cow::Borrowed("h2"),
                    "h3" => Cow::Borrowed("h3"),
                    "h4" => Cow::Borrowed("h4"),
                    "h5" => Cow::Borrowed("h5"),
                    "h6" => Cow::Borrowed("h6"),
                    "table" => Cow::Borrowed("table"),
                    "tbody" => Cow::Borrowed("tbody"),
                    "thead" => Cow::Borrowed("thead"),
                    "tr" => Cow::Borrowed("tr"),
                    "td" => Cow::Borrowed("td"),
                    "th" => Cow::Borrowed("th"),
                    "title" => Cow::Borrowed("title"),
                    "sup" => Cow::Borrowed("sup"),
                    "sub" => Cow::Borrowed("sub"),
                    "pre" => Cow::Borrowed("pre"),
                    "code" => Cow::Borrowed("code"),
                    "dl" => Cow::Borrowed("dl"),
                    "dt" => Cow::Borrowed("dt"),
                    "dd" => Cow::Borrowed("dd"),
                    _ => Cow::Owned(tag_cow.into_owned()),
                });
            }
            Ok(Event::Empty(_)) => {
                element_count += 1;
                if element_count > quire_core::importer::budget::MAX_IMPORT_XML_ELEMENTS {
                    return Err(ImportError::ContentLimit(format!(
                        "source exceeds import content limit (maximum {} XML/HTML elements); split or simplify the source file first",
                        quire_core::importer::budget::MAX_IMPORT_XML_ELEMENTS
                    )));
                }
                if raw_text_tag.is_none() {
                    saw_html_element = true;
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let tag_cow = html_tag_lower(local_name(qname.as_ref()));
                let tag: &str = &tag_cow;
                if let Some(ref raw_tag) = raw_text_tag {
                    if &**raw_tag == tag {
                        raw_text_tag = None;
                        if stack.last().is_some_and(|top| &**top == tag) {
                            stack.pop();
                        }
                    }
                    continue;
                }
                if is_html_void(tag) {
                    continue;
                }
                // Pop any HTML5 optional-close tags sitting immediately above the matching ancestor.
                while stack
                    .last()
                    .is_some_and(|top| &**top != tag && is_html_optional_close(top))
                {
                    stack.pop();
                }
                if stack.last().is_some_and(|top| &**top == tag) {
                    stack.pop();
                } else {
                    let short_tag = truncate_tag_name(tag);
                    return Err(ImportError::TagSoup(format!(
                        "{}: HTML file contains misnested or unclosed HTML5 tag soup (unexpected '</{short_tag}>'); convert it to .epub or clean XHTML and import that file instead",
                        short_path(source_label)
                    )));
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format!(
                    "{} (convert complex HTML5 files to .epub or clean XHTML first)",
                    format_xml_error(source_label, &err)
                )));
            }
            _ => {}
        }
    }

    if !saw_html_element {
        return Err(ImportError::TagSoup(format!(
            "{}: file contains no valid XHTML/HTML markup; import as .txt or .md, or convert via .epub",
            short_path(source_label)
        )));
    }

    // Pop trailing HTML5 optional-close tags, then reject unclosed structural containers.
    while stack.last().is_some_and(|top| is_html_optional_close(top)) {
        stack.pop();
    }
    if !stack.is_empty() {
        let unclosed = stack.last().map(|s| &**s).unwrap_or("element");
        let short_tag = truncate_tag_name(unclosed);
        return Err(ImportError::TagSoup(format!(
            "{}: HTML file has unclosed '<{short_tag}>' tag (HTML5 tag soup); convert it to .epub or clean XHTML and import that file instead",
            short_path(source_label)
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use quire_core::diagnostics::WarningDetail;
    use quire_core::importer::StructurePolicy;
    use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog};
    use quire_core::importer::zip_io::ZipBudget;
    use quire_core::model::Block;

    const MINIMAL_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];

    fn import_html(filename: Option<&str>, html: &str) -> Result<Work, ImportError> {
        let mut content_budget = ImportContentBudget::new();
        let mut zip_budget = ZipBudget::new();
        let mut warnings = ImportWarningLog::new();
        let mut ctx = ImportContext {
            filename,
            structure_policy: StructurePolicy::Auto,
            content_budget: &mut content_budget,
            zip_budget: &mut zip_budget,
            warnings: &mut warnings,
        };
        let mut work = HtmlImporter.import_with_context(html.as_bytes(), &mut ctx)?;
        work.attach_import_warnings(warnings);
        Ok(work)
    }

    #[test]
    fn ao3_single_file_html_classifies_long_preface_as_frontmatter_and_splits_chapters() {
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(MINIMAL_PNG);
        // Deliberately build a realistic AO3 `<div id="preface">` exceeding 4 blocks and 120 words!
        let long_summary = "A long fanfiction summary with rich worldbuilding details, archival metadata, and careful author context. ".repeat(14);
        let ao3_html = format!(
            r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="author" content="Bindery Scribe">
  <title>The Clockwork Folio</title>
  <style>.center {{ text-align: center; }}</style>
</head>
<body>
  <div id="preface">
    <h1 class="title">The Clockwork Folio</h1>
    <div class="byline">by Bindery Scribe</div>
    <dl class="tags">
      <dt>Rating:</dt><dd>General Audiences</dd>
      <dt>Archive Warning:</dt><dd>No Archive Warnings Apply</dd>
      <dt>Fandom:</dt><dd>Original Work</dd>
      <dt>Additional Tags:</dt><dd>Bookbinding, Typography, Found Family, Printing Press</dd>
    </dl>
    <div class="summary">
      <h3>Summary</h3>
      <p>{long_summary}</p>
    </div>
    <div class="notes">
      <h3>Notes</h3>
      <p>Thank you to everyone who read along chapter by chapter.</p>
      <p>Additional dedication note for the bound edition.</p>
    </div>
  </div>
  <div id="chapters">
    <div class="chapter">
      <h2 class="heading">Chapter 1: Paper and Thread</h2>
      <div class="userstuff">
        <p>She folded the first signature by lamplight.</p>
        <p class="center"><em>A centered epigraph.</em></p>
        <p><img src="data:image/png;base64,{png_b64}" alt="Colophon"><img src="https://cdn.example.test/banner.png" alt="Remote"><img src="./local-art.png" alt="Local"></p>
      </div>
    </div>
    <div class="chapter">
      <h2 class="heading">Chapter 2: The Standing Press</h2>
      <div class="userstuff">
        <p>Morning arrived with the scent of wheat paste.</p>
        <hr>
        <p>The boards sat square against the spine.</p>
      </div>
    </div>
  </div>
</body>
</html>"#
        );

        let work = import_html(Some("clockwork-folio.html"), &ao3_html).unwrap();
        assert_eq!(work.source_format, Some(SourceFormat::Html));
        assert_eq!(work.metadata.title, "The Clockwork Folio");
        assert_eq!(work.metadata.authors, vec!["Bindery Scribe"]);
        assert_eq!(work.metadata.language.as_deref(), Some("en"));

        assert_eq!(work.tree.len(), 3, "Preface + 2 chapters");
        assert_eq!(
            work.tree[0].kind,
            NodeKind::FrontMatter,
            "AO3 #preface > 120 words / > 4 blocks MUST classify as FrontMatter"
        );
        assert!(work.tree[0].word_count() > 120);
        assert_eq!(work.tree[1].kind, NodeKind::Chapter);
        assert_eq!(work.tree[1].title, "Chapter 1: Paper and Thread");
        assert_eq!(work.tree[2].kind, NodeKind::Chapter);
        assert_eq!(work.tree[2].title, "Chapter 2: The Standing Press");
        assert!(work.tree[2].blocks.contains(&Block::SceneBreak));

        // Data URI image decoded; remote and local images emitted structured warnings without host FS reads!
        assert_eq!(work.assets.len(), 1);
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ImportRemoteImageOmitted { url, .. }) if url == "https://cdn.example.test/banner.png"
        )));
        assert!(work.structured_import_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ImportMissingImage { image_path, .. }) if image_path == "./local-art.png"
        )));
        // Non-EPUB missing image warning must NOT claim "EPUB archive"!
        assert!(
            !work
                .import_warnings
                .iter()
                .any(|w| w.contains("EPUB archive")),
            "standalone HTML warnings must not mention EPUB archive: {:?}",
            work.import_warnings
        );
    }

    /// A standalone HTML file never loses text silently to a raw-text element without its end
    /// tag: the structure check refuses the file before the tree is built, so the EPUB warning
    /// for text such an element hid has nothing to report here.
    #[test]
    fn html_importer_refuses_an_unclosed_raw_text_element() {
        for element in ["script", "style", "title", "noscript"] {
            for html in [
                format!("<html><head><{element}>x</head><body><p>Words</p></body></html>"),
                format!("<html><body><p>A</p><{element}>x<p>Words</p></body></html>"),
                format!("<html><body><p>A</p><{element}>x</body></html>"),
            ] {
                let err = import_html(Some("page.html"), &html)
                    .expect_err("an unclosed raw-text element must fail loud");
                assert!(matches!(err, ImportError::TagSoup(_)), "{html}: {err}");
            }
        }
    }

    #[test]
    fn html_importer_rejects_broken_html5_tag_soup_with_parse_error() {
        let soup = "<html><body><div><p><b><i>Cross-nested</div></b></i></body></html>";
        let err = import_html(Some("soup.html"), soup)
            .expect_err("misnested HTML5 tag soup must fail loud");
        assert!(
            matches!(err, ImportError::TagSoup(ref msg) if msg.contains("tag soup") && msg.contains(".epub") && !msg.contains(".docx")),
            "expected clear tag-soup error without .docx recommendation, got: {err}"
        );

        let plain = "Not HTML at all, just plain text.";
        let plain_err = import_html(Some("fake.html"), plain)
            .expect_err("plain text named .html must fail loud");
        assert!(matches!(plain_err, ImportError::TagSoup(ref msg) if !msg.contains(".docx")));

        // Crafted 200 KB unclosed / mismatched HTML tag name must truncate cleanly.
        let giant_tag = "x".repeat(200 * 1024);
        let unclosed_giant = format!("<html><body><{giant_tag}><p>hi</p></body></html>");
        let err_unclosed = import_html(Some("giant.html"), &unclosed_giant)
            .expect_err("misnested 200KB tag must fail");
        assert!(
            err_unclosed.to_string().len() < 320,
            "error message must truncate giant echoed tag names, got {} bytes",
            err_unclosed.to_string().len()
        );
        let giant_close = format!("<html><body></{giant_tag}></body></html>");
        let err_close = import_html(Some("giant-close.html"), &giant_close)
            .expect_err("unexpected 200KB closing tag must fail");
        assert!(
            err_close.to_string().len() < 320,
            "error message must truncate giant unexpected closing tag, got {} bytes",
            err_close.to_string().len()
        );

        // Long title & vertical-rl standalone HTML warnings must use format-neutral wording.
        let long_title = "H".repeat(MAX_TITLE_CHARS + 20);
        let vert_html = format!(
            "<!DOCTYPE html><html lang=\"ja\"><head><title>{long_title}</title><style>body {{ writing-mode: vertical-rl; }}</style></head><body><p>本文</p></body></html>"
        );
        let vert_work = import_html(Some("vert.html"), &vert_html).unwrap();
        assert!(
            !vert_work.import_warnings.iter().any(|w| w.contains("EPUB")),
            "standalone HTML warnings must not say EPUB: {:?}",
            vert_work.import_warnings
        );
        assert!(
            vert_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::EpubTitleTruncated { .. })))
        );
        assert!(
            vert_work
                .structured_import_warnings
                .iter()
                .any(|w| matches!(
                    w.detail,
                    Some(WarningDetail::VerticalWritingFallback { .. })
                ))
        );

        // AO3-style HTML with Preface + 2 Chapters reports 2 chapters (not 3).
        let ao3_html = concat!(
            "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"/>",
            "<title>Lanterns of the North</title></head><body>",
            "<div id=\"preface\"><h1>Lanterns of the North</h1><p>Preface.</p></div>",
            "<div id=\"chapters\"><h2>Chapter 1: First Watch</h2><p>Cold wind swept across.</p>",
            "<h2>Chapter 2: Second Watch</h2><p>A distant signal answered.</p></div>",
            "</body></html>"
        );
        let ao3_work = import_html(Some("lanterns.html"), ao3_html).unwrap();
        assert_eq!(ao3_work.chapter_nodes().len(), 2);
        assert!(ao3_work.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::ImportStructureSummary {
                format: SourceFormat::Html,
                chapter_count: 2,
                ..
            })
        )));
    }

    #[test]
    fn standalone_html_routes_through_shared_outline_ir_and_honors_structure_policies() {
        let import_with = |policy: StructurePolicy, html: &str| -> Work {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename: Some("book.html"),
                structure_policy: policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let mut work = HtmlImporter
                .import_with_context(html.as_bytes(), &mut ctx)
                .expect("import html");
            work.attach_import_warnings(warnings);
            work
        };

        let two_parts_html = concat!(
            "<!DOCTYPE html><html lang=\"en\"><head><title>Two Parts</title></head><body>",
            "<h1>Part I</h1><h2>Chapter 1</h2><p>Alpha prose.</p>",
            "<h1>Part II</h1><h2>Chapter 2</h2><p>Beta prose.</p>",
            "</body></html>"
        );
        let auto = import_with(StructurePolicy::Auto, two_parts_html);
        assert_eq!(auto.tree.len(), 2);
        assert_eq!(auto.tree[0].kind, NodeKind::Part);
        assert_eq!(auto.tree[0].title, "Part I");
        assert_eq!(auto.tree[0].children.len(), 1);
        assert_eq!(auto.tree[0].children[0].kind, NodeKind::Chapter);
        assert_eq!(auto.tree[0].children[0].title, "Chapter 1");
        assert_eq!(auto.tree[1].kind, NodeKind::Part);
        assert_eq!(auto.tree[1].children[0].title, "Chapter 2");
        let auto_dec = auto
            .structure_decision
            .as_ref()
            .expect("standalone HTML must emit StructureDecision");
        assert_eq!(auto_dec.part_count, 2);
        assert_eq!(auto_dec.chapter_count, 2);
        assert_eq!(auto_dec.split_rule, ImportSplitRule::HtmlHeadings);

        // Explicit policies take effect and never emit HtmlStructurePolicyIgnored.
        for policy in [
            StructurePolicy::H1PartsH2Chapters,
            StructurePolicy::H1Chapters,
            StructurePolicy::H2Chapters,
            StructurePolicy::SingleChapter,
        ] {
            let work = import_with(policy, two_parts_html);
            assert!(
                !work
                    .structured_import_warnings
                    .iter()
                    .any(|w| matches!(w.detail, Some(WarningDetail::HtmlStructurePolicyIgnored))),
                "HTML importer must honor {policy:?} instead of ignoring it: {:?}",
                work.structured_import_warnings
            );
            assert_eq!(work.structure_decision.as_ref().unwrap().policy, policy);
        }

        let h1_only = import_with(StructurePolicy::H1Chapters, two_parts_html);
        assert_eq!(h1_only.tree.len(), 2);
        assert_eq!(h1_only.tree[0].kind, NodeKind::Chapter);
        assert_eq!(h1_only.tree[0].title, "Part I");
        assert!(h1_only.tree[0].children.is_empty());

        let single = import_with(StructurePolicy::SingleChapter, two_parts_html);
        assert_eq!(single.tree.len(), 1);
        assert_eq!(single.tree[0].kind, NodeKind::Chapter);
    }
}

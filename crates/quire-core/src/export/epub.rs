//! Clean EPUB 3.3 / OCF 3.3 exporter.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::archive::MAX_ARCHIVE_TOTAL_BYTES;
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::SessionError;
use crate::model::{
    AssetId, Inline, NodeId, NodeKind, PageDirection, Project, SourceWritingMode, TextAlign, Work,
};

use super::{
    BoundedZipWriter, ExportBlock, ExportManuscriptArgs, ExportManuscriptFormat, ExportNode,
    FNV1A_64_OFFSET, ManuscriptExportResult, canonical_export_image_mime_ext, charge_export_bytes,
    escape_xml_attr, escape_xml_text, export_binding, fnv1a_64_update, is_already_compressed_mime,
    is_export_horizontal_rtl, list_item_starts_with_literal_bullet, push_xml_text,
    reads_back_as_scene_break, resolve_export_blocks, resolve_export_selection,
    resolve_modified_utc,
};

struct ExportedImage<'a> {
    manifest_id: String,
    filename: String,
    mime: &'static str,
    bytes: &'a [u8],
}

struct ExportedChapter {
    manifest_id: String,
    rel_href: String,
    xhtml: String,
}

/// A contents entry. `untitled` marks a node with no title of its own, whose `title` is only the
/// display fallback that e-readers show.
enum NavItem {
    Leaf {
        title: String,
        href: String,
        untitled: bool,
    },
    Container {
        kind: NodeKind,
        title: String,
        href: Option<String>,
        children: Vec<NavItem>,
        untitled: bool,
    },
}

/// The class on the `<section>` and the contents entry of a node with no title of its own. Its
/// `<title>` and contents label hold a display fallback such as "Chapter 2", which an import
/// must not take as the node's title (`DA-12`). The EPUB importer reads it from here.
pub const UNTITLED_CLASS: &str = "quire-untitled";

struct EpubBuildCtx<'a> {
    work: &'a Work,
    project: &'a Project,
    resolved_titles: HashMap<NodeId, String>,
    include_hidden_images: bool,
    lang: &'a str,
    dir: &'static str,
    chapters: Vec<ExportedChapter>,
    images: Vec<ExportedImage<'a>>,
    image_map: HashMap<AssetId, usize>,
    total_bytes_budget: usize,
    max_total_bytes: usize,
    omitted_assets: HashSet<AssetId>,
    omitted_asset_warnings: Vec<StructuredWarning>,
    hidden_images_omitted: usize,
}

impl<'a> EpubBuildCtx<'a> {
    fn charge_bytes(&mut self, len: usize) -> Result<(), SessionError> {
        charge_export_bytes(&mut self.total_bytes_budget, self.max_total_bytes, len)
    }

    fn record_omitted_asset(&mut self, asset_id: &AssetId, reason: &str) {
        if self.omitted_assets.insert(asset_id.clone()) {
            self.omitted_asset_warnings
                .push(StructuredWarning::export_image_omitted(
                    asset_id.0.clone(),
                    reason,
                ));
        }
    }

    fn register_image(&mut self, asset_id: &AssetId) -> Result<Option<String>, SessionError> {
        if let Some(&idx) = self.image_map.get(asset_id) {
            return Ok(Some(self.images[idx].filename.clone()));
        }
        if self.omitted_assets.contains(asset_id) {
            return Ok(None);
        }
        let Some(asset) = self.work.assets.get(asset_id) else {
            self.record_omitted_asset(asset_id, "asset missing from manuscript");
            return Ok(None);
        };
        let Some((mime, ext)) = canonical_export_image_mime_ext(&asset.mime, &asset.bytes) else {
            self.record_omitted_asset(asset_id, "unsupported or unrecognized image format");
            return Ok(None);
        };
        self.charge_bytes(asset.bytes.len())?;
        let seq = self.images.len() + 1;
        let manifest_id = format!("img-{seq:04}");
        let filename = format!("img-{seq:04}.{ext}");
        let idx = self.images.len();
        self.images.push(ExportedImage {
            manifest_id,
            filename: filename.clone(),
            mime,
            bytes: &asset.bytes,
        });
        self.image_map.insert(asset_id.clone(), idx);
        Ok(Some(filename))
    }

    fn build_nodes(&mut self, nodes: &[ExportNode<'a>]) -> Result<Vec<NavItem>, SessionError> {
        let mut items = Vec::with_capacity(nodes.len());
        for node in nodes {
            let display_title = self
                .resolved_titles
                .get(&node.node_id)
                .map(String::as_str)
                .map(non_empty_node_title)
                .unwrap_or_else(|| non_empty_node_title(node.title))
                .to_string();
            let heading_title = (!node.title.trim().is_empty()).then_some(node.title);
            let untitled = heading_title.is_none();
            if !node.children.is_empty() {
                let intro_href = if !node.blocks.is_empty() {
                    let seq = self.chapters.len() + 1;
                    let manifest_id = format!("node-{seq:04}");
                    let rel_href = format!("text/node-{seq:04}.xhtml");
                    let resolved = resolve_export_blocks(
                        node.node_id,
                        node.blocks,
                        &self.project.image_overrides,
                        self.include_hidden_images,
                        &mut self.hidden_images_omitted,
                    );
                    let xhtml = self.render_chapter_xhtml(
                        node.kind,
                        &display_title,
                        heading_title,
                        &resolved,
                    )?;
                    self.chapters.push(ExportedChapter {
                        manifest_id,
                        rel_href: rel_href.clone(),
                        xhtml,
                    });
                    Some(rel_href)
                } else {
                    None
                };
                let children = self.build_nodes(&node.children)?;
                if !children.is_empty() {
                    items.push(NavItem::Container {
                        kind: node.kind,
                        title: display_title,
                        href: intro_href,
                        children,
                        untitled,
                    });
                } else if let Some(href) = intro_href {
                    items.push(NavItem::Leaf {
                        title: display_title,
                        href,
                        untitled,
                    });
                }
            } else {
                let seq = self.chapters.len() + 1;
                let manifest_id = format!("node-{seq:04}");
                let rel_href = format!("text/node-{seq:04}.xhtml");
                let resolved = resolve_export_blocks(
                    node.node_id,
                    node.blocks,
                    &self.project.image_overrides,
                    self.include_hidden_images,
                    &mut self.hidden_images_omitted,
                );
                let xhtml =
                    self.render_chapter_xhtml(node.kind, &display_title, heading_title, &resolved)?;
                self.chapters.push(ExportedChapter {
                    manifest_id,
                    rel_href: rel_href.clone(),
                    xhtml,
                });
                items.push(NavItem::Leaf {
                    title: display_title,
                    href: rel_href,
                    untitled,
                });
            }
        }
        Ok(items)
    }

    fn render_chapter_xhtml(
        &mut self,
        kind: NodeKind,
        head_title: &str,
        heading_title: Option<&str>,
        blocks: &[ExportBlock<'a>],
    ) -> Result<String, SessionError> {
        let kind_type = leaf_epub_type(kind);
        let esc_lang = escape_xml_attr(self.lang);
        let raw_head_title = non_empty_node_title(head_title);
        if self.total_bytes_budget.saturating_add(raw_head_title.len()) > self.max_total_bytes {
            return Err(SessionError::ProjectArchiveFull {
                max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
            });
        }
        let esc_head_title = escape_xml_text(raw_head_title);

        let mut out = String::with_capacity(4096);
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<!DOCTYPE html>\n");
        let _ = writeln!(
            out,
            "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{esc_lang}\" lang=\"{esc_lang}\" dir=\"{}\">",
            self.dir
        );
        out.push_str("<head>\n");
        out.push_str("  <meta charset=\"utf-8\"/>\n");
        let _ = writeln!(out, "  <title>{esc_head_title}</title>");
        out.push_str("  <link rel=\"stylesheet\" type=\"text/css\" href=\"../style.css\"/>\n");
        out.push_str("</head>\n");
        let _ = writeln!(out, "<body epub:type=\"{kind_type}\">");
        // Only write a visible `<h1>` heading when the canonical node carries a real title;
        // untitled chapters keep their display fallback strictly in `<title>` / `nav.xhtml`, and
        // their section says so, so a round-trip does not bake synthetic `"Chapter N"` titles
        // into the manuscript.
        let real_heading = heading_title.filter(|t| !t.trim().is_empty());
        let _ = write!(out, "<section epub:type=\"{kind_type}\"");
        if real_heading.is_none() {
            let _ = write!(out, " class=\"{UNTITLED_CLASS}\"");
        }
        out.push_str(">\n");
        if let Some(real_heading) = real_heading {
            let esc_heading = escape_xml_text(real_heading);
            let _ = writeln!(
                out,
                "  <h1 class=\"quire-chapter-title\">{esc_heading}</h1>"
            );
        }
        self.charge_bytes(out.len())?;

        let mut footnotes: Vec<&'a [Inline]> = Vec::new();
        for blk in blocks {
            self.emit_block(&mut out, blk, &mut footnotes)?;
        }

        if !footnotes.is_empty() {
            let fn_open = out.len();
            out.push_str("  <section epub:type=\"footnotes\">\n");
            self.charge_bytes(out.len() - fn_open)?;
            for (idx, note_inlines) in footnotes.iter().enumerate() {
                let before = out.len();
                let n = idx + 1;
                let _ = write!(
                    out,
                    "    <aside id=\"fn-{n}\" epub:type=\"footnote\" role=\"doc-footnote\"><p><a role=\"doc-backlink\" href=\"#fnref-{n}\">{n}.</a> "
                );
                self.charge_bytes(out.len() - before)?;
                emit_inlines_no_footnotes(
                    &mut out,
                    note_inlines,
                    &mut self.total_bytes_budget,
                    self.max_total_bytes,
                )?;
                let close_before = out.len();
                out.push_str("</p></aside>\n");
                self.charge_bytes(out.len() - close_before)?;
            }
            let fn_close = out.len();
            out.push_str("  </section>\n");
            self.charge_bytes(out.len() - fn_close)?;
        }

        let end_before = out.len();
        out.push_str("</section>\n");
        out.push_str("</body>\n");
        out.push_str("</html>\n");
        self.charge_bytes(out.len() - end_before)?;
        Ok(out)
    }

    fn emit_block(
        &mut self,
        out: &mut String,
        blk: &ExportBlock<'a>,
        footnotes: &mut Vec<&'a [Inline]>,
    ) -> Result<(), SessionError> {
        match blk {
            ExportBlock::Paragraph { content, align } => {
                let is_literal = reads_back_as_scene_break(content);
                let align_cls = align.map(align_class_name);
                let before = out.len();
                out.push_str("  <p");
                match (align_cls, is_literal) {
                    (Some(a), true) => {
                        let _ = write!(out, " class=\"{a} quire-literal-p\"");
                    }
                    (Some(a), false) => {
                        let _ = write!(out, " class=\"{a}\"");
                    }
                    (None, true) => {
                        out.push_str(" class=\"quire-literal-p\"");
                    }
                    (None, false) => {}
                }
                out.push('>');
                self.charge_bytes(out.len() - before)?;
                emit_inlines(
                    out,
                    content,
                    footnotes,
                    &mut self.total_bytes_budget,
                    self.max_total_bytes,
                )?;
                let close_before = out.len();
                out.push_str("</p>\n");
                self.charge_bytes(out.len() - close_before)?;
            }
            ExportBlock::Heading {
                level,
                content,
                align,
            } => {
                let lvl = (*level).clamp(2, 6);
                let before = out.len();
                let _ = write!(out, "  <h{lvl}");
                if let Some(a) = align {
                    let _ = write!(out, " class=\"{}\"", align_class_name(*a));
                }
                out.push('>');
                self.charge_bytes(out.len() - before)?;
                emit_inlines(
                    out,
                    content,
                    footnotes,
                    &mut self.total_bytes_budget,
                    self.max_total_bytes,
                )?;
                let close_before = out.len();
                let _ = writeln!(out, "</h{lvl}>");
                self.charge_bytes(out.len() - close_before)?;
            }
            ExportBlock::Preformatted { content, language } => {
                let before = out.len();
                out.push_str("  <pre");
                if let Some(lang) = language {
                    let _ = write!(out, " class=\"language-{}\"", escape_xml_attr(lang));
                }
                out.push('>');
                self.charge_bytes(out.len() - before)?;
                // Top-level breaks become newlines inside `<pre>`. A break nested in a styled run
                // stays `<br/>`, which also breaks the line there, and keeps the borrowed
                // footnote content tied to the book.
                for (idx, line) in content
                    .split(|inline| matches!(inline, Inline::LineBreak))
                    .enumerate()
                {
                    if idx > 0 {
                        out.push('\n');
                        self.charge_bytes(1)?;
                    }
                    emit_inlines(
                        out,
                        line,
                        footnotes,
                        &mut self.total_bytes_budget,
                        self.max_total_bytes,
                    )?;
                }
                let close_before = out.len();
                out.push_str("</pre>\n");
                self.charge_bytes(out.len() - close_before)?;
            }
            ExportBlock::SceneBreak => {
                let before = out.len();
                out.push_str("  <hr class=\"quire-scene-break\"/>\n");
                self.charge_bytes(out.len() - before)?;
            }
            ExportBlock::BlockQuote(inner) => {
                let before = out.len();
                out.push_str("  <blockquote>\n");
                self.charge_bytes(out.len() - before)?;
                for child in inner {
                    self.emit_block(out, child, footnotes)?;
                }
                let close_before = out.len();
                out.push_str("  </blockquote>\n");
                self.charge_bytes(out.len() - close_before)?;
            }
            ExportBlock::List {
                ordered,
                items,
                start,
                list_style,
            } => {
                let tag = if *ordered { "ol" } else { "ul" };
                let open_before = out.len();
                let _ = write!(out, "  <{tag}");
                if *ordered {
                    if let Some(s) = start.filter(|&n| n != 1) {
                        let _ = write!(out, " start=\"{s}\"");
                    }
                    if let Some(style) =
                        list_style.filter(|&st| st != crate::model::OrderedListStyle::Decimal)
                    {
                        let _ = write!(out, " type=\"{}\"", style.html_type());
                    }
                }
                out.push_str(">\n");
                self.charge_bytes(out.len() - open_before)?;
                for item in *items {
                    let before = out.len();
                    if list_item_starts_with_literal_bullet(item) {
                        out.push_str("    <li class=\"quire-literal-li\">");
                    } else {
                        out.push_str("    <li>");
                    }
                    self.charge_bytes(out.len() - before)?;
                    emit_inlines(
                        out,
                        item,
                        footnotes,
                        &mut self.total_bytes_budget,
                        self.max_total_bytes,
                    )?;
                    let close_before = out.len();
                    out.push_str("</li>\n");
                    self.charge_bytes(out.len() - close_before)?;
                }
                let end_before = out.len();
                let _ = writeln!(out, "  </{tag}>");
                self.charge_bytes(out.len() - end_before)?;
            }
            ExportBlock::Table { headers, rows } => {
                let open_before = out.len();
                out.push_str("  <table>\n");
                self.charge_bytes(out.len() - open_before)?;
                if !headers.is_empty() {
                    let h_before = out.len();
                    out.push_str("    <thead><tr>");
                    self.charge_bytes(out.len() - h_before)?;
                    for cell in *headers {
                        let c_before = out.len();
                        out.push_str("<th>");
                        self.charge_bytes(out.len() - c_before)?;
                        emit_inlines(
                            out,
                            cell,
                            footnotes,
                            &mut self.total_bytes_budget,
                            self.max_total_bytes,
                        )?;
                        let ce_before = out.len();
                        out.push_str("</th>");
                        self.charge_bytes(out.len() - ce_before)?;
                    }
                    let he_before = out.len();
                    out.push_str("</tr></thead>\n");
                    self.charge_bytes(out.len() - he_before)?;
                }
                if !rows.is_empty() {
                    let b_before = out.len();
                    out.push_str("    <tbody>\n");
                    self.charge_bytes(out.len() - b_before)?;
                    for row in *rows {
                        let r_before = out.len();
                        out.push_str("      <tr>");
                        self.charge_bytes(out.len() - r_before)?;
                        for cell in row {
                            let c_before = out.len();
                            out.push_str("<td>");
                            self.charge_bytes(out.len() - c_before)?;
                            emit_inlines(
                                out,
                                cell,
                                footnotes,
                                &mut self.total_bytes_budget,
                                self.max_total_bytes,
                            )?;
                            let ce_before = out.len();
                            out.push_str("</td>");
                            self.charge_bytes(out.len() - ce_before)?;
                        }
                        let re_before = out.len();
                        out.push_str("</tr>\n");
                        self.charge_bytes(out.len() - re_before)?;
                    }
                    let be_before = out.len();
                    out.push_str("    </tbody>\n");
                    self.charge_bytes(out.len() - be_before)?;
                }
                let end_before = out.len();
                out.push_str("  </table>\n");
                self.charge_bytes(out.len() - end_before)?;
            }
            ExportBlock::Image {
                asset_id,
                alt,
                caption,
                ..
            } => {
                let Some(fname) = self.register_image(asset_id)? else {
                    return Ok(());
                };
                let est = alt
                    .len()
                    .saturating_add(caption.as_deref().map_or(0, str::len));
                if self.total_bytes_budget.saturating_add(est) > self.max_total_bytes {
                    return Err(SessionError::ProjectArchiveFull {
                        max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
                    });
                }
                let before = out.len();
                out.push_str("  <figure>");
                let _ = write!(
                    out,
                    "<img src=\"../images/{}\" alt=\"{}\"/>",
                    escape_xml_attr(&fname),
                    escape_xml_attr(alt)
                );
                if let Some(cap) = caption {
                    out.push_str("<figcaption>");
                    push_xml_text(out, cap);
                    out.push_str("</figcaption>");
                }
                out.push_str("</figure>\n");
                self.charge_bytes(out.len() - before)?;
            }
        }
        Ok(())
    }
}

fn align_class_name(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "quire-align-left",
        TextAlign::Center => "quire-align-center",
        TextAlign::Right => "quire-align-right",
    }
}

fn non_empty_node_title(raw: &str) -> &str {
    if raw.trim().is_empty() {
        "Untitled"
    } else {
        raw
    }
}

fn leaf_epub_type(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::FrontMatter => "frontmatter",
        NodeKind::BackMatter => "backmatter",
        NodeKind::Chapter => "bodymatter chapter",
        NodeKind::Book => "bodymatter book",
        NodeKind::Volume => "bodymatter volume",
        NodeKind::Part => "bodymatter part",
    }
}

fn container_epub_type(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Book => "book",
        NodeKind::Volume => "volume",
        NodeKind::Part => "part",
        NodeKind::FrontMatter => "frontmatter",
        NodeKind::BackMatter => "backmatter",
        NodeKind::Chapter => "chapter",
    }
}

fn push_xml_text_bounded(
    out: &mut String,
    raw: &str,
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<(), SessionError> {
    if used_bytes.saturating_add(raw.len()) > max_total_bytes {
        return Err(SessionError::ProjectArchiveFull {
            max_mib: MAX_ARCHIVE_TOTAL_BYTES / (1024 * 1024),
        });
    }
    let before = out.len();
    push_xml_text(out, raw);
    charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)
}

fn emit_inlines<'a>(
    out: &mut String,
    inlines: &'a [Inline],
    footnotes: &mut Vec<&'a [Inline]>,
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<(), SessionError> {
    for inl in inlines {
        match inl {
            Inline::Text(s) => push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?,
            Inline::Emphasis(children) => {
                let before = out.len();
                out.push_str("<em>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                emit_inlines(out, children, footnotes, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</em>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Strong(children) => {
                let before = out.len();
                out.push_str("<strong>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                emit_inlines(out, children, footnotes, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</strong>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Superscript(s) => {
                let before = out.len();
                out.push_str("<sup>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</sup>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Subscript(s) => {
                let before = out.len();
                out.push_str("<sub>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</sub>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Ruby { base, annotation } => {
                let open = out.len();
                out.push_str("<ruby>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - open)?;
                push_xml_text_bounded(out, base, used_bytes, max_total_bytes)?;
                let mid = out.len();
                out.push_str("<rp>(</rp><rt>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - mid)?;
                push_xml_text_bounded(out, annotation, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</rt><rp>)</rp></ruby>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::LineBreak => {
                let before = out.len();
                out.push_str("<br/>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
            }
            Inline::Footnote(children) => {
                let before = out.len();
                footnotes.push(children);
                let n = footnotes.len();
                let _ = write!(
                    out,
                    "<sup><a id=\"fnref-{n}\" epub:type=\"noteref\" role=\"doc-noteref\" href=\"#fn-{n}\">{n}</a></sup>"
                );
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
            }
        }
    }
    Ok(())
}

fn emit_inlines_no_footnotes(
    out: &mut String,
    inlines: &[Inline],
    used_bytes: &mut usize,
    max_total_bytes: usize,
) -> Result<(), SessionError> {
    for inl in inlines {
        match inl {
            Inline::Text(s) => push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?,
            Inline::Emphasis(children) => {
                let before = out.len();
                out.push_str("<em>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                emit_inlines_no_footnotes(out, children, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</em>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Strong(children) => {
                let before = out.len();
                out.push_str("<strong>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                emit_inlines_no_footnotes(out, children, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</strong>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Superscript(s) => {
                let before = out.len();
                out.push_str("<sup>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</sup>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Subscript(s) => {
                let before = out.len();
                out.push_str("<sub>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
                push_xml_text_bounded(out, s, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</sub>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::Ruby { base, annotation } => {
                let open = out.len();
                out.push_str("<ruby>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - open)?;
                push_xml_text_bounded(out, base, used_bytes, max_total_bytes)?;
                let mid = out.len();
                out.push_str("<rp>(</rp><rt>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - mid)?;
                push_xml_text_bounded(out, annotation, used_bytes, max_total_bytes)?;
                let close = out.len();
                out.push_str("</rt><rp>)</rp></ruby>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - close)?;
            }
            Inline::LineBreak => {
                let before = out.len();
                out.push_str("<br/>");
                charge_export_bytes(used_bytes, max_total_bytes, out.len() - before)?;
            }
            Inline::Footnote(children) => {
                emit_inlines_no_footnotes(out, children, used_bytes, max_total_bytes)?;
            }
        }
    }
    Ok(())
}

fn deterministic_identifier(title: &str, work: &Work, chapters: &[ExportedChapter]) -> String {
    if let Some(id) = work
        .metadata
        .identifier
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return id.to_string();
    }
    let mut h = FNV1A_64_OFFSET;
    h = fnv1a_64_update(h, title.as_bytes());
    h = fnv1a_64_update(h, &[0]);
    for author in &work.metadata.authors {
        h = fnv1a_64_update(h, author.as_bytes());
        h = fnv1a_64_update(h, &[0]);
    }
    h = fnv1a_64_update(h, &(chapters.len() as u64).to_le_bytes());
    for ch in chapters {
        h = fnv1a_64_update(h, &(ch.xhtml.len() as u64).to_le_bytes());
    }
    format!("urn:quire:work:{h:016x}")
}

fn render_nav_items(out: &mut String, items: &[NavItem], indent: usize) {
    fn class_attr(untitled: bool) -> String {
        if untitled {
            format!(" class=\"{UNTITLED_CLASS}\"")
        } else {
            String::new()
        }
    }
    let pad = " ".repeat(indent);
    let _ = writeln!(out, "{pad}<ol>");
    for item in items {
        match item {
            NavItem::Leaf {
                title,
                href,
                untitled,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}  <li><a href=\"{}\"{}>{}</a></li>",
                    escape_xml_attr(href),
                    class_attr(*untitled),
                    escape_xml_text(title)
                );
            }
            NavItem::Container {
                kind,
                title,
                href,
                children,
                untitled,
            } => {
                if let Some(target) = href {
                    let _ = writeln!(
                        out,
                        "{pad}  <li><a href=\"{}\" epub:type=\"{}\"{}>{}</a>",
                        escape_xml_attr(target),
                        container_epub_type(*kind),
                        class_attr(*untitled),
                        escape_xml_text(title)
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "{pad}  <li><span epub:type=\"{}\"{}>{}</span>",
                        container_epub_type(*kind),
                        class_attr(*untitled),
                        escape_xml_text(title)
                    );
                }
                render_nav_items(out, children, indent + 4);
                let _ = writeln!(out, "{pad}  </li>");
            }
        }
    }
    let _ = writeln!(out, "{pad}</ol>");
}

fn build_nav_xhtml(
    title: &str,
    nav_heading: &str,
    lang: &str,
    dir: &str,
    items: &[NavItem],
) -> String {
    let esc_lang = escape_xml_attr(lang);
    let esc_title = escape_xml_text(title);
    let esc_nav_heading = escape_xml_text(nav_heading);
    let mut out = String::with_capacity(2048);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<!DOCTYPE html>\n");
    let _ = writeln!(
        out,
        "<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{esc_lang}\" lang=\"{esc_lang}\" dir=\"{dir}\">"
    );
    out.push_str("<head>\n");
    out.push_str("  <meta charset=\"utf-8\"/>\n");
    let _ = writeln!(out, "  <title>{esc_title}</title>");
    out.push_str("</head>\n");
    out.push_str("<body>\n");
    out.push_str("  <nav epub:type=\"toc\" id=\"toc\">\n");
    let _ = writeln!(out, "    <h1>{esc_nav_heading}</h1>");
    render_nav_items(&mut out, items, 4);
    out.push_str("  </nav>\n");
    out.push_str("</body>\n");
    out.push_str("</html>\n");
    out
}

fn build_style_css(is_vertical_rl: bool) -> String {
    let mut css = String::from(
        "body { line-height: 1.5; margin: 1em; }\n\
         .quire-chapter-title { margin-bottom: 1em; }\n\
         .quire-align-left { text-align: left; }\n\
         .quire-align-center { text-align: center; }\n\
         .quire-align-right { text-align: right; }\n\
         .quire-scene-break { border: 0; border-top: 1px solid currentColor; width: 30%; margin: 1.5em auto; }\n\
         figure { margin: 1.2em 0; text-align: center; }\n\
         figure img { max-width: 100%; height: auto; }\n\
         figcaption { font-size: 0.9em; font-style: italic; margin-top: 0.4em; }\n\
         table { border-collapse: collapse; width: 100%; margin: 1em 0; }\n\
         th, td { border: 1px solid currentColor; padding: 0.35em 0.5em; text-align: start; }\n\
         pre { white-space: pre-wrap; font-size: 0.9em; margin: 1em 0; }\n",
    );
    if is_vertical_rl {
        css.push_str(
            "html { writing-mode: vertical-rl; -epub-writing-mode: vertical-rl; -webkit-writing-mode: vertical-rl; }\n",
        );
    }
    css
}

#[allow(clippy::too_many_arguments)]
fn build_content_opf(
    identifier: &str,
    title: &str,
    authors: &[String],
    lang: &str,
    modified_utc: &str,
    writing_mode: Option<SourceWritingMode>,
    page_direction: Option<PageDirection>,
    chapters: &[ExportedChapter],
    images: &[ExportedImage<'_>],
) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"bookid\">\n");
    out.push_str("  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    let _ = writeln!(
        out,
        "    <dc:identifier id=\"bookid\">{}</dc:identifier>",
        escape_xml_text(identifier)
    );
    let _ = writeln!(out, "    <dc:title>{}</dc:title>", escape_xml_text(title));
    for author in authors {
        let trimmed = author.trim();
        if !trimmed.is_empty() {
            let _ = writeln!(
                out,
                "    <dc:creator>{}</dc:creator>",
                escape_xml_text(trimmed)
            );
        }
    }
    let _ = writeln!(
        out,
        "    <dc:language>{}</dc:language>",
        escape_xml_text(lang)
    );
    let _ = writeln!(
        out,
        "    <meta property=\"dcterms:modified\">{}</meta>",
        escape_xml_text(modified_utc)
    );
    if let Some(wm) = writing_mode {
        let wm_val = match wm {
            SourceWritingMode::VerticalRl => "vertical-rl",
            SourceWritingMode::HorizontalRtl => "horizontal-rl",
            SourceWritingMode::HorizontalLtr => "horizontal-lr",
        };
        let _ = writeln!(
            out,
            "    <meta name=\"primary-writing-mode\" content=\"{wm_val}\"/>"
        );
    }
    out.push_str("  </metadata>\n");
    out.push_str("  <manifest>\n");
    out.push_str("    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    out.push_str("    <item id=\"style\" href=\"style.css\" media-type=\"text/css\"/>\n");
    for ch in chapters {
        let _ = writeln!(
            out,
            "    <item id=\"{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>",
            escape_xml_attr(&ch.manifest_id),
            escape_xml_attr(&ch.rel_href)
        );
    }
    for img in images {
        let _ = writeln!(
            out,
            "    <item id=\"{}\" href=\"images/{}\" media-type=\"{}\"/>",
            escape_xml_attr(&img.manifest_id),
            escape_xml_attr(&img.filename),
            escape_xml_attr(img.mime)
        );
    }
    out.push_str("  </manifest>\n");
    match page_direction {
        Some(PageDirection::Rtl) => out.push_str("  <spine page-progression-direction=\"rtl\">\n"),
        Some(PageDirection::Ltr) => out.push_str("  <spine page-progression-direction=\"ltr\">\n"),
        None => out.push_str("  <spine>\n"),
    }
    for ch in chapters {
        let _ = writeln!(
            out,
            "    <itemref idref=\"{}\"/>",
            escape_xml_attr(&ch.manifest_id)
        );
    }
    out.push_str("  </spine>\n");
    out.push_str("</package>\n");
    out
}

const CONTAINER_XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
  <rootfiles>\n\
    <rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n\
  </rootfiles>\n\
</container>\n";

/// Exports a literary project as a strict, clean EPUB 3.3 / OCF 3.3 package.
pub fn export_epub(
    project: &Project,
    args: &ExportManuscriptArgs,
) -> Result<ManuscriptExportResult, SessionError> {
    export_epub_with_budget(project, args, MAX_ARCHIVE_TOTAL_BYTES)
}

fn export_epub_with_budget(
    project: &Project,
    args: &ExportManuscriptArgs,
    max_total_bytes: usize,
) -> Result<ManuscriptExportResult, SessionError> {
    let work = project
        .work()
        .ok_or(SessionError::UnsupportedForPdf("export_manuscript"))?;
    let modified_utc = resolve_modified_utc(args.modified_utc.as_deref())?;
    let selection = resolve_export_selection(project, work, args)?;

    let title = if selection.title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        selection.title
    };
    let lang_opt = work
        .language_for(selection.layout)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let lang = lang_opt.unwrap_or("und");
    let is_vertical_rl = work.source_writing_mode == Some(SourceWritingMode::VerticalRl);
    let is_horizontal_rtl = is_export_horizontal_rtl(work, selection.layout, lang_opt);
    let dir = if is_horizontal_rtl { "rtl" } else { "ltr" };
    let binding = export_binding(work, selection.layout, is_horizontal_rtl);
    // Left is what readers assume, so it is written only to keep or to contradict something.
    let page_direction = (binding.side == PageDirection::Rtl
        || !binding.follows_text
        || work.source_page_direction.is_some())
    .then_some(binding.side);

    let mut ctx = EpubBuildCtx {
        work,
        project,
        resolved_titles: work.resolved_titles_across(&project.volumes),
        include_hidden_images: args.include_hidden_images,
        lang,
        dir,
        chapters: Vec::new(),
        images: Vec::new(),
        image_map: HashMap::new(),
        total_bytes_budget: 0,
        max_total_bytes,
        omitted_assets: HashSet::new(),
        omitted_asset_warnings: Vec::new(),
        hidden_images_omitted: 0,
    };

    let nav_items = ctx.build_nodes(&selection.nodes)?;
    if ctx.chapters.is_empty() {
        return Err(SessionError::InvalidInput(
            "no included chapters to export".into(),
        ));
    }

    let identifier = deterministic_identifier(&title, work, &ctx.chapters);
    let nav_heading = args
        .volume_id
        .and_then(|id| project.volume(id))
        .or_else(|| project.volumes.first())
        .map(|vol| vol.toc.effective_title(lang_opt))
        .unwrap_or_else(|| crate::model::layout::default_toc_title_for_language(lang_opt));
    let nav_xhtml = build_nav_xhtml(&title, nav_heading, lang, dir, &nav_items);
    let style_css = build_style_css(is_vertical_rl);
    let opf = build_content_opf(
        &identifier,
        &title,
        &work.metadata.authors,
        lang,
        &modified_utc,
        work.source_writing_mode,
        page_direction,
        &ctx.chapters,
        &ctx.images,
    );

    let mut zip = BoundedZipWriter::with_limit(max_total_bytes);
    // OCF 3.3 §3.3: `mimetype` MUST be first, uncompressed (`Stored`), with 0 extra-field bytes.
    zip.write_stored_no_extra("mimetype", b"application/epub+zip")?;
    zip.write_deflated("META-INF/container.xml", CONTAINER_XML.as_bytes())?;
    zip.write_deflated("OEBPS/content.opf", opf.as_bytes())?;
    zip.write_deflated("OEBPS/nav.xhtml", nav_xhtml.as_bytes())?;
    zip.write_deflated("OEBPS/style.css", style_css.as_bytes())?;
    for ch in &ctx.chapters {
        let path = format!("OEBPS/{}", ch.rel_href);
        zip.write_deflated(&path, ch.xhtml.as_bytes())?;
    }
    for img in &ctx.images {
        let path = format!("OEBPS/images/{}", img.filename);
        if is_already_compressed_mime(img.mime) {
            zip.write_stored(&path, img.bytes)?;
        } else {
            zip.write_deflated(&path, img.bytes)?;
        }
    }
    let bytes = zip.finish()?;

    let mut structured_warnings = Vec::new();
    if ctx.hidden_images_omitted > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::ExportHiddenImagesOmitted {
                count: ctx.hidden_images_omitted,
            },
        ));
    }
    structured_warnings.extend(ctx.omitted_asset_warnings);
    let warnings = structured_warnings
        .iter()
        .map(|w| w.message.clone())
        .collect();

    Ok(ManuscriptExportResult {
        format: ExportManuscriptFormat::Epub,
        bytes,
        filename_ext: "epub".to_string(),
        mime_type: "application/epub+zip".to_string(),
        hidden_images_omitted: ctx.hidden_images_omitted,
        warnings,
        structured_warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::WarningDetail;
    use crate::model::{Block, LiteraryNode, NodeId};
    use std::io::{Cursor, Read};

    fn read_zip_text(bytes: &[u8], name: &str) -> String {
        let mut zr = zip::ZipArchive::new(Cursor::new(bytes)).expect("open epub");
        let mut s = String::new();
        zr.by_name(name)
            .unwrap_or_else(|e| panic!("missing {name}: {e}"))
            .read_to_string(&mut s)
            .expect("read utf8");
        s
    }

    #[test]
    fn epub_writes_preformatted_text_as_pre_with_every_line_and_space_intact() {
        let lines = ["fn main() {", "    let  x = \"<a>\";", "", "  }"];
        let mut content = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                content.push(Inline::LineBreak);
            }
            if !l.is_empty() {
                content.push(Inline::Text((*l).to_string()));
            }
        }
        let mut work = Work::default();
        work.metadata.title = "Code".into();
        work.tree.push(LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![
                Block::Preformatted {
                    content: content.clone(),
                    language: Some("rust".into()),
                },
                Block::BlockQuote(vec![Block::Preformatted {
                    content,
                    language: None,
                }]),
            ],
            children: Vec::new(),
        });
        work.next_node_id = Some(2);
        let exported = export_epub(
            &Project::from_work(work),
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export epub");
        let mut zr = zip::ZipArchive::new(Cursor::new(&exported.bytes)).expect("open epub");
        let names: Vec<String> = (0..zr.len())
            .map(|i| zr.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        let mut xhtml = String::new();
        for name in names
            .iter()
            .filter(|n| n.ends_with(".xhtml") && !n.ends_with("nav.xhtml"))
        {
            zr.by_name(name)
                .unwrap()
                .read_to_string(&mut xhtml)
                .unwrap();
        }
        let escaped: Vec<String> = lines.iter().map(|l| escape_xml_text(l)).collect();
        let body = escaped.join("\n");
        assert!(
            xhtml.contains(&format!("<pre class=\"language-rust\">{body}</pre>")),
            "{xhtml}"
        );
        assert!(
            xhtml.contains(&format!("<blockquote>\n  <pre>{body}</pre>")),
            "{xhtml}"
        );
    }

    #[test]
    fn epub_preserves_container_prose_handles_empty_titles_vertical_rl_and_missing_assets() {
        let mut work = Work::default();
        work.metadata.title = "Vertical Container Book".into();
        work.metadata.language = Some("ja".into());
        work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
        work.source_page_direction = None;

        // PNG bytes stored under a mismatched mime to verify magic-byte canonicalization.
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(1, 1, image::Rgb([9, 8, 7])))
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode png");
        work.assets.insert("img-png", "image/jpeg", png);

        let ch = LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "   ".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Body text.".into())]),
                Block::Image {
                    asset_id: AssetId("img-png".into()),
                    alt: "Real".into(),
                    caption: None,
                },
                Block::Image {
                    asset_id: AssetId("missing-img".into()),
                    alt: "Gone".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        };
        let part = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Part epigraph.".into(),
            )])],
            children: vec![ch],
        };
        work.tree.push(part);
        work.next_node_id = Some(3);

        let project = Project::from_work(work);
        let exported = export_epub(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export epub");

        // Missing image emits structured ExportImageOmitted warning.
        assert!(exported.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ExportImageOmitted { asset_id }) if asset_id == "missing-img"
        )));

        let opf = read_zip_text(&exported.bytes, "OEBPS/content.opf");
        // VerticalRl with page_direction=None emits page-progression-direction="rtl".
        assert!(
            opf.contains("page-progression-direction=\"rtl\""),
            "expected rtl page progression for vertical-rl: {opf}"
        );
        // Sniffed PNG overrides wrong stored mime.
        assert!(
            opf.contains("href=\"images/img-0001.png\" media-type=\"image/png\""),
            "expected sniffed image/png in OPF manifest: {opf}"
        );

        let nav = read_zip_text(&exported.bytes, "OEBPS/nav.xhtml");
        // Nav heading localizes to the book's language (`目次` for `lang="ja"`).
        assert!(
            nav.contains("<h1>目次</h1>"),
            "expected localized nav heading in nav.xhtml: {nav}"
        );
        // Container with own prose gets a linked intro entry before child chapters.
        assert!(
            nav.contains("<a href=\"text/node-0001.xhtml\" epub:type=\"part\">Part I</a>"),
            "expected linked container intro in nav.xhtml: {nav}"
        );
        // Untitled chapter derives localized fallback label (`第1章` for `lang="ja"`), marked as
        // a fallback so an import keeps the chapter untitled.
        assert!(
            nav.contains("<a href=\"text/node-0002.xhtml\" class=\"quire-untitled\">第1章</a>"),
            "expected localized fallback title in nav.xhtml: {nav}"
        );

        let part_xhtml = read_zip_text(&exported.bytes, "OEBPS/text/node-0001.xhtml");
        assert!(part_xhtml.contains("Part epigraph."));
        let ch_xhtml = read_zip_text(&exported.bytes, "OEBPS/text/node-0002.xhtml");
        assert!(ch_xhtml.contains("<title>第1章</title>"));
        assert!(
            ch_xhtml
                .contains("<section epub:type=\"bodymatter chapter\" class=\"quire-untitled\">")
        );
        assert!(
            !ch_xhtml.contains("<h1 class=\"quire-chapter-title\">"),
            "untitled chapter must not bake display fallback into real <h1>: {ch_xhtml}"
        );
    }

    #[test]
    fn epub_aborts_immediately_when_chapter_xhtml_exceeds_budget() {
        let chapters: Vec<LiteraryNode> = (1u32..=20)
            .map(|i| LiteraryNode {
                id: NodeId(i),
                kind: NodeKind::Chapter,
                title: format!("Chapter {i}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                    "Chapter {i} prose: {}",
                    "sentence ".repeat(80)
                ))])],
                children: Vec::new(),
            })
            .collect();
        let mut work = Work::default();
        work.metadata.title = "Budget EPUB".into();
        work.tree = chapters;
        let project = Project::from_work(work);

        let err = export_epub_with_budget(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
            2048,
        )
        .expect_err("chapter XHTML exceeding budget must abort immediately");
        assert!(matches!(err, SessionError::ProjectArchiveFull { .. }));
    }

    #[test]
    fn epub_rtl_alignment_honors_source_page_dir_writing_mode_and_layout_overrides() {
        use crate::model::TextDirection;

        let make_single =
            |lang: Option<&str>, ppd: Option<PageDirection>, wm: Option<SourceWritingMode>| {
                let mut work = Work::default();
                work.metadata.title = "Direction Test".into();
                work.metadata.language = lang.map(str::to_string);
                work.source_page_direction = ppd;
                work.source_writing_mode = wm;
                work.tree.push(LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "One".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
                    children: Vec::new(),
                });
                Project::from_work(work)
            };

        // 1. source_page_direction = Rtl alone (source_writing_mode = None, untagged lang) puts the
        //    spine on the right with page-progression-direction="rtl". The text stays dir="ltr".
        let proj_ppd = make_single(None, Some(PageDirection::Rtl), None);
        let epub_ppd = export_epub(
            &proj_ppd,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export ppd rtl epub");
        assert!(
            read_zip_text(&epub_ppd.bytes, "OEBPS/content.opf")
                .contains("page-progression-direction=\"rtl\"")
        );
        for page in ["OEBPS/text/node-0001.xhtml", "OEBPS/nav.xhtml"] {
            assert!(read_zip_text(&epub_ppd.bytes, page).contains("dir=\"ltr\""));
        }

        // 2. source_writing_mode = HorizontalRtl (with source_page_direction = None)
        //    emits BOTH page-progression-direction="rtl" AND dir="rtl".
        let proj_hrtl = make_single(Some("ar"), None, Some(SourceWritingMode::HorizontalRtl));
        let epub_hrtl = export_epub(
            &proj_hrtl,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export horizontal rtl epub");
        assert!(
            read_zip_text(&epub_hrtl.bytes, "OEBPS/content.opf")
                .contains("page-progression-direction=\"rtl\"")
        );
        for page in ["OEBPS/text/node-0001.xhtml", "OEBPS/nav.xhtml"] {
            assert!(read_zip_text(&epub_hrtl.bytes, page).contains("dir=\"rtl\""));
        }

        // 3. source_writing_mode = VerticalRl keeps page-progression-direction="rtl" and
        //    vertical-rl CSS while keeping dir="ltr" (top-to-bottom inline progression).
        let proj_vrl = make_single(Some("ja"), None, Some(SourceWritingMode::VerticalRl));
        let epub_vrl = export_epub(
            &proj_vrl,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export vertical rl epub");
        assert!(
            read_zip_text(&epub_vrl.bytes, "OEBPS/content.opf")
                .contains("page-progression-direction=\"rtl\"")
        );
        assert!(
            read_zip_text(&epub_vrl.bytes, "OEBPS/style.css").contains("writing-mode: vertical-rl")
        );
        assert!(
            read_zip_text(&epub_vrl.bytes, "OEBPS/text/node-0001.xhtml").contains("dir=\"ltr\"")
        );

        // 4. Active layout page_direction / text_direction overrides propagate to EPUB RTL output.
        let mut proj_layout = make_single(Some("en"), None, None);
        proj_layout.volumes[0].layout.page_direction = PageDirection::Rtl;
        proj_layout.volumes[0].layout.text_direction = TextDirection::Rtl;
        let epub_layout = export_epub(
            &proj_layout,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .expect("export layout-rtl epub");
        assert!(
            read_zip_text(&epub_layout.bytes, "OEBPS/content.opf")
                .contains("page-progression-direction=\"rtl\"")
        );
        assert!(
            read_zip_text(&epub_layout.bytes, "OEBPS/text/node-0001.xhtml").contains("dir=\"rtl\"")
        );
    }

    #[test]
    fn epub_export_omits_synthetic_h1_for_untitled_chapters_and_localizes_nav_heading() {
        for (lang, expected_nav_h1) in [
            ("pt-BR", "Sumário"),
            ("es", "Índice"),
            ("fr", "Table des matières"),
            ("de", "Inhalt"),
            ("en", "Contents"),
        ] {
            let mut work = Work::default();
            work.metadata.title = "Round Trip Book".into();
            work.metadata.language = Some(lang.into());
            work.tree = vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: String::new(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Opening body.".into())])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Real Title".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Second body.".into())])],
                    children: Vec::new(),
                },
            ];
            let project = Project::from_work(work);
            let exported = export_epub(
                &project,
                &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
            )
            .expect("export epub");
            let nav = read_zip_text(&exported.bytes, "OEBPS/nav.xhtml");
            assert!(
                nav.contains(&format!("<h1>{expected_nav_h1}</h1>")),
                "lang={lang} nav:\n{nav}"
            );
            let ch1 = read_zip_text(&exported.bytes, "OEBPS/text/node-0001.xhtml");
            assert!(
                !ch1.contains("<h1 class=\"quire-chapter-title\">"),
                "untitled chapter must not write display fallback into real <h1>: {ch1}"
            );
            let ch2 = read_zip_text(&exported.bytes, "OEBPS/text/node-0002.xhtml");
            assert!(
                ch2.contains("<h1 class=\"quire-chapter-title\">Real Title</h1>"),
                "titled chapter keeps its real <h1>: {ch2}"
            );
        }
    }
}

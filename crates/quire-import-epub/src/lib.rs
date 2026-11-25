use std::collections::HashMap;
use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
};

/// Per-entry decompressed byte limit inside an EPUB (64 MiB).
const MAX_EPUB_ENTRY_BYTES: usize = 64 * 1024 * 1024;
/// Aggregate decompressed byte budget across an entire EPUB (256 MiB).
const MAX_EPUB_TOTAL_BYTES: usize = 256 * 1024 * 1024;

struct ZipBudget {
    remaining_total: usize,
}

impl ZipBudget {
    fn new() -> Self {
        Self {
            remaining_total: MAX_EPUB_TOTAL_BYTES,
        }
    }
}

/// v1 EPUB importer (supports EPUB 2 NCX and EPUB 3 Nav, per-file chapters and fragment-split multi-chapter XHTML).
pub struct EpubImporter;

impl Importer for EpubImporter {
    fn format_id(&self) -> &'static str {
        "epub"
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        let is_zip = head.len() >= 4 && &head[..4] == b"PK\x03\x04";
        is_zip && filename.to_ascii_lowercase().ends_with(".epub")
    }

    fn import(&self, bytes: &[u8]) -> Result<Work, ImportError> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        let mut budget = ZipBudget::new();

        let opf_path = parse_container_opf_path(&mut archive, &mut budget)?;
        let opf_dir = parent_dir(&opf_path);
        let opf_xml = read_zip_string(&mut archive, &opf_path, &mut budget)?;
        let opf = parse_opf(&opf_xml, &opf_dir)?;

        let toc_entries = load_toc(&mut archive, &opf, &mut budget);
        let mut toc_by_file: HashMap<String, Vec<TocEntry>> = HashMap::new();
        for entry in toc_entries {
            toc_by_file
                .entry(entry.file_path.clone())
                .or_default()
                .push(entry);
        }

        let mut work = Work {
            metadata: opf.metadata,
            tree: Vec::new(),
            assets: Default::default(),
        };

        let mut next_node_id = 1u32;
        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut raw_buf = Vec::with_capacity(32 * 1024);

        for idref in &opf.spine {
            let Some(item) = opf.manifest.get(idref) else {
                return Err(ImportError::InvalidStructure(format!(
                    "spine references unknown manifest idref '{idref}'"
                )));
            };
            if !is_xhtml_media_type(&item.media_type) {
                continue;
            }

            raw_buf.clear();
            read_zip_into(&mut archive, &item.path, &mut raw_buf, &mut budget)?;
            let xhtml = String::from_utf8_lossy(&raw_buf);
            let file_dir = parent_dir(&item.path);
            let file_toc = toc_by_file.get(&item.path);

            let frag_splits: HashMap<&str, &str> = file_toc
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|e| {
                            e.fragment
                                .as_deref()
                                .filter(|f| !f.is_empty())
                                .map(|f| (f, e.label.as_str()))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let has_unfragmented_toc = file_toc.is_some_and(|entries| {
                entries
                    .iter()
                    .any(|e| e.fragment.as_deref().is_none_or(|f| f.is_empty()))
            });
            let use_fragment_splits =
                frag_splits.len() >= 2 || (!frag_splits.is_empty() && !has_unfragmented_toc);
            let default_title = file_toc
                .and_then(|v| v.first())
                .map(|e| e.label.clone())
                .unwrap_or_default();

            let sections = parse_xhtml_sections(
                &xhtml,
                &item.path,
                &file_dir,
                &default_title,
                if use_fragment_splits {
                    Some(&frag_splits)
                } else {
                    None
                },
                &mut archive,
                &mut budget,
                &opf.manifest_by_path,
                &mut work.assets,
                &mut seen_assets,
            )?;

            for (sec_idx, sec) in sections.into_iter().enumerate() {
                if sec.blocks.is_empty() && sec.title.is_empty() {
                    continue;
                }
                if sec.is_continuation
                    && sec_idx == 0
                    && let Some(prev) = work.tree.last_mut()
                    && prev.kind == NodeKind::Chapter
                {
                    prev.blocks.extend(sec.blocks);
                    continue;
                }
                let title = if !sec.title.is_empty() {
                    sec.title
                } else {
                    file_stem(&item.path)
                };
                let kind = if sec.is_lightbox_wrapper {
                    NodeKind::BackMatter
                } else {
                    classify_node(&item.path, &title, sec_idx == 0 && work.tree.is_empty())
                };
                let blocks = strip_duplicate_leading_heading(sec.blocks, &title);

                work.tree.push(LiteraryNode {
                    id: NodeId(next_node_id),
                    kind,
                    title,
                    blocks,
                    children: Vec::new(),
                });
                next_node_id += 1;
            }
        }

        if work.metadata.title.is_empty() {
            work.metadata.title = "Untitled".to_string();
        }

        Ok(work)
    }
}

#[derive(Debug)]
struct ManifestItem {
    path: String,
    media_type: String,
}

struct OpfData {
    metadata: WorkMetadata,
    manifest: HashMap<String, ManifestItem>,
    manifest_by_path: HashMap<String, String>,
    spine: Vec<String>,
    toc_id: Option<String>,
    nav_path: Option<String>,
}

#[derive(Debug, Clone)]
struct TocEntry {
    label: String,
    file_path: String,
    fragment: Option<String>,
}

struct ParsedSection {
    title: String,
    blocks: Vec<Block>,
    is_continuation: bool,
    is_lightbox_wrapper: bool,
}

fn parse_container_opf_path<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    budget: &mut ZipBudget,
) -> Result<String, ImportError> {
    let xml = read_zip_string(archive, "META-INF/container.xml", budget)?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local_name(e.name().as_ref()) == "rootfile" =>
            {
                if let Some(path) = attr_value(&e, "full-path") {
                    return Ok(normalize_path(&path));
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format!("container.xml: {e}"))),
            _ => {}
        }
    }
    Err(ImportError::InvalidStructure(
        "META-INF/container.xml missing rootfile full-path".into(),
    ))
}

fn parse_opf(xml: &str, opf_dir: &str) -> Result<OpfData, ImportError> {
    let mut reader = Reader::from_str(xml);

    let mut metadata = WorkMetadata::default();
    let mut manifest = HashMap::new();
    let mut manifest_by_path = HashMap::new();
    let mut spine = Vec::new();
    let mut toc_id = None;
    let mut nav_path = None;

    let mut in_metadata = false;
    let mut current_meta_tag: Option<String> = None;
    let mut meta_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                match tag {
                    "metadata" => in_metadata = true,
                    "spine" => toc_id = attr_value(&e, "toc"),
                    "item" => register_manifest_item(
                        &e,
                        opf_dir,
                        &mut manifest,
                        &mut manifest_by_path,
                        &mut nav_path,
                    ),
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            spine.push(idref);
                        }
                    }
                    _ if in_metadata => {
                        current_meta_tag = Some(tag.to_string());
                        meta_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                "item" => register_manifest_item(
                    &e,
                    opf_dir,
                    &mut manifest,
                    &mut manifest_by_path,
                    &mut nav_path,
                ),
                "itemref" => {
                    if let Some(idref) = attr_value(&e, "idref") {
                        spine.push(idref);
                    }
                }
                _ => {}
            },
            Ok(Event::Text(e)) if current_meta_tag.is_some() => {
                meta_text.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(e)) if current_meta_tag.is_some() => {
                push_entity_ref(e.as_ref(), &mut meta_text);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "metadata" {
                    in_metadata = false;
                } else if current_meta_tag.as_deref() == Some(tag) {
                    let val = collapse_ws(&meta_text);
                    if !val.is_empty() {
                        match tag {
                            "title" if metadata.title.is_empty() => metadata.title = val,
                            "creator" => metadata.authors.push(val),
                            "language" if metadata.language.is_none() => {
                                metadata.language = Some(val);
                            }
                            "identifier" if metadata.identifier.is_none() => {
                                metadata.identifier = Some(val);
                            }
                            _ => {}
                        }
                    }
                    current_meta_tag = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format!("OPF: {e}"))),
            _ => {}
        }
    }

    Ok(OpfData {
        metadata,
        manifest,
        manifest_by_path,
        spine,
        toc_id,
        nav_path,
    })
}

fn register_manifest_item(
    e: &BytesStart<'_>,
    opf_dir: &str,
    manifest: &mut HashMap<String, ManifestItem>,
    manifest_by_path: &mut HashMap<String, String>,
    nav_path: &mut Option<String>,
) {
    let Some(id) = attr_value(e, "id") else {
        return;
    };
    let Some(href) = attr_value(e, "href") else {
        return;
    };
    let media_type = attr_value(e, "media-type").unwrap_or_default();
    let properties = attr_value(e, "properties").unwrap_or_default();
    let path = resolve_path(opf_dir, &href);

    if properties.split_whitespace().any(|p| p == "nav") {
        *nav_path = Some(path.clone());
    }
    manifest_by_path.insert(path.clone(), media_type.clone());
    manifest.insert(id, ManifestItem { path, media_type });
}

fn load_toc<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    opf: &OpfData,
    budget: &mut ZipBudget,
) -> Vec<TocEntry> {
    let ncx_path = opf
        .toc_id
        .as_deref()
        .and_then(|id| opf.manifest.get(id))
        .map(|m| m.path.clone())
        .or_else(|| {
            opf.manifest
                .values()
                .find(|m| m.media_type == "application/x-dtbncx+xml")
                .map(|m| m.path.clone())
        });

    if let Some(path) = ncx_path
        && let Ok(xml) = read_zip_string(archive, &path, budget)
    {
        let entries = parse_ncx(&xml, &parent_dir(&path));
        if !entries.is_empty() {
            return entries;
        }
    }

    if let Some(path) = &opf.nav_path
        && let Ok(xml) = read_zip_string(archive, path, budget)
    {
        return parse_epub3_nav(&xml, &parent_dir(path));
    }

    Vec::new()
}

fn parse_ncx(xml: &str, ncx_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();

    let mut in_nav_map = false;
    let mut in_text = false;
    let mut cur_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => cur_label.clear(),
                    "text" if in_nav_map => in_text = true,
                    "content" if in_nav_map => {
                        if let Some(src) = attr_value(&e, "src") {
                            push_toc_href(&mut entries, ncx_dir, &cur_label, &src);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if in_nav_map => {
                let name = e.name();
                if local_name(name.as_ref()) == "content"
                    && let Some(src) = attr_value(&e, "src")
                {
                    push_toc_href(&mut entries, ncx_dir, &cur_label, &src);
                }
            }
            Ok(Event::Text(e)) if in_nav_map && in_text => cur_label.push_str(e.as_ref()),
            Ok(Event::GeneralRef(e)) if in_nav_map && in_text => {
                push_entity_ref(e.as_ref(), &mut cur_label);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => break,
                    "text" => in_text = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    entries
}

fn parse_epub3_nav(xml: &str, nav_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut entries = Vec::new();

    let mut in_toc_nav = false;
    let mut cur_href: Option<String> = None;
    let mut cur_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "nav" {
                    let is_toc = attr_value(&e, "type")
                        .or_else(|| attr_value(&e, "epub:type"))
                        .map(|v| v.contains("toc"))
                        .unwrap_or(false);
                    if is_toc {
                        in_toc_nav = true;
                    }
                } else if in_toc_nav && tag == "a" {
                    cur_href = attr_value(&e, "href");
                    cur_label.clear();
                }
            }
            Ok(Event::Text(e)) if cur_href.is_some() => cur_label.push_str(e.as_ref()),
            Ok(Event::GeneralRef(e)) if cur_href.is_some() => {
                push_entity_ref(e.as_ref(), &mut cur_label);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "nav" && in_toc_nav {
                    break;
                } else if tag == "a"
                    && let Some(href) = cur_href.take()
                {
                    push_toc_href(&mut entries, nav_dir, &cur_label, &href);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    entries
}

fn push_toc_href(entries: &mut Vec<TocEntry>, base_dir: &str, raw_label: &str, raw_href: &str) {
    let (file_part, frag) = match raw_href.split_once('#') {
        Some((f, id)) => (f, Some(id.to_string())),
        None => (raw_href, None),
    };
    let file_path = resolve_path(base_dir, &percent_decode(file_part));
    let label = collapse_ws(raw_label);
    if !file_path.is_empty() {
        entries.push(TocEntry {
            label,
            file_path,
            fragment: frag,
        });
    }
}

/// Pre-scans an XHTML document for EPUB3 footnote/endnote `<aside>` definitions keyed by `id`
/// so `epub:type="noteref"` links can resolve them cleanly into `Inline::Footnote(...)`.
fn collect_footnote_defs(xhtml: &str) -> HashMap<String, Vec<Inline>> {
    let mut defs: HashMap<String, Vec<Inline>> = HashMap::new();
    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut active_id: Option<String> = None;
    let mut depth: usize = 0;
    let mut buf: Vec<Inline> = Vec::new();
    let mut em_depth = 0usize;
    let mut strong_depth = 0usize;
    let mut sup_depth = 0usize;
    let mut sub_depth = 0usize;
    let mut skip_backlink_depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if active_id.is_none() {
                    if is_footnote_container(&tag, &e)
                        && let Some(id) = attr_value(&e, "id")
                        && !id.is_empty()
                    {
                        active_id = Some(id);
                        depth = 1;
                        buf.clear();
                        em_depth = 0;
                        strong_depth = 0;
                        sup_depth = 0;
                        sub_depth = 0;
                        skip_backlink_depth = 0;
                    }
                } else {
                    depth += 1;
                    if skip_backlink_depth > 0
                        || (tag == "a"
                            && attr_value(&e, "role")
                                .as_deref()
                                .is_some_and(|r| r.contains("doc-backlink")))
                    {
                        skip_backlink_depth += 1;
                    } else {
                        match tag.as_str() {
                            "em" | "i" => em_depth += 1,
                            "strong" | "b" => strong_depth += 1,
                            "sup" => sup_depth += 1,
                            "sub" => sub_depth += 1,
                            "br" => buf.push(Inline::LineBreak),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Event::Text(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                push_styled_text(
                    &mut buf,
                    e.as_ref(),
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                );
            }
            Ok(Event::GeneralRef(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                let mut decoded = String::new();
                push_entity_ref(e.as_ref(), &mut decoded);
                push_styled_text(
                    &mut buf,
                    &decoded,
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                );
            }
            Ok(Event::End(e)) if active_id.is_some() => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if skip_backlink_depth > 0 {
                    skip_backlink_depth -= 1;
                } else {
                    match tag.as_str() {
                        "em" | "i" => em_depth = em_depth.saturating_sub(1),
                        "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                        "sup" => sup_depth = sup_depth.saturating_sub(1),
                        "sub" => sub_depth = sub_depth.saturating_sub(1),
                        _ => {}
                    }
                }
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(id) = active_id.take()
                {
                    let cleaned = normalize_inlines(std::mem::take(&mut buf));
                    if !cleaned.is_empty() {
                        defs.insert(id, cleaned);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    defs
}

fn is_footnote_container(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "aside" | "div" | "section" | "li" | "p") {
        return false;
    }
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype
        .split_whitespace()
        .any(|t| matches!(t, "footnote" | "endnote" | "rearnote" | "note"))
        || matches!(role.as_str(), "doc-footnote" | "doc-endnote")
}

fn is_noteref_anchor(e: &BytesStart<'_>) -> bool {
    let etype = attr_value(e, "type")
        .or_else(|| attr_value(e, "epub:type"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = attr_value(e, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();
    etype.split_whitespace().any(|t| t == "noteref") || role == "doc-noteref"
}

fn is_pg_boilerplate_header(tag: &str, e: &BytesStart<'_>) -> bool {
    if !matches!(tag, "header" | "section") {
        return false;
    }
    let id = attr_value(e, "id").unwrap_or_default().to_ascii_lowercase();
    let class = attr_value(e, "class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    id == "pg-header" || (class.contains("pg-boilerplate") && class.contains("pgheader"))
}

#[allow(clippy::too_many_arguments)]
fn parse_xhtml_sections<R: Read + std::io::Seek>(
    xhtml: &str,
    source_path: &str,
    file_dir: &str,
    default_title: &str,
    fragment_splits: Option<&HashMap<&str, &str>>,
    archive: &mut ZipArchive<R>,
    budget: &mut ZipBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
) -> Result<Vec<ParsedSection>, ImportError> {
    let footnote_defs = collect_footnote_defs(xhtml);
    let mut referenced_footnotes: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut sections: Vec<ParsedSection> = Vec::new();
    // When splitting a multi-chapter XHTML file by TOC fragment anchors, blocks appearing
    // BEFORE the first anchor belong to the preceding chapter (continuation), not the first anchor's title.
    let mut cur_title = if fragment_splits.is_some() {
        String::new()
    } else {
        default_title.to_string()
    };
    let mut cur_is_continuation = fragment_splits.is_some();
    let mut matched_any_fragment = false;
    let mut cur_blocks: Vec<Block> = Vec::new();
    let mut html_title = String::new();
    let mut is_cover_page = source_path.to_ascii_lowercase().contains("cover");
    let mut is_lightbox_wrapper = source_path.to_ascii_lowercase().contains(".wrap-");

    let mut in_head = false;
    let mut in_title = false;
    let mut skip_depth: usize = 0;
    let mut footnote_aside_depth: usize = 0;
    let mut noteref_depth: usize = 0;
    let mut pg_header_depth: usize = 0;
    let mut in_blockquote = false;
    let mut quote_blocks: Vec<Block> = Vec::new();

    let mut in_list: Option<bool> = None;
    let mut list_items: Vec<Vec<Inline>> = Vec::new();
    let mut in_list_item = false;
    let mut list_item_inlines: Vec<Inline> = Vec::new();

    let mut table_depth: usize = 0;
    let mut table_headers: Vec<Vec<Inline>> = Vec::new();
    let mut table_rows: Vec<Vec<Vec<Inline>>> = Vec::new();
    let mut cur_row: Vec<Vec<Inline>> = Vec::new();
    let mut cur_row_is_header = false;
    let mut in_cell = false;
    let mut cell_inlines: Vec<Inline> = Vec::new();

    let mut active_heading: Option<u8> = None;
    let mut active_para = false;
    let mut inlines: Vec<Inline> = Vec::new();
    let mut em_depth: usize = 0;
    let mut strong_depth: usize = 0;
    let mut sup_depth: usize = 0;
    let mut sub_depth: usize = 0;

    let flush_text_block = |active_heading: &mut Option<u8>,
                            active_para: &mut bool,
                            inlines: &mut Vec<Inline>,
                            in_blockquote: bool,
                            quote_blocks: &mut Vec<Block>,
                            cur_blocks: &mut Vec<Block>| {
        let target = if in_blockquote {
            quote_blocks
        } else {
            cur_blocks
        };
        if let Some(level) = active_heading.take() {
            let cleaned = normalize_inlines(std::mem::take(inlines));
            if !cleaned.is_empty() {
                target.push(Block::Heading {
                    level,
                    content: cleaned,
                });
            }
        } else if *active_para {
            *active_para = false;
            let cleaned = normalize_inlines(std::mem::take(inlines));
            if !cleaned.is_empty() {
                let mut plain = String::new();
                for i in &cleaned {
                    i.plain_text(&mut plain);
                }
                if is_text_scene_break(&plain) {
                    target.push(Block::SceneBreak);
                } else {
                    target.push(Block::Paragraph(cleaned));
                }
            }
        } else {
            inlines.clear();
        }
    };

    let flush_list = |in_list: &mut Option<bool>,
                      in_list_item: &mut bool,
                      list_item_inlines: &mut Vec<Inline>,
                      list_items: &mut Vec<Vec<Inline>>,
                      in_blockquote: bool,
                      quote_blocks: &mut Vec<Block>,
                      cur_blocks: &mut Vec<Block>| {
        if *in_list_item {
            *in_list_item = false;
            let cleaned = normalize_inlines(std::mem::take(list_item_inlines));
            if !cleaned.is_empty() {
                list_items.push(cleaned);
            }
        }
        if let Some(ordered) = in_list.take() {
            let items = std::mem::take(list_items);
            if !items.is_empty() {
                let target = if in_blockquote {
                    quote_blocks
                } else {
                    cur_blocks
                };
                target.push(Block::List { ordered, items });
            }
        }
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if tag == "head" {
                    in_head = true;
                    continue;
                }
                if tag == "title" && in_head {
                    in_title = true;
                    continue;
                }
                if matches!(tag.as_str(), "script" | "style") {
                    skip_depth += 1;
                    continue;
                }
                if in_head || skip_depth > 0 {
                    continue;
                }
                if footnote_aside_depth > 0 {
                    footnote_aside_depth += 1;
                    continue;
                }
                if noteref_depth > 0 {
                    noteref_depth += 1;
                    continue;
                }

                if tag == "body" {
                    let cls = attr_value(&e, "class")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let et = attr_value(&e, "type")
                        .or_else(|| attr_value(&e, "epub:type"))
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if cls.contains("cover") || et.contains("cover") {
                        is_cover_page = true;
                    }
                }

                // Skip footnote definition containers from body flow (they are emitted inline at their noteref).
                if is_footnote_container(&tag, &e)
                    && let Some(id) = attr_value(&e, "id")
                    && footnote_defs.contains_key(&id)
                {
                    footnote_aside_depth = 1;
                    continue;
                }

                // Isolate Project Gutenberg `<header class="pg-boilerplate pgheader" id="pg-header">`
                // into its own dedicated section so real series/half-title text right after it is never dropped.
                if pg_header_depth > 0 {
                    pg_header_depth += 1;
                } else if is_pg_boilerplate_header(&tag, &e) {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    if !cur_blocks.is_empty() {
                        sections.push(ParsedSection {
                            title: std::mem::take(&mut cur_title),
                            blocks: std::mem::take(&mut cur_blocks),
                            is_continuation: cur_is_continuation,
                            is_lightbox_wrapper: false,
                        });
                    }
                    cur_title = "Project Gutenberg Header".to_string();
                    cur_is_continuation = false;
                    pg_header_depth = 1;
                }

                if let Some(splits) = fragment_splits
                    && let Some(id_val) = attr_value(&e, "id")
                    && let Some(&new_title) = splits.get(id_val.as_str())
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    if !cur_blocks.is_empty() {
                        sections.push(ParsedSection {
                            title: std::mem::take(&mut cur_title),
                            blocks: std::mem::take(&mut cur_blocks),
                            is_continuation: cur_is_continuation,
                            is_lightbox_wrapper: false,
                        });
                    }
                    cur_title = new_title.to_string();
                    cur_is_continuation = false;
                    matched_any_fragment = true;
                }

                match tag.as_str() {
                    "a" => {
                        if let Some(href) = attr_value(&e, "href")
                            && let Some((_, frag)) = href.split_once('#')
                            && !frag.is_empty()
                            && let Some(fn_inlines) = footnote_defs.get(frag)
                            && (is_noteref_anchor(&e) || !fn_inlines.is_empty())
                        {
                            referenced_footnotes.insert(frag.to_string());
                            let target_inlines = if in_cell {
                                &mut cell_inlines
                            } else if in_list_item {
                                &mut list_item_inlines
                            } else {
                                if !active_para && active_heading.is_none() {
                                    active_para = true;
                                }
                                &mut inlines
                            };
                            target_inlines.push(Inline::Footnote(fn_inlines.clone()));
                            noteref_depth = 1;
                            continue;
                        }
                    }
                    "table" => {
                        if table_depth == 0 {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                            flush_list(
                                &mut in_list,
                                &mut in_list_item,
                                &mut list_item_inlines,
                                &mut list_items,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                            table_headers.clear();
                            table_rows.clear();
                            cur_row.clear();
                            cur_row_is_header = false;
                            in_cell = false;
                            cell_inlines.clear();
                        }
                        table_depth += 1;
                    }
                    "tr" if table_depth == 1 => {
                        cur_row.clear();
                        cur_row_is_header = false;
                    }
                    "th" if table_depth == 1 => {
                        cur_row_is_header = true;
                        in_cell = true;
                        cell_inlines.clear();
                    }
                    "td" if table_depth == 1 => {
                        in_cell = true;
                        cell_inlines.clear();
                    }
                    "ol" | "ul" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        in_list = Some(tag == "ol");
                    }
                    "li" if table_depth == 0 => {
                        if in_list.is_some() {
                            if in_list_item {
                                let cleaned =
                                    normalize_inlines(std::mem::take(&mut list_item_inlines));
                                if !cleaned.is_empty() {
                                    list_items.push(cleaned);
                                }
                            }
                            in_list_item = true;
                            list_item_inlines.clear();
                        } else {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                            active_para = true;
                        }
                    }
                    "p" if table_depth == 0 => {
                        if !in_list_item {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                            active_para = true;
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        let lvl = tag.as_bytes()[1].saturating_sub(b'0').clamp(1, 6);
                        active_heading = Some(lvl);
                    }
                    "blockquote" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        in_blockquote = true;
                    }
                    "em" | "i" => em_depth += 1,
                    "strong" | "b" => strong_depth += 1,
                    "sup" => sup_depth += 1,
                    "sub" => sub_depth += 1,
                    "hr" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        cur_blocks.push(Block::SceneBreak);
                    }
                    "br" => {
                        if in_cell {
                            cell_inlines.push(Inline::LineBreak);
                        } else if in_list_item {
                            list_item_inlines.push(Inline::LineBreak);
                        } else if active_para || active_heading.is_some() {
                            inlines.push(Inline::LineBreak);
                        }
                    }
                    "img" | "image" => {
                        if attr_value(&e, "class")
                            .as_deref()
                            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
                        {
                            is_lightbox_wrapper = true;
                        }
                        maybe_push_image(
                            &e,
                            file_dir,
                            archive,
                            budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            &mut cur_blocks,
                        )?;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_head || skip_depth > 0 || footnote_aside_depth > 0 || noteref_depth > 0 {
                    continue;
                }
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if let Some(splits) = fragment_splits
                    && let Some(id_val) = attr_value(&e, "id")
                    && let Some(&new_title) = splits.get(id_val.as_str())
                {
                    flush_text_block(
                        &mut active_heading,
                        &mut active_para,
                        &mut inlines,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    flush_list(
                        &mut in_list,
                        &mut in_list_item,
                        &mut list_item_inlines,
                        &mut list_items,
                        in_blockquote,
                        &mut quote_blocks,
                        &mut cur_blocks,
                    );
                    if !cur_blocks.is_empty() {
                        sections.push(ParsedSection {
                            title: std::mem::take(&mut cur_title),
                            blocks: std::mem::take(&mut cur_blocks),
                            is_continuation: cur_is_continuation,
                            is_lightbox_wrapper: false,
                        });
                    }
                    cur_title = new_title.to_string();
                    cur_is_continuation = false;
                    matched_any_fragment = true;
                }

                match tag.as_str() {
                    "br" => {
                        if in_cell {
                            cell_inlines.push(Inline::LineBreak);
                        } else if in_list_item {
                            list_item_inlines.push(Inline::LineBreak);
                        } else if active_para || active_heading.is_some() {
                            inlines.push(Inline::LineBreak);
                        }
                    }
                    "hr" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        cur_blocks.push(Block::SceneBreak);
                    }
                    "img" | "image" => {
                        if attr_value(&e, "class")
                            .as_deref()
                            .is_some_and(|c| c.contains("x-ebookmaker-wrapper"))
                        {
                            is_lightbox_wrapper = true;
                        }
                        maybe_push_image(
                            &e,
                            file_dir,
                            archive,
                            budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            &mut cur_blocks,
                        )?;
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) => {
                let txt = e.as_ref();
                if in_title {
                    html_title.push_str(txt);
                } else if !in_head
                    && skip_depth == 0
                    && footnote_aside_depth == 0
                    && noteref_depth == 0
                {
                    if in_cell {
                        push_styled_text(
                            &mut cell_inlines,
                            txt,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                        );
                    } else if in_list_item {
                        push_styled_text(
                            &mut list_item_inlines,
                            txt,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                        );
                    } else if table_depth == 0 {
                        if !active_para && active_heading.is_none() && !txt.trim().is_empty() {
                            active_para = true;
                        }
                        if active_para || active_heading.is_some() {
                            push_styled_text(
                                &mut inlines,
                                txt,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                            );
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(e)) => {
                let mut decoded = String::new();
                push_entity_ref(e.as_ref(), &mut decoded);
                if in_title {
                    html_title.push_str(&decoded);
                } else if !in_head
                    && skip_depth == 0
                    && footnote_aside_depth == 0
                    && noteref_depth == 0
                {
                    if in_cell {
                        push_styled_text(
                            &mut cell_inlines,
                            &decoded,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                        );
                    } else if in_list_item {
                        push_styled_text(
                            &mut list_item_inlines,
                            &decoded,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                        );
                    } else if table_depth == 0 && (active_para || active_heading.is_some()) {
                        push_styled_text(
                            &mut inlines,
                            &decoded,
                            em_depth,
                            strong_depth,
                            sup_depth,
                            sub_depth,
                        );
                    }
                }
            }
            Ok(Event::End(e)) => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if tag == "head" {
                    in_head = false;
                    continue;
                }
                if tag == "title" {
                    in_title = false;
                    continue;
                }
                if matches!(tag.as_str(), "script" | "style") {
                    skip_depth = skip_depth.saturating_sub(1);
                    continue;
                }
                if footnote_aside_depth > 0 {
                    footnote_aside_depth -= 1;
                    continue;
                }
                if noteref_depth > 0 {
                    noteref_depth -= 1;
                    continue;
                }

                match tag.as_str() {
                    "td" | "th" if table_depth == 1 => {
                        if in_cell {
                            in_cell = false;
                            cur_row.push(normalize_inlines(std::mem::take(&mut cell_inlines)));
                        }
                    }
                    "tr" if table_depth == 1 => {
                        if in_cell {
                            in_cell = false;
                            cur_row.push(normalize_inlines(std::mem::take(&mut cell_inlines)));
                        }
                        let has_text = cur_row.iter().any(|c| !c.is_empty());
                        if has_text {
                            if cur_row_is_header
                                && table_headers.is_empty()
                                && table_rows.is_empty()
                            {
                                table_headers = std::mem::take(&mut cur_row);
                            } else {
                                table_rows.push(std::mem::take(&mut cur_row));
                            }
                        } else {
                            cur_row.clear();
                        }
                    }
                    "table" => {
                        if table_depth == 1 && (!table_headers.is_empty() || !table_rows.is_empty())
                        {
                            let target = if in_blockquote {
                                &mut quote_blocks
                            } else {
                                &mut cur_blocks
                            };
                            target.push(Block::Table {
                                headers: std::mem::take(&mut table_headers),
                                rows: std::mem::take(&mut table_rows),
                            });
                        }
                        table_depth = table_depth.saturating_sub(1);
                    }
                    "li" if table_depth == 0 => {
                        if in_list_item {
                            in_list_item = false;
                            let cleaned = normalize_inlines(std::mem::take(&mut list_item_inlines));
                            if !cleaned.is_empty() {
                                list_items.push(cleaned);
                            }
                        } else {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                        }
                    }
                    "ol" | "ul" if table_depth == 0 => {
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                    }
                    "p" if table_depth == 0 => {
                        if !in_list_item {
                            flush_text_block(
                                &mut active_heading,
                                &mut active_para,
                                &mut inlines,
                                in_blockquote,
                                &mut quote_blocks,
                                &mut cur_blocks,
                            );
                        }
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                    }
                    "blockquote" if table_depth == 0 => {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        in_blockquote = false;
                        if !quote_blocks.is_empty() {
                            cur_blocks.push(Block::BlockQuote(std::mem::take(&mut quote_blocks)));
                        }
                    }
                    "em" | "i" => em_depth = em_depth.saturating_sub(1),
                    "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                    "sup" => sup_depth = sup_depth.saturating_sub(1),
                    "sub" => sub_depth = sub_depth.saturating_sub(1),
                    _ => {}
                }

                if pg_header_depth > 0 {
                    pg_header_depth -= 1;
                    if pg_header_depth == 0 {
                        flush_text_block(
                            &mut active_heading,
                            &mut active_para,
                            &mut inlines,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        flush_list(
                            &mut in_list,
                            &mut in_list_item,
                            &mut list_item_inlines,
                            &mut list_items,
                            in_blockquote,
                            &mut quote_blocks,
                            &mut cur_blocks,
                        );
                        if !cur_blocks.is_empty() {
                            sections.push(ParsedSection {
                                title: std::mem::take(&mut cur_title),
                                blocks: std::mem::take(&mut cur_blocks),
                                is_continuation: false,
                                is_lightbox_wrapper: false,
                            });
                        }
                        cur_title = "Half Title".to_string();
                        cur_is_continuation = false;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format!("{source_path}: {err}")));
            }
            _ => {}
        }
    }

    flush_text_block(
        &mut active_heading,
        &mut active_para,
        &mut inlines,
        in_blockquote,
        &mut quote_blocks,
        &mut cur_blocks,
    );
    flush_list(
        &mut in_list,
        &mut in_list_item,
        &mut list_item_inlines,
        &mut list_items,
        in_blockquote,
        &mut quote_blocks,
        &mut cur_blocks,
    );

    // Preserve any unreferenced footnote definitions at chapter end so zero content is silently dropped.
    if footnote_defs.len() > referenced_footnotes.len() {
        let mut unref: Vec<(&String, &Vec<Inline>)> = footnote_defs
            .iter()
            .filter(|(id, _)| !referenced_footnotes.contains(*id))
            .collect();
        unref.sort_by_key(|(id, _)| id.as_str());
        for (_, note_inlines) in unref {
            cur_blocks.push(Block::Paragraph(note_inlines.clone()));
        }
    }

    // Strip trivial "back" navigation link from Gutenberg click-to-zoom lightbox image wrappers
    // and never let them inherit a bogus `<title>` such as "THE FULL PROJECT GUTENBERG LICENSE".
    let is_image_plus_back = is_lightbox_wrapper
        || (cur_blocks.len() == 2
            && matches!(cur_blocks[0], Block::Image { .. })
            && cur_blocks[1]
                .plain_text()
                .trim()
                .eq_ignore_ascii_case("back"));
    if is_image_plus_back {
        is_lightbox_wrapper = true;
        cur_blocks.retain(|b| !b.plain_text().trim().eq_ignore_ascii_case("back"));
    }

    let cleaned_html_title = collapse_ws(&html_title);
    let trimmed_html_title = cleaned_html_title
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”'))
        .to_string();
    if trimmed_html_title.eq_ignore_ascii_case("cover")
        || trimmed_html_title.eq_ignore_ascii_case("cover page")
    {
        is_cover_page = true;
    }

    if is_cover_page && cur_title.is_empty() {
        cur_title = "Cover".to_string();
    } else if is_lightbox_wrapper {
        let stem = cur_blocks
            .iter()
            .find_map(|b| match b {
                Block::Image { alt, asset_id, .. } => {
                    let a = collapse_ws(alt);
                    if !a.is_empty() {
                        Some(a)
                    } else {
                        Some(file_stem(&asset_id.0))
                    }
                }
                _ => None,
            })
            .unwrap_or_else(|| file_stem(source_path));
        cur_title = format!("Image Wrapper: {stem}");
    } else if cur_title.is_empty() && !cur_is_continuation {
        let is_image_only_plate =
            !cur_blocks.is_empty() && cur_blocks.iter().all(|b| matches!(b, Block::Image { .. }));
        if is_image_only_plate {
            if let Some(Block::Image { alt, asset_id, .. }) = cur_blocks.first() {
                let alt_clean = collapse_ws(alt);
                cur_title = if !alt_clean.is_empty() {
                    alt_clean
                } else {
                    file_stem(&asset_id.0)
                };
            }
        } else if !cleaned_html_title.is_empty() {
            cur_title = cleaned_html_title;
        }
    }
    // If no TOC fragment anchor ever matched in this file, treat it as a normal standalone section
    // rather than silently appending it as a continuation of the previous chapter.
    if cur_is_continuation && !matched_any_fragment {
        cur_is_continuation = false;
        if cur_title.is_empty() && !default_title.is_empty() {
            cur_title = default_title.to_string();
        }
    }

    if !cur_blocks.is_empty() || !cur_title.is_empty() {
        sections.push(ParsedSection {
            title: cur_title,
            blocks: cur_blocks,
            is_continuation: cur_is_continuation,
            is_lightbox_wrapper,
        });
    }

    Ok(sections)
}

#[allow(clippy::too_many_arguments)]
fn maybe_push_image<R: Read + std::io::Seek>(
    e: &BytesStart<'_>,
    file_dir: &str,
    archive: &mut ZipArchive<R>,
    budget: &mut ZipBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    blocks: &mut Vec<Block>,
) -> Result<(), ImportError> {
    let raw_src = attr_value(e, "src")
        .or_else(|| attr_value(e, "href"))
        .or_else(|| attr_value(e, "xlink:href"));
    let Some(src) = raw_src else {
        return Ok(());
    };
    let path = resolve_path(file_dir, &percent_decode(&src));
    let alt = attr_value(e, "alt").unwrap_or_default();

    let asset_id = if let Some(existing) = seen_assets.get(&path) {
        existing.clone()
    } else {
        let mut img_bytes = Vec::new();
        match read_zip_into(archive, &path, &mut img_bytes, budget) {
            Ok(()) => {}
            Err(ImportError::InvalidArchive(msg)) if msg.contains("decompressed size limit") => {
                return Err(ImportError::InvalidArchive(msg));
            }
            Err(_) => return Ok(()),
        }
        let mime = manifest_by_path
            .get(&path)
            .cloned()
            .unwrap_or_else(|| guess_mime(&path).to_string());
        let id = assets.insert(path.clone(), mime, img_bytes);
        seen_assets.insert(path, id.clone());
        id
    };

    blocks.push(Block::Image {
        asset_id,
        alt,
        caption: None,
    });
    Ok(())
}

fn push_styled_text(
    inlines: &mut Vec<Inline>,
    raw: &str,
    em_depth: usize,
    strong_depth: usize,
    sup_depth: usize,
    sub_depth: usize,
) {
    let text = collapse_inline_ws(raw);
    if text.is_empty() {
        return;
    }
    if sup_depth > 0 {
        inlines.push(Inline::Superscript(text));
    } else if sub_depth > 0 {
        inlines.push(Inline::Subscript(text));
    } else if strong_depth > 0 && em_depth > 0 {
        inlines.push(Inline::Strong(vec![Inline::Emphasis(vec![Inline::Text(
            text,
        )])]));
    } else if strong_depth > 0 {
        inlines.push(Inline::Strong(vec![Inline::Text(text)]));
    } else if em_depth > 0 {
        inlines.push(Inline::Emphasis(vec![Inline::Text(text)]));
    } else if let Some(Inline::Text(prev)) = inlines.last_mut() {
        if !(prev.ends_with(' ') && text.starts_with(' ')) {
            prev.push_str(&text);
        } else {
            prev.push_str(text.trim_start());
        }
    } else {
        inlines.push(Inline::Text(text));
    }
}

fn normalize_inlines(mut inlines: Vec<Inline>) -> Vec<Inline> {
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        *first = first.trim_start().to_string();
    }
    if let Some(Inline::Text(last)) = inlines.last_mut() {
        *last = last.trim_end().to_string();
    }
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
    inlines
}

fn strip_duplicate_leading_heading(mut blocks: Vec<Block>, title: &str) -> Vec<Block> {
    let norm_title = normalize_heading_compare(title);
    if norm_title.is_empty() {
        return blocks;
    }
    let matches_first = match blocks.first() {
        Some(Block::Heading { content, .. }) | Some(Block::Paragraph(content)) => {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            let norm_first = normalize_heading_compare(&h);
            !norm_first.is_empty() && norm_first == norm_title
        }
        _ => false,
    };
    if matches_first {
        blocks.remove(0);
    }
    blocks
}

fn normalize_heading_compare(s: &str) -> String {
    collapse_ws(s)
        .replace(['’', '‘'], "'")
        .replace(['“', '”'], "\"")
        .to_ascii_lowercase()
}

/// Recognizes standalone typographic scene-break paragraphs such as `* * *`, `***`,
/// `— — —`, `~~~`, `• • •`, `---`, or a lone asterism/ornament (`⁂`, `*`, `❦`, `✦`).
fn is_text_scene_break(plain: &str) -> bool {
    let trimmed = plain.trim();
    if trimmed.is_empty() || trimmed.len() > 40 {
        return false;
    }
    let mut glyph_count = 0usize;
    let mut first_glyph: Option<char> = None;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if matches!(
            ch,
            '*' | '•'
                | '·'
                | '~'
                | '-'
                | '–'
                | '—'
                | '§'
                | '◊'
                | '✦'
                | '✧'
                | '❦'
                | '⁂'
                | '⁑'
                | '⁎'
                | '#'
                | '+'
        ) {
            if first_glyph.is_none() {
                first_glyph = Some(ch);
            }
            glyph_count += 1;
        } else {
            return false;
        }
    }
    glyph_count >= 3
        || (glyph_count == 1
            && matches!(
                first_glyph,
                Some('⁂' | '⁑' | '⁎' | '*' | '❦' | '✦' | '✧' | '◊' | '§')
            ))
}

fn classify_node(path: &str, title: &str, is_first: bool) -> NodeKind {
    let p = path.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();

    if p.contains("cover")
        || p.contains("title")
        || p.contains("toc")
        || p.contains("table-of-contents")
        || t == "cover"
        || t == "\"cover\""
        || t == "information"
        || t == "table of contents"
        || t == "contents"
        || t.contains("preface")
        || t.contains("author’s note")
        || t.contains("author's note")
        || (is_first && p.contains("wrap"))
    {
        return NodeKind::FrontMatter;
    }

    if p.contains("notes.html")
        || t == "notes"
        || t.contains("gutenberg")
        || t.contains("license")
        || t == "index"
        || t == "glossary"
        || t.contains("transcriber")
    {
        return NodeKind::BackMatter;
    }

    NodeKind::Chapter
}

fn push_entity_ref(raw: &str, out: &mut String) {
    let wrapped = format!("&{raw};");
    if let Ok(resolved) = unescape(&wrapped) {
        out.push_str(&resolved);
    } else {
        out.push(' ');
    }
}

fn attr_value(e: &BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = attr.key.as_ref();
        if k == target || local_name(k) == target {
            let raw = attr.value.as_ref();
            return Some(
                unescape(raw)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw.to_string()),
            );
        }
    }
    None
}

fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

fn read_zip_string<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    budget: &mut ZipBudget,
) -> Result<String, ImportError> {
    let mut buf = Vec::new();
    read_zip_into(archive, path, &mut buf, budget)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn read_zip_into<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    out: &mut Vec<u8>,
    budget: &mut ZipBudget,
) -> Result<(), ImportError> {
    let normalized = normalize_path(path);
    let file = archive
        .by_name(&normalized)
        .map_err(|e| ImportError::InvalidArchive(format!("{normalized}: {e}")))?;
    let allowed = MAX_EPUB_ENTRY_BYTES.min(budget.remaining_total);
    let start_len = out.len();
    let mut limited = file.take(allowed.saturating_add(1) as u64);
    limited
        .read_to_end(out)
        .map_err(|e| ImportError::InvalidArchive(format!("{normalized}: {e}")))?;
    let read_bytes = out.len().saturating_sub(start_len);
    if read_bytes > allowed {
        return Err(ImportError::InvalidArchive(format!(
            "{normalized}: entry exceeds decompressed size limit ({allowed} bytes)"
        )));
    }
    budget.remaining_total = budget.remaining_total.saturating_sub(read_bytes);
    Ok(())
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[..idx].to_string(),
        None => String::new(),
    }
}

fn file_stem(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    base.split('.').next().unwrap_or(base).to_string()
}

fn resolve_path(base_dir: &str, href: &str) -> String {
    let stripped = href.split('#').next().unwrap_or(href);
    let combined = if base_dir.is_empty() || stripped.starts_with('/') {
        stripped.trim_start_matches('/').to_string()
    } else {
        format!("{base_dir}/{stripped}")
    };
    normalize_path(&combined)
}

fn normalize_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn is_xhtml_media_type(mt: &str) -> bool {
    let m = mt.to_ascii_lowercase();
    m.contains("xhtml") || m.contains("html")
}

fn guess_mime(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collapse_inline_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() && ch != '\u{00a0}' {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_parent_relative_paths_like_lotm_cover() {
        assert_eq!(
            resolve_path("OEBPS", "../OEBPS/cover-image.jpg"),
            "OEBPS/cover-image.jpg"
        );
        assert_eq!(resolve_path("", "OEBPS/page-0.html"), "OEBPS/page-0.html");
    }

    #[test]
    fn entity_spaces_preserved_in_opf_and_ncx_titles() {
        let opf = r#"<package><metadata>
            <dc:title>Bookbinders &amp; Librarians</dc:title>
        </metadata></package>"#;
        let parsed = parse_opf(opf, "OEBPS").unwrap();
        assert_eq!(parsed.metadata.title, "Bookbinders & Librarians");

        let ncx = r#"<ncx><navMap>
            <navPoint><navLabel><text>Chapter 27: Siblings&#39; Dinner</text></navLabel><content src="ch27.xhtml"/></navPoint>
            <navPoint><navLabel><text>1 + 1 &gt; 2</text></navLabel><content src="ch28.xhtml"/></navPoint>
            <navPoint><navLabel><text>The Mysterious &#34;Philosopher&#34;</text></navLabel><content src="ch29.xhtml"/></navPoint>
        </navMap></ncx>"#;
        let toc = parse_ncx(ncx, "OEBPS");
        assert_eq!(toc[0].label, "Chapter 27: Siblings' Dinner");
        assert_eq!(toc[1].label, "1 + 1 > 2");
        assert_eq!(toc[2].label, "The Mysterious \"Philosopher\"");
    }

    #[test]
    fn scene_breaks_and_heading_dedup_recognized() {
        assert!(is_text_scene_break("* * *"));
        assert!(is_text_scene_break("~~~"));
        assert!(is_text_scene_break("⁂"));
        assert!(is_text_scene_break("*"));
        assert!(is_text_scene_break("❦"));
        assert!(!is_text_scene_break("Hello * world"));

        let blocks = vec![
            Block::Paragraph(vec![Inline::Text("Chapter 224: Title".into())]),
            Block::Paragraph(vec![Inline::Text("Story begins.".into())]),
        ];
        let deduped = strip_duplicate_leading_heading(blocks, "Chapter 224: Title");
        assert_eq!(deduped.len(), 1);
    }

    #[test]
    fn epub_importer_parses_tables_lists_footnotes_wrappers_and_continuations() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Craft &amp; Lore</dc:title><dc:creator>Binder</dc:creator></metadata><manifest><item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="cov" href="wrap0000.xhtml" media-type="application/xhtml+xml"/><item id="front" href="front.xhtml" media-type="application/xhtml+xml"/><item id="p1" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="p2" href="ch2.xhtml" media-type="application/xhtml+xml"/><item id="pl" href="plate.xhtml" media-type="application/xhtml+xml"/><item id="lb" href="plate1.wrap-0.html.xhtml" media-type="application/xhtml+xml"/><item id="img1" href="img.svg" media-type="image/svg+xml"/></manifest><spine toc="ncx"><itemref idref="cov"/><itemref idref="front"/><itemref idref="p1"/><itemref idref="p2"/><itemref idref="pl"/><itemref idref="lb"/></spine></package>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/toc.ncx", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><ncx><navMap><navPoint><navLabel><text>Chapter 1: Binder&#39;s Craft</text></navLabel><content src="ch1.xhtml"/></navPoint><navPoint><navLabel><text>Chapter 2: Continuation Split</text></navLabel><content src="ch2.xhtml#sec2"/></navPoint></navMap></ncx>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/wrap0000.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>"Cover"</title></head><body class="x-ebookmaker-coverpage"><img src="img.svg" alt="Cover Art"/></body></html>"#,
            )
            .unwrap();

            // Gutenberg header block must be split from the Half Title that follows it.
            zw.start_file("OEBPS/front.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Front</title></head><body><header class="pg-boilerplate pgheader" id="pg-header"><p>The Project Gutenberg eBook of Craft</p></header><p>THE ARTISTIC CRAFTS SERIES</p></body></html>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(
                r##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ignored</title></head><body><p>Chapter 1: Binder's Craft</p><p>Opening <em><strong>bold-italic</strong></em> with H<sub>2</sub>O and note<a epub:type="noteref" href="#fn1">1</a>.</p><ol><li>First fold</li><li>Second stitch</li></ol><ul><li>Linen thread</li></ul><p>⁂</p><table><tr><th>Item</th><th>Qty</th></tr><tr><td>Thread</td><td>2</td></tr></table><aside id="fn1" epub:type="footnote"><p>See <em>Workshop Manual</em>.</p></aside><aside id="fn2" epub:type="footnote"><p>Unreferenced addendum kept safely.</p></aside></body></html>"##
                    .as_bytes(),
            )
            .unwrap();

            // Continuation chunk before `#sec2` must append to Chapter 1 rather than create a duplicate chapter.
            zw.start_file("OEBPS/ch2.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head><body><p>Trailing paragraph of chapter one.</p><h2 id="sec2">Chapter 2: Continuation Split</h2><p>Fresh second chapter body.</p></body></html>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/plate.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>THE FULL PROJECT GUTENBERG LICENSE</title></head><body><img src="img.svg" alt="Frontispiece Plate"/></body></html>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/plate1.wrap-0.html.xhtml", opts)
                .unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>THE FULL PROJECT GUTENBERG LICENSE</title></head><body><img class="x-ebookmaker-wrapper" src="img.svg" alt=""/><p><a title="back" href="ch1.xhtml">back</a></p></body></html>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/img.svg", opts).unwrap();
            zw.write_all(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
                .unwrap();

            zw.finish().unwrap();
        }

        let work = EpubImporter
            .import(&buf.into_inner())
            .expect("synthetic epub import");
        assert_eq!(work.metadata.title, "Craft & Lore");

        // Cover wrapper keeps "Cover" title and FrontMatter kind.
        let cover = &work.tree[0];
        assert_eq!(cover.title, "Cover");
        assert_eq!(cover.kind, NodeKind::FrontMatter);

        // PG boilerplate header split into its own node, leaving Half Title preserved separately.
        assert!(
            work.tree
                .iter()
                .any(|n| n.title.contains("Project Gutenberg")),
            "expected isolated PG header node"
        );
        let half_title = work
            .tree
            .iter()
            .find(|n| n.title == "Half Title")
            .expect("Half Title following pg-header must be preserved");
        assert!(
            half_title
                .blocks
                .iter()
                .any(|b| b.plain_text().contains("ARTISTIC CRAFTS"))
        );

        let ch1 = work
            .tree
            .iter()
            .find(|n| n.title == "Chapter 1: Binder's Craft")
            .expect("Chapter 1 present");
        // Verify bold-italic, subscript, EPUB3 inline footnote, ordered/unordered lists,
        // asterism scene break, table, unreferenced footnote fallback, AND appended continuation paragraph!
        let first_para = match &ch1.blocks[0] {
            Block::Paragraph(inlines) => inlines,
            other => panic!("expected first block to be Paragraph, got {other:?}"),
        };
        assert!(
            first_para.iter().any(|i| matches!(
                i,
                Inline::Strong(inner) if matches!(inner.as_slice(), [Inline::Emphasis(_)])
            )),
            "expected nested Strong(Emphasis) bold-italic, got {first_para:?}"
        );
        assert!(
            first_para
                .iter()
                .any(|i| matches!(i, Inline::Subscript(s) if s == "2")),
            "expected Subscript('2'), got {first_para:?}"
        );
        assert!(
            first_para.iter().any(|i| matches!(i, Inline::Footnote(_))),
            "expected EPUB3 Inline::Footnote from noteref+aside, got {first_para:?}"
        );
        assert!(
            ch1.blocks
                .iter()
                .any(|b| matches!(b, Block::List { ordered: true, items } if items.len() == 2))
        );
        assert!(
            ch1.blocks
                .iter()
                .any(|b| matches!(b, Block::List { ordered: false, items } if items.len() == 1))
        );
        assert!(ch1.blocks.iter().any(|b| matches!(b, Block::SceneBreak)));
        assert!(ch1.blocks.iter().any(
            |b| matches!(b, Block::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)
        ));
        assert!(
            ch1.blocks
                .iter()
                .any(|b| b.plain_text().contains("Unreferenced addendum kept safely")),
            "unreferenced footnote aside must not be dropped"
        );
        assert!(
            ch1.blocks
                .iter()
                .any(|b| b.plain_text().contains("Trailing paragraph of chapter one")),
            "continuation chunk before #sec2 must append onto Chapter 1"
        );

        let ch2_count = work
            .tree
            .iter()
            .filter(|n| n.title == "Chapter 2: Continuation Split")
            .count();
        assert_eq!(ch2_count, 1, "Chapter 2 must appear exactly once");

        // Image-only plate keeps alt title; click-to-zoom lightbox strips "back" & gets Image Wrapper title.
        let plate = work
            .tree
            .iter()
            .find(|n| n.title == "Frontispiece Plate")
            .expect("illustrated plate preserved");
        assert!(!plate.title.contains("GUTENBERG"));

        let lightbox = work
            .tree
            .iter()
            .find(|n| n.title.starts_with("Image Wrapper:"))
            .expect("lightbox wrapper titled cleanly");
        assert_eq!(lightbox.kind, NodeKind::BackMatter);
        assert!(
            !lightbox
                .blocks
                .iter()
                .any(|b| b.plain_text().trim().eq_ignore_ascii_case("back")),
            "trivial 'back' link must be stripped from lightbox wrapper"
        );
    }
}

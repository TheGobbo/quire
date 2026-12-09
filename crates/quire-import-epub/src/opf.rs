use std::collections::HashMap;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::diagnostics::StructuredWarning;
use quire_core::images::sanitize_mime_essence;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES as MAX_EPUB_PATH_BYTES,
    format_bounded_display, short_path,
};
use quire_core::importer::postprocess::is_invisible_junk;
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, normalize_path, parent_dir, percent_decode, read_zip_into,
    read_zip_string, resolve_href,
};
use quire_core::model::{NodeKind, PageDirection, SourceWritingMode, WorkMetadata};

use crate::xhtml::push_entity_ref;

/// Maximum spine `<itemref>` entries accepted in a single EPUB OPF.
pub(crate) const MAX_EPUB_SPINE_ITEMS: usize = 20_000;
/// Maximum manifest `<item>` entries accepted in a single EPUB OPF.
pub(crate) const MAX_EPUB_MANIFEST_ITEMS: usize = 40_000;
/// Maximum cumulative bytes stored across OPF manifest IDs and resolved paths.
pub(crate) const MAX_EPUB_MANIFEST_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn format_xml_error(prefix: &str, err: &quick_xml::Error) -> String {
    format_bounded_display(prefix, err)
}

/// Maximum UTF-8 bytes buffered for a single OPF metadata field or TOC label.
const MAX_META_TEXT_BYTES: usize = 16 * 1024;
/// Maximum `dc:creator` entries retained from OPF metadata.
const MAX_METADATA_AUTHORS: usize = 256;

/// Appends `src` into `dst` while filtering invisible junk, collapsing repeated whitespace
/// runs into a single ASCII space, suppressing leading whitespace, and capping output at
/// `max_bytes`. Keeps OPF metadata and NCX/Nav `<text>` collection strictly O(n) with zero
/// quadratic re-collapse scans even across alternating whitespace/content chunks.
fn push_bounded_collapsed_ws(dst: &mut String, src: &str, max_bytes: usize) {
    if dst.len() >= max_bytes || src.is_empty() {
        return;
    }
    for ch in src.chars() {
        if is_invisible_junk(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !dst.is_empty() && !dst.ends_with(' ') {
                if dst.len() >= max_bytes {
                    return;
                }
                dst.push(' ');
            }
            continue;
        }
        let needed = ch.len_utf8();
        if dst.len() + needed > max_bytes {
            return;
        }
        dst.push(ch);
    }
}

#[derive(Debug)]
pub(crate) struct ManifestItem {
    pub(crate) path: String,
    pub(crate) media_type: String,
}

pub(crate) struct OpfData {
    pub(crate) metadata: WorkMetadata,
    pub(crate) manifest: HashMap<String, ManifestItem>,
    pub(crate) manifest_by_path: HashMap<String, String>,
    /// External/remote manifest items (`http://`, `https://`, `data:`) skipped from archive reads,
    /// kept by ID so spine `<itemref>` entries referencing them warn and skip instead of failing.
    pub(crate) remote_manifest_ids: HashMap<String, String>,
    pub(crate) spine: Vec<String>,
    pub(crate) page_progression_direction: Option<PageDirection>,
    pub(crate) primary_writing_mode: Option<SourceWritingMode>,
    pub(crate) toc_id: Option<String>,
    pub(crate) nav_path: Option<String>,
}

/// Maximum nested container depth reconstructed from EPUB 3 `<nav>` hierarchies (`W4E-05`).
pub(crate) const MAX_CONTAINER_DEPTH: usize = 8;
/// Maximum UTF-8 bytes retained for an EPUB 3 `<nav>` container title (`H-1`).
pub(crate) const MAX_CONTAINER_TITLE_BYTES: usize = 512;
/// Maximum container nodes retained in the EPUB 3 `<nav>` container arena (`H-1`).
pub(crate) const MAX_TOC_CONTAINERS: usize = 4_096;

/// Indexed ancestor container stored once in [`OpfToc::containers`] (`OD-10`, `H-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TocContainerNode {
    pub(crate) parent: Option<usize>,
    pub(crate) kind: NodeKind,
    pub(crate) title: String,
}

/// Parsed OPF TOC entries paired with the indexed EPUB 3 `<nav>` container arena (`H-1`).
#[derive(Debug, Default)]
pub(crate) struct OpfToc {
    pub(crate) entries: Vec<TocEntry>,
    pub(crate) containers: Vec<TocContainerNode>,
}

#[derive(Debug, Clone)]
pub(crate) struct TocEntry {
    pub(crate) label: String,
    pub(crate) file_path: String,
    pub(crate) fragment: Option<String>,
    pub(crate) container_id: Option<usize>,
    pub(crate) self_container_id: Option<usize>,
    /// 1-based nesting depth inside the NCX `<navPoint>` or EPUB 3 `<nav>` `<li>` tree (`R4-13`).
    pub(crate) toc_depth: usize,
}

/// Truncates `s` to at most `max_bytes` on a UTF-8 char boundary, trimming trailing whitespace.
fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s.trim_end();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end()
}

/// Computes the nesting depth of `container_id` in `containers`, capped at [`MAX_CONTAINER_DEPTH`].
fn container_depth(containers: &[TocContainerNode], container_id: Option<usize>) -> usize {
    let mut depth = 0usize;
    let mut cur = container_id;
    while let Some(id) = cur {
        depth += 1;
        if depth >= MAX_CONTAINER_DEPTH {
            break;
        }
        cur = containers.get(id).and_then(|n| n.parent);
    }
    depth
}

/// Fills `out` with the root-to-leaf ancestor container IDs for `container_id`, strictly bounded
/// by [`MAX_CONTAINER_DEPTH`].
pub(crate) fn fill_container_chain(
    containers: &[TocContainerNode],
    container_id: Option<usize>,
    out: &mut Vec<usize>,
) {
    out.clear();
    let mut cur = container_id;
    while let Some(id) = cur {
        if out.len() >= MAX_CONTAINER_DEPTH {
            break;
        }
        let Some(node) = containers.get(id) else {
            break;
        };
        out.push(id);
        cur = node.parent;
    }
    out.reverse();
}

pub(crate) fn check_drm_encryption<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<bool, ImportError> {
    const ENCRYPTION_XML: &str = "META-INF/encryption.xml";
    let mut raw = Vec::new();
    if zip_index.resolve(ENCRYPTION_XML).is_none()
        || read_zip_into(archive, zip_index, ENCRYPTION_XML, &mut raw, budget).is_err()
    {
        return Ok(false);
    }
    let xml = String::from_utf8_lossy(&raw);
    let mut reader = Reader::from_str(&xml);
    let mut has_non_font_encryption = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("EncryptionMethod") {
                    let alg = attr_value(&e, "Algorithm")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let is_font_obfuscation = alg.contains("idpf.org/2008/embedding")
                        || alg.contains("adobe.com/pdf/enc");
                    if !is_font_obfuscation {
                        has_non_font_encryption = true;
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if has_non_font_encryption {
        warnings.push_structured_summary(StructuredWarning::epub_drm_detected());
    }
    Ok(has_non_font_encryption)
}

pub(crate) fn parse_container_opf_path<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<String, ImportError> {
    let xml = read_zip_string(
        archive,
        zip_index,
        "META-INF/container.xml",
        budget,
        warnings,
    )?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let mut fallback_path: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                if local_name(e.name().as_ref()) == "rootfile"
                    && let Some(path) = attr_value(&e, "full-path")
                {
                    if path.len() > MAX_EPUB_PATH_BYTES * 4 {
                        return Err(ImportError::ContentLimit(format!(
                            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
                        )));
                    }
                    let norm = normalize_path(&percent_decode(&path));
                    if norm.len() > MAX_EPUB_PATH_BYTES {
                        return Err(ImportError::ContentLimit(format!(
                            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
                        )));
                    }
                    if zip_index.resolve(&norm).is_some() {
                        return Ok(norm);
                    }
                    if fallback_path.is_none() {
                        fallback_path = Some(norm);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format_xml_error("container.xml", &e))),
            _ => {}
        }
    }
    if let Some(p) = fallback_path {
        return Ok(p);
    }
    Err(ImportError::MissingPackage(
        "META-INF/container.xml missing rootfile full-path".into(),
    ))
}

pub(crate) fn parse_opf(
    xml: &str,
    opf_dir: &str,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<OpfData, ImportError> {
    let mut reader = Reader::from_str(xml);

    let mut metadata = WorkMetadata::default();
    let mut manifest = HashMap::new();
    let mut manifest_by_path = HashMap::new();
    let mut remote_manifest_ids = HashMap::new();
    let mut manifest_item_count = 0usize;
    let mut manifest_path_bytes = 0usize;
    let mut spine = Vec::new();
    let mut page_progression_direction = None;
    let mut primary_writing_mode = None;
    let mut toc_id = None;
    let mut nav_path = None;

    let mut in_metadata = false;
    let mut current_meta_tag: Option<String> = None;
    let mut meta_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                content_budget.add_xml_element()?;
                let name = e.name();
                let tag = local_name(name.as_ref());
                match tag {
                    "metadata" => in_metadata = true,
                    "spine" => {
                        toc_id = attr_value(&e, "toc");
                        if let Some(ppd) = attr_value(&e, "page-progression-direction") {
                            let norm = ppd.trim().to_ascii_lowercase();
                            page_progression_direction = match norm.as_str() {
                                "rtl" => Some(PageDirection::Rtl),
                                "ltr" => Some(PageDirection::Ltr),
                                "" | "default" => None,
                                _ => {
                                    warnings.push_structured_with(|| {
                                        StructuredWarning::epub_unrecognized_direction(
                                            short_path(&ppd).into_owned(),
                                        )
                                    });
                                    None
                                }
                            };
                        }
                    }
                    "item" => register_manifest_item(
                        &e,
                        opf_dir,
                        &mut manifest,
                        &mut manifest_by_path,
                        &mut remote_manifest_ids,
                        &mut manifest_item_count,
                        &mut manifest_path_bytes,
                        &mut nav_path,
                    )?,
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            if spine.len() >= MAX_EPUB_SPINE_ITEMS {
                                return Err(ImportError::ContentLimit(format!(
                                    "EPUB exceeds import content limit (maximum {MAX_EPUB_SPINE_ITEMS} spine itemrefs); split the source EPUB into smaller files first"
                                )));
                            }
                            spine.push(idref);
                        }
                    }
                    "meta" if in_metadata => {
                        inspect_writing_mode_meta(
                            &e,
                            "OPF metadata",
                            &mut primary_writing_mode,
                            warnings,
                        );
                        current_meta_tag = Some(tag.to_string());
                        meta_text.clear();
                    }
                    _ if in_metadata => {
                        current_meta_tag = Some(tag.to_string());
                        meta_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                match local_name(e.name().as_ref()) {
                    "item" => register_manifest_item(
                        &e,
                        opf_dir,
                        &mut manifest,
                        &mut manifest_by_path,
                        &mut remote_manifest_ids,
                        &mut manifest_item_count,
                        &mut manifest_path_bytes,
                        &mut nav_path,
                    )?,
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            if spine.len() >= MAX_EPUB_SPINE_ITEMS {
                                return Err(ImportError::ContentLimit(format!(
                                    "EPUB exceeds import content limit (maximum {MAX_EPUB_SPINE_ITEMS} spine itemrefs); split the source EPUB into smaller files first"
                                )));
                            }
                            spine.push(idref);
                        }
                    }
                    "meta" if in_metadata => {
                        inspect_writing_mode_meta(
                            &e,
                            "OPF metadata",
                            &mut primary_writing_mode,
                            warnings,
                        );
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if current_meta_tag.is_some() => {
                push_bounded_collapsed_ws(&mut meta_text, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            // Legacy EPUBs wrap metadata values in CDATA sections.
            Ok(Event::CData(e)) if current_meta_tag.is_some() => {
                push_bounded_collapsed_ws(&mut meta_text, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::GeneralRef(e)) if current_meta_tag.is_some() => {
                if meta_text.len() < MAX_META_TEXT_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_collapsed_ws(&mut meta_text, &decoded, MAX_META_TEXT_BYTES);
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "metadata" {
                    in_metadata = false;
                } else if current_meta_tag.as_deref() == Some(tag) {
                    let val = meta_text.trim_end();
                    if !val.is_empty() {
                        match tag {
                            "title" if metadata.title.is_empty() => {
                                metadata.title = val.to_string();
                            }
                            "creator" if metadata.authors.len() < MAX_METADATA_AUTHORS => {
                                metadata.authors.push(val.to_string());
                            }
                            "language" if metadata.language.is_none() => {
                                metadata.language = Some(val.to_string());
                            }
                            "identifier" if metadata.identifier.is_none() => {
                                metadata.identifier = Some(val.to_string());
                            }
                            _ => {}
                        }
                    }
                    current_meta_tag = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format_xml_error("OPF", &e))),
            _ => {}
        }
    }

    Ok(OpfData {
        metadata,
        manifest,
        manifest_by_path,
        remote_manifest_ids,
        spine,
        page_progression_direction,
        primary_writing_mode,
        toc_id,
        nav_path,
    })
}

pub(crate) fn inspect_writing_mode_meta(
    e: &BytesStart<'_>,
    origin: &str,
    out_mode: &mut Option<SourceWritingMode>,
    warnings: &mut ImportWarningLog,
) {
    inspect_writing_mode_meta_attrs(
        attr_value(e, "name").as_deref(),
        attr_value(e, "content").as_deref(),
        origin,
        out_mode,
        warnings,
    );
}

/// Reads a `<meta name="primary-writing-mode" content="...">` from its two attribute values.
pub(crate) fn inspect_writing_mode_meta_attrs(
    name: Option<&str>,
    content: Option<&str>,
    origin: &str,
    out_mode: &mut Option<SourceWritingMode>,
    warnings: &mut ImportWarningLog,
) {
    let Some(name) = name else {
        return;
    };
    if !name.trim().eq_ignore_ascii_case("primary-writing-mode") {
        return;
    }
    let Some(content) = content else {
        return;
    };
    let norm = content.trim().to_ascii_lowercase();
    match norm.as_str() {
        "vertical-rl" | "tb-rl" => *out_mode = Some(SourceWritingMode::VerticalRl),
        "horizontal-rl" => *out_mode = Some(SourceWritingMode::HorizontalRtl),
        "horizontal-lr" | "horizontal-tb" => *out_mode = Some(SourceWritingMode::HorizontalLtr),
        "" => {}
        _ => {
            warnings.push_structured_with(|| {
                StructuredWarning::epub_unrecognized_writing_mode(
                    &short_path(origin),
                    short_path(content).into_owned(),
                )
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn register_manifest_item(
    e: &BytesStart<'_>,
    opf_dir: &str,
    manifest: &mut HashMap<String, ManifestItem>,
    manifest_by_path: &mut HashMap<String, String>,
    remote_manifest_ids: &mut HashMap<String, String>,
    manifest_item_count: &mut usize,
    manifest_path_bytes: &mut usize,
    nav_path: &mut Option<String>,
) -> Result<(), ImportError> {
    let Some(id) = attr_value(e, "id") else {
        return Ok(());
    };
    let Some(href) = attr_value(e, "href") else {
        return Ok(());
    };
    // Count every `<item>` (including duplicate ids) so repeated ids cannot bypass the cap.
    *manifest_item_count = manifest_item_count.saturating_add(1);
    if *manifest_item_count > MAX_EPUB_MANIFEST_ITEMS {
        return Err(ImportError::ContentLimit(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_MANIFEST_ITEMS} manifest items); split or simplify the source EPUB first"
        )));
    }
    let trimmed_href = href.trim();
    if trimmed_href
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed_href
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || trimmed_href
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
    {
        let display_href = short_path(trimmed_href).into_owned();
        *manifest_path_bytes = manifest_path_bytes
            .saturating_add(display_href.len())
            .saturating_add(id.len());
        if *manifest_path_bytes > MAX_EPUB_MANIFEST_BYTES {
            return Err(ImportError::ContentLimit(format!(
                "EPUB exceeds import content limit (maximum {} MiB of manifest paths); split or simplify the source EPUB first",
                MAX_EPUB_MANIFEST_BYTES / (1024 * 1024)
            )));
        }
        manifest.remove(&id);
        remote_manifest_ids.insert(id, display_href);
        return Ok(());
    }
    if trimmed_href.len() > MAX_EPUB_PATH_BYTES * 4 {
        return Err(ImportError::ContentLimit(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
        )));
    }
    let raw_media_type = attr_value(e, "media-type").unwrap_or_default();
    let media_type = sanitize_mime_essence(&raw_media_type).unwrap_or_default();
    let properties = attr_value(e, "properties").unwrap_or_default();
    let path = resolve_href(opf_dir, trimmed_href);
    if path.len() > MAX_EPUB_PATH_BYTES {
        return Err(ImportError::ContentLimit(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
        )));
    }
    *manifest_path_bytes = manifest_path_bytes
        .saturating_add(path.len())
        .saturating_add(id.len());
    if *manifest_path_bytes > MAX_EPUB_MANIFEST_BYTES {
        return Err(ImportError::ContentLimit(format!(
            "EPUB exceeds import content limit (maximum {} MiB of manifest paths); split or simplify the source EPUB first",
            MAX_EPUB_MANIFEST_BYTES / (1024 * 1024)
        )));
    }

    if properties.split_whitespace().any(|p| p == "nav") {
        *nav_path = Some(path.clone());
    }
    remote_manifest_ids.remove(&id);
    manifest_by_path.insert(path.clone(), media_type.clone());
    manifest.insert(id, ManifestItem { path, media_type });
    Ok(())
}

pub(crate) fn load_toc<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    opf: &OpfData,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<OpfToc, ImportError> {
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
        && let Ok(xml) = read_zip_string(archive, zip_index, &path, budget, warnings)
    {
        let entries = parse_ncx(&xml, &parent_dir(&path), content_budget)?;
        if !entries.is_empty() {
            return Ok(OpfToc {
                entries,
                containers: Vec::new(),
            });
        }
    }

    if let Some(path) = &opf.nav_path
        && let Ok(xml) = read_zip_string(archive, zip_index, path, budget, warnings)
    {
        return parse_epub3_nav(&xml, &parent_dir(path), content_budget);
    }

    Ok(OpfToc::default())
}

pub(crate) fn parse_ncx(
    xml: &str,
    ncx_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<Vec<TocEntry>, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();

    let mut in_nav_map = false;
    let mut in_text = false;
    let mut nav_point_depth = 0usize;
    let mut cur_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                content_budget.add_xml_element()?;
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => {
                        nav_point_depth = nav_point_depth.saturating_add(1);
                        cur_label.clear();
                    }
                    "text" if in_nav_map => in_text = true,
                    "content" if in_nav_map => {
                        if let Some(src) = attr_value(&e, "src") {
                            push_toc_href(
                                &mut entries,
                                ncx_dir,
                                cur_label.trim_end(),
                                &src,
                                nav_point_depth.max(1),
                                content_budget,
                            )?;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                if in_nav_map
                    && local_name(e.name().as_ref()) == "content"
                    && let Some(src) = attr_value(&e, "src")
                {
                    push_toc_href(
                        &mut entries,
                        ncx_dir,
                        cur_label.trim_end(),
                        &src,
                        nav_point_depth.max(1),
                        content_budget,
                    )?;
                }
            }
            Ok(Event::Text(e)) if in_nav_map && in_text => {
                push_bounded_collapsed_ws(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::CData(e)) if in_nav_map && in_text => {
                push_bounded_collapsed_ws(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::GeneralRef(e)) if in_nav_map && in_text => {
                if cur_label.len() < MAX_META_TEXT_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_collapsed_ws(&mut cur_label, &decoded, MAX_META_TEXT_BYTES);
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => break,
                    "navPoint" if in_nav_map => {
                        nav_point_depth = nav_point_depth.saturating_sub(1);
                    }
                    "text" => in_text = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(entries)
}

pub(crate) fn parse_epub3_nav(
    xml: &str,
    nav_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<OpfToc, ImportError> {
    const MAX_NAV_DEPTH: usize = 64;
    struct NavLiFrame {
        container_id: Option<usize>,
        has_anchor: bool,
    }

    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut entries = Vec::new();
    let mut containers: Vec<TocContainerNode> = Vec::new();

    let mut in_toc_nav = false;
    let mut cur_href: Option<String> = None;
    let mut cur_anchor_kind: Option<NodeKind> = None;
    let mut cur_label = String::new();
    let mut li_stack: Vec<NavLiFrame> = Vec::new();
    let mut li_overflow = 0usize;
    let mut span_depth = 0usize;
    let mut span_kind: Option<NodeKind> = None;
    let mut span_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                content_budget.add_xml_element()?;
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
                } else if in_toc_nav {
                    match tag {
                        "li" => {
                            if li_stack.len() >= MAX_NAV_DEPTH {
                                li_overflow += 1;
                            } else {
                                li_stack.push(NavLiFrame {
                                    container_id: None,
                                    has_anchor: false,
                                });
                            }
                        }
                        "span" if cur_href.is_none() && li_overflow == 0 => {
                            if span_depth > 0 {
                                span_depth += 1;
                            } else if let Some(top) = li_stack.last()
                                && !top.has_anchor
                                && top.container_id.is_none()
                                && let Some(kind) = parse_nav_container_kind(&e)
                            {
                                span_depth = 1;
                                span_kind = Some(kind);
                                span_label.clear();
                            }
                        }
                        "a" if cur_href.is_none() && span_depth == 0 => {
                            cur_href = attr_value(&e, "href");
                            cur_anchor_kind = if li_overflow == 0 {
                                parse_nav_container_kind(&e)
                            } else {
                                None
                            };
                            cur_label.clear();
                            if li_overflow == 0
                                && let Some(top) = li_stack.last_mut()
                            {
                                top.has_anchor = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Empty(_)) => {
                content_budget.add_xml_element()?;
            }
            Ok(Event::Text(e)) if cur_href.is_some() => {
                push_bounded_collapsed_ws(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::CData(e)) if cur_href.is_some() => {
                push_bounded_collapsed_ws(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::GeneralRef(e)) if cur_href.is_some() => {
                if cur_label.len() < MAX_META_TEXT_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_collapsed_ws(&mut cur_label, &decoded, MAX_META_TEXT_BYTES);
                }
            }
            Ok(Event::Text(e)) if span_depth > 0 => {
                push_bounded_collapsed_ws(&mut span_label, e.as_ref(), MAX_CONTAINER_TITLE_BYTES);
            }
            Ok(Event::CData(e)) if span_depth > 0 => {
                push_bounded_collapsed_ws(&mut span_label, e.as_ref(), MAX_CONTAINER_TITLE_BYTES);
            }
            Ok(Event::GeneralRef(e)) if span_depth > 0 => {
                if span_label.len() < MAX_CONTAINER_TITLE_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_collapsed_ws(&mut span_label, &decoded, MAX_CONTAINER_TITLE_BYTES);
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "nav" && in_toc_nav {
                    break;
                } else if tag == "a"
                    && let Some(href) = cur_href.take()
                {
                    let ancestor_end = if li_overflow == 0 {
                        li_stack.len().saturating_sub(1)
                    } else {
                        li_stack.len()
                    };
                    let parent_container_id = li_stack[..ancestor_end]
                        .iter()
                        .rev()
                        .find_map(|frame| frame.container_id);
                    let parent_depth = container_depth(&containers, parent_container_id);
                    let label = cur_label.trim_end();
                    let mut self_container_id = None;
                    if let Some(kind) = cur_anchor_kind.take()
                        && !label.is_empty()
                        && li_overflow == 0
                        && parent_depth < MAX_CONTAINER_DEPTH
                        && containers.len() < MAX_TOC_CONTAINERS
                        && let Some(top) = li_stack.last_mut()
                        && top.container_id.is_none()
                    {
                        let title = truncate_utf8_bytes(label, MAX_CONTAINER_TITLE_BYTES);
                        if !title.is_empty() {
                            content_budget.add_toc_entry(title.len().max(1))?;
                            let id = containers.len();
                            containers.push(TocContainerNode {
                                parent: parent_container_id,
                                kind,
                                title: title.to_string(),
                            });
                            top.container_id = Some(id);
                            self_container_id = Some(id);
                        }
                    }
                    push_toc_href_with_containers(
                        &mut entries,
                        nav_dir,
                        label,
                        &href,
                        parent_container_id,
                        self_container_id,
                        (li_stack.len() + li_overflow).max(1),
                        content_budget,
                    )?;
                } else if tag == "span" && span_depth > 0 {
                    span_depth -= 1;
                    if span_depth == 0 {
                        let title = truncate_utf8_bytes(&span_label, MAX_CONTAINER_TITLE_BYTES);
                        let ancestor_end = li_stack.len().saturating_sub(1);
                        let parent_container_id = li_stack[..ancestor_end]
                            .iter()
                            .rev()
                            .find_map(|frame| frame.container_id);
                        let parent_depth = container_depth(&containers, parent_container_id);
                        if !title.is_empty()
                            && li_overflow == 0
                            && parent_depth < MAX_CONTAINER_DEPTH
                            && containers.len() < MAX_TOC_CONTAINERS
                            && let Some(kind) = span_kind.take()
                            && let Some(top) = li_stack.last_mut()
                            && !top.has_anchor
                            && top.container_id.is_none()
                        {
                            content_budget.add_toc_entry(title.len().max(1))?;
                            let id = containers.len();
                            containers.push(TocContainerNode {
                                parent: parent_container_id,
                                kind,
                                title: title.to_string(),
                            });
                            top.container_id = Some(id);
                        }
                    }
                } else if tag == "li" && in_toc_nav {
                    if li_overflow > 0 {
                        li_overflow -= 1;
                    } else {
                        li_stack.pop();
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let mut referenced = vec![false; containers.len()];
    for entry in &entries {
        let mut cur = entry.container_id;
        let mut hops = 0usize;
        while let Some(id) = cur {
            if hops >= MAX_CONTAINER_DEPTH || id >= referenced.len() || referenced[id] {
                break;
            }
            referenced[id] = true;
            cur = containers[id].parent;
            hops += 1;
        }
    }
    for entry in &mut entries {
        if entry
            .self_container_id
            .is_some_and(|id| !referenced.get(id).copied().unwrap_or(false))
        {
            entry.self_container_id = None;
        }
    }
    Ok(OpfToc {
        entries,
        containers,
    })
}

fn parse_nav_container_kind(e: &BytesStart<'_>) -> Option<NodeKind> {
    let raw = epub_type_value(e)?;
    for tok in raw.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "book" => return Some(NodeKind::Book),
            "volume" => return Some(NodeKind::Volume),
            "part" => return Some(NodeKind::Part),
            "frontmatter" => return Some(NodeKind::FrontMatter),
            "backmatter" => return Some(NodeKind::BackMatter),
            "chapter" => return Some(NodeKind::Chapter),
            _ => {}
        }
    }
    None
}

fn push_toc_href(
    entries: &mut Vec<TocEntry>,
    base_dir: &str,
    collapsed_label: &str,
    raw_href: &str,
    toc_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    push_toc_href_with_containers(
        entries,
        base_dir,
        collapsed_label,
        raw_href,
        None,
        None,
        toc_depth,
        content_budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn push_toc_href_with_containers(
    entries: &mut Vec<TocEntry>,
    base_dir: &str,
    collapsed_label: &str,
    raw_href: &str,
    container_id: Option<usize>,
    self_container_id: Option<usize>,
    toc_depth: usize,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    // Charge every TOC target unconditionally (including `base_dir` and fragment-only `#` at
    // archive root) before decoding or resolving paths so empty-path or deep-dir floods stay bounded.
    content_budget.add_toc_entry(
        collapsed_label
            .len()
            .saturating_add(raw_href.len())
            .saturating_add(base_dir.len())
            .max(1),
    )?;
    let trimmed_href = raw_href.trim();
    let (file_part, frag) = match trimmed_href.split_once('#') {
        Some((f, id)) => (f, Some(id)),
        None => (trimmed_href, None),
    };
    let raw_frag_len = frag.map_or(0, str::len);
    if file_part.len() > MAX_EPUB_PATH_BYTES * 4 || raw_frag_len > MAX_EPUB_PATH_BYTES * 4 {
        return Ok(());
    }
    let file_path = resolve_href(base_dir, file_part);
    if !file_path.is_empty() && file_path.len() <= MAX_EPUB_PATH_BYTES {
        entries.push(TocEntry {
            label: collapsed_label.to_string(),
            file_path,
            fragment: frag.map(str::to_string),
            container_id,
            self_container_id,
            toc_depth,
        });
    }
    Ok(())
}

/// Returns the value of a namespaced `epub:type` (or `*:type`) attribute without matching bare HTML `type`.
pub(crate) fn epub_type_value(e: &BytesStart<'_>) -> Option<String> {
    for attr in e.attributes().with_checks(false).flatten() {
        let k = attr.key.as_ref();
        if k == "epub:type" || k.ends_with(":type") {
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

pub(crate) fn attr_value(e: &BytesStart<'_>, target: &str) -> Option<String> {
    // Disable quick-xml's O(n) duplicate-attribute re-scan on every lookup; first match wins.
    for attr in e.attributes().with_checks(false).flatten() {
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

pub(crate) fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::images::sanitize_mime_essence;
use quire_core::importer::ImportError;
use quire_core::importer::postprocess::collapse_ws;
use quire_core::model::{PageDirection, SourceWritingMode, WorkMetadata};

use crate::budget::{
    ImportContentBudget, ImportWarningLog, MAX_EPUB_MANIFEST_BYTES, MAX_EPUB_MANIFEST_ITEMS,
    MAX_EPUB_PATH_BYTES, MAX_EPUB_SPINE_ITEMS, format_xml_error, short_path,
};
use crate::xhtml::push_entity_ref;
use crate::zip_io::{
    ZipBudget, ZipIndex, normalize_path, parent_dir, percent_decode, read_zip_into,
    read_zip_string, resolve_path,
};

/// Maximum UTF-8 bytes buffered for a single OPF metadata field or TOC label.
const MAX_META_TEXT_BYTES: usize = 16 * 1024;
/// Maximum `dc:creator` entries retained from OPF metadata.
const MAX_METADATA_AUTHORS: usize = 256;

fn push_bounded_str(dst: &mut String, src: &str, max_bytes: usize) {
    let remaining = max_bytes.saturating_sub(dst.len());
    if remaining == 0 || src.is_empty() {
        return;
    }
    if src.len() <= remaining {
        dst.push_str(src);
        return;
    }
    let mut end = remaining;
    while end > 0 && !src.is_char_boundary(end) {
        end -= 1;
    }
    if end > 0 {
        dst.push_str(&src[..end]);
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
    pub(crate) spine: Vec<String>,
    pub(crate) page_progression_direction: Option<PageDirection>,
    pub(crate) primary_writing_mode: Option<SourceWritingMode>,
    pub(crate) toc_id: Option<String>,
    pub(crate) nav_path: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct TocEntry {
    pub(crate) label: String,
    pub(crate) file_path: String,
    pub(crate) fragment: Option<String>,
}

pub(crate) fn check_drm_encryption<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    warnings: &mut ImportWarningLog,
) -> bool {
    let mut raw = Vec::new();
    if read_zip_into(
        archive,
        zip_index,
        "META-INF/encryption.xml",
        &mut raw,
        budget,
    )
    .is_err()
    {
        return false;
    }
    let xml = String::from_utf8_lossy(&raw);
    let mut reader = Reader::from_str(&xml);
    let mut has_non_font_encryption = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("EncryptionMethod") =>
            {
                let alg = attr_value(&e, "Algorithm")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_font_obfuscation =
                    alg.contains("idpf.org/2008/embedding") || alg.contains("adobe.com/pdf/enc");
                if !is_font_obfuscation {
                    has_non_font_encryption = true;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if has_non_font_encryption {
        warnings.push_summary(
            "EPUB contains META-INF/encryption.xml declaring encrypted/DRM content; protected chapters may fail to parse or render as unreadable text",
        );
    }
    has_non_font_encryption
}

pub(crate) fn parse_container_opf_path<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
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
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local_name(e.name().as_ref()) == "rootfile" =>
            {
                if let Some(path) = attr_value(&e, "full-path") {
                    if path.len() > MAX_EPUB_PATH_BYTES * 4 {
                        return Err(ImportError::InvalidStructure(format!(
                            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
                        )));
                    }
                    let norm = normalize_path(&percent_decode(&path));
                    if norm.len() > MAX_EPUB_PATH_BYTES {
                        return Err(ImportError::InvalidStructure(format!(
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
    Err(ImportError::InvalidStructure(
        "META-INF/container.xml missing rootfile full-path".into(),
    ))
}

pub(crate) fn parse_opf(
    xml: &str,
    opf_dir: &str,
    warnings: &mut ImportWarningLog,
) -> Result<OpfData, ImportError> {
    let mut reader = Reader::from_str(xml);

    let mut metadata = WorkMetadata::default();
    let mut manifest = HashMap::new();
    let mut manifest_by_path = HashMap::new();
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
                                    warnings.push_with(|| {
                                        format!(
                                            "OPF spine declares unrecognized page-progression-direction='{}'; ignoring",
                                            short_path(&ppd)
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
                        &mut manifest_item_count,
                        &mut manifest_path_bytes,
                        &mut nav_path,
                    )?,
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            if spine.len() >= MAX_EPUB_SPINE_ITEMS {
                                return Err(ImportError::InvalidStructure(format!(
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
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                "item" => register_manifest_item(
                    &e,
                    opf_dir,
                    &mut manifest,
                    &mut manifest_by_path,
                    &mut manifest_item_count,
                    &mut manifest_path_bytes,
                    &mut nav_path,
                )?,
                "itemref" => {
                    if let Some(idref) = attr_value(&e, "idref") {
                        if spine.len() >= MAX_EPUB_SPINE_ITEMS {
                            return Err(ImportError::InvalidStructure(format!(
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
            },
            Ok(Event::Text(e)) if current_meta_tag.is_some() => {
                push_bounded_str(&mut meta_text, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            // Legacy EPUBs wrap metadata values in CDATA sections.
            Ok(Event::CData(e)) if current_meta_tag.is_some() => {
                push_bounded_str(&mut meta_text, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::GeneralRef(e)) if current_meta_tag.is_some() => {
                if meta_text.len() < MAX_META_TEXT_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_str(&mut meta_text, &decoded, MAX_META_TEXT_BYTES);
                }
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
                            "creator" if metadata.authors.len() < MAX_METADATA_AUTHORS => {
                                metadata.authors.push(val);
                            }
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
            Err(e) => return Err(ImportError::Parse(format_xml_error("OPF", &e))),
            _ => {}
        }
    }

    Ok(OpfData {
        metadata,
        manifest,
        manifest_by_path,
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
    let Some(name) = attr_value(e, "name") else {
        return;
    };
    if !name.trim().eq_ignore_ascii_case("primary-writing-mode") {
        return;
    }
    let Some(content) = attr_value(e, "content") else {
        return;
    };
    let norm = content.trim().to_ascii_lowercase();
    match norm.as_str() {
        "vertical-rl" | "tb-rl" => *out_mode = Some(SourceWritingMode::VerticalRl),
        "horizontal-rl" => *out_mode = Some(SourceWritingMode::HorizontalRtl),
        "horizontal-lr" | "horizontal-tb" => *out_mode = Some(SourceWritingMode::HorizontalLtr),
        "" => {}
        _ => {
            warnings.push_with(|| {
                format!(
                    "{} declares unrecognized primary-writing-mode='{}'; ignoring",
                    short_path(origin),
                    short_path(&content)
                )
            });
        }
    }
}

fn register_manifest_item(
    e: &BytesStart<'_>,
    opf_dir: &str,
    manifest: &mut HashMap<String, ManifestItem>,
    manifest_by_path: &mut HashMap<String, String>,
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
        return Err(ImportError::InvalidStructure(format!(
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
        return Ok(());
    }
    if href.len() > MAX_EPUB_PATH_BYTES * 4 {
        return Err(ImportError::InvalidStructure(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
        )));
    }
    let raw_media_type = attr_value(e, "media-type").unwrap_or_default();
    let media_type = sanitize_mime_essence(&raw_media_type).unwrap_or_default();
    let properties = attr_value(e, "properties").unwrap_or_default();
    let path = resolve_path(opf_dir, &percent_decode(&href));
    if path.len() > MAX_EPUB_PATH_BYTES {
        return Err(ImportError::InvalidStructure(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_PATH_BYTES} bytes per archive path); simplify or repack the source EPUB first"
        )));
    }
    *manifest_path_bytes = manifest_path_bytes
        .saturating_add(path.len())
        .saturating_add(id.len());
    if *manifest_path_bytes > MAX_EPUB_MANIFEST_BYTES {
        return Err(ImportError::InvalidStructure(format!(
            "EPUB exceeds import content limit (maximum {} MiB of manifest paths); split or simplify the source EPUB first",
            MAX_EPUB_MANIFEST_BYTES / (1024 * 1024)
        )));
    }

    if properties.split_whitespace().any(|p| p == "nav") {
        *nav_path = Some(path.clone());
    }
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
) -> Result<Vec<TocEntry>, ImportError> {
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
            return Ok(entries);
        }
    }

    if let Some(path) = &opf.nav_path
        && let Ok(xml) = read_zip_string(archive, zip_index, path, budget, warnings)
    {
        return parse_epub3_nav(&xml, &parent_dir(path), content_budget);
    }

    Ok(Vec::new())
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
    let mut cur_label = String::new();
    let mut collapsed_label: Option<String> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => {
                        cur_label.clear();
                        collapsed_label = None;
                    }
                    "text" if in_nav_map => in_text = true,
                    "content" if in_nav_map => {
                        if let Some(src) = attr_value(&e, "src") {
                            let label =
                                collapsed_label.get_or_insert_with(|| collapse_ws(&cur_label));
                            push_toc_href(&mut entries, ncx_dir, label, &src, content_budget)?;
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
                    let label = collapsed_label.get_or_insert_with(|| collapse_ws(&cur_label));
                    push_toc_href(&mut entries, ncx_dir, label, &src, content_budget)?;
                }
            }
            Ok(Event::Text(e)) if in_nav_map && in_text => {
                let before = cur_label.len();
                push_bounded_str(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
                if cur_label.len() != before {
                    collapsed_label = None;
                }
            }
            Ok(Event::CData(e)) if in_nav_map && in_text => {
                let before = cur_label.len();
                push_bounded_str(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
                if cur_label.len() != before {
                    collapsed_label = None;
                }
            }
            Ok(Event::GeneralRef(e)) if in_nav_map && in_text => {
                if cur_label.len() < MAX_META_TEXT_BYTES {
                    let before = cur_label.len();
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_str(&mut cur_label, &decoded, MAX_META_TEXT_BYTES);
                    if cur_label.len() != before {
                        collapsed_label = None;
                    }
                }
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
    Ok(entries)
}

fn parse_epub3_nav(
    xml: &str,
    nav_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<Vec<TocEntry>, ImportError> {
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
            Ok(Event::Text(e)) if cur_href.is_some() => {
                push_bounded_str(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::CData(e)) if cur_href.is_some() => {
                push_bounded_str(&mut cur_label, e.as_ref(), MAX_META_TEXT_BYTES);
            }
            Ok(Event::GeneralRef(e)) if cur_href.is_some() => {
                if cur_label.len() < MAX_META_TEXT_BYTES {
                    let mut decoded = String::new();
                    push_entity_ref(e.as_ref(), &mut decoded);
                    push_bounded_str(&mut cur_label, &decoded, MAX_META_TEXT_BYTES);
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
                    push_toc_href(&mut entries, nav_dir, &cur_label, &href, content_budget)?;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(entries)
}

fn push_toc_href(
    entries: &mut Vec<TocEntry>,
    base_dir: &str,
    raw_label: &str,
    raw_href: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    // Charge every TOC target unconditionally (including `base_dir` and fragment-only `#` at
    // archive root) before decoding or resolving paths so empty-path or deep-dir floods stay bounded.
    content_budget.add_toc_entry(
        raw_label
            .len()
            .saturating_add(raw_href.len())
            .saturating_add(base_dir.len())
            .max(1),
    )?;
    let (file_part, frag) = match raw_href.split_once('#') {
        Some((f, id)) => (f, Some(id)),
        None => (raw_href, None),
    };
    let raw_frag_len = frag.map_or(0, str::len);
    if file_part.len() > MAX_EPUB_PATH_BYTES * 4 || raw_frag_len > MAX_EPUB_PATH_BYTES * 4 {
        return Ok(());
    }
    let file_path = resolve_path(base_dir, &percent_decode(file_part));
    if !file_path.is_empty() && file_path.len() <= MAX_EPUB_PATH_BYTES {
        let label = collapse_ws(raw_label);
        entries.push(TocEntry {
            label,
            file_path,
            fragment: frag.map(str::to_string),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssAlignValue {
    Left,
    Center,
    Right,
    End,
    Justify,
    Inherit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CssSimpleSelector {
    pub(crate) tag: Option<String>,
    pub(crate) classes: Vec<String>,
}

impl CssSimpleSelector {
    fn canonical_str(&self) -> String {
        let mut s = String::new();
        if let Some(ref t) = self.tag {
            s.push_str(t);
        }
        for c in &self.classes {
            s.push('.');
            s.push_str(c);
        }
        s
    }
}

/// Complex-rule selector segment with stylesheet class names interned to `u32` IDs so matching
/// never hashes or compares variable-length class strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InternedSimpleSelector {
    pub(crate) tag: Option<String>,
    /// Sorted, deduplicated interned class IDs.
    pub(crate) classes: Vec<u32>,
}

impl InternedSimpleSelector {
    /// Matches this selector against `tag` and a **sorted** slice of interned element class IDs.
    pub(crate) fn matches(&self, tag: &str, sorted_elem_class_ids: &[u32]) -> bool {
        if let Some(ref req_tag) = self.tag
            && req_tag != tag
        {
            return false;
        }
        self.classes
            .iter()
            .all(|req| sorted_elem_class_ids.binary_search(req).is_ok())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssCombinator {
    Descendant,
    Child,
}

/// Compact integer identifier for an alignment origin (CSS rule, inline style, or HTML `align`
/// attribute), replacing string-hashed keys so book-wide start-edge suppression indexes a dense
/// `Vec<usize>` in O(1) with zero hashing and zero collision risk on both Native and WASM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct OriginId(pub(crate) u32);

impl OriginId {
    pub(crate) const STYLE: Self = Self(0);
    pub(crate) const ALIGN_ATTR: Self = Self(1);
    /// Dedicated overflow bucket when distinct local `<style>` selectors exceed the cap, so
    /// capped local origins never alias `OriginId::STYLE`.
    const LOCAL_OVERFLOW: Self = Self(2);
    const FIRST_RULE_ID: u32 = 3;
}

/// Allocates sequential `OriginId`s across manifest and per-chapter `<style>` rules.
#[derive(Debug)]
pub(crate) struct OriginAllocator {
    next_id: u32,
    /// Interns local `<style>` selectors not present in the manifest stylesheet across chapters
    /// using a `BTreeMap` (guaranteed O(log N) worst-case, zero hash-collision exposure on WASM).
    local_ids: BTreeMap<String, OriginId>,
}

impl Default for OriginAllocator {
    fn default() -> Self {
        Self::new()
    }
}

impl OriginAllocator {
    pub(crate) fn new() -> Self {
        Self {
            next_id: OriginId::FIRST_RULE_ID,
            local_ids: BTreeMap::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.next_id as usize
    }

    fn alloc_fresh(&mut self) -> OriginId {
        let id = OriginId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn intern_local(&mut self, key: String) -> OriginId {
        if let Some(&id) = self.local_ids.get(&key) {
            return id;
        }
        if self.local_ids.len() >= MAX_SIMPLE_ALIGN_RULES {
            return OriginId::LOCAL_OVERFLOW;
        }
        let id = self.alloc_fresh();
        self.local_ids.insert(key, id);
        id
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CssComplexRule {
    /// Maximal contiguous `Child` (`>`) runs in the ancestor chain, separated by `Descendant` gaps.
    /// Splitting on `Descendant` makes right-to-left matching greedy-optimal with zero backtracking.
    pub(crate) child_runs: Vec<Vec<InternedSimpleSelector>>,
    /// True when the last ancestor segment is linked to `subject` by `>` (direct child).
    pub(crate) subject_is_direct_child: bool,
    /// Deduplicated interned class IDs required somewhere in the ancestor chain.
    pub(crate) required_ancestor_classes: Vec<u32>,
    pub(crate) subject: InternedSimpleSelector,
    pub(crate) class_count: u16,
    pub(crate) tag_count: u16,
    pub(crate) order: u32,
    pub(crate) important: bool,
    pub(crate) value: CssAlignValue,
    pub(crate) origin_id: OriginId,
}

const MAX_SIMPLE_ALIGN_RULES: usize = 65_536;
const MAX_COMPLEX_ALIGN_RULES: usize = 1024;
const MAX_SELECTOR_SEGMENTS: usize = 8;
const MAX_CLASSES_PER_SELECTOR: usize = 16;
/// Maximum byte length of a CSS tag name (HTML/SVG/MathML tags are <= 14 bytes).
pub(crate) const MAX_CSS_TAG_BYTES: usize = 64;
/// Maximum byte length of a CSS class token tracked for alignment rules.
const MAX_CSS_CLASS_BYTES: usize = 128;

pub(crate) type SimpleAlignRule = (u32, bool, CssAlignValue, OriginId);

#[derive(Debug, Default)]
pub(crate) struct CssAlignRules {
    next_order: u32,
    next_class_id: u32,
    simple_rule_count: usize,
    /// Incremented whenever a complex rule is added or modified, so per-document `<style>` closes
    /// only refresh `<html>` and invalidate complex caches when the complex rule set actually changes.
    pub(crate) complex_revision: u32,
    /// `.class` -> `(cascade_order, important, CssAlignValue, origin_id)` (case-sensitive class).
    pub(crate) classes: BTreeMap<String, SimpleAlignRule>,
    /// `class` -> (`tag` -> `SimpleAlignRule`) for O(log C + log T) lookups with zero key cloning.
    pub(crate) tag_classes: BTreeMap<String, BTreeMap<String, SimpleAlignRule>>,
    /// Multi-class (`.a.b`, `p.a.b`) and descendant/child (`.poem p`, `div.poem > p`) rules
    /// containing at least one class selector.
    pub(crate) complex_rules: Vec<CssComplexRule>,
    /// O(log N) lookup from canonical selector string to index in `complex_rules`.
    complex_index_by_key: BTreeMap<String, usize>,
    /// Intern table mapping complex-rule class names to compact `u32` IDs.
    class_intern: BTreeMap<String, u32>,
    /// Interned IDs for classes appearing in `complex_rules` subject segments.
    pub(crate) complex_subject_class_ids: BTreeMap<String, u32>,
    /// Interned IDs for classes appearing in `complex_rules` ancestor segments only; `AncestorStack`
    /// ignores classes outside this map so simple `.class` rules never bloat ancestor lookups.
    pub(crate) complex_ancestor_class_ids: BTreeMap<String, u32>,
    /// Complex rules whose subject has at least one class, indexed by `subject.classes[0]`.
    pub(crate) complex_by_subject_class: BTreeMap<u32, Vec<usize>>,
    /// Complex rules whose subject has no class, indexed by `required_ancestor_classes[0]`.
    pub(crate) complex_by_ancestor_class: BTreeMap<u32, Vec<usize>>,
}

impl CssAlignRules {
    pub(crate) fn new_local_overlay(manifest: &CssAlignRules) -> Self {
        Self {
            next_order: manifest.next_order,
            // Reserve the high bit so local interned class IDs never collide with manifest IDs.
            next_class_id: 1u32 << 31,
            ..Self::default()
        }
    }

    pub(crate) fn has_simple_rules(&self) -> bool {
        !self.classes.is_empty() || !self.tag_classes.is_empty()
    }

    pub(crate) fn lookup_tag_class(&self, tag: &str, cls: &str) -> Option<SimpleAlignRule> {
        self.tag_classes.get(cls)?.get(tag).copied()
    }

    fn intern_class(&mut self, cls: &str) -> u32 {
        if let Some(&id) = self.class_intern.get(cls) {
            return id;
        }
        let id = self.next_class_id;
        self.next_class_id = self.next_class_id.wrapping_add(1);
        self.class_intern.insert(cls.to_string(), id);
        id
    }

    pub(crate) fn insert_class(
        &mut self,
        cls: String,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssAlignRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        if let Some(existing) = self.classes.get_mut(&cls) {
            if important || !existing.1 {
                *existing = (self.next_order, important, val, existing.3);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.classes
                .get(&cls)
                .map(|r| r.3)
                .unwrap_or_else(|| origins.intern_local(format!(".{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.classes
            .insert(cls, (self.next_order, important, val, origin_id));
    }

    pub(crate) fn insert_tag_class(
        &mut self,
        tag: String,
        cls: String,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssAlignRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        if let Some(existing) = self.tag_classes.get_mut(&cls).and_then(|m| m.get_mut(&tag)) {
            if important || !existing.1 {
                *existing = (self.next_order, important, val, existing.3);
            }
            return;
        }
        if self.simple_rule_count >= MAX_SIMPLE_ALIGN_RULES {
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.lookup_tag_class(&tag, &cls)
                .map(|r| r.3)
                .unwrap_or_else(|| origins.intern_local(format!("{tag}.{cls}")))
        } else {
            origins.alloc_fresh()
        };
        self.simple_rule_count += 1;
        self.tag_classes
            .entry(cls)
            .or_default()
            .insert(tag, (self.next_order, important, val, origin_id));
    }

    pub(crate) fn insert_complex(
        &mut self,
        ancestors: Vec<(CssSimpleSelector, CssCombinator)>,
        subject: CssSimpleSelector,
        val: CssAlignValue,
        important: bool,
        manifest: Option<&CssAlignRules>,
        origins: &mut OriginAllocator,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let mut class_count = u16::try_from(subject.classes.len()).unwrap_or(u16::MAX);
        let mut tag_count = u16::from(subject.tag.is_some());
        let mut selector_key = String::new();
        for (sel, comb) in &ancestors {
            class_count =
                class_count.saturating_add(u16::try_from(sel.classes.len()).unwrap_or(u16::MAX));
            tag_count = tag_count.saturating_add(u16::from(sel.tag.is_some()));
            selector_key.push_str(&sel.canonical_str());
            match comb {
                CssCombinator::Descendant => selector_key.push(' '),
                CssCombinator::Child => selector_key.push_str(" > "),
            }
        }
        selector_key.push_str(&subject.canonical_str());

        if let Some(&existing_idx) = self.complex_index_by_key.get(&selector_key) {
            let existing = &mut self.complex_rules[existing_idx];
            if important || !existing.important {
                existing.order = self.next_order;
                existing.important = important;
                existing.value = val;
                self.complex_revision = self.complex_revision.wrapping_add(1);
            }
            return;
        }
        if self.complex_rules.len() >= MAX_COMPLEX_ALIGN_RULES {
            return;
        }
        let origin_id = if let Some(m) = manifest {
            m.complex_index_by_key
                .get(&selector_key)
                .map(|&idx| m.complex_rules[idx].origin_id)
                .unwrap_or_else(|| origins.intern_local(selector_key.clone()))
        } else {
            origins.alloc_fresh()
        };
        let subject_is_direct_child = ancestors
            .last()
            .is_some_and(|(_, comb)| *comb == CssCombinator::Child);
        let mut subject_ids = Vec::with_capacity(subject.classes.len());
        for cls in &subject.classes {
            let id = self.intern_class(cls);
            self.complex_subject_class_ids.insert(cls.clone(), id);
            subject_ids.push(id);
        }
        subject_ids.sort_unstable();
        subject_ids.dedup();
        let interned_subject = InternedSimpleSelector {
            tag: subject.tag,
            classes: subject_ids,
        };

        let mut required_ancestor_classes: Vec<u32> = Vec::new();
        let mut child_runs: Vec<Vec<InternedSimpleSelector>> = Vec::new();
        let mut current_run: Vec<InternedSimpleSelector> = Vec::new();
        for (sel, comb) in ancestors {
            let mut seg_ids = Vec::with_capacity(sel.classes.len());
            for cls in &sel.classes {
                let id = self.intern_class(cls);
                self.complex_ancestor_class_ids.insert(cls.clone(), id);
                seg_ids.push(id);
                if !required_ancestor_classes.contains(&id) {
                    required_ancestor_classes.push(id);
                }
            }
            seg_ids.sort_unstable();
            seg_ids.dedup();
            current_run.push(InternedSimpleSelector {
                tag: sel.tag,
                classes: seg_ids,
            });
            if comb == CssCombinator::Descendant {
                child_runs.push(std::mem::take(&mut current_run));
            }
        }
        if !current_run.is_empty() {
            child_runs.push(current_run);
        }
        let idx = self.complex_rules.len();
        if let Some(&anchor) = interned_subject.classes.first() {
            self.complex_by_subject_class
                .entry(anchor)
                .or_default()
                .push(idx);
        } else if let Some(&anchor) = required_ancestor_classes.first() {
            self.complex_by_ancestor_class
                .entry(anchor)
                .or_default()
                .push(idx);
        }
        self.complex_index_by_key.insert(selector_key, idx);
        self.complex_rules.push(CssComplexRule {
            child_runs,
            subject_is_direct_child,
            required_ancestor_classes,
            subject: interned_subject,
            class_count,
            tag_count,
            order: self.next_order,
            important,
            value: val,
            origin_id,
        });
        self.complex_revision = self.complex_revision.wrapping_add(1);
    }
}

#[derive(Debug, Default)]
pub(crate) struct CssStyleSummary {
    pub(crate) has_vertical_rl: bool,
    pub(crate) align_rules: CssAlignRules,
}

pub(crate) fn scan_css_styles<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    manifest: &HashMap<String, ManifestItem>,
    budget: &mut ZipBudget,
    origins: &mut OriginAllocator,
    warnings: &mut ImportWarningLog,
) -> CssStyleSummary {
    let mut summary = CssStyleSummary::default();
    let mut css_paths: Vec<&str> = manifest
        .values()
        .filter(|m| {
            m.media_type.eq_ignore_ascii_case("text/css")
                || m.path.to_ascii_lowercase().ends_with(".css")
        })
        .map(|m| m.path.as_str())
        .collect();
    css_paths.sort_unstable();
    css_paths.dedup();
    for path in css_paths {
        if let Ok(css) = read_zip_string(archive, zip_index, path, budget, warnings) {
            if !summary.has_vertical_rl && css_declares_vertical_rl(&css) {
                summary.has_vertical_rl = true;
            }
            parse_css_align_rules(&css, &mut summary.align_rules, None, origins);
        }
    }
    summary
}

pub(crate) fn parse_css_align_decl(raw: &str) -> Option<(CssAlignValue, bool)> {
    let lowered_full = raw.trim().to_ascii_lowercase();
    let (val_part, important) = match lowered_full.split_once('!') {
        Some((v, rest)) => (
            v.trim(),
            rest.split_whitespace().next() == Some("important"),
        ),
        None => (lowered_full.as_str(), false),
    };
    let first_tok = val_part.split_whitespace().next().unwrap_or("");
    let val = match first_tok {
        "left" | "-webkit-left" | "-moz-left" => CssAlignValue::Left,
        "center" | "-webkit-center" | "-moz-center" => CssAlignValue::Center,
        "right" | "-webkit-right" | "-moz-right" => CssAlignValue::Right,
        "end" => CssAlignValue::End,
        "justify" | "justify-all" | "start" | "initial" | "unset" => CssAlignValue::Justify,
        "inherit" => CssAlignValue::Inherit,
        _ => return None,
    };
    Some((val, important))
}

pub(crate) fn parse_css_align_value(raw: &str) -> Option<CssAlignValue> {
    parse_css_align_decl(raw).map(|(v, _)| v)
}

pub(crate) fn parse_inline_style_text_align_decl(style: &str) -> Option<(CssAlignValue, bool)> {
    let stripped = strip_css_comments(style);
    let mut found: Option<(CssAlignValue, bool)> = None;
    for decl in stripped.split(';') {
        if let Some((prop, val)) = decl.split_once(':')
            && prop.trim().eq_ignore_ascii_case("text-align")
            && let Some((parsed, imp)) = parse_css_align_decl(val)
            && found.is_none_or(|(_, prev_imp)| imp || !prev_imp)
        {
            found = Some((parsed, imp));
        }
    }
    found
}

/// Extracts `.class`, `tag.class`, multi-class, and descendant/child `text-align` rules (such as
/// `.poem p` or `div.poem > p`) from top-level CSS rules.
/// Skips `@`-rules (`@media`, `@page`, `@font-face`), pseudo/attribute/sibling/ID selectors, and
/// tag-only selectors with no class anywhere (`body`, `p`, `div p`). Single dominant start-edge
/// selectors (>50% of paragraphs) are stripped book-wide during post-processing.
pub(crate) fn parse_css_align_rules(
    css: &str,
    out: &mut CssAlignRules,
    manifest: Option<&CssAlignRules>,
    origins: &mut OriginAllocator,
) {
    let stripped = strip_css_comments(css);
    let bytes = stripped.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let sel_start = i;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                i += 1;
                continue;
            }
            if b == b'{' || b == b';' {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b';' {
            // Top-level @import / @charset / @namespace statement.
            i += 1;
            continue;
        }
        let selector_list = stripped[sel_start..i].trim();
        // Advance through the matching `{ ... }` block tracking nested braces and quoted strings.
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        let mut body_quote: Option<u8> = None;
        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if let Some(q) = body_quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    body_quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => body_quote = Some(b),
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 || selector_list.starts_with('@') {
            continue;
        }
        let body_end = i - 1;
        let body = &stripped[body_start..body_end];
        let Some((align_val, important)) = parse_inline_style_text_align_decl(body) else {
            continue;
        };

        for raw_sel in selector_list.split(',') {
            let Some((ancestors, subject)) = parse_align_selector(raw_sel) else {
                continue;
            };
            if ancestors.is_empty() && subject.classes.len() == 1 {
                let cls = subject.classes.into_iter().next().unwrap();
                match subject.tag {
                    None => out.insert_class(cls, align_val, important, manifest, origins),
                    Some(tag) => {
                        out.insert_tag_class(tag, cls, align_val, important, manifest, origins)
                    }
                }
            } else {
                out.insert_complex(ancestors, subject, align_val, important, manifest, origins);
            }
        }
    }
}

fn parse_simple_selector(tok: &str) -> Option<CssSimpleSelector> {
    if tok.is_empty() {
        return None;
    }
    let mut parts = tok.split('.');
    let first = parts.next()?;
    let tag = if first.is_empty() {
        None
    } else if first.len() <= MAX_CSS_TAG_BYTES && first.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Some(first.to_ascii_lowercase())
    } else {
        return None;
    };
    let mut classes = Vec::new();
    let mut raw_count = 0usize;
    for cls in parts {
        if cls.is_empty() || cls.len() > MAX_CSS_CLASS_BYTES {
            return None;
        }
        raw_count += 1;
        if raw_count > MAX_CLASSES_PER_SELECTOR {
            return None;
        }
        classes.push(cls.to_string());
    }
    classes.sort();
    classes.dedup();
    if tag.is_none() && classes.is_empty() {
        return None;
    }
    Some(CssSimpleSelector { tag, classes })
}

fn parse_align_selector(
    raw: &str,
) -> Option<(Vec<(CssSimpleSelector, CssCombinator)>, CssSimpleSelector)> {
    let sel = raw.trim();
    if sel.is_empty()
        || sel.bytes().any(|b| {
            matches!(
                b,
                b'+' | b'~' | b':' | b'[' | b']' | b'#' | b'*' | b'(' | b')' | b'@'
            )
        })
    {
        return None;
    }

    let bytes = sel.as_bytes();
    let mut i = 0usize;
    let mut segments: Vec<CssSimpleSelector> = Vec::new();
    let mut combinators: Vec<CssCombinator> = Vec::new();

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if !segments.is_empty() {
            let comb = if bytes[i] == b'>' {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= bytes.len() || bytes[i] == b'>' {
                    return None;
                }
                CssCombinator::Child
            } else {
                CssCombinator::Descendant
            };
            combinators.push(comb);
        } else if bytes[i] == b'>' {
            return None;
        }

        let tok_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
            i += 1;
        }
        let parsed = parse_simple_selector(&sel[tok_start..i])?;
        segments.push(parsed);
        if segments.len() > MAX_SELECTOR_SEGMENTS {
            return None;
        }
    }

    if segments.is_empty() || combinators.len() + 1 != segments.len() {
        return None;
    }
    // Require at least one class selector somewhere in the chain so global tag-only rules
    // (`body`, `p`, `div p`, `body > p`) never override Quire's book typography.
    if !segments.iter().any(|s| !s.classes.is_empty()) {
        return None;
    }
    let subject = segments.pop()?;
    let ancestors = segments.into_iter().zip(combinators).collect();
    Some((ancestors, subject))
}

pub(crate) fn css_declares_vertical_rl(css: &str) -> bool {
    let stripped = strip_css_comments(css);
    let low = stripped.to_ascii_lowercase();
    for decl in low.split([';', '{', '}']) {
        if let Some((prop, val)) = decl.split_once(':') {
            let p = prop.trim();
            if matches!(
                p,
                "writing-mode" | "-epub-writing-mode" | "-webkit-writing-mode"
            ) {
                let first_tok = val
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches("!important");
                if matches!(first_tok, "vertical-rl" | "tb-rl") {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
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

use std::collections::{HashMap, HashSet};
use std::io::Read;

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::images::sanitize_mime_essence;
use quire_core::importer::ImportError;
use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES as MAX_EPUB_PATH_BYTES,
    format_bounded_display, short_path,
};
use quire_core::importer::postprocess::{is_collapsible_ws, is_invisible_junk};
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, normalize_path, parent_dir, percent_decode, read_zip_into,
    read_zip_string, resolve_href,
};
use quire_core::model::{
    NodeKind, PageDirection, SourceWritingMode, WorkMetadata, names_no_language,
};
use quire_core::policy::MAX_TOC_GROUP_LABELS;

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

/// Appends `src` into `dst` while filtering invisible junk, collapsing repeated prose whitespace
/// runs into a single ASCII space (typographic spaces such as NBSP stay, as in
/// [`is_collapsible_ws`]), suppressing leading whitespace of every kind, and capping output at
/// `max_bytes`. Keeps OPF metadata and NCX/Nav `<text>` collection strictly O(n) with zero
/// quadratic re-collapse scans even across alternating whitespace/content chunks.
fn push_bounded_collapsed_ws(dst: &mut String, src: &str, max_bytes: usize) {
    if dst.len() >= max_bytes || src.is_empty() {
        return;
    }
    for ch in src.chars() {
        if is_invisible_junk(ch) || (dst.is_empty() && ch.is_whitespace()) {
            continue;
        }
        if is_collapsible_ws(ch) {
            if !dst.ends_with(' ') {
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
    pub(crate) cover_path: Option<String>,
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
    /// Spine `<itemref>`s marked `linear="no"`. They import in reading order like any other.
    pub(crate) non_linear_spine_items: usize,
    /// Spine indices marked `linear="no"` so they stay standalone instead of merging as
    /// continuations into a preceding chapter.
    pub(crate) non_linear_indices: HashSet<usize>,
}

impl OpfData {
    /// Gives every file the name its archive member has (`ZipIndex::canonical_path`), so a link
    /// that spells it another way still reaches the same key. When two items turn out to be one
    /// member, the media type stays that of the item that spells it the same.
    pub(crate) fn use_archive_names(&mut self, zip_index: &ZipIndex) {
        let rename = |path: &mut String| {
            *path = zip_index.canonical_path(std::mem::take(path));
        };
        for item in self.manifest.values_mut() {
            rename(&mut item.path);
        }
        self.nav_path.iter_mut().for_each(rename);
        self.cover_path.iter_mut().for_each(rename);
        let mut aliases: Vec<(String, String)> = self
            .manifest_by_path
            .keys()
            .map(|path| (path.clone(), zip_index.canonical_path(path.clone())))
            .filter(|(path, canonical)| path != canonical)
            .collect();
        aliases.sort_unstable();
        for (path, canonical) in aliases {
            if let Some(media_type) = self.manifest_by_path.remove(&path) {
                self.manifest_by_path.entry(canonical).or_insert(media_type);
            }
        }
    }
}

/// Maximum UTF-8 bytes retained for an EPUB 3 `<nav>` group label or a container title.
pub(crate) const MAX_CONTAINER_TITLE_BYTES: usize = 512;

/// The table of contents in reading order. Every entry's parent comes before it.
#[derive(Debug, Default)]
pub(crate) struct OpfToc {
    pub(crate) entries: Vec<TocEntry>,
    /// Group labels left out past [`MAX_TOC_GROUP_LABELS`].
    pub(crate) labels_over_limit: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct TocEntry {
    pub(crate) label: String,
    /// Where the entry points; `None` for a nav group label (`<li><span>`) that links nowhere.
    pub(crate) link: Option<TocLink>,
    /// The entry this one nests under, from NCX `navPoint` or nav `<li>` nesting.
    pub(crate) parent: Option<usize>,
    /// The kind a nav `epub:type` declares on the entry's `<a>` or `<span>`.
    pub(crate) nav_kind: Option<NodeKind>,
    /// The entry is marked [`crate::UNTITLED_CLASS`]: its label is a display fallback such as
    /// "Chapter 2", not the title of the node it starts.
    pub(crate) untitled: bool,
}

impl TocEntry {
    /// The title the entry gives the node it starts: empty for an entry marked untitled.
    pub(crate) fn title(&self) -> &str {
        if self.untitled { "" } else { &self.label }
    }
}

/// What a nav entry's own `<a>` or `<span>` declares about the node it starts.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct NavMarks {
    pub(crate) kind: Option<NodeKind>,
    pub(crate) untitled: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct TocLink {
    pub(crate) file_path: String,
    /// The `#id` part, `None` when the link names the whole file.
    pub(crate) fragment: Option<String>,
}

impl TocLink {
    pub(crate) fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref().filter(|f| !f.is_empty())
    }
}

/// Truncates `s` to at most `max_bytes` on a UTF-8 char boundary, trimming trailing whitespace.
pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s.trim_end();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end()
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
        warnings.push_structured_summary(StructuredWarning::from(WarningDetail::EpubDrmDetected));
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
    let mut cover_id = None;
    let mut cover_image_id = None;
    let mut non_linear_spine_items = 0usize;
    let mut non_linear_indices = HashSet::new();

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
                                        StructuredWarning::from(
                                            WarningDetail::EpubUnrecognizedDirection {
                                                value: short_path(&ppd).into_owned(),
                                            },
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
                        &mut cover_image_id,
                    )?,
                    "itemref" => push_spine_itemref(
                        &e,
                        &mut spine,
                        &mut non_linear_spine_items,
                        &mut non_linear_indices,
                    )?,
                    "meta" if in_metadata => {
                        if attr_value(&e, "name").is_some_and(|n| n.eq_ignore_ascii_case("cover")) {
                            cover_id = attr_value(&e, "content");
                        }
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
                        &mut cover_image_id,
                    )?,
                    "itemref" => push_spine_itemref(
                        &e,
                        &mut spine,
                        &mut non_linear_spine_items,
                        &mut non_linear_indices,
                    )?,
                    "meta" if in_metadata => {
                        if attr_value(&e, "name").is_some_and(|n| n.eq_ignore_ascii_case("cover")) {
                            cover_id = attr_value(&e, "content");
                        }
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
                    let val = meta_text.trim();
                    if !val.is_empty() {
                        match tag {
                            "title" if metadata.title.is_empty() => {
                                metadata.title = val.to_string();
                            }
                            "creator" if metadata.authors.len() < MAX_METADATA_AUTHORS => {
                                metadata.authors.push(val.to_string());
                            }
                            // EPUB requires a language, so a book without one says `und`.
                            "language"
                                if metadata.language.is_none() && !names_no_language(val) =>
                            {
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

    // EPUB 3 names the image on the manifest item. EPUB 2 points to its id from metadata.
    let cover_path = [cover_image_id, cover_id]
        .into_iter()
        .flatten()
        .filter_map(|id| manifest.get(id.trim()))
        .find(|item| item.media_type.starts_with("image/"))
        .map(|item| item.path.clone());
    Ok(OpfData {
        cover_path,
        metadata,
        manifest,
        manifest_by_path,
        remote_manifest_ids,
        spine,
        page_progression_direction,
        primary_writing_mode,
        toc_id,
        nav_path,
        non_linear_spine_items,
        non_linear_indices,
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

/// Adds an `<itemref>` to the spine. One with no `idref` attribute goes in with an empty idref,
/// which names no manifest item, so it gets the unknown-idref warning a blank `idref` gets.
fn push_spine_itemref(
    e: &BytesStart<'_>,
    spine: &mut Vec<String>,
    non_linear_spine_items: &mut usize,
    non_linear_indices: &mut HashSet<usize>,
) -> Result<(), ImportError> {
    if spine.len() >= MAX_EPUB_SPINE_ITEMS {
        return Err(ImportError::ContentLimit(format!(
            "EPUB exceeds import content limit (maximum {MAX_EPUB_SPINE_ITEMS} spine itemrefs); split the source EPUB into smaller files first"
        )));
    }
    if attr_value(e, "linear").is_some_and(|v| v.trim() == "no") {
        *non_linear_spine_items += 1;
        non_linear_indices.insert(spine.len());
    }
    spine.push(attr_value(e, "idref").unwrap_or_default());
    Ok(())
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
    cover_image_id: &mut Option<String>,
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
    if properties.split_whitespace().any(|p| p == "cover-image") {
        *cover_image_id = Some(id.clone());
    }
    remote_manifest_ids.remove(&id);
    manifest_by_path.insert(path.clone(), media_type.clone());
    manifest.insert(id, ManifestItem { path, media_type });
    Ok(())
}

/// Reads the table of contents. Its links name each file as `OpfData::use_archive_names` does.
pub(crate) fn load_toc<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    opf: &OpfData,
    budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<OpfToc, ImportError> {
    let mut toc = read_toc(archive, zip_index, opf, budget, content_budget, warnings)?;
    for link in toc.entries.iter_mut().filter_map(|e| e.link.as_mut()) {
        link.file_path = zip_index.canonical_path(std::mem::take(&mut link.file_path));
    }
    Ok(toc)
}

fn read_toc<R: Read + std::io::Seek>(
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
                labels_over_limit: 0,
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

/// The open NCX `navPoint`s or nav `<li>`s, innermost last. Each frame keeps the entry it made
/// and the nearest entry an enclosing frame had made when it opened, so finding the entry a new
/// item hangs under never walks the open frames, however deep the TOC nests.
#[derive(Default)]
struct OpenItems {
    /// `(made, enclosing)` per open item.
    frames: Vec<(Option<usize>, Option<usize>)>,
}

impl OpenItems {
    fn open(&mut self) {
        let enclosing = self.innermost_entry();
        self.frames.push((None, enclosing));
    }

    fn close(&mut self) {
        self.frames.pop();
    }

    fn depth(&self) -> usize {
        self.frames.len()
    }

    /// The entry an entry of the innermost item hangs under: the innermost enclosing item that
    /// made one. An enclosing item makes its entry only outside the items it holds, so the value
    /// kept when the innermost item opened is still current.
    fn parent(&self) -> Option<usize> {
        self.frames.last().and_then(|&(_, enclosing)| enclosing)
    }

    /// The innermost entry any open item made.
    fn innermost_entry(&self) -> Option<usize> {
        self.frames
            .last()
            .and_then(|&(made, enclosing)| made.or(enclosing))
    }

    /// Whether the innermost item is open and has made no entry yet.
    fn awaits_entry(&self) -> bool {
        self.frames.last().is_some_and(|(made, _)| made.is_none())
    }

    /// Records `entry` as the innermost item's own, unless it already made one.
    fn record(&mut self, entry: Option<usize>) {
        if let Some((made, _)) = self.frames.last_mut()
            && made.is_none()
        {
            *made = entry;
        }
    }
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
    // One frame per open `navPoint`: the entry its first `content` made.
    let mut nav_points = OpenItems::default();
    let mut cur_label = String::new();

    let push_content = |e: &BytesStart<'_>,
                        entries: &mut Vec<TocEntry>,
                        nav_points: &mut OpenItems,
                        label: &str,
                        content_budget: &mut ImportContentBudget|
     -> Result<(), ImportError> {
        let Some(src) = attr_value(e, "src") else {
            return Ok(());
        };
        let parent = nav_points.parent();
        let pushed = push_toc_link(
            entries,
            ncx_dir,
            label,
            &src,
            parent,
            NavMarks::default(),
            content_budget,
        )?;
        nav_points.record(pushed);
        Ok(())
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                content_budget.add_xml_element()?;
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => {
                        nav_points.open();
                        cur_label.clear();
                    }
                    "text" if in_nav_map => in_text = true,
                    "content" if in_nav_map => push_content(
                        &e,
                        &mut entries,
                        &mut nav_points,
                        cur_label.trim(),
                        content_budget,
                    )?,
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                content_budget.add_xml_element()?;
                if in_nav_map && local_name(e.name().as_ref()) == "content" {
                    push_content(
                        &e,
                        &mut entries,
                        &mut nav_points,
                        cur_label.trim(),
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
                        nav_points.close();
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

/// Reads the `epub:type="toc"` list of an EPUB 3 navigation document. Each `<li>` makes at most
/// one entry from its first link, or, when it has no link, from a `<span>` whose `epub:type`
/// declares a kind: a group label that links nowhere. The children of an untyped `<span>`
/// label hang under the enclosing entry. Lists deeper than `MAX_NAV_DEPTH` hang under the
/// deepest kept item.
pub(crate) fn parse_epub3_nav(
    xml: &str,
    nav_dir: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<OpfToc, ImportError> {
    const MAX_NAV_DEPTH: usize = 64;

    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut entries = Vec::new();
    let mut group_labels = 0usize;
    let mut labels_over_limit = 0usize;

    let mut in_toc_nav = false;
    let mut cur_href: Option<String> = None;
    let mut cur_anchor = NavMarks::default();
    let mut cur_label = String::new();
    // One frame per open `<li>`: the entry it made.
    let mut li_stack = OpenItems::default();
    let mut li_overflow = 0usize;
    let mut span_depth = 0usize;
    let mut span_marks = NavMarks::default();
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
                            if li_stack.depth() >= MAX_NAV_DEPTH {
                                li_overflow += 1;
                            } else {
                                li_stack.open();
                            }
                        }
                        "span" if cur_href.is_none() && li_overflow == 0 => {
                            if span_depth > 0 {
                                span_depth += 1;
                            } else if li_stack.awaits_entry()
                                && let Some(kind) = parse_nav_container_kind(&e)
                            {
                                span_depth = 1;
                                span_marks = NavMarks {
                                    kind: Some(kind),
                                    untitled: has_untitled_class(&e),
                                };
                                span_label.clear();
                            }
                        }
                        "a" if cur_href.is_none() => {
                            // A link inside a group label makes the item a link, and the
                            // label's declared kind and untitled mark go with it.
                            let label = if span_depth > 0 {
                                std::mem::take(&mut span_marks)
                            } else {
                                NavMarks::default()
                            };
                            span_depth = 0;
                            cur_href = attr_value(&e, "href");
                            cur_anchor = if li_overflow == 0 {
                                NavMarks {
                                    kind: parse_nav_container_kind(&e).or(label.kind),
                                    untitled: has_untitled_class(&e) || label.untitled,
                                }
                            } else {
                                NavMarks::default()
                            };
                            cur_label.clear();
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
                    // Past `MAX_NAV_DEPTH` the item hangs under the deepest kept item.
                    let parent = if li_overflow == 0 {
                        li_stack.parent()
                    } else {
                        li_stack.innermost_entry()
                    };
                    let pushed = push_toc_link(
                        &mut entries,
                        nav_dir,
                        cur_label.trim(),
                        &href,
                        parent,
                        std::mem::take(&mut cur_anchor),
                        content_budget,
                    )?;
                    if li_overflow == 0 {
                        li_stack.record(pushed);
                    }
                } else if tag == "span" && span_depth > 0 {
                    span_depth -= 1;
                    if span_depth == 0 {
                        let marks = std::mem::take(&mut span_marks);
                        let title = truncate_utf8_bytes(&span_label, MAX_CONTAINER_TITLE_BYTES);
                        let parent = li_stack.parent();
                        if !title.is_empty() && li_stack.awaits_entry() {
                            if group_labels >= MAX_TOC_GROUP_LABELS {
                                labels_over_limit += 1;
                            } else {
                                content_budget.add_toc_entry(title.len().max(1))?;
                                group_labels += 1;
                                li_stack.record(Some(entries.len()));
                                entries.push(TocEntry {
                                    label: title.to_string(),
                                    link: None,
                                    parent,
                                    nav_kind: marks.kind,
                                    untitled: marks.untitled,
                                });
                            }
                        }
                    }
                } else if tag == "li" && in_toc_nav {
                    if li_overflow > 0 {
                        li_overflow -= 1;
                    } else {
                        li_stack.close();
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(OpfToc {
        entries,
        labels_over_limit,
    })
}

/// Whether a nav `<a>` or `<span>` carries [`crate::UNTITLED_CLASS`].
fn has_untitled_class(e: &BytesStart<'_>) -> bool {
    attr_value(e, "class").is_some_and(|c| c.split_whitespace().any(|t| t == crate::UNTITLED_CLASS))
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

/// Appends the entry for one TOC link and returns its index, or `None` when the path is unusable.
fn push_toc_link(
    entries: &mut Vec<TocEntry>,
    base_dir: &str,
    collapsed_label: &str,
    raw_href: &str,
    parent: Option<usize>,
    nav: NavMarks,
    content_budget: &mut ImportContentBudget,
) -> Result<Option<usize>, ImportError> {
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
        return Ok(None);
    }
    let file_path = resolve_href(base_dir, file_part);
    if file_path.is_empty() || file_path.len() > MAX_EPUB_PATH_BYTES {
        return Ok(None);
    }
    entries.push(TocEntry {
        label: collapsed_label.to_string(),
        link: Some(TocLink {
            file_path,
            fragment: frag.map(str::to_string),
        }),
        parent,
        nav_kind: nav.kind,
        untitled: nav.untitled,
    });
    Ok(Some(entries.len() - 1))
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

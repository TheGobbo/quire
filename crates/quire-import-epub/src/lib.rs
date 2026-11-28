use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use base64::Engine as _;
use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, PageDirection, SourceWritingMode,
    TextDirection, Work, WorkMetadata, is_rtl_language, primary_lang_subtag,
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

/// Pre-indexed ZIP entry names supporting exact lookup plus Unicode NFC/NFD fallback.
struct ZipIndex {
    exact: HashSet<String>,
    by_nfc: HashMap<String, String>,
}

impl ZipIndex {
    fn build<R: Read + std::io::Seek>(archive: &ZipArchive<R>, warnings: &mut Vec<String>) -> Self {
        let mut exact = HashSet::with_capacity(archive.len());
        let mut by_nfc = HashMap::with_capacity(archive.len());
        let mut warned_dups: HashSet<String> = HashSet::new();
        for name in archive.file_names().flatten() {
            let owned = name.into_owned();
            let norm_nfc: String = normalize_path(&owned).nfc().collect();
            if !owned.ends_with('/')
                && !exact.insert(owned.clone())
                && warned_dups.insert(owned.clone())
            {
                warnings.push(format!(
                    "EPUB archive contains duplicate entry '{owned}'; using last occurrence"
                ));
            }
            by_nfc.insert(norm_nfc, owned);
        }
        Self { exact, by_nfc }
    }

    fn resolve<'a>(&'a self, normalized_path: &'a str) -> Option<&'a str> {
        if self.exact.contains(normalized_path) {
            return Some(normalized_path);
        }
        let key: String = normalized_path.nfc().collect();
        self.by_nfc.get(&key).map(String::as_str)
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
        let mut import_warnings: Vec<String> = Vec::new();
        let zip_index = ZipIndex::build(&archive, &mut import_warnings);
        let mut budget = ZipBudget::new();

        let has_drm_encryption =
            check_drm_encryption(&mut archive, &zip_index, &mut budget, &mut import_warnings);

        let opf_path =
            parse_container_opf_path(&mut archive, &zip_index, &mut budget, &mut import_warnings)?;
        let opf_dir = parent_dir(&opf_path);
        let opf_xml = match read_zip_string(
            &mut archive,
            &zip_index,
            &opf_path,
            &mut budget,
            &mut import_warnings,
        ) {
            Ok(xml) => xml,
            Err(_) if has_drm_encryption => {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            Err(err) => return Err(err),
        };
        let opf = match parse_opf(&opf_xml, &opf_dir) {
            Ok(o) => o,
            Err(_) if has_drm_encryption => {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            Err(err) => return Err(err),
        };
        import_warnings.extend(opf.warnings.iter().cloned());

        let toc_entries = load_toc(
            &mut archive,
            &zip_index,
            &opf,
            &mut budget,
            &mut import_warnings,
        );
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
            source_page_direction: opf.page_progression_direction,
            source_writing_mode: None,
            detected_language: None,
            import_warnings: Vec::new(),
        };

        let mut any_vertical_css = opf.primary_writing_mode == Some(SourceWritingMode::VerticalRl)
            || scan_css_vertical_writing_mode(
                &mut archive,
                &zip_index,
                &opf.manifest,
                &mut budget,
                &mut import_warnings,
            );
        let mut rtl_files = 0usize;
        let mut ltr_files = 0usize;
        let mut xhtml_lang_counts: HashMap<String, (String, usize)> = HashMap::new();
        let mut total_lang_files = 0usize;

        let mut next_node_id = 1u32;
        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut seen_spine_idrefs: HashSet<&str> = HashSet::new();
        let mut seen_titles: HashSet<String> = HashSet::new();
        let mut linked_image_targets: HashMap<AssetId, String> = HashMap::new();
        let mut lightbox_full_images: HashMap<String, AssetId> = HashMap::new();
        let mut data_uri_seq = 0usize;
        let mut raw_buf = Vec::with_capacity(32 * 1024);

        let xhtml_spine_count = opf
            .spine
            .iter()
            .filter_map(|idref| opf.manifest.get(idref))
            .filter(|item| is_xhtml_media_type(&item.media_type))
            .count();

        for idref in &opf.spine {
            if !seen_spine_idrefs.insert(idref.as_str()) {
                import_warnings.push(format!(
                    "OPF spine repeats itemref '{idref}'; duplicate chapter content imported"
                ));
            }
            let Some(item) = opf.manifest.get(idref) else {
                return Err(ImportError::InvalidStructure(format!(
                    "spine references unknown manifest idref '{idref}'"
                )));
            };
            if !is_xhtml_media_type(&item.media_type) {
                continue;
            }

            raw_buf.clear();
            if zip_index.resolve(&item.path).is_none() {
                import_warnings.push(format!(
                    "spine file '{}' is missing from the EPUB archive and was skipped",
                    item.path
                ));
                continue;
            }
            if let Err(err) = read_zip_into(
                &mut archive,
                &zip_index,
                &item.path,
                &mut raw_buf,
                &mut budget,
            ) {
                if has_drm_encryption {
                    return Err(ImportError::InvalidStructure(
                        "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                    ));
                }
                return Err(err);
            }
            let xhtml = decode_xml_bytes(&raw_buf, &item.path, &mut import_warnings);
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
            // Split an XHTML file on TOC fragment anchors unless an unfragmented TOC entry already
            // owns the file in a multi-file EPUB (e.g. EPUB 2 NCX subsection anchors `#s1`, `#s2`
            // inside `ch0.xhtml`).
            let use_fragment_splits =
                !frag_splits.is_empty() && !(has_unfragmented_toc && xhtml_spine_count > 1);
            let allow_leading_continuation = use_fragment_splits
                && !has_unfragmented_toc
                && work
                    .tree
                    .last()
                    .is_some_and(|n| n.kind == NodeKind::Chapter);
            let default_title = file_toc
                .and_then(|v| v.first())
                .map(|e| e.label.clone())
                .unwrap_or_default();

            let (sections, doc_meta) = match parse_xhtml_sections(
                &xhtml,
                &item.path,
                &file_dir,
                &default_title,
                if use_fragment_splits {
                    Some(&frag_splits)
                } else {
                    None
                },
                allow_leading_continuation,
                &mut archive,
                &zip_index,
                &mut budget,
                &opf.manifest_by_path,
                &mut work.assets,
                &mut seen_assets,
                &mut data_uri_seq,
                &mut linked_image_targets,
                &mut import_warnings,
            ) {
                Ok(parsed) => parsed,
                Err(_) if has_drm_encryption => {
                    return Err(ImportError::InvalidStructure(
                        "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                    ));
                }
                Err(err) => return Err(err),
            };
            if doc_meta.has_vertical_style {
                any_vertical_css = true;
            }
            match doc_meta.dir {
                Some(TextDirection::Rtl) => rtl_files += 1,
                Some(TextDirection::Ltr) => ltr_files += 1,
                None => {}
            }
            if let Some(ref lang_raw) = doc_meta.lang {
                let primary = primary_lang_subtag(lang_raw);
                if !primary.is_empty() {
                    total_lang_files += 1;
                    let entry = xhtml_lang_counts
                        .entry(primary)
                        .or_insert_with(|| (lang_raw.clone(), 0));
                    entry.1 += 1;
                }
            }

            for (sec_idx, sec) in sections.into_iter().enumerate() {
                if sec.blocks.is_empty() && sec.title.is_empty() {
                    continue;
                }
                if sec.is_lightbox_wrapper
                    && sec.blocks.len() == 1
                    && let Block::Image { ref asset_id, .. } = sec.blocks[0]
                {
                    lightbox_full_images.insert(item.path.clone(), asset_id.clone());
                }
                if sec.is_continuation
                    && sec_idx == 0
                    && let Some(prev) = work.tree.last_mut()
                    && prev.kind == NodeKind::Chapter
                {
                    prev.blocks.extend(sec.blocks);
                    continue;
                }
                // Merge a heading-less table-only TOC continuation whose `<title>` duplicates an
                // earlier chapter onto the immediately preceding empty TOC node (e.g. Gutenberg PT "INDICE").
                if sec.used_html_title_fallback
                    && seen_titles.contains(&sec.title)
                    && let Some(prev) = work.tree.last_mut()
                    && prev.blocks.is_empty()
                    && is_toc_title(&prev.title)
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
                seen_titles.insert(title.clone());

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

        // Single-file EPUB fallback: when the entire book landed inside a single Chapter node
        // (no TOC fragment splits) with multiple `<h2>` (or `<h1>`) chapter headings, split it
        // cleanly into separate LiteraryNodes so chapters, TOC, Recto starts, and Auto-Split work.
        split_single_file_heading_chapters(&mut work);

        // Upgrade inline thumbnails wrapped in `<a href="wrapper.xhtml"><img src="thumb"/></a>`
        // to their higher-resolution counterpart inside the lightbox wrapper page.
        upgrade_lightbox_thumbnails(&mut work, &linked_image_targets, &lightbox_full_images);

        // Reconcile OPF `dc:language` against chapter XHTML `xml:lang`/`lang` and `dir`.
        // Never let boilerplate XHTML `en` override a specific non-English OPF language (e.g. `el`/`pl`),
        // but DO override missing or generic `en` OPF metadata when chapters declare a real script language (e.g. `he` + `dir="rtl"`).
        let opf_primary = work
            .metadata
            .language
            .as_deref()
            .map(primary_lang_subtag)
            .unwrap_or_default();
        if let Some((top_primary, (top_raw, top_count))) = xhtml_lang_counts
            .iter()
            .max_by_key(|(k, (_, count))| (*count, k.as_str()))
            && (opf_primary.is_empty() || opf_primary == "en")
            && top_primary != "en"
            && *top_count * 2 >= total_lang_files
        {
            work.detected_language = Some(top_raw.clone());
            if !opf_primary.is_empty() && opf_primary != *top_primary {
                let rtl_note = if rtl_files > 0 { " (dir=\"rtl\")" } else { "" };
                import_warnings.push(format!(
                    "OPF metadata declares language '{}', but chapter XHTML declares '{top_raw}'{rtl_note}; using '{top_raw}' for typesetting",
                    work.metadata.language.as_deref().unwrap_or("")
                ));
            }
        }

        let eff_lang = work.effective_language().unwrap_or("").to_string();
        if any_vertical_css {
            work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
            if opf.page_progression_direction == Some(PageDirection::Rtl) {
                import_warnings.push(
                    "EPUB declares vertical-rl (tategaki) writing mode with right-bound page progression; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally with right-bound pages (page_direction: 'rtl')"
                        .into(),
                );
            } else {
                import_warnings.push(
                    "EPUB declares vertical-rl (tategaki) writing mode; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally (set page_direction: 'rtl' if you want right-bound pages)"
                        .into(),
                );
            }
        } else if (rtl_files > 0 && rtl_files >= ltr_files)
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || is_rtl_language(&eff_lang)
        {
            work.source_writing_mode = Some(SourceWritingMode::HorizontalRtl);
            if opf.page_progression_direction == Some(PageDirection::Ltr) {
                import_warnings.push(
                    "EPUB OPF spine declares page-progression-direction='ltr', conflicting with RTL content; Quire defaults to RTL text and right-bound pages"
                        .into(),
                );
            }
        } else if ltr_files > 0
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalLtr)
            || opf.page_progression_direction == Some(PageDirection::Ltr)
        {
            work.source_writing_mode = Some(SourceWritingMode::HorizontalLtr);
        }

        if work.tree.is_empty() {
            if has_drm_encryption {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            return Err(ImportError::InvalidStructure(
                "EPUB spine contains no readable XHTML chapters".into(),
            ));
        }
        if work.metadata.title.is_empty() {
            work.metadata.title = "Untitled".to_string();
        } else if work.metadata.title.chars().count() > 500 {
            let orig_len = work.metadata.title.chars().count();
            let mut truncated: String = work.metadata.title.chars().take(499).collect();
            truncated.push('…');
            work.metadata.title = truncated;
            import_warnings.push(format!(
                "EPUB metadata title was overly long ({orig_len} chars) and was truncated to 500 characters for safe typesetting"
            ));
        }
        work.import_warnings = import_warnings;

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
    page_progression_direction: Option<PageDirection>,
    primary_writing_mode: Option<SourceWritingMode>,
    warnings: Vec<String>,
    toc_id: Option<String>,
    nav_path: Option<String>,
}

#[derive(Debug, Default)]
struct XhtmlDocMeta {
    dir: Option<TextDirection>,
    lang: Option<String>,
    has_vertical_style: bool,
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
    used_html_title_fallback: bool,
}

fn check_drm_encryption<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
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
        warnings.push(
            "EPUB contains META-INF/encryption.xml declaring encrypted/DRM content; protected chapters may fail to parse or render as unreadable text"
                .into(),
        );
    }
    has_non_font_encryption
}

fn upgrade_lightbox_thumbnails(
    work: &mut Work,
    linked_image_targets: &HashMap<AssetId, String>,
    lightbox_full_images: &HashMap<String, AssetId>,
) {
    if linked_image_targets.is_empty() || lightbox_full_images.is_empty() {
        return;
    }
    let pixel_area = |id: &AssetId| -> Option<u64> {
        let asset = work.assets.get(id)?;
        let (w, h) = image::ImageReader::new(Cursor::new(&asset.bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        Some(u64::from(w) * u64::from(h))
    };

    let mut upgrade_map: HashMap<AssetId, AssetId> = HashMap::new();
    for (thumb_id, wrapper_path) in linked_image_targets {
        if let Some(full_id) = lightbox_full_images.get(wrapper_path)
            && full_id != thumb_id
            && let (Some(thumb_area), Some(full_area)) = (pixel_area(thumb_id), pixel_area(full_id))
            && full_area > thumb_area
        {
            upgrade_map.insert(thumb_id.clone(), full_id.clone());
        }
    }
    if upgrade_map.is_empty() {
        return;
    }

    fn rewrite_blocks(blocks: &mut [Block], upgrade_map: &HashMap<AssetId, AssetId>) {
        for b in blocks {
            match b {
                Block::Image { asset_id, .. } => {
                    if let Some(better) = upgrade_map.get(asset_id) {
                        *asset_id = better.clone();
                    }
                }
                Block::BlockQuote(inner) => rewrite_blocks(inner, upgrade_map),
                _ => {}
            }
        }
    }

    for node in &mut work.tree {
        if node.title.starts_with("Image Wrapper:") {
            continue;
        }
        rewrite_blocks(&mut node.blocks, &upgrade_map);
    }
}

fn is_toc_title(title: &str) -> bool {
    matches!(
        title.trim().to_ascii_lowercase().as_str(),
        "table of contents" | "contents" | "indice" | "índice" | "sumario" | "sumário"
    )
}

fn parse_container_opf_path<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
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
                    let norm = normalize_path(&percent_decode(&path));
                    if zip_index.resolve(&norm).is_some() {
                        return Ok(norm);
                    }
                    if fallback_path.is_none() {
                        fallback_path = Some(norm);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format!("container.xml: {e}"))),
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

fn parse_opf(xml: &str, opf_dir: &str) -> Result<OpfData, ImportError> {
    let mut reader = Reader::from_str(xml);

    let mut metadata = WorkMetadata::default();
    let mut manifest = HashMap::new();
    let mut manifest_by_path = HashMap::new();
    let mut spine = Vec::new();
    let mut page_progression_direction = None;
    let mut primary_writing_mode = None;
    let mut warnings = Vec::new();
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
                                    warnings.push(format!(
                                        "OPF spine declares unrecognized page-progression-direction='{ppd}'; ignoring"
                                    ));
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
                        &mut nav_path,
                    ),
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            spine.push(idref);
                        }
                    }
                    "meta" if in_metadata => {
                        inspect_writing_mode_meta(
                            &e,
                            "OPF metadata",
                            &mut primary_writing_mode,
                            &mut warnings,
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
                    &mut nav_path,
                ),
                "itemref" => {
                    if let Some(idref) = attr_value(&e, "idref") {
                        spine.push(idref);
                    }
                }
                "meta" if in_metadata => {
                    inspect_writing_mode_meta(
                        &e,
                        "OPF metadata",
                        &mut primary_writing_mode,
                        &mut warnings,
                    );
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
        page_progression_direction,
        primary_writing_mode,
        warnings,
        toc_id,
        nav_path,
    })
}

fn inspect_writing_mode_meta(
    e: &BytesStart<'_>,
    origin: &str,
    out_mode: &mut Option<SourceWritingMode>,
    warnings: &mut Vec<String>,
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
            warnings.push(format!(
                "{origin} declares unrecognized primary-writing-mode='{content}'; ignoring"
            ));
        }
    }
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
    let path = resolve_path(opf_dir, &percent_decode(&href));

    if properties.split_whitespace().any(|p| p == "nav") {
        *nav_path = Some(path.clone());
    }
    manifest_by_path.insert(path.clone(), media_type.clone());
    manifest.insert(id, ManifestItem { path, media_type });
}

fn load_toc<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    opf: &OpfData,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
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
        && let Ok(xml) = read_zip_string(archive, zip_index, &path, budget, warnings)
    {
        let entries = parse_ncx(&xml, &parent_dir(&path));
        if !entries.is_empty() {
            return entries;
        }
    }

    if let Some(path) = &opf.nav_path
        && let Ok(xml) = read_zip_string(archive, zip_index, path, budget, warnings)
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
    let mut ruby = RubyState::default();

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
                        ruby.reset();
                    }
                } else {
                    let is_void = is_html_void_tag(&tag);
                    if !is_void {
                        depth += 1;
                    }
                    if skip_backlink_depth > 0 {
                        if !is_void {
                            skip_backlink_depth += 1;
                        }
                    } else if tag == "a"
                        && attr_value(&e, "role")
                            .as_deref()
                            .is_some_and(|r| r.contains("doc-backlink"))
                    {
                        skip_backlink_depth = 1;
                    } else {
                        match tag.as_str() {
                            "ruby" => ruby.start(),
                            "rb" if ruby.active => ruby.start_rb(),
                            "rt" if ruby.active => ruby.start_rt(),
                            "rp" if ruby.active => ruby.in_rp = true,
                            "span" => {
                                if !ruby.active {
                                    if classify_ruby_span(&e, false)
                                        == Some(RubySpanRole::Container)
                                    {
                                        ruby.start_span();
                                    }
                                } else {
                                    let role =
                                        classify_ruby_span(&e, true).unwrap_or(RubySpanRole::Other);
                                    ruby.enter_span(role);
                                }
                            }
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
                if ruby.active {
                    ruby.push_text(e.as_ref());
                } else {
                    push_styled_text(
                        &mut buf,
                        e.as_ref(),
                        em_depth,
                        strong_depth,
                        sup_depth,
                        sub_depth,
                    );
                }
            }
            Ok(Event::GeneralRef(e)) if active_id.is_some() && skip_backlink_depth == 0 => {
                let mut decoded = String::new();
                push_entity_ref(e.as_ref(), &mut decoded);
                if ruby.active {
                    ruby.push_text(&decoded);
                } else {
                    push_styled_text(
                        &mut buf,
                        &decoded,
                        em_depth,
                        strong_depth,
                        sup_depth,
                        sub_depth,
                    );
                }
            }
            Ok(Event::End(e)) if active_id.is_some() => {
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_html_void_tag(&tag) {
                    continue;
                }
                if skip_backlink_depth > 0 {
                    skip_backlink_depth -= 1;
                } else {
                    match tag.as_str() {
                        "rp" if ruby.active => ruby.in_rp = false,
                        "rt" if ruby.active => ruby.end_rt(),
                        "ruby" if ruby.active => {
                            ruby.finish_into(
                                &mut buf,
                                em_depth,
                                strong_depth,
                                sup_depth,
                                sub_depth,
                            );
                        }
                        "span" if !ruby.span_stack.is_empty() => {
                            ruby.leave_span(&mut buf, em_depth, strong_depth, sup_depth, sub_depth);
                        }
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

fn pg_boilerplate_section_title(tag: &str, e: &BytesStart<'_>) -> Option<&'static str> {
    if !matches!(tag, "header" | "section" | "footer" | "div") {
        return None;
    }
    let id = attr_value(e, "id").unwrap_or_default().to_ascii_lowercase();
    let class = attr_value(e, "class")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if id == "pg-header" || (class.contains("pg-boilerplate") && class.contains("pgheader")) {
        Some("Project Gutenberg Header")
    } else if id == "pg-footer" || (class.contains("pg-boilerplate") && class.contains("pgfooter"))
    {
        Some("Project Gutenberg Footer")
    } else {
        None
    }
}

fn is_skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script" | "style" | "button" | "iframe" | "audio" | "video" | "object" | "noscript"
    )
}

/// HTML5 void elements have no closing tag when parsed leniently (`check_end_names = false`),
/// so they must never increment/decrement nesting depth counters.
fn is_html_void_tag(tag: &str) -> bool {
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

fn is_hidden_element(e: &BytesStart<'_>) -> bool {
    for attr in e.attributes().flatten() {
        let k = local_name(attr.key.as_ref());
        if k.eq_ignore_ascii_case("hidden") {
            return true;
        }
        if k.eq_ignore_ascii_case("style") {
            let v = attr.value.as_ref().to_ascii_lowercase();
            for decl in v.split(';') {
                if let Some((prop, val)) = decl.split_once(':')
                    && prop.trim() == "display"
                    && val
                        .split_whitespace()
                        .next()
                        .is_some_and(|tok| tok == "none" || tok == "none!important")
                {
                    return true;
                }
            }
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn parse_xhtml_sections<R: Read + std::io::Seek>(
    xhtml: &str,
    source_path: &str,
    file_dir: &str,
    default_title: &str,
    fragment_splits: Option<&HashMap<&str, &str>>,
    allow_leading_continuation: bool,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    data_uri_seq: &mut usize,
    linked_image_targets: &mut HashMap<AssetId, String>,
    import_warnings: &mut Vec<String>,
) -> Result<(Vec<ParsedSection>, XhtmlDocMeta), ImportError> {
    let footnote_defs = collect_footnote_defs(xhtml);
    let mut referenced_footnotes: HashSet<String> = HashSet::new();
    let mut doc_meta = XhtmlDocMeta::default();

    let mut reader = Reader::from_str(xhtml);
    reader.config_mut().check_end_names = false;

    let mut sections: Vec<ParsedSection> = Vec::new();
    // Only treat blocks preceding the first fragment anchor as a continuation of the previous
    // chapter when the file has no unfragmented TOC entry of its own and a previous chapter exists.
    let mut cur_title = if allow_leading_continuation {
        String::new()
    } else {
        default_title.to_string()
    };
    let mut cur_is_continuation = allow_leading_continuation;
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
    let mut pg_boilerplate_depth: usize = 0;
    let mut pg_boilerplate_is_header = false;
    let mut after_pg_header = false;
    let mut saw_pg_footer = false;
    let mut active_link_href: Option<String> = None;
    let mut link_depth: usize = 0;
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
    let mut ruby = RubyState::default();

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
                let is_void = is_html_void_tag(&tag);
                if tag == "html" {
                    capture_doc_meta(&e, &mut doc_meta);
                }
                if tag == "head" {
                    in_head = true;
                    continue;
                }
                if tag == "title" && in_head {
                    in_title = true;
                    continue;
                }
                if in_head {
                    if tag == "meta" {
                        let mut meta_mode = None;
                        inspect_writing_mode_meta(&e, source_path, &mut meta_mode, import_warnings);
                        if meta_mode == Some(SourceWritingMode::VerticalRl) {
                            doc_meta.has_vertical_style = true;
                        }
                    }
                    continue;
                }
                if skip_depth > 0 {
                    if !is_void {
                        skip_depth += 1;
                    }
                    continue;
                }
                if is_skipped_tag(&tag) || is_hidden_element(&e) {
                    if !is_void {
                        skip_depth = 1;
                    }
                    continue;
                }
                if footnote_aside_depth > 0 {
                    if !is_void {
                        footnote_aside_depth += 1;
                    }
                    continue;
                }
                if noteref_depth > 0 {
                    if !is_void {
                        noteref_depth += 1;
                    }
                    continue;
                }

                if tag == "body" {
                    capture_doc_meta(&e, &mut doc_meta);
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

                // Isolate Project Gutenberg `#pg-header` and `#pg-footer` boilerplate containers
                // into dedicated sections so adjacent real text (Half Title / final chapter) stays intact.
                if pg_boilerplate_depth > 0 {
                    if !is_void {
                        pg_boilerplate_depth += 1;
                    }
                } else if let Some(pg_title) = pg_boilerplate_section_title(&tag, &e) {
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
                        let flushed_title = if cur_title.is_empty() && !cur_is_continuation {
                            collapse_ws(&html_title)
                        } else {
                            std::mem::take(&mut cur_title)
                        };
                        sections.push(ParsedSection {
                            title: flushed_title,
                            blocks: std::mem::take(&mut cur_blocks),
                            is_continuation: cur_is_continuation,
                            is_lightbox_wrapper: false,
                            used_html_title_fallback: false,
                        });
                    }
                    cur_title = pg_title.to_string();
                    cur_is_continuation = false;
                    pg_boilerplate_is_header = pg_title == "Project Gutenberg Header";
                    if !pg_boilerplate_is_header {
                        saw_pg_footer = true;
                    }
                    pg_boilerplate_depth = 1;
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
                        let is_leading_opener = !matched_any_fragment
                            && (!allow_leading_continuation
                                || cur_blocks.iter().all(|b| {
                                    matches!(
                                        b,
                                        Block::BlockQuote(_)
                                            | Block::Image { .. }
                                            | Block::SceneBreak
                                            | Block::Heading { .. }
                                    )
                                }));
                        if !is_leading_opener {
                            sections.push(ParsedSection {
                                title: std::mem::take(&mut cur_title),
                                blocks: std::mem::take(&mut cur_blocks),
                                is_continuation: cur_is_continuation,
                                is_lightbox_wrapper: false,
                                used_html_title_fallback: false,
                            });
                        }
                    }
                    cur_title = new_title.to_string();
                    cur_is_continuation = false;
                    matched_any_fragment = true;
                }

                if link_depth > 0 && !is_void {
                    link_depth += 1;
                }

                match tag.as_str() {
                    "a" => {
                        if let Some(href) = attr_value(&e, "href") {
                            if let Some((_, frag)) = href.split_once('#')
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
                                link_depth = link_depth.saturating_sub(1);
                                continue;
                            }
                            if !href.trim().starts_with('#')
                                && !href.trim().starts_with("http://")
                                && !href.trim().starts_with("https://")
                            {
                                active_link_href =
                                    Some(resolve_path(file_dir, &percent_decode(&href)));
                                link_depth = 1;
                            }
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
                    "ruby" => {
                        if !in_cell
                            && !in_list_item
                            && table_depth == 0
                            && !active_para
                            && active_heading.is_none()
                        {
                            active_para = true;
                        }
                        ruby.start();
                    }
                    "rb" if ruby.active => ruby.start_rb(),
                    "rt" if ruby.active => ruby.start_rt(),
                    "rp" if ruby.active => ruby.in_rp = true,
                    "span" => {
                        if !ruby.active {
                            if classify_ruby_span(&e, false) == Some(RubySpanRole::Container) {
                                if !in_cell
                                    && !in_list_item
                                    && table_depth == 0
                                    && !active_para
                                    && active_heading.is_none()
                                {
                                    active_para = true;
                                }
                                ruby.start_span();
                            }
                        } else {
                            let role = classify_ruby_span(&e, true).unwrap_or(RubySpanRole::Other);
                            ruby.enter_span(role);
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
                            source_path,
                            file_dir,
                            archive,
                            zip_index,
                            budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            data_uri_seq,
                            active_link_href.as_deref(),
                            linked_image_targets,
                            import_warnings,
                            &mut cur_blocks,
                        )?;
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                if in_head {
                    let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                    if tag == "meta" {
                        let mut meta_mode = None;
                        inspect_writing_mode_meta(&e, source_path, &mut meta_mode, import_warnings);
                        if meta_mode == Some(SourceWritingMode::VerticalRl) {
                            doc_meta.has_vertical_style = true;
                        }
                    }
                    continue;
                }
                if skip_depth > 0 || footnote_aside_depth > 0 || noteref_depth > 0 {
                    continue;
                }
                let tag = local_name(e.name().as_ref()).to_ascii_lowercase();
                if is_skipped_tag(&tag) || is_hidden_element(&e) {
                    continue;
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
                        let is_leading_opener = !matched_any_fragment
                            && (!allow_leading_continuation
                                || cur_blocks.iter().all(|b| {
                                    matches!(
                                        b,
                                        Block::BlockQuote(_)
                                            | Block::Image { .. }
                                            | Block::SceneBreak
                                            | Block::Heading { .. }
                                    )
                                }));
                        if !is_leading_opener {
                            sections.push(ParsedSection {
                                title: std::mem::take(&mut cur_title),
                                blocks: std::mem::take(&mut cur_blocks),
                                is_continuation: cur_is_continuation,
                                is_lightbox_wrapper: false,
                                used_html_title_fallback: false,
                            });
                        }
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
                            source_path,
                            file_dir,
                            archive,
                            zip_index,
                            budget,
                            manifest_by_path,
                            assets,
                            seen_assets,
                            data_uri_seq,
                            active_link_href.as_deref(),
                            linked_image_targets,
                            import_warnings,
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
                    if ruby.active {
                        ruby.push_text(txt);
                    } else if in_cell {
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
                    if ruby.active {
                        ruby.push_text(&decoded);
                    } else if in_cell {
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
                if is_html_void_tag(&tag) {
                    continue;
                }
                if tag == "head" {
                    in_head = false;
                    continue;
                }
                if tag == "title" {
                    in_title = false;
                    continue;
                }
                if skip_depth > 0 {
                    skip_depth -= 1;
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
                if link_depth > 0 {
                    link_depth -= 1;
                    if link_depth == 0 {
                        active_link_href = None;
                    }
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
                            let mut cleaned =
                                normalize_inlines(std::mem::take(&mut list_item_inlines));
                            strip_leading_list_bullet(&mut cleaned);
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
                    "rp" if ruby.active => ruby.in_rp = false,
                    "rt" if ruby.active => ruby.end_rt(),
                    "ruby" if ruby.active => {
                        let target = if in_cell {
                            &mut cell_inlines
                        } else if in_list_item {
                            &mut list_item_inlines
                        } else {
                            &mut inlines
                        };
                        ruby.finish_into(target, em_depth, strong_depth, sup_depth, sub_depth);
                    }
                    "span" if !ruby.span_stack.is_empty() => {
                        let target = if in_cell {
                            &mut cell_inlines
                        } else if in_list_item {
                            &mut list_item_inlines
                        } else {
                            &mut inlines
                        };
                        ruby.leave_span(target, em_depth, strong_depth, sup_depth, sub_depth);
                    }
                    "em" | "i" => em_depth = em_depth.saturating_sub(1),
                    "strong" | "b" => strong_depth = strong_depth.saturating_sub(1),
                    "sup" => sup_depth = sup_depth.saturating_sub(1),
                    "sub" => sub_depth = sub_depth.saturating_sub(1),
                    _ => {}
                }

                if pg_boilerplate_depth > 0 {
                    pg_boilerplate_depth -= 1;
                    if pg_boilerplate_depth == 0 {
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
                                used_html_title_fallback: false,
                            });
                        }
                        if pg_boilerplate_is_header {
                            after_pg_header = true;
                        }
                        cur_title.clear();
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

    let mut used_html_title_fallback = false;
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
    } else if after_pg_header && cur_title.is_empty() && !cur_blocks.is_empty() {
        // Content following `#pg-header` is only a "Half Title" when it is a short front-matter
        // / title-page block; if a real chapter heading or substantial prose follows, use its heading.
        let leading_heading = match cur_blocks.first() {
            Some(Block::Heading { content, .. }) => {
                let mut h = String::new();
                for i in content {
                    i.plain_text(&mut h);
                }
                let cleaned = collapse_ws(&h);
                (!cleaned.is_empty()).then_some(cleaned)
            }
            _ => None,
        };
        let word_count: usize = cur_blocks.iter().map(Block::word_count).sum();
        if let Some(h) = leading_heading
            && (cur_blocks.len() >= 4 || word_count >= 60 || looks_like_section_heading(&h))
        {
            cur_title = h;
        } else {
            cur_title = "Half Title".to_string();
        }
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
        } else if !cleaned_html_title.is_empty()
            && !(saw_pg_footer && cur_blocks.is_empty())
            && !(after_pg_header && cur_blocks.is_empty())
        {
            cur_title = cleaned_html_title;
            used_html_title_fallback = true;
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

    if !cur_blocks.is_empty() || (!cur_title.is_empty() && !after_pg_header) {
        sections.push(ParsedSection {
            title: cur_title,
            blocks: cur_blocks,
            is_continuation: cur_is_continuation,
            is_lightbox_wrapper,
            used_html_title_fallback,
        });
    }

    Ok((sections, doc_meta))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RubySpanRole {
    Container,
    Rb,
    Rt,
    Rp,
    Other,
}

fn classify_ruby_span(e: &BytesStart<'_>, ruby_active: bool) -> Option<RubySpanRole> {
    let cls = attr_value(e, "class")?;
    let mut role = None;
    for tok in cls.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "ruby" if !ruby_active => return Some(RubySpanRole::Container),
            "xhtml_rb" | "rb" if ruby_active => role = Some(RubySpanRole::Rb),
            "xhtml_rt" | "rt" if ruby_active => role = Some(RubySpanRole::Rt),
            "xhtml_rp" | "rp" if ruby_active => role = Some(RubySpanRole::Rp),
            _ => {}
        }
    }
    if ruby_active {
        Some(role.unwrap_or(RubySpanRole::Other))
    } else {
        None
    }
}

#[derive(Default)]
struct RubyState {
    active: bool,
    in_rt: bool,
    in_rp: bool,
    base: String,
    rt: String,
    pairs: Vec<(String, String)>,
    span_stack: Vec<RubySpanRole>,
}

impl RubyState {
    fn reset(&mut self) {
        self.active = false;
        self.in_rt = false;
        self.in_rp = false;
        self.base.clear();
        self.rt.clear();
        self.pairs.clear();
        self.span_stack.clear();
    }

    fn start(&mut self) {
        self.reset();
        self.active = true;
    }

    fn start_span(&mut self) {
        self.reset();
        self.active = true;
        self.span_stack.push(RubySpanRole::Container);
    }

    fn enter_span(&mut self, role: RubySpanRole) {
        match role {
            RubySpanRole::Rb => self.start_rb(),
            RubySpanRole::Rt => self.start_rt(),
            RubySpanRole::Rp => self.in_rp = true,
            RubySpanRole::Container | RubySpanRole::Other => {}
        }
        self.span_stack.push(role);
    }

    fn leave_span(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
    ) {
        let Some(role) = self.span_stack.pop() else {
            return;
        };
        match role {
            RubySpanRole::Rp => self.in_rp = false,
            RubySpanRole::Rt => self.end_rt(),
            RubySpanRole::Container => {
                self.finish_into(target, em_depth, strong_depth, sup_depth, sub_depth);
            }
            RubySpanRole::Rb | RubySpanRole::Other => {}
        }
    }

    fn start_rb(&mut self) {
        if !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
        self.in_rt = false;
    }

    fn start_rt(&mut self) {
        self.in_rt = true;
    }

    fn end_rt(&mut self) {
        self.in_rt = false;
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
    }

    fn push_text(&mut self, txt: &str) {
        if self.in_rp {
            return;
        }
        if self.in_rt {
            self.rt.push_str(txt);
        } else {
            self.base.push_str(txt);
        }
    }

    fn finish_into(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
    ) {
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
        let pairs = std::mem::take(&mut self.pairs);
        self.reset();
        for (raw_base, raw_rt) in pairs {
            let base = collapse_ws(&raw_base);
            let annotation = collapse_ws(&raw_rt);
            if !base.is_empty() && !annotation.is_empty() {
                let mut node = Inline::Ruby { base, annotation };
                if em_depth > 0 {
                    node = Inline::Emphasis(vec![node]);
                }
                if strong_depth > 0 {
                    node = Inline::Strong(vec![node]);
                }
                target.push(node);
            } else if !base.is_empty() {
                push_styled_text(target, &base, em_depth, strong_depth, sup_depth, sub_depth);
            }
        }
    }
}

fn capture_doc_meta(e: &BytesStart<'_>, meta: &mut XhtmlDocMeta) {
    if let Some(dir) = attr_value(e, "dir") {
        match dir.trim().to_ascii_lowercase().as_str() {
            "rtl" => meta.dir = Some(TextDirection::Rtl),
            "ltr" => meta.dir = Some(TextDirection::Ltr),
            _ => {}
        }
    }
    if let Some(lang) = attr_value(e, "xml:lang").or_else(|| attr_value(e, "lang")) {
        let trimmed = lang.trim();
        if !trimmed.is_empty() {
            meta.lang = Some(trimmed.to_string());
        }
    }
    if let Some(style) = attr_value(e, "style")
        && css_declares_vertical_rl(&style)
    {
        meta.has_vertical_style = true;
    }
}

fn scan_css_vertical_writing_mode<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    manifest: &HashMap<String, ManifestItem>,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> bool {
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
        if let Ok(css) = read_zip_string(archive, zip_index, path, budget, warnings)
            && css_declares_vertical_rl(&css)
        {
            return true;
        }
    }
    false
}

fn css_declares_vertical_rl(css: &str) -> bool {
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

#[allow(clippy::too_many_arguments)]
fn maybe_push_image<R: Read + std::io::Seek>(
    e: &BytesStart<'_>,
    source_path: &str,
    file_dir: &str,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    manifest_by_path: &HashMap<String, String>,
    assets: &mut quire_core::model::AssetStore,
    seen_assets: &mut HashMap<String, AssetId>,
    data_uri_seq: &mut usize,
    active_link_href: Option<&str>,
    linked_image_targets: &mut HashMap<AssetId, String>,
    import_warnings: &mut Vec<String>,
    blocks: &mut Vec<Block>,
) -> Result<(), ImportError> {
    let raw_src = attr_value(e, "src")
        .or_else(|| attr_value(e, "href"))
        .or_else(|| attr_value(e, "xlink:href"));
    let Some(src) = raw_src else {
        return Ok(());
    };
    let trimmed_src = src.trim();
    let alt = attr_value(e, "alt").unwrap_or_default();

    // Handle inline data:image/...;base64,... URIs directly instead of dropping them.
    if trimmed_src
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("data:"))
    {
        match decode_data_uri_image(trimmed_src) {
            Some((mime, img_bytes)) => {
                *data_uri_seq += 1;
                let ext = mime_to_ext(&mime);
                let id_str = format!("embedded/data-image-{:04}.{ext}", *data_uri_seq);
                let asset_id = assets.insert(id_str, mime, img_bytes);
                if let Some(link) = active_link_href {
                    linked_image_targets.insert(asset_id.clone(), link.to_string());
                }
                blocks.push(Block::Image {
                    asset_id,
                    alt,
                    caption: None,
                });
            }
            None => {
                import_warnings.push(format!(
                    "{source_path}: unsupported or malformed data: URI image was omitted"
                ));
            }
        }
        return Ok(());
    }

    // Warn explicitly on external remote URLs rather than dropping silently.
    if trimmed_src
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || trimmed_src
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
    {
        import_warnings.push(format!(
            "{source_path}: remote image '{trimmed_src}' is not fetched offline and was omitted"
        ));
        return Ok(());
    }

    let path = resolve_path(file_dir, &percent_decode(trimmed_src));

    let asset_id = if let Some(existing) = seen_assets.get(&path) {
        existing.clone()
    } else {
        let mut img_bytes = Vec::new();
        match read_zip_into(archive, zip_index, &path, &mut img_bytes, budget) {
            Ok(()) => {}
            Err(ImportError::InvalidArchive(msg)) if msg.contains("decompressed size limit") => {
                return Err(ImportError::InvalidArchive(msg));
            }
            Err(_) => {
                import_warnings.push(format!(
                    "{source_path}: missing image '{path}' not found in EPUB archive"
                ));
                return Ok(());
            }
        }
        let mime = manifest_by_path
            .get(&path)
            .cloned()
            .unwrap_or_else(|| guess_mime(&path).to_string());
        let id = assets.insert(path.clone(), mime, img_bytes);
        seen_assets.insert(path, id.clone());
        id
    };

    if let Some(link) = active_link_href {
        linked_image_targets.insert(asset_id.clone(), link.to_string());
    }
    blocks.push(Block::Image {
        asset_id,
        alt,
        caption: None,
    });
    Ok(())
}

fn decode_data_uri_image(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.get(5..)?;
    let (meta, payload) = rest.split_once(',')?;
    let mut parts = meta.split(';');
    let mime = parts.next()?.trim().to_ascii_lowercase();
    if !mime.starts_with("image/") {
        return None;
    }
    let is_base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    if is_base64 {
        let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .ok()?;
        if bytes.is_empty() || bytes.len() > MAX_EPUB_ENTRY_BYTES {
            return None;
        }
        Some((mime, bytes))
    } else if mime == "image/svg+xml" {
        let decoded = percent_decode(payload);
        if decoded.is_empty() {
            return None;
        }
        Some((mime, decoded.into_bytes()))
    } else {
        None
    }
}

fn mime_to_ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/svg+xml" => "svg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "bin",
    }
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

/// Removes a redundant literal bullet (`• ` or `· `) at the start of an HTML `<li>` item
/// so Quire's list renderer never prints a doubled bullet (`• • item`).
fn strip_leading_list_bullet(inlines: &mut Vec<Inline>) {
    let has_more = inlines.len() > 1;
    if let Some(Inline::Text(first)) = inlines.first_mut() {
        let trimmed = first.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix('•')
            .or_else(|| trimmed.strip_prefix('·'))
            .or_else(|| trimmed.strip_prefix('▪'))
        {
            let after = rest.trim_start();
            if !after.is_empty() || has_more {
                *first = after.to_string();
            }
        }
    }
    inlines.retain(|i| !matches!(i, Inline::Text(s) if s.is_empty()));
}

fn block_heading_plain_text(block: &Block, max_paragraph_chars: usize) -> Option<String> {
    match block {
        Block::Heading { content, .. } => {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            Some(h)
        }
        Block::Paragraph(content) => {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            (h.chars().count() <= max_paragraph_chars).then_some(h)
        }
        _ => None,
    }
}

fn looks_like_section_heading(title: &str) -> bool {
    let low = title.trim().to_ascii_lowercase();
    let prefixes = [
        "chapter ",
        "chap.",
        "book ",
        "part ",
        "volume ",
        "prologue",
        "preface",
        "introduction",
        "foreword",
        "contents",
        "epilogue",
        "appendix",
    ];
    prefixes.iter().any(|p| low.starts_with(p))
}

fn strip_duplicate_leading_heading(mut blocks: Vec<Block>, title: &str) -> Vec<Block> {
    let norm_title = normalize_heading_compare(title);
    if norm_title.is_empty() {
        return blocks;
    }

    // 1. Handle split 2-line chapter headings (e.g. `<h1>Chapter I.</h1><h2>Down the Rabbit-Hole</h2>`
    //    when the TOC title is `"Chapter I: Down the Rabbit-Hole"`).
    if blocks.len() >= 2
        && let Some(first) = block_heading_plain_text(&blocks[0], 120)
        && let Some(second) = block_heading_plain_text(&blocks[1], 140)
    {
        let combined = normalize_heading_compare(&format!("{first} {second}"));
        if !combined.is_empty() && combined == norm_title {
            blocks.drain(0..2);
            return blocks;
        }
    }

    // 2. Strip a matching leading Heading or short Paragraph, plus a consecutive duplicate Heading
    //    (e.g. `<h1>Chapter 1</h1><h2>Chapter 1</h2>`). Also strip a leading Heading whose text
    //    duplicates the subtitle suffix of a numbered TOC label (e.g. TOC `"Chapter 1: Loomings"`
    //    or `"I. Loomings"` followed by `<h1>Loomings</h1>`).
    let mut removed_first = false;
    if let Some(first_block) = blocks.first()
        && let Some(first) = block_heading_plain_text(first_block, 200)
    {
        let norm_first = normalize_heading_compare(&first);
        let is_exact = !norm_first.is_empty() && norm_first == norm_title;
        let is_heading_suffix = !is_exact
            && matches!(first_block, Block::Heading { .. })
            && heading_matches_numbered_title_suffix(&norm_first, title);
        if is_exact || is_heading_suffix {
            blocks.remove(0);
            removed_first = true;
        }
    }
    if removed_first && let Some(Block::Heading { content, .. }) = blocks.first() {
        let mut h = String::new();
        for i in content {
            i.plain_text(&mut h);
        }
        let norm_next = normalize_heading_compare(&h);
        if !norm_next.is_empty()
            && (norm_next == norm_title || heading_matches_numbered_title_suffix(&norm_next, title))
        {
            blocks.remove(0);
        }
    } else if !removed_first {
        // Also strip a duplicate `Block::Heading` appearing immediately after chapter-opening
        // epigraphs or illustrations (e.g. `<blockquote class="epigraph">...</blockquote><h1 id="h1">Chapter 1</h1>`).
        let first_non_opener = blocks
            .iter()
            .position(|b| !matches!(b, Block::BlockQuote(_) | Block::Image { .. }));
        if let Some(idx) = first_non_opener
            && idx > 0
            && let Block::Heading { content, .. } = &blocks[idx]
        {
            let mut h = String::new();
            for i in content {
                i.plain_text(&mut h);
            }
            let norm_h = normalize_heading_compare(&h);
            if !norm_h.is_empty()
                && (norm_h == norm_title || heading_matches_numbered_title_suffix(&norm_h, title))
            {
                blocks.remove(idx);
            }
        }
    }
    blocks
}

fn heading_matches_numbered_title_suffix(norm_heading: &str, toc_title: &str) -> bool {
    if norm_heading.chars().count() < 3 {
        return false;
    }
    for sep in [":", "—", "–", " - ", ". "] {
        if let Some((prefix, suffix)) = toc_title.split_once(sep) {
            let norm_suffix = normalize_heading_compare(suffix);
            if norm_suffix == norm_heading && looks_like_chapter_number_prefix(prefix) {
                return true;
            }
        }
    }
    false
}

fn looks_like_chapter_number_prefix(prefix: &str) -> bool {
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if looks_like_section_heading(&low) {
        return true;
    }
    // Pure digits ("1", "12") or Roman numerals ("I", "IV", "XII")
    trimmed.chars().all(|c| c.is_ascii_digit())
        || (trimmed.len() <= 8
            && trimmed.chars().all(|c| {
                matches!(
                    c.to_ascii_uppercase(),
                    'I' | 'V' | 'X' | 'L' | 'C' | 'D' | 'M'
                )
            }))
}

fn normalize_heading_compare(s: &str) -> String {
    let unified: String = s
        .chars()
        .map(|ch| match ch {
            '’' | '‘' => '\'',
            '“' | '”' => '"',
            ':' | '.' | ';' | '-' | '–' | '—' | '·' | '|' | '/' | ',' | '!' | '?' => ' ',
            _ => ch,
        })
        .collect();
    collapse_ws(&unified).to_lowercase()
}

/// Splits a single-file EPUB whose entire prose landed in one `NodeKind::Chapter` node
/// (because the TOC had no fragment anchors) on `<h2>` headings (or `<h1>` if <2 `<h2>`s).
/// Multi-chapter EPUBs (`chapter_count != 1`) are left completely untouched so subheadings
/// inside normal chapters are never falsely split.
fn split_single_file_heading_chapters(work: &mut Work) {
    let chapter_positions: Vec<usize> = work
        .tree
        .iter()
        .enumerate()
        .filter_map(|(idx, n)| {
            (n.kind == NodeKind::Chapter && n.children.is_empty()).then_some(idx)
        })
        .collect();
    if chapter_positions.len() != 1 {
        return;
    }

    let target_idx = chapter_positions[0];
    let find_split_indices = |blocks: &[Block], target_level: u8| -> Vec<usize> {
        blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| match b {
                Block::Heading { level, content } if *level == target_level => {
                    let mut h = String::new();
                    for inl in content {
                        inl.plain_text(&mut h);
                    }
                    (!collapse_ws(&h).is_empty()).then_some(i)
                }
                _ => None,
            })
            .collect()
    };

    let split_indices = {
        let blocks = &work.tree[target_idx].blocks;
        let h2 = find_split_indices(blocks, 2);
        if h2.len() >= 2 {
            h2
        } else {
            let h1 = find_split_indices(blocks, 1);
            if h1.len() >= 2 { h1 } else { return }
        }
    };

    // Require at least 2 heading slices to contain actual non-heading body blocks so a
    // bare list of headings / TOC outline is never shattered into empty chapters.
    let blocks_ref = &work.tree[target_idx].blocks;
    let substantive_slices = split_indices
        .iter()
        .enumerate()
        .filter(|(k, start)| {
            let end = split_indices
                .get(k + 1)
                .copied()
                .unwrap_or(blocks_ref.len());
            blocks_ref[*start + 1..end]
                .iter()
                .any(|b| !matches!(b, Block::Heading { .. }))
        })
        .count();
    if substantive_slices < 2 {
        return;
    }

    let original = work.tree.remove(target_idx);
    let mut blocks = original.blocks;
    let mut replacement: Vec<LiteraryNode> = Vec::with_capacity(split_indices.len() + 1);

    // Slice from back to front using `split_off` so zero blocks are cloned.
    let mut tail_slices: Vec<(String, Vec<Block>)> = Vec::with_capacity(split_indices.len());
    for &start in split_indices.iter().rev() {
        let mut chunk = blocks.split_off(start);
        let heading_block = chunk.remove(0);
        let heading_title = collapse_ws(&heading_block.plain_text());
        let cleaned_blocks = strip_duplicate_leading_heading(chunk, &heading_title);
        tail_slices.push((heading_title, cleaned_blocks));
    }
    tail_slices.reverse();

    // Handle preamble blocks appearing before the first split heading.
    if !blocks.is_empty() {
        let preamble_words: usize = blocks.iter().map(Block::word_count).sum();
        let preamble_title = match blocks.first() {
            Some(Block::Heading { .. }) => {
                let t = collapse_ws(&blocks[0].plain_text());
                if !t.is_empty() {
                    t
                } else {
                    original.title.clone()
                }
            }
            _ => original.title.clone(),
        };
        let preamble_kind = if blocks.len() <= 4 && preamble_words <= 120 {
            NodeKind::FrontMatter
        } else {
            classify_node("", &preamble_title, true)
        };
        let cleaned_pre = strip_duplicate_leading_heading(blocks, &preamble_title);
        if !cleaned_pre.is_empty() {
            replacement.push(LiteraryNode {
                id: NodeId(0),
                kind: preamble_kind,
                title: preamble_title,
                blocks: cleaned_pre,
                children: Vec::new(),
            });
        }
    }

    for (title, sec_blocks) in tail_slices {
        let kind = classify_node("", &title, false);
        replacement.push(LiteraryNode {
            id: NodeId(0),
            kind,
            title,
            blocks: sec_blocks,
            children: Vec::new(),
        });
    }

    work.tree.splice(target_idx..target_idx, replacement);

    // Re-number node IDs sequentially in tree order.
    fn assign_ids(nodes: &mut [LiteraryNode], next: &mut u32) {
        for n in nodes {
            n.id = NodeId(*next);
            *next += 1;
            assign_ids(&mut n.children, next);
        }
    }
    let mut seq = 1u32;
    assign_ids(&mut work.tree, &mut seq);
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
        || t == "half title"
        || t == "title page"
        || t == "information"
        || is_toc_title(&t)
        || (t.contains("gutenberg") && t.contains("header"))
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
        || t == "appendix"
        || t.starts_with("appendix ")
        || t.starts_with("appendix:")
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
    zip_index: &ZipIndex,
    path: &str,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> Result<String, ImportError> {
    let mut buf = Vec::new();
    read_zip_into(archive, zip_index, path, &mut buf, budget)?;
    Ok(decode_xml_bytes(&buf, path, warnings))
}

fn read_zip_into<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    path: &str,
    out: &mut Vec<u8>,
    budget: &mut ZipBudget,
) -> Result<(), ImportError> {
    let normalized = normalize_path(path);
    let actual_name = zip_index.resolve(&normalized).unwrap_or(&normalized);
    let file = archive
        .by_name(actual_name)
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

/// Decodes XML/XHTML bytes handling UTF-16 LE/BE (with or without BOM), UTF-8 (with or
/// without BOM), and legacy Windows-1252/Latin-1 chapters (recording a warning on fallback).
fn decode_xml_bytes(raw: &[u8], path: &str, warnings: &mut Vec<String>) -> String {
    // 1) UTF-16 LE BOM or BOM-less LE XML (`<\0`)
    if raw.starts_with(&[0xFF, 0xFE]) || (raw.len() >= 4 && raw[0] == b'<' && raw[1] == 0) {
        let body = raw.strip_prefix(&[0xFF, 0xFE]).unwrap_or(raw);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // 2) UTF-16 BE BOM or BOM-less BE XML (`\0<`)
    if raw.starts_with(&[0xFE, 0xFF]) || (raw.len() >= 4 && raw[0] == 0 && raw[1] == b'<') {
        let body = raw.strip_prefix(&[0xFE, 0xFF]).unwrap_or(raw);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // 3) UTF-8 (fast path)
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    if let Ok(s) = std::str::from_utf8(body) {
        return s.to_string();
    }
    // 4) Non-UTF-8 legacy single-byte encoding (Latin-1 / Windows-1252) -> decode cleanly + warn
    warnings.push(format!(
        "{path}: non-UTF-8 bytes detected; decoded as Windows-1252/Latin-1"
    ));
    decode_windows_1252(body)
}

fn decode_windows_1252(bytes: &[u8]) -> String {
    const CP1252_80_9F: [char; 32] = [
        '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
        '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
        '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
    ];
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if (0x80..=0x9F).contains(&b) {
            out.push(CP1252_80_9F[(b - 0x80) as usize]);
        } else {
            out.push(b as char);
        }
    }
    out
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
    let stripped = href.split(['#', '?']).next().unwrap_or(href);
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

fn is_invisible_junk(ch: char) -> bool {
    ch == '\u{FEFF}' || (ch.is_control() && !ch.is_whitespace())
}

fn collapse_ws(s: &str) -> String {
    let cleaned: String = s.chars().filter(|&c| !is_invisible_junk(c)).collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collapse_inline_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if is_invisible_junk(ch) {
            continue;
        }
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

    #[test]
    fn epub_importer_handles_encodings_percent_hrefs_hidden_text_data_uris_drm_and_lightbox_upgrade()
     {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let make_png = |w: u32, h: u32| -> Vec<u8> {
            let img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> =
                image::ImageBuffer::from_pixel(w, h, image::Rgb([120, 80, 40]));
            let mut cur = Cursor::new(Vec::new());
            img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
            cur.into_inner()
        };
        let thumb_png = make_png(100, 100);
        let full_png = make_png(400, 400);
        let data_uri_b64 = base64::engine::general_purpose::STANDARD.encode(make_png(16, 16));

        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();

            zw.start_file("META-INF/encryption.xml", opts).unwrap();
            zw.write_all(
                br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            )
            .unwrap();

            // Percent-encoded manifest href ("My%20Chapter.xhtml") + UTF-16 + Latin-1 + lightbox wrapper.
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Robustness</dc:title></metadata><manifest><item id="c1" href="My%20Chapter.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="utf16.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="latin1.xhtml" media-type="application/xhtml+xml"/><item id="lb" href="plate.wrap-0.html.xhtml" media-type="application/xhtml+xml"/><item id="th" href="thumb.png" media-type="image/png"/><item id="full" href="full.png" media-type="image/png"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/><itemref idref="lb"/></spine></package>"#,
            )
            .unwrap();

            // Chapter 1: hidden display:none text, button fallback, data: URI image, missing + remote images,
            // linked thumbnail -> lightbox wrapper, and #pg-footer boilerplate.
            let ch1_html = format!(
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title></head><body><p style="display: none">SECRET-HIDDEN</p><p hidden="hidden">ATTR-HIDDEN</p><button>CLICK-ME</button><p>Visible prose.</p><p><a href="plate.wrap-0.html.xhtml"><img src="thumb.png" alt="Plate"/></a></p><p><img src="data:image/png;base64,{data_uri_b64}" alt="InlineData"/></p><p><img src="missing.png" alt="Gone"/><img src="https://example.invalid/pic.png" alt="Remote"/></p><section id="pg-footer" class="pg-boilerplate pgfooter"><p>*** END OF THE PROJECT GUTENBERG EBOOK ***</p></section></body></html>"#
            );
            zw.start_file("OEBPS/My Chapter.xhtml", opts).unwrap();
            zw.write_all(ch1_html.as_bytes()).unwrap();

            // Chapter 2: UTF-16 LE with BOM.
            let u16_src = r#"<?xml version="1.0" encoding="utf-16"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>UTF16 Chapter</title></head><body><p>Decoded cleanly from UTF-16.</p></body></html>"#;
            let mut u16_bytes = vec![0xFFu8, 0xFEu8];
            for unit in u16_src.encode_utf16() {
                u16_bytes.extend_from_slice(&unit.to_le_bytes());
            }
            zw.start_file("OEBPS/utf16.xhtml", opts).unwrap();
            zw.write_all(&u16_bytes).unwrap();

            // Chapter 3: Latin-1 bytes in a file declared UTF-8 ("Café naïve").
            let mut l1_bytes = b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Latin1</title></head><body><p>Caf".to_vec();
            l1_bytes.push(0xE9); // é in Latin-1
            l1_bytes.extend_from_slice(b" na");
            l1_bytes.push(0xEF); // ï in Latin-1
            l1_bytes.extend_from_slice(b"ve</p></body></html>");
            zw.start_file("OEBPS/latin1.xhtml", opts).unwrap();
            zw.write_all(&l1_bytes).unwrap();

            // Lightbox wrapper holding the full-size 400x400 plate.
            zw.start_file("OEBPS/plate.wrap-0.html.xhtml", opts)
                .unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Wrapper</title></head><body><img class="x-ebookmaker-wrapper" src="full.png" alt="Full Plate"/><p><a title="back" href="My%20Chapter.xhtml">back</a></p></body></html>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/thumb.png", opts).unwrap();
            zw.write_all(&thumb_png).unwrap();
            zw.start_file("OEBPS/full.png", opts).unwrap();
            zw.write_all(&full_png).unwrap();

            zw.finish().unwrap();
        }

        let work = EpubImporter
            .import(&buf.into_inner())
            .expect("robustness epub import");

        // Chapter 1: hidden & button text dropped; linked thumbnail upgraded to full.png; data: URI decoded; #pg-footer split off.
        let ch1 = work
            .tree
            .iter()
            .find(|n| n.title == "Chapter One")
            .expect("percent-decoded Chapter One imported");
        let ch1_text: String = ch1
            .blocks
            .iter()
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(ch1_text.contains("Visible prose."));
        assert!(!ch1_text.contains("SECRET-HIDDEN"));
        assert!(!ch1_text.contains("ATTR-HIDDEN"));
        assert!(!ch1_text.contains("CLICK-ME"));
        assert!(!ch1_text.contains("END OF THE PROJECT GUTENBERG"));
        assert!(
            ch1.blocks.iter().any(
                |b| matches!(b, Block::Image { asset_id, .. } if asset_id.0 == "OEBPS/full.png")
            ),
            "inline linked thumbnail must upgrade to full-size plate OEBPS/full.png"
        );
        assert!(
            ch1.blocks
                .iter()
                .any(|b| matches!(b, Block::Image { asset_id, .. } if asset_id.0.starts_with("embedded/data-image-"))),
            "data: URI PNG must decode into embedded asset"
        );

        // #pg-footer isolated into its own BackMatter node.
        assert!(
            work.tree
                .iter()
                .any(|n| n.title == "Project Gutenberg Footer" && n.kind == NodeKind::BackMatter)
        );

        // Chapter 2: UTF-16 decoded cleanly without NUL bytes.
        let ch2 = work
            .tree
            .iter()
            .find(|n| n.title == "UTF16 Chapter")
            .expect("UTF-16 chapter imported");
        assert!(
            ch2.blocks
                .iter()
                .any(|b| b.plain_text().contains("Decoded cleanly from UTF-16."))
        );

        // Chapter 3: Latin-1 decoded to real accents (Café naïve) with warning.
        let ch3 = work
            .tree
            .iter()
            .find(|n| n.title == "Latin1")
            .expect("Latin-1 chapter imported");
        assert!(
            ch3.blocks
                .iter()
                .any(|b| b.plain_text().contains("Café naïve"))
        );

        // All expected import warnings surfaced (DRM, Latin-1 fallback, missing image, remote image).
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("encryption.xml"))
        );
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("Windows-1252/Latin-1"))
        );
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("missing image"))
        );
        assert!(
            work.import_warnings
                .iter()
                .any(|w| w.contains("remote image"))
        );
    }

    #[test]
    fn epub_importer_detects_rtl_misdeclared_lang_vertical_css_and_parses_ruby() {
        use quire_core::model::Project;
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let build_epub = |opf_lang: &str,
                          spine_attr: &str,
                          css: Option<&str>,
                          html_tag: &str,
                          body_html: &str|
         -> Vec<u8> {
            let mut buf = Cursor::new(Vec::new());
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();

            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();

            let css_manifest = if css.is_some() {
                r#"<item id="s1" href="style.css" media-type="text/css"/>"#
            } else {
                ""
            };
            let opf = format!(
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Test</dc:title><dc:language>{opf_lang}</dc:language></metadata><manifest>{css_manifest}<item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine{spine_attr}><itemref idref="c1"/></spine></package>"#
            );
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(opf.as_bytes()).unwrap();

            if let Some(css_text) = css {
                zw.start_file("OEBPS/style.css", opts).unwrap();
                zw.write_all(css_text.as_bytes()).unwrap();
            }

            let xhtml = format!(
                r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" {html_tag}><head><title>Ch 1</title></head><body>{body_html}</body></html>"#
            );
            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(xhtml.as_bytes()).unwrap();
            zw.finish().unwrap();
            buf.into_inner()
        };

        // 1. Misdeclared OPF `en` with Hebrew RTL XHTML (like Wikisource Hebrew EPUBs).
        let he_bytes = build_epub(
            "en",
            "",
            None,
            r#"xml:lang="he" lang="he" dir="rtl""#,
            "<p>שלום עולם</p>",
        );
        let he_work = EpubImporter.import(&he_bytes).expect("import Hebrew EPUB");
        assert_eq!(he_work.detected_language.as_deref(), Some("he"));
        assert_eq!(he_work.effective_language(), Some("he"));
        assert_eq!(
            he_work.source_writing_mode,
            Some(SourceWritingMode::HorizontalRtl)
        );
        assert!(
            he_work
                .import_warnings
                .iter()
                .any(|w| w.contains("OPF metadata declares language 'en'") && w.contains("'he'")),
            "expected language mismatch warning, got {:?}",
            he_work.import_warnings
        );
        let he_proj = Project::from_work(he_work);
        assert_eq!(he_proj.volumes[0].layout.text_direction, TextDirection::Rtl);
        assert_eq!(he_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
        assert_eq!(
            he_proj.volumes[0].imposition.page_direction,
            PageDirection::Rtl
        );

        // 2. Japanese EPUB with OPF `page-progression-direction="rtl"`, CSS `writing-mode: vertical-rl`,
        //    both `<rb>/<rp>/<rt>` & shorthand HTML5 `<ruby>`, AND Gutenberg `<span class="ruby"><span class="xhtml_rb">`.
        let ja_bytes = build_epub(
            "ja",
            r#" page-progression-direction="rtl""#,
            Some("/* comment */ html { -epub-writing-mode: vertical-rl; }"),
            r#"xml:lang="ja""#,
            r#"<p><ruby><rb>吾輩</rb><rp>（</rp><rt>わがはい</rt><rp>）</rp></ruby>は<ruby>猫<rt>ねこ</rt></ruby>と<span class="ruby"><span class="xhtml_rb">佐伯</span><span class="rp">（</span><span class="rt">さへぎ</span><span class="rp">）</span></span>である。</p>"#,
        );
        let ja_work = EpubImporter
            .import(&ja_bytes)
            .expect("import Japanese EPUB");
        assert_eq!(ja_work.source_page_direction, Some(PageDirection::Rtl));
        assert_eq!(
            ja_work.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );
        assert!(
            ja_work
                .import_warnings
                .iter()
                .any(|w| w.contains("vertical-rl") && w.contains("right-bound pages")),
            "expected explicit vertical-rl + rtl notice, got {:?}",
            ja_work.import_warnings
        );
        // E1c-02: OPF page-progression-direction="rtl" MUST be honored even with vertical-rl CSS!
        let ja_proj = Project::from_work(ja_work.clone());
        assert_eq!(ja_proj.volumes[0].layout.text_direction, TextDirection::Ltr);
        assert_eq!(ja_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
        assert_eq!(
            ja_proj.volumes[0].imposition.page_direction,
            PageDirection::Rtl
        );

        let Block::Paragraph(ref inlines) = ja_work.tree[0].blocks[0] else {
            panic!("expected paragraph block");
        };
        assert!(
            inlines.iter().any(|i| matches!(
                i,
                Inline::Ruby { base, annotation } if base == "吾輩" && annotation == "わがはい"
            )),
            "expected parsed Ruby(吾輩, わがはい), got {inlines:?}"
        );
        assert!(
            inlines.iter().any(|i| matches!(
                i,
                Inline::Ruby { base, annotation } if base == "猫" && annotation == "ねこ"
            )),
            "expected parsed shorthand Ruby(猫, ねこ), got {inlines:?}"
        );
        assert!(
            inlines.iter().any(|i| matches!(
                i,
                Inline::Ruby { base, annotation } if base == "佐伯" && annotation == "さへぎ"
            )),
            "expected parsed Gutenberg span-ruby Ruby(佐伯, さへぎ), got {inlines:?}"
        );
        let plain = ja_work.tree[0].blocks[0].plain_text();
        assert_eq!(
            plain, "吾輩は猫と佐伯である。",
            "fallback <rp>/<span class=rp> parens and span-ruby rt readings must not inline-flatten"
        );

        // 3. Polish OPF (`pl`) with Gutenberg boilerplate XHTML (`xml:lang="en"`) must keep `pl`!
        let pl_bytes = build_epub(
            "pl",
            "",
            None,
            r#"xml:lang="en" lang="en""#,
            "<p>Zażółć gęślą jaźń.</p>",
        );
        let pl_work = EpubImporter.import(&pl_bytes).expect("import Polish EPUB");
        assert_eq!(pl_work.detected_language, None);
        assert_eq!(pl_work.effective_language(), Some("pl"));
        assert!(pl_work.import_warnings.is_empty());

        // 4. A2a-1-03 & A2a-1-04: `<meta name="primary-writing-mode" content="vertical-rl"/>`
        //    detected cleanly, and unrecognized `page-progression-direction` surfaces a warning.
        let mut pwm_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut pwm_buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>PWM</dc:title><dc:language>ja</dc:language><meta name="primary-writing-mode" content="vertical-rl"/></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="sideways"><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p>本文</p></body></html>"#.as_bytes()).unwrap();
            zw.finish().unwrap();
        }
        let pwm_work = EpubImporter.import(&pwm_buf.into_inner()).unwrap();
        assert_eq!(
            pwm_work.source_writing_mode,
            Some(SourceWritingMode::VerticalRl)
        );
        assert!(
            pwm_work
                .import_warnings
                .iter()
                .any(|w| w.contains("vertical-rl"))
        );
        assert!(
            pwm_work
                .import_warnings
                .iter()
                .any(|w| w.contains("unrecognized page-progression-direction='sideways'"))
        );

        // 5. A1a-1-01: Spineless 0-chapter EPUB is rejected cleanly rather than creating an empty project.
        let mut empty_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut empty_buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Empty</dc:title></metadata><manifest/><spine/></package>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let err = EpubImporter
            .import(&empty_buf.into_inner())
            .expect_err("spineless 0-chapter EPUB must fail import");
        assert!(err.to_string().contains("no readable XHTML chapters"));
    }

    #[test]
    fn duplicate_heading_variants_half_title_cleanup_and_single_file_h2_splitting() {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        // 1. Punctuation-normalized and 2-part split leading headings are cleanly deduplicated.
        let blocks_punct = vec![
            Block::Heading {
                level: 1,
                content: vec![Inline::Text("CHAPTER 1. THE BEGINNING".into())],
            },
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("Chapter 1 — The Beginning".into())],
            },
            Block::Paragraph(vec![Inline::Text("Actual opening paragraph.".into())]),
        ];
        let deduped_punct =
            strip_duplicate_leading_heading(blocks_punct, "Chapter 1: The Beginning");
        assert_eq!(deduped_punct.len(), 1);
        assert_eq!(deduped_punct[0].plain_text(), "Actual opening paragraph.");

        let blocks_two_part = vec![
            Block::Heading {
                level: 1,
                content: vec![Inline::Text("Chapter I.".into())],
            },
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("Down the Rabbit-Hole".into())],
            },
            Block::Paragraph(vec![Inline::Text(
                "Alice was beginning to get tired.".into(),
            )]),
        ];
        let deduped_two_part =
            strip_duplicate_leading_heading(blocks_two_part, "Chapter I: Down the Rabbit-Hole");
        assert_eq!(deduped_two_part.len(), 1);
        assert_eq!(
            deduped_two_part[0].plain_text(),
            "Alice was beginning to get tired."
        );

        // 2. Single-file EPUB without TOC fragments splits cleanly on `<h2>` headings,
        //    and `#pg-header`-only files never create an empty phantom "Half Title" node.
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Single-File Codex</dc:title></metadata><manifest><item id="pg" href="pg_only.xhtml" media-type="application/xhtml+xml"/><item id="book" href="book.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="pg"/><itemref idref="book"/></spine></package>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/pg_only.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>PG</title></head><body><section id="pg-header"><p>The Project Gutenberg eBook</p></section></body></html>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/book.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Single-File Codex</title></head><body><h1>Single-File Codex</h1><p>By Anon</p><h2>Chapter I: Arrival</h2><p>First chapter prose here.</p><h2>Chapter II: Departure</h2><p>Second chapter prose here.</p><h2>Appendix</h2><p>Back matter notes.</p></body></html>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let work = EpubImporter.import(&buf.into_inner()).unwrap();
        assert!(
            !work.tree.iter().any(|n| n.title == "Half Title"),
            "pg-header-only file must not emit an empty phantom Half Title node: {:?}",
            work.tree.iter().map(|n| &n.title).collect::<Vec<_>>()
        );
        let chapters: Vec<&LiteraryNode> = work
            .tree
            .iter()
            .filter(|n| n.kind == NodeKind::Chapter)
            .collect();
        assert_eq!(
            chapters.len(),
            2,
            "expected 2 split chapters from single-file h2s"
        );
        assert_eq!(chapters[0].title, "Chapter I: Arrival");
        assert_eq!(
            chapters[0].blocks[0].plain_text(),
            "First chapter prose here."
        );
        assert_eq!(chapters[1].title, "Chapter II: Departure");
        assert_eq!(
            chapters[1].blocks[0].plain_text(),
            "Second chapter prose here."
        );
        let appendix = work
            .tree
            .iter()
            .find(|n| n.title == "Appendix")
            .expect("Appendix section present");
        assert_eq!(appendix.kind, NodeKind::BackMatter);

        // 3. Normal multi-chapter EPUB containing `<h2>` subheadings must NOT falsely split.
        let mut multi_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut multi_buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Multi</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 1</title></head><body><h1>Chapter 1</h1><h2>Part A</h2><p>Alpha.</p><h2>Part B</h2><p>Beta.</p></body></html>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/c2.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter 2</title></head><body><h1>Chapter 2</h1><p>Gamma.</p></body></html>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let multi_work = EpubImporter.import(&multi_buf.into_inner()).unwrap();
        assert_eq!(
            multi_work.tree.len(),
            2,
            "multi-chapter EPUB must keep internal h2 subheadings inside their chapter"
        );

        // 4. Real chapter heading immediately following `#pg-header` takes its real heading, not "Half Title".
        let mut pg_ch_buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut pg_ch_buf);
            let opts = SimpleFileOptions::default();
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>PG Chap</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Book</title></head><body><section id="pg-header"><p>The Project Gutenberg eBook</p></section><h1>Chapter I: The Storm</h1><p>Lightning split the sky.</p></body></html>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let pg_ch_work = EpubImporter.import(&pg_ch_buf.into_inner()).unwrap();
        assert!(
            pg_ch_work
                .tree
                .iter()
                .any(|n| n.title == "Chapter I: The Storm"),
            "chapter following pg-header should use its heading rather than 'Half Title'"
        );
        assert!(
            !pg_ch_work.tree.iter().any(|n| n.title == "Half Title"),
            "should not mislabel a real chapter as Half Title"
        );
    }

    #[test]
    fn non_ascii_image_src_and_html5_void_tags_in_skipped_blocks_do_not_panic_or_swallow() {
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
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Edge Cases</dc:title></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="img1" href="表紙.svg" media-type="image/svg+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.start_file("OEBPS/表紙.svg", opts).unwrap();
            zw.write_all(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"></svg>"#,
            )
            .unwrap();
            zw.start_file("OEBPS/c1.xhtml", opts).unwrap();
            zw.write_all(
                "<!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\"><head><title>Chapter 1</title></head><body>\
                 <section id=\"pg-header\"><hr><p>PG header line<br>second line</p></section>\
                 <div style=\"display:none\"><p>Hidden<br><img src=\"表紙.svg\"></p></div>\
                 <img style=\"display:none\" src=\"表紙.svg\">\
                 <h1>Chapter 1</h1>\
                 <p>Opening paragraph with footnote<a epub:type=\"noteref\" href=\"#fn1\">1</a>.</p>\
                 <p><img src=\"表紙.svg\" alt=\"Cover\"></p>\
                 <aside epub:type=\"footnote\" id=\"fn1\"><p>Note line 1<br>Note line 2</p></aside>\
                 <p>Closing paragraph must survive all void tags.</p>\
                 </body></html>"
                    .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let work = EpubImporter.import(&buf.into_inner()).unwrap();
        let all_text: String = work
            .tree
            .iter()
            .flat_map(|n| n.blocks.iter())
            .map(Block::plain_text)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all_text.contains("Opening paragraph with footnote"),
            "missing opening paragraph: {all_text}"
        );
        assert!(
            all_text.contains("Note line 1"),
            "footnote with unclosed <br> should parse cleanly: {all_text}"
        );
        assert!(
            all_text.contains("Closing paragraph must survive all void tags."),
            "content after void tags in skipped/footnote/pg-header blocks was swallowed: {all_text}"
        );
        assert!(
            !all_text.contains("Hidden"),
            "hidden div must stay skipped: {all_text}"
        );
        assert!(
            work.assets.items.keys().any(|k| k.0.contains("表紙.svg")),
            "non-ASCII image asset should be imported cleanly"
        );
    }
}

mod budget;
mod css;
mod opf;
mod xhtml;
mod zip_io;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use zip::ZipArchive;

use quire_core::importer::postprocess::{
    classify_node, duplicate_leading_heading_range, is_toc_title,
    split_single_file_heading_chapters,
};
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, Block, LiteraryNode, NodeId, NodeKind, PageDirection, SourceWritingMode, TextAlign,
    TextDirection, Work, is_rtl_language, primary_lang_subtag,
};

use budget::{ImportContentBudget, ImportWarningLog, short_path};
use css::{OriginAllocator, scan_css_styles};
use opf::{TocEntry, check_drm_encryption, load_toc, parse_container_opf_path, parse_opf};
use xhtml::{
    BlockAlignOrigin, ComplexCssRuleCache, parse_xhtml_sections, upgrade_lightbox_thumbnails,
};
use zip_io::{
    ZipBudget, ZipIndex, decode_xml_bytes, file_stem, is_xhtml_media_type, parent_dir,
    read_zip_into, read_zip_string,
};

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
        let mut import_warnings = ImportWarningLog::new();
        let zip_index = ZipIndex::build(&archive, &mut import_warnings)?;
        let mut budget = ZipBudget::new();
        let mut content_budget = ImportContentBudget::new();
        let mut origin_alloc = OriginAllocator::new();
        let mut shared_css_cache = ComplexCssRuleCache::default();

        let has_drm_encryption = check_drm_encryption(
            &mut archive,
            &zip_index,
            &mut budget,
            &mut content_budget,
            &mut import_warnings,
        )?;

        let opf_path = parse_container_opf_path(
            &mut archive,
            &zip_index,
            &mut budget,
            &mut content_budget,
            &mut import_warnings,
        )?;
        let opf_dir = parent_dir(&opf_path);
        let opf_xml = match read_zip_string(
            &mut archive,
            &zip_index,
            &opf_path,
            &mut budget,
            &mut import_warnings,
        ) {
            Ok(xml) => xml,
            Err(err)
                if has_drm_encryption
                    && !matches!(
                        &err,
                        ImportError::InvalidArchive(msg) if msg.contains("decompressed size limit")
                    ) =>
            {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            Err(err) => return Err(err),
        };
        let opf = match parse_opf(
            &opf_xml,
            &opf_dir,
            &mut content_budget,
            &mut import_warnings,
        ) {
            Ok(o) => o,
            Err(ImportError::Parse(_)) if has_drm_encryption => {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            Err(err) => return Err(err),
        };

        let toc_entries = load_toc(
            &mut archive,
            &zip_index,
            &opf,
            &mut budget,
            &mut content_budget,
            &mut import_warnings,
        )?;
        let mut toc_by_file: HashMap<String, Vec<TocEntry>> = HashMap::new();
        for entry in toc_entries {
            toc_by_file
                .entry(entry.file_path.clone())
                .or_default()
                .push(entry);
        }
        struct FileTocIndex<'a> {
            frag_splits: HashMap<&'a str, &'a str>,
            has_unfragmented_toc: bool,
            default_title: &'a str,
        }
        let toc_index_by_file: HashMap<&str, FileTocIndex<'_>> = toc_by_file
            .iter()
            .map(|(path, entries)| {
                let mut frag_splits: HashMap<&str, &str> = HashMap::new();
                let mut has_unfragmented_toc = false;
                for e in entries {
                    if let Some(f) = e.fragment.as_deref().filter(|f| !f.is_empty()) {
                        frag_splits.insert(f, e.label.as_str());
                    } else {
                        has_unfragmented_toc = true;
                    }
                }
                let default_title = entries.first().map_or("", |e| e.label.as_str());
                (
                    path.as_str(),
                    FileTocIndex {
                        frag_splits,
                        has_unfragmented_toc,
                        default_title,
                    },
                )
            })
            .collect();

        let mut work = Work {
            metadata: opf.metadata,
            tree: Vec::new(),
            assets: Default::default(),
            source_page_direction: opf.page_progression_direction,
            source_writing_mode: None,
            detected_language: None,
            import_warnings: Vec::new(),
            next_node_id: None,
        };

        let css_styles = scan_css_styles(
            &mut archive,
            &zip_index,
            &opf.manifest,
            &mut budget,
            &mut content_budget,
            &mut origin_alloc,
            &mut import_warnings,
        );
        let mut any_vertical_css = opf.primary_writing_mode == Some(SourceWritingMode::VerticalRl)
            || css_styles.has_vertical_rl;
        let opf_is_rtl = opf.primary_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || work
                .metadata
                .language
                .as_deref()
                .is_some_and(is_rtl_language);
        let mut rtl_files = 0usize;
        let mut ltr_files = 0usize;
        let mut untagged_prose_files = 0usize;
        let mut xhtml_lang_counts: HashMap<String, (String, usize)> = HashMap::new();
        let mut total_lang_files = 0usize;

        struct PendingNode {
            kind: NodeKind,
            title: String,
            blocks: Vec<Block>,
            align_origins: Vec<BlockAlignOrigin>,
        }
        let mut pending_nodes: Vec<PendingNode> = Vec::new();

        let mut next_node_id = 1u32;
        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut failed_assets: HashSet<String> = HashSet::new();
        let mut seen_spine_idrefs: HashSet<&str> = HashSet::new();
        let mut missing_spine_paths: HashSet<&str> = HashSet::new();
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
            let Some(item) = opf.manifest.get(idref) else {
                if let Some(remote_href) = opf.remote_manifest_ids.get(idref) {
                    content_budget.add_spine_work(remote_href.len().max(1))?;
                    import_warnings.push_with(|| {
                        format!(
                            "spine item '{}' references external resource '{}' which is not fetched offline and was skipped",
                            short_path(idref),
                            short_path(remote_href)
                        )
                    });
                    continue;
                }
                return Err(ImportError::InvalidStructure(format!(
                    "spine references unknown manifest idref '{}'",
                    short_path(idref)
                )));
            };
            if !seen_spine_idrefs.insert(idref.as_str()) {
                import_warnings.push_with(|| {
                    format!(
                        "OPF spine repeats itemref '{}'; duplicate chapter content imported",
                        short_path(idref)
                    )
                });
            }
            content_budget.add_spine_work(item.path.len().max(1))?;
            if !is_xhtml_media_type(&item.media_type) {
                continue;
            }

            raw_buf.clear();
            if missing_spine_paths.contains(item.path.as_str()) {
                continue;
            }
            if zip_index.resolve(&item.path).is_none() {
                missing_spine_paths.insert(item.path.as_str());
                import_warnings.push_with(|| {
                    format!(
                        "spine file '{}' is missing from the EPUB archive and was skipped",
                        short_path(&item.path)
                    )
                });
                continue;
            }
            if let Err(err) = read_zip_into(
                &mut archive,
                &zip_index,
                &item.path,
                &mut raw_buf,
                &mut budget,
            ) {
                if has_drm_encryption
                    && !matches!(
                        &err,
                        ImportError::InvalidArchive(msg) if msg.contains("decompressed size limit")
                    )
                {
                    return Err(ImportError::InvalidStructure(
                        "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                    ));
                }
                return Err(err);
            }
            let xhtml = decode_xml_bytes(&raw_buf, &item.path, &mut import_warnings);
            let file_dir = parent_dir(&item.path);
            let file_toc = toc_index_by_file.get(item.path.as_str());

            let has_unfragmented_toc = file_toc.is_some_and(|idx| idx.has_unfragmented_toc);
            // Split an XHTML file on TOC fragment anchors unless an unfragmented TOC entry already
            // owns the file in a multi-file EPUB (e.g. EPUB 2 NCX subsection anchors `#s1`, `#s2`
            // inside `ch0.xhtml`).
            let use_fragment_splits = file_toc.is_some_and(|idx| !idx.frag_splits.is_empty())
                && !(has_unfragmented_toc && xhtml_spine_count > 1);
            let allow_leading_continuation = use_fragment_splits
                && !has_unfragmented_toc
                && pending_nodes
                    .last()
                    .is_some_and(|n| n.kind == NodeKind::Chapter);
            let default_title = file_toc.map_or("", |idx| idx.default_title);

            let (sections, doc_meta) = match parse_xhtml_sections(
                &xhtml,
                &item.path,
                &file_dir,
                default_title,
                if use_fragment_splits {
                    file_toc.map(|idx| &idx.frag_splits)
                } else {
                    None
                },
                allow_leading_continuation,
                &css_styles.align_rules,
                &mut origin_alloc,
                &mut shared_css_cache,
                opf_is_rtl,
                &mut archive,
                &zip_index,
                &mut budget,
                &mut content_budget,
                &opf.manifest_by_path,
                &mut work.assets,
                &mut seen_assets,
                &mut failed_assets,
                &mut data_uri_seq,
                &mut linked_image_targets,
                &mut import_warnings,
            ) {
                Ok(parsed) => parsed,
                // Only XML parse failures are plausible DRM corruption; never mask content-budget
                // or decompressed-size rejections as DRM errors.
                Err(ImportError::Parse(_)) if has_drm_encryption => {
                    return Err(ImportError::InvalidStructure(
                        "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                    ));
                }
                Err(err) => return Err(err),
            };
            if doc_meta.has_vertical_style {
                any_vertical_css = true;
            }
            let has_prose_blocks = sections.iter().any(|s| {
                s.blocks
                    .iter()
                    .any(|b| matches!(b, Block::Paragraph { .. } | Block::BlockQuote(_)))
            });
            match doc_meta.dir {
                Some(TextDirection::Rtl) => rtl_files += 1,
                Some(TextDirection::Ltr) => ltr_files += 1,
                None if has_prose_blocks => untagged_prose_files += 1,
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
                    let canonical_path = zip_index
                        .resolve(&item.path)
                        .unwrap_or(&item.path)
                        .to_string();
                    lightbox_full_images.insert(canonical_path, asset_id.clone());
                }
                if sec.is_continuation
                    && sec_idx == 0
                    && let Some(prev) = pending_nodes.last_mut()
                    && prev.kind == NodeKind::Chapter
                {
                    prev.blocks.extend(sec.blocks);
                    prev.align_origins.extend(sec.align_origins);
                    continue;
                }
                // Merge a heading-less table-only TOC continuation whose `<title>` duplicates an
                // earlier chapter onto the immediately preceding empty TOC node (e.g. Gutenberg PT "INDICE").
                if sec.used_html_title_fallback
                    && seen_titles.contains(&sec.title)
                    && let Some(prev) = pending_nodes.last_mut()
                    && prev.blocks.is_empty()
                    && is_toc_title(&prev.title)
                {
                    prev.blocks.extend(sec.blocks);
                    prev.align_origins.extend(sec.align_origins);
                    continue;
                }
                let title = if !sec.title.is_empty() {
                    sec.title
                } else {
                    let stem = file_stem(&item.path);
                    content_budget.add_text_bytes(stem.len())?;
                    stem
                };
                let kind = if sec.is_lightbox_wrapper {
                    NodeKind::BackMatter
                } else {
                    classify_node(&item.path, &title, sec_idx == 0 && pending_nodes.is_empty())
                };
                seen_titles.insert(title.clone());

                content_budget.add_nodes(1)?;
                pending_nodes.push(PendingNode {
                    kind,
                    title,
                    blocks: sec.blocks,
                    align_origins: sec.align_origins,
                });
            }
        }

        // Reconcile OPF `dc:language` against chapter XHTML `xml:lang`/`lang` and `dir` BEFORE
        // dominant start-edge class suppression so books declaring RTL only via `<html lang="ar">`
        // resolve their start edge accurately. Never let boilerplate XHTML `en` override a specific
        // non-English OPF language (e.g. `el`/`pl`), but DO override missing or generic `en` OPF
        // metadata when chapters declare a real script language (e.g. `he` + `dir="rtl"`).
        let opf_primary = work
            .metadata
            .language
            .as_deref()
            .map(primary_lang_subtag)
            .unwrap_or_default();
        let total_prose_files = rtl_files + ltr_files + untagged_prose_files;
        let lang_denominator = if opf_primary.is_empty() {
            total_lang_files
        } else {
            total_lang_files.max(total_prose_files)
        };
        if let Some((top_primary, (top_raw, top_count))) = xhtml_lang_counts
            .iter()
            .max_by_key(|(k, (_, count))| (*count, k.as_str()))
            && (opf_primary.is_empty() || opf_primary == "en")
            && top_primary != "en"
            && if opf_primary.is_empty() {
                *top_count * 2 >= lang_denominator
            } else {
                *top_count * 2 > lang_denominator
            }
        {
            work.detected_language = Some(top_raw.clone());
            if !opf_primary.is_empty() && opf_primary != *top_primary {
                let rtl_note = if rtl_files > 0 { " (dir=\"rtl\")" } else { "" };
                import_warnings.push_summary(format!(
                    "OPF metadata declares language '{}', but chapter XHTML declares '{top_raw}'{rtl_note}; using '{top_raw}' for typesetting",
                    work.metadata.language.as_deref().unwrap_or("")
                ));
            }
        }

        // Strip duplicate leading title blocks before counting surviving body paragraphs so
        // stripped title paragraphs never inflate dominant-class suppression thresholds. Drain the
        // exact removed index range from `align_origins` so opener epigraphs keep their origins.
        for pn in &mut pending_nodes {
            if let Some(range) = duplicate_leading_heading_range(&pn.blocks, &pn.title) {
                // Images marked `HeadingLeadImage` immediately ahead of the stripped heading
                // belonged to that heading, not to whatever heading ends up after the drain.
                let mut prev = range.start.min(pn.align_origins.len());
                while prev > 0
                    && matches!(
                        pn.align_origins[prev - 1],
                        BlockAlignOrigin::HeadingLeadImage
                    )
                {
                    pn.align_origins[prev - 1] = BlockAlignOrigin::None;
                    prev -= 1;
                }
                pn.blocks.drain(range.clone());
                if range.start < pn.align_origins.len() {
                    let end = range.end.min(pn.align_origins.len());
                    pn.align_origins.drain(range.start..end);
                }
            }
        }

        // Strict majority-RTL spine signal: untagged prose chapters in a standard LTR EPUB count
        // against minority or 50/50 tied `dir="rtl"` appendices so an LTR book never flips to RTL.
        let rtl_majority = rtl_files > 0 && rtl_files > (ltr_files + untagged_prose_files);
        let eff_lang = work.effective_language().unwrap_or("").to_string();

        // Suppress start-edge CSS-class alignment that covers the dominant body paragraphs
        // (e.g. Calibre `.calibre1 { text-align: left }` on >50% of paragraphs) so Quire's
        // LayoutSpec.justify stays authoritative while preserving Center, opposite-edge,
        // minority semantic classes (verse/colophon), and explicit inline overrides.
        let book_is_rtl = rtl_majority
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || opf_is_rtl
            || is_rtl_language(&eff_lang);
        let start_edge = if book_is_rtl {
            TextAlign::Right
        } else {
            TextAlign::Left
        };
        let mut total_paragraphs = 0usize;
        let mut start_edge_counts = vec![0usize; origin_alloc.len()];
        for pn in &pending_nodes {
            for (blk, origin) in pn.blocks.iter().zip(pn.align_origins.iter()) {
                match (blk, origin) {
                    (Block::Paragraph { align, .. }, BlockAlignOrigin::CssClass(origin_id)) => {
                        total_paragraphs += 1;
                        if *align == Some(start_edge)
                            && let Some(slot) = start_edge_counts.get_mut(origin_id.0 as usize)
                        {
                            *slot += 1;
                        }
                    }
                    (Block::Paragraph { .. }, _) => {
                        total_paragraphs += 1;
                    }
                    (Block::BlockQuote(children), BlockAlignOrigin::Quote(child_origins)) => {
                        for (cb, co) in children.iter().zip(child_origins.iter()) {
                            if let Block::Paragraph { align, .. } = cb {
                                total_paragraphs += 1;
                                if *align == Some(start_edge)
                                    && let Some(origin_id) = co
                                    && let Some(slot) =
                                        start_edge_counts.get_mut(origin_id.0 as usize)
                                {
                                    *slot += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut any_suppressed = false;
        let suppressed_origins: Vec<bool> = if total_paragraphs >= 4 {
            start_edge_counts
                .into_iter()
                .map(|count| {
                    let suppress = count * 2 > total_paragraphs;
                    if suppress {
                        any_suppressed = true;
                    }
                    suppress
                })
                .collect()
        } else {
            Vec::new()
        };

        let mut heading_lead_images: Vec<Vec<usize>> = Vec::with_capacity(pending_nodes.len());
        for mut pn in pending_nodes {
            if any_suppressed {
                for (blk, origin) in pn.blocks.iter_mut().zip(pn.align_origins.iter()) {
                    match (blk, origin) {
                        (
                            Block::Paragraph { align, .. } | Block::Heading { align, .. },
                            BlockAlignOrigin::CssClass(origin_id),
                        ) if *align == Some(start_edge)
                            && suppressed_origins
                                .get(origin_id.0 as usize)
                                .copied()
                                .unwrap_or(false) =>
                        {
                            *align = None;
                        }
                        (Block::BlockQuote(children), BlockAlignOrigin::Quote(child_origins)) => {
                            for (cb, co) in children.iter_mut().zip(child_origins.iter()) {
                                if let (
                                    Block::Paragraph { align, .. } | Block::Heading { align, .. },
                                    Some(origin_id),
                                ) = (cb, co)
                                    && *align == Some(start_edge)
                                    && suppressed_origins
                                        .get(origin_id.0 as usize)
                                        .copied()
                                        .unwrap_or(false)
                                {
                                    *align = None;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            heading_lead_images.push(
                pn.align_origins
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, origin)| {
                        matches!(origin, BlockAlignOrigin::HeadingLeadImage).then_some(idx)
                    })
                    .collect(),
            );
            work.tree.push(LiteraryNode {
                id: NodeId(next_node_id),
                kind: pn.kind,
                title: pn.title,
                blocks: pn.blocks,
                children: Vec::new(),
            });
            next_node_id += 1;
        }

        // Single-file EPUB fallback: when the entire book landed inside a single Chapter node
        // (no TOC fragment splits) with multiple `<h2>` (or `<h1>`) chapter headings, split it
        // cleanly into separate LiteraryNodes so chapters, TOC, Recto starts, and Auto-Split work.
        split_single_file_heading_chapters(&mut work, &heading_lead_images);
        ImportContentBudget::check_node_total(work.tree.len())?;

        // Upgrade inline thumbnails wrapped in `<a href="wrapper.xhtml"><img src="thumb"/></a>`
        // to their higher-resolution counterpart inside the lightbox wrapper page.
        upgrade_lightbox_thumbnails(&mut work, &linked_image_targets, &lightbox_full_images);

        if any_vertical_css {
            work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
            if opf.page_progression_direction == Some(PageDirection::Rtl) {
                import_warnings.push_summary(
                    "EPUB declares vertical-rl (tategaki) writing mode with right-bound page progression; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally with right-bound pages (page_direction: 'rtl')",
                );
            } else {
                import_warnings.push_summary(
                    "EPUB declares vertical-rl (tategaki) writing mode; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally (set page_direction: 'rtl' if you want right-bound pages)",
                );
            }
        } else if rtl_majority
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || is_rtl_language(&eff_lang)
        {
            work.source_writing_mode = Some(SourceWritingMode::HorizontalRtl);
            if opf.page_progression_direction == Some(PageDirection::Ltr) {
                import_warnings.push_summary(
                    "EPUB OPF spine declares page-progression-direction='ltr', conflicting with RTL content; Quire defaults to RTL text and right-bound pages",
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
            import_warnings.push_summary(format!(
                "EPUB metadata title was overly long ({orig_len} chars) and was truncated to 500 characters for safe typesetting"
            ));
        }
        work.import_warnings = import_warnings.into_vec();

        Ok(work)
    }
}

#[cfg(test)]
mod tests;

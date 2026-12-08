mod css;
mod opf;
mod standalone_html;
mod xhtml;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use zip::ZipArchive;

use quire_core::importer::budget::{ImportContentBudget, short_path};
use quire_core::importer::postprocess::{
    classify_node, is_toc_title, split_single_file_heading_chapters,
};
use quire_core::importer::zip_io::{
    ZipIndex, decode_xml_bytes, file_stem, is_xhtml_media_type, parent_dir, read_zip_into,
    read_zip_string,
};
use quire_core::importer::{ImportContext, ImportError, Importer};
use quire_core::model::{
    AssetId, Block, LiteraryNode, NodeId, NodeKind, PageDirection, SourceFormat, SourceWritingMode,
    TextDirection, Work, is_rtl_language, primary_lang_subtag,
};

pub use standalone_html::HtmlImporter;

use css::{OriginAllocator, scan_css_styles};
use opf::{
    MAX_CONTAINER_DEPTH, TocContainerNode, TocEntry, check_drm_encryption, fill_container_chain,
    load_toc, parse_container_opf_path, parse_opf,
};
use xhtml::{
    ComplexCssRuleCache, CrossFileFootnotes, ImageSource, PendingNode,
    finalize_pending_nodes_with_alignment, parse_xhtml_sections, strip_duplicate_leading_headings,
    upgrade_lightbox_thumbnails,
};

/// v1 EPUB importer (supports EPUB 2 NCX and EPUB 3 Nav, per-file chapters and fragment-split multi-chapter XHTML).
pub struct EpubImporter;

impl Importer for EpubImporter {
    fn format_id(&self) -> &'static str {
        "epub"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["epub"]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        let is_zip = head.len() >= 4 && &head[..4] == b"PK\x03\x04";
        is_zip && filename.to_ascii_lowercase().ends_with(".epub")
    }

    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        let import_warnings = &mut *ctx.warnings;
        let zip_index = ZipIndex::build(&archive, import_warnings)?;
        let budget = &mut *ctx.zip_budget;
        let content_budget = &mut *ctx.content_budget;
        let mut origin_alloc = OriginAllocator::new();
        let mut shared_css_cache = ComplexCssRuleCache::default();

        let has_drm_encryption = check_drm_encryption(
            &mut archive,
            &zip_index,
            budget,
            content_budget,
            import_warnings,
        )?;

        let opf_path = parse_container_opf_path(
            &mut archive,
            &zip_index,
            budget,
            content_budget,
            import_warnings,
        )?;
        let opf_dir = parent_dir(&opf_path);
        let opf_xml = match read_zip_string(
            &mut archive,
            &zip_index,
            &opf_path,
            budget,
            import_warnings,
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
        let opf = match parse_opf(&opf_xml, &opf_dir, content_budget, import_warnings) {
            Ok(o) => o,
            Err(ImportError::Parse(_)) if has_drm_encryption => {
                return Err(ImportError::InvalidStructure(
                    "EPUB is DRM-protected (encrypted via META-INF/encryption.xml); remove DRM first or use a DRM-free EPUB".into(),
                ));
            }
            Err(err) => return Err(err),
        };

        let toc = load_toc(
            &mut archive,
            &zip_index,
            &opf,
            budget,
            content_budget,
            import_warnings,
        )?;
        let toc_containers = toc.containers;
        let mut toc_by_file: HashMap<String, Vec<TocEntry>> = HashMap::new();
        for entry in toc.entries {
            toc_by_file
                .entry(entry.file_path.clone())
                .or_default()
                .push(entry);
        }
        let xhtml_spine_count = opf
            .spine
            .iter()
            .filter_map(|idref| opf.manifest.get(idref))
            .filter(|item| is_xhtml_media_type(&item.media_type))
            .count();

        struct FileTocIndex<'a> {
            frag_splits: HashMap<&'a str, &'a str>,
            frag_containers: HashMap<&'a str, (Option<usize>, Option<usize>)>,
            has_unfragmented_toc: bool,
            default_title: &'a str,
            default_container_id: Option<usize>,
            default_self_container_id: Option<usize>,
        }
        let toc_index_by_file: HashMap<&str, FileTocIndex<'_>> = toc_by_file
            .iter()
            .map(|(path, entries)| {
                let mut frag_splits: HashMap<&str, &str> = HashMap::new();
                let mut frag_containers: HashMap<&str, (Option<usize>, Option<usize>)> =
                    HashMap::new();
                let mut has_unfragmented_toc = false;
                let mut unfragmented_entry: Option<&TocEntry> = None;
                let mut min_bare_depth: Option<usize> = None;
                for e in entries {
                    if e.fragment.as_deref().is_none_or(str::is_empty) {
                        has_unfragmented_toc = true;
                        min_bare_depth =
                            Some(min_bare_depth.map_or(e.toc_depth, |cur| cur.min(e.toc_depth)));
                        if unfragmented_entry.is_none() {
                            unfragmented_entry = Some(e);
                        }
                    }
                }
                // Preserve sibling/same-level TOC fragment splits even when the file ALSO has a
                // bare entry (`a.xhtml`, `a.xhtml#c2`, `a.xhtml#c3`, `R4-13`), while still ignoring
                // strictly deeper nested subsection anchors (`ch0.xhtml` > `#s1`, `#s2`) in
                // multi-file EPUBs.
                for e in entries {
                    if let Some(f) = e.fragment.as_deref().filter(|f| !f.is_empty()) {
                        let is_nested_subsection_under_bare = xhtml_spine_count > 1
                            && min_bare_depth.is_some_and(|d| e.toc_depth > d);
                        if !is_nested_subsection_under_bare {
                            frag_splits.insert(f, e.label.as_str());
                            frag_containers.insert(f, (e.container_id, e.self_container_id));
                        }
                    }
                }
                let primary = unfragmented_entry.or_else(|| entries.first());
                let default_title = primary.map_or("", |e| e.label.as_str());
                let default_container_id = primary.and_then(|e| e.container_id);
                let default_self_container_id = primary.and_then(|e| e.self_container_id);
                (
                    path.as_str(),
                    FileTocIndex {
                        frag_splits,
                        frag_containers,
                        has_unfragmented_toc,
                        default_title,
                        default_container_id,
                        default_self_container_id,
                    },
                )
            })
            .collect();

        let mut work = Work {
            metadata: opf.metadata,
            tree: Vec::new(),
            assets: Default::default(),
            source_format: Some(SourceFormat::Epub),
            source_page_direction: opf.page_progression_direction,
            source_writing_mode: None,
            detected_language: None,
            import_warnings: Vec::new(),
            structured_import_warnings: Vec::new(),
            next_node_id: None,
            ..Work::default()
        };

        let css_styles = scan_css_styles(
            &mut archive,
            &zip_index,
            &opf.manifest,
            budget,
            content_budget,
            &mut origin_alloc,
            import_warnings,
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

        let mut pending_nodes: Vec<PendingNode> = Vec::new();
        let mut any_quire_chapter_title = false;
        let mut active_container_id: Option<usize> = None;
        let mut untitled_chapter_count = 0usize;

        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut failed_assets: HashSet<String> = HashSet::new();
        let mut seen_spine_idrefs: HashSet<&str> = HashSet::new();
        let mut missing_spine_paths: HashSet<&str> = HashSet::new();
        let mut seen_titles: HashSet<String> = HashSet::new();
        let mut linked_image_targets: HashMap<AssetId, String> = HashMap::new();
        let mut lightbox_full_images: HashMap<String, AssetId> = HashMap::new();
        let mut cross_file_footnotes = CrossFileFootnotes::default();
        let mut data_uri_seq = 0usize;
        let mut raw_buf = Vec::with_capacity(32 * 1024);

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

            let (xhtml, precomputed_prescan) = if let Some((cached_xhtml, cached_prescan)) =
                cross_file_footnotes.take_cached_file(&item.path)
            {
                (cached_xhtml, Some(cached_prescan))
            } else {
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
                if let Err(err) =
                    read_zip_into(&mut archive, &zip_index, &item.path, &mut raw_buf, budget)
                {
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
                (
                    decode_xml_bytes(&raw_buf, &item.path, import_warnings),
                    None,
                )
            };
            let file_dir = parent_dir(&item.path);
            let file_toc = toc_index_by_file.get(item.path.as_str());

            let has_unfragmented_toc = file_toc.is_some_and(|idx| idx.has_unfragmented_toc);
            let use_fragment_splits = file_toc.is_some_and(|idx| !idx.frag_splits.is_empty());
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
                has_unfragmented_toc,
                allow_leading_continuation,
                false,
                &css_styles.align_rules,
                &mut origin_alloc,
                &mut shared_css_cache,
                opf_is_rtl,
                ImageSource::Zip {
                    archive: &mut archive,
                    zip_index: &zip_index,
                    zip_budget: budget,
                    manifest_by_path: &opf.manifest_by_path,
                },
                precomputed_prescan,
                Some(&mut cross_file_footnotes),
                content_budget,
                &mut work.assets,
                &mut seen_assets,
                &mut failed_assets,
                &mut data_uri_seq,
                &mut linked_image_targets,
                import_warnings,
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

            let sections_len = sections.len();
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
                let (container_id, self_container_id) = if use_fragment_splits {
                    if let Some(&(frag_c, frag_sc)) = sec
                        .matched_fragment
                        .as_deref()
                        .and_then(|frag| file_toc.and_then(|idx| idx.frag_containers.get(frag)))
                    {
                        active_container_id = frag_sc.or(frag_c);
                        (frag_c, frag_sc)
                    } else if sec_idx == 0
                        && let Some(idx) = file_toc
                    {
                        if idx.has_unfragmented_toc || sections_len == 1 {
                            let c = idx.default_container_id;
                            let sc = idx.default_self_container_id;
                            active_container_id = sc.or(c);
                            (c, sc)
                        } else if idx.default_container_id.is_some() {
                            let c = idx.default_container_id;
                            active_container_id = c;
                            (c, None)
                        } else {
                            (active_container_id, None)
                        }
                    } else {
                        (active_container_id, None)
                    }
                } else if let Some(idx) = file_toc
                    && sec_idx == 0
                {
                    let c = idx.default_container_id;
                    let sc = idx.default_self_container_id;
                    active_container_id = sc.or(c);
                    (c, sc)
                } else {
                    (active_container_id, None)
                };

                if sec.has_quire_chapter_title {
                    any_quire_chapter_title = true;
                }
                let is_first_node = sec_idx == 0 && pending_nodes.is_empty();
                // Preserve explicit/structural non-chapter kinds (`F8`): Quire-exported sections
                // honor `explicit_node_kind` directly; third-party titled sections preserve the
                // L-2 heuristic while untitled non-chapter sections (`FrontMatter`, `BackMatter`,
                // `Part`, `Book`, `Volume`) keep their structural kind and never bump `"Chapter N"`.
                let structural_kind = if sec.has_quire_chapter_title
                    && let Some(explicit_kind) = sec.explicit_node_kind
                {
                    Some(explicit_kind)
                } else if sec.is_lightbox_wrapper || sec.is_endnotes_section {
                    Some(NodeKind::BackMatter)
                } else if sec.is_explicit_frontmatter {
                    Some(NodeKind::FrontMatter)
                } else if sec.title.is_empty()
                    && let Some(explicit_kind) = sec.explicit_node_kind
                    && explicit_kind != NodeKind::Chapter
                {
                    Some(explicit_kind)
                } else {
                    None
                };

                let (title, kind) = if !sec.title.is_empty() {
                    let kind = structural_kind
                        .unwrap_or_else(|| classify_node(&item.path, &sec.title, is_first_node));
                    (sec.title, kind)
                } else {
                    let inferred_kind = if let Some(sc_id) = self_container_id {
                        toc_containers.get(sc_id).map_or(NodeKind::Part, |c| c.kind)
                    } else {
                        structural_kind
                            .unwrap_or_else(|| classify_node(&item.path, "", is_first_node))
                    };
                    if inferred_kind == NodeKind::Chapter {
                        untitled_chapter_count += 1;
                        let generated = format!("Chapter {untitled_chapter_count}");
                        content_budget.add_text_bytes(generated.len())?;
                        (generated, NodeKind::Chapter)
                    } else {
                        let fallback_title = if sec.is_explicit_frontmatter {
                            "Preface".to_string()
                        } else {
                            file_stem(&item.path)
                        };
                        content_budget.add_text_bytes(fallback_title.len())?;
                        (fallback_title, inferred_kind)
                    }
                };
                seen_titles.insert(title.clone());

                content_budget.add_nodes(1)?;
                pending_nodes.push(PendingNode {
                    kind,
                    title,
                    blocks: sec.blocks,
                    align_origins: sec.align_origins,
                    has_quire_chapter_title: sec.has_quire_chapter_title,
                    container_id,
                    self_container_id,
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
        // stripped title paragraphs never inflate dominant-class suppression thresholds.
        strip_duplicate_leading_headings(&mut pending_nodes);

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
        let node_containers: Vec<(Option<usize>, Option<usize>)> = pending_nodes
            .iter()
            .map(|pn| (pn.container_id, pn.self_container_id))
            .collect();
        let has_nav_containers = node_containers
            .iter()
            .any(|(c, sc)| c.is_some() || sc.is_some());

        let heading_lead_images = finalize_pending_nodes_with_alignment(
            pending_nodes,
            origin_alloc.len(),
            book_is_rtl,
            &mut work.tree,
        );

        // Single-file EPUB fallback: when the entire book landed inside a single Chapter node
        // (no TOC fragment splits and no Quire chapter title / nav containers) with multiple
        // `<h2>` (or `<h1>`) chapter headings, split it cleanly into separate LiteraryNodes.
        if !any_quire_chapter_title && !has_nav_containers {
            split_single_file_heading_chapters(&mut work, &heading_lead_images);
        }
        ImportContentBudget::check_node_total(work.tree.len())?;

        // Upgrade inline thumbnails wrapped in `<a href="wrapper.xhtml"><img src="thumb"/></a>`
        // to their higher-resolution counterpart inside the lightbox wrapper page.
        upgrade_lightbox_thumbnails(&mut work, &linked_image_targets, &lightbox_full_images);

        // OD-10 Option A: reconstruct nested container nodes (`Book`/`Volume`/`Part`) declared via
        // EPUB 3 `<nav>` `<li><span [epub:type="..."]>...</span><ol>` when present.
        if has_nav_containers {
            let flat = std::mem::take(&mut work.tree);
            work.tree = reconstruct_nav_container_tree(
                flat,
                node_containers,
                &toc_containers,
                content_budget,
            )?;
        }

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

        if untitled_chapter_count > 0 {
            let msg = if untitled_chapter_count == 1 {
                "1 chapter had an empty heading and was titled 'Chapter 1'.".to_string()
            } else {
                format!(
                    "{untitled_chapter_count} chapters had empty headings and were assigned numbered Chapter titles."
                )
            };
            import_warnings.push_summary(msg);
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

        Ok(work)
    }
}

/// Reconstructs nested container nodes (`Book`/`Volume`/`Part`/etc.) from EPUB 3 `<nav>`
/// `<li><span [epub:type="..."]>Title</span><ol>...</ol></li>` and linked container intros
/// `<li><a href="..." epub:type="...">Title</a><ol>...</ol></li>` hierarchies (`OD-10` Option A),
/// billing container nodes against `content_budget` and reassigning sequential pre-order `NodeId`s.
fn reconstruct_nav_container_tree(
    flat_nodes: Vec<LiteraryNode>,
    node_containers: Vec<(Option<usize>, Option<usize>)>,
    toc_containers: &[TocContainerNode],
    content_budget: &mut ImportContentBudget,
) -> Result<Vec<LiteraryNode>, ImportError> {
    fn close_to_depth(
        open_stack: &mut Vec<(usize, LiteraryNode)>,
        root: &mut Vec<LiteraryNode>,
        target_depth: usize,
    ) {
        while open_stack.len() > target_depth {
            if let Some((_, finished)) = open_stack.pop() {
                if let Some((_, parent)) = open_stack.last_mut() {
                    parent.children.push(finished);
                } else {
                    root.push(finished);
                }
            }
        }
    }

    fn assign_preorder_ids(nodes: &mut [LiteraryNode], next_id: &mut u32) {
        for node in nodes {
            node.id = NodeId(*next_id);
            *next_id = next_id.saturating_add(1);
            assign_preorder_ids(&mut node.children, next_id);
        }
    }

    let mut root: Vec<LiteraryNode> = Vec::new();
    let mut open_stack: Vec<(usize, LiteraryNode)> = Vec::new();
    let mut chain_buf: Vec<usize> = Vec::with_capacity(MAX_CONTAINER_DEPTH);
    let mut total_nodes = 0usize;

    for (leaf, (container_id, self_container_id)) in flat_nodes.into_iter().zip(node_containers) {
        fill_container_chain(toc_containers, container_id, &mut chain_buf);
        let common_prefix = open_stack
            .iter()
            .zip(chain_buf.iter())
            .take_while(|((open_id, _), cid)| open_id == *cid)
            .count();
        close_to_depth(&mut open_stack, &mut root, common_prefix);

        for &cid in &chain_buf[common_prefix..] {
            if open_stack.len() >= MAX_CONTAINER_DEPTH {
                break;
            }
            let Some(c) = toc_containers.get(cid) else {
                break;
            };
            content_budget.add_nodes(1)?;
            content_budget.add_text_bytes(c.title.len())?;
            total_nodes = total_nodes.saturating_add(1);
            open_stack.push((
                cid,
                LiteraryNode {
                    id: NodeId(0),
                    kind: c.kind,
                    title: c.title.clone(),
                    blocks: Vec::new(),
                    children: Vec::new(),
                },
            ));
        }

        total_nodes = total_nodes.saturating_add(1);
        if let Some(scid) = self_container_id
            && let Some(sc) = toc_containers.get(scid)
            && open_stack.len() < MAX_CONTAINER_DEPTH
        {
            let title = if leaf.title.is_empty() {
                content_budget.add_text_bytes(sc.title.len())?;
                sc.title.clone()
            } else {
                leaf.title
            };
            open_stack.push((
                scid,
                LiteraryNode {
                    id: NodeId(0),
                    kind: sc.kind,
                    title,
                    blocks: leaf.blocks,
                    children: Vec::new(),
                },
            ));
        } else if let Some((_, parent)) = open_stack.last_mut() {
            parent.children.push(leaf);
        } else {
            root.push(leaf);
        }
    }
    close_to_depth(&mut open_stack, &mut root, 0);

    ImportContentBudget::check_node_total(total_nodes)?;
    let mut next_id = 1u32;
    assign_preorder_ids(&mut root, &mut next_id);
    Ok(root)
}

#[cfg(test)]
mod tests;

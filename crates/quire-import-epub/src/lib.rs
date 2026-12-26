mod css;
mod opf;
mod standalone_html;
mod toc_plan;
mod toc_structure;
mod xhtml;

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, SeekFrom};

use zip::ZipArchive;

use quire_core::diagnostics::{ImportSplitRule, StructuredWarning, WarningDetail};
use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog, short_path};
use quire_core::importer::outline::{
    OutlineMeta, PreambleDecision, StructureDecision, StructurePolicy, build_outline_tree,
    policy_levels_notice, split_heading_title_and_footnotes,
};
use quire_core::importer::postprocess::{
    classify_node, duplicate_leading_heading_range, is_toc_title, normalize_heading_compare,
    remove_title_repeat, title_repeat_has_paragraph,
};
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, decode_xml_bytes, is_xhtml_media_type, parent_dir, read_zip_into,
    read_zip_string,
};
use quire_core::importer::{
    ImportContext, ImportError, Importer, ReadSeek, TocResolution, report_binding_conflict,
};
use quire_core::model::{
    AssetId, Block, LiteraryNode, NodeId, NodeKind, PageDirection, SourceFormat, SourceWritingMode,
    TextDirection, Work, is_rtl_language, names_no_language, primary_lang_subtag,
};
use quire_core::policy::{MAX_CONTAINER_DEPTH, MAX_TITLE_CHARS, truncate_title};

pub use standalone_html::HtmlImporter;

use css::{OriginAllocator, scan_css_styles};
use opf::{check_drm_encryption, load_toc, parse_container_opf_path, parse_opf};
use toc_plan::{ContainerNode, fill_container_chain, plan_toc, scan_toc_files, spine_file_indices};
use xhtml::{
    BookCss, ComplexCssRuleCache, CrossFileFootnotes, DocBase, ImageSource, NoteCounts,
    PendingNode, SectionToc, SpineDoc, finalize_pending_nodes_with_alignment, parse_xhtml_sections,
    push_outline_items, strip_duplicate_leading_headings, upgrade_lightbox_thumbnails,
};
#[cfg(not(target_arch = "wasm32"))]
use xhtml::{PreparsedSpineDoc, preparse_spine_chapter};

// The class Quire's EPUB export puts on the `<section>` and the contents entry of a node with no
// title of its own. That node's `<title>` and contents label hold a display fallback such as
// "Chapter 2", so the import keeps the node untitled (`DA-12`).
use quire_core::export::epub::UNTITLED_CLASS;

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
        ctx.zip_budget.check_container_bytes(bytes.len() as u64)?;
        let mut cur = Cursor::new(bytes);
        let reader: &mut dyn ReadSeek = &mut cur;
        let archive = quire_core::importer::zip_io::open_zip_archive(reader)
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        self.import_zip_archive(archive, ctx)
    }

    fn import_from_reader(
        &self,
        reader: &mut dyn ReadSeek,
        len: u64,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        ctx.zip_budget.check_container_bytes(len)?;
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        let archive = quire_core::importer::zip_io::open_zip_archive(reader)
            .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
        self.import_zip_archive(archive, ctx)
    }
}

impl EpubImporter {
    fn import_zip_archive<'a>(
        &self,
        mut archive: ZipArchive<&'a mut (dyn ReadSeek + 'a)>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        let structure_policy = ctx.structure_policy;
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
        let opf_xml =
            match read_zip_string(&mut archive, &zip_index, &opf_path, budget, import_warnings) {
                Ok(xml) => xml,
                Err(err) if has_drm_encryption && !matches!(err, ImportError::SizeLimit(_)) => {
                    return Err(ImportError::Drm);
                }
                Err(err) => return Err(err),
            };
        let mut opf = match parse_opf(&opf_xml, &opf_dir, content_budget, import_warnings) {
            Ok(o) => o,
            Err(ImportError::Parse(_)) if has_drm_encryption => {
                return Err(ImportError::Drm);
            }
            Err(err) => return Err(err),
        };
        opf.use_archive_names(&zip_index);

        let toc = load_toc(
            &mut archive,
            &zip_index,
            &opf,
            budget,
            content_budget,
            import_warnings,
        )?;
        let mut cross_file_footnotes = CrossFileFootnotes::default();
        let spine_files = spine_file_indices(&opf, &zip_index);
        let has_multiple_spine_files = spine_files.len() > 1;
        let css_styles = scan_css_styles(
            &mut archive,
            &zip_index,
            &opf.manifest,
            budget,
            content_budget,
            &mut origin_alloc,
            import_warnings,
        );
        let scans = scan_toc_files(
            &toc.entries,
            &spine_files,
            &mut archive,
            &zip_index,
            &mut BookCss {
                rules: &css_styles.rules,
                cache: &mut shared_css_cache,
            },
            budget,
            content_budget,
            &mut cross_file_footnotes,
            import_warnings,
        )?;
        let toc_plan = plan_toc(&toc.entries, &spine_files, &scans, structure_policy);
        drop(scans);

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
        let mut untitled_part_count = 0usize;

        let mut seen_assets: HashMap<String, AssetId> = HashMap::new();
        let mut failed_assets: HashSet<String> = HashSet::new();
        let mut seen_spine_idrefs: HashSet<&str> = HashSet::new();
        let mut missing_spine_paths: HashSet<&str> = HashSet::new();
        let mut seen_titles: HashSet<String> = HashSet::new();
        let mut joined_spine_files = 0usize;
        let mut linked_image_targets: HashMap<AssetId, String> = HashMap::new();
        let mut lightbox_full_images: HashMap<String, AssetId> = HashMap::new();
        let mut data_uri_seq = 0usize;
        let mut nav_lists_skipped = 0usize;
        // Fragment entries the TOC model could not check, found missing while lowering.
        let mut missing_split_anchors = 0usize;
        let mut images_moved_out_of_text = 0usize;
        let mut notes = NoteCounts::default();
        let mut reopened_formatting_count = 0usize;
        let mut reopened_formatting_files = 0usize;
        let mut unclosed_note_defs_at_eof = 0usize;

        #[cfg(not(target_arch = "wasm32"))]
        const PARALLEL_SPINE_CHUNK: usize = 128;
        // Cap aggregate raw XHTML bytes in flight across one parallel chunk to 8 MiB. Since even
        // the smallest XML tag (`<a>`) is >= 3 bytes, 8 MiB bounds total DOM elements across all
        // workers combined to <= ~2.8M (well under the 5M book cap) while keeping typical 3,000-ch
        // books (~12 KiB/ch -> ~1.5 MiB per 128-ch chunk) at full parallelism.
        #[cfg(not(target_arch = "wasm32"))]
        const MAX_PARALLEL_CHUNK_BYTES: usize = 8 * 1024 * 1024;
        #[cfg(not(target_arch = "wasm32"))]
        struct PreparsedSlot {
            read_bytes: usize,
            result: Result<(PreparsedSpineDoc, ImportContentBudget, ImportWarningLog), ImportError>,
        }
        #[cfg(not(target_arch = "wasm32"))]
        let parallel_enabled = !has_drm_encryption && opf.spine.len() >= 16;
        #[cfg(not(target_arch = "wasm32"))]
        let mut active_chunk_start = 0usize;
        #[cfg(not(target_arch = "wasm32"))]
        let mut next_chunk_start = 0usize;
        #[cfg(not(target_arch = "wasm32"))]
        let mut chunk_base_budget = ImportContentBudget::new();
        #[cfg(not(target_arch = "wasm32"))]
        let mut chunk_slots: Vec<Option<PreparsedSlot>> = Vec::new();

        for (spine_idx, idref) in opf.spine.iter().enumerate() {
            #[cfg(not(target_arch = "wasm32"))]
            if parallel_enabled && spine_idx == next_chunk_start {
                chunk_slots.clear();
                active_chunk_start = spine_idx;
                let chunk_byte_budget =
                    content_budget.parallel_chunk_byte_budget(MAX_PARALLEL_CHUNK_BYTES);
                if chunk_byte_budget > 0 {
                    use rayon::prelude::*;
                    let max_chunk_end = (spine_idx + PARALLEL_SPINE_CHUNK).min(opf.spine.len());
                    let mut jobs: Vec<(usize, &str, Vec<u8>)> = Vec::new();
                    let mut chunk_seen_paths: HashSet<&str> = HashSet::new();
                    let mut chunk_raw_bytes = 0usize;
                    let mut actual_chunk_end = spine_idx;
                    let mut probe_zip_budget = ZipBudget {
                        remaining_total: budget.remaining_total,
                        max_total_bytes: budget.max_total_bytes,
                        max_entry_bytes: budget.max_entry_bytes,
                    };
                    for (offset, chunk_idref) in
                        opf.spine[spine_idx..max_chunk_end].iter().enumerate()
                    {
                        let Some(c_item) = opf.manifest.get(chunk_idref) else {
                            actual_chunk_end = spine_idx + offset + 1;
                            continue;
                        };
                        let Some(zip_entry_idx) = zip_index.resolve_index(&c_item.path) else {
                            actual_chunk_end = spine_idx + offset + 1;
                            continue;
                        };
                        if !is_xhtml_media_type(&c_item.media_type)
                            || opf.nav_path.as_deref() == Some(c_item.path.as_str())
                            || missing_spine_paths.contains(c_item.path.as_str())
                            || cross_file_footnotes.has_read(&c_item.path)
                            || !chunk_seen_paths.insert(c_item.path.as_str())
                        {
                            actual_chunk_end = spine_idx + offset + 1;
                            continue;
                        }
                        let c_toc = toc_plan.files.get(c_item.path.as_str());
                        if c_toc.is_some_and(|f| !f.has_unfragmented_toc) {
                            actual_chunk_end = spine_idx + offset + 1;
                            continue;
                        }
                        let remaining_chunk = chunk_byte_budget.saturating_sub(chunk_raw_bytes);
                        // Pre-check declared uncompressed size BEFORE inflating so a large chapter
                        // (e.g. 40 MiB after a 7 MiB chapter) never overshoots the 8 MiB chunk cap.
                        let declared_size = archive
                            .by_index_data(zip_entry_idx)
                            .map(|entry| entry.size())
                            .unwrap_or(u64::MAX);
                        if declared_size > remaining_chunk as u64 {
                            if jobs.is_empty() {
                                // This single chapter exceeds the chunk cap: skip parallelizing it
                                // so the sequential loop reads it once under exact book budgets.
                                actual_chunk_end = spine_idx + offset + 1;
                            }
                            break;
                        }
                        // Also clamp `probe_zip_budget` to `remaining_chunk` so even a spoofed ZIP
                        // header cannot inflate past the chunk cap during speculative pre-reading.
                        probe_zip_budget.max_entry_bytes =
                            budget.max_entry_bytes.min(remaining_chunk);
                        probe_zip_budget.remaining_total =
                            probe_zip_budget.remaining_total.min(remaining_chunk);
                        let mut entry_bytes = Vec::new();
                        if read_zip_into(
                            &mut archive,
                            &zip_index,
                            &c_item.path,
                            &mut entry_bytes,
                            &mut probe_zip_budget,
                        )
                        .is_err()
                        {
                            if jobs.is_empty() {
                                actual_chunk_end = spine_idx + offset + 1;
                            }
                            break;
                        }
                        actual_chunk_end = spine_idx + offset + 1;
                        chunk_raw_bytes = chunk_raw_bytes.saturating_add(entry_bytes.len());
                        jobs.push((offset, c_item.path.as_str(), entry_bytes));
                        if chunk_raw_bytes >= chunk_byte_budget {
                            break;
                        }
                    }
                    // Ensure forward progress if the first eligible item was skipped without jobs.
                    if actual_chunk_end <= spine_idx {
                        actual_chunk_end = spine_idx + 1;
                    }
                    let chunk_len = actual_chunk_end - spine_idx;
                    chunk_base_budget = content_budget.clone();
                    let base_budget_ref = &chunk_base_budget;
                    let book_title_ref = work.metadata.title.as_str();
                    let manifest_css_ref = &css_styles.rules;
                    let toc_files_ref = &toc_plan.files;
                    let zip_index_ref = &zip_index;
                    let parsed_jobs: Vec<(usize, PreparsedSlot)> = jobs
                        .into_par_iter()
                        .map(|(offset, path, entry_bytes)| {
                            let read_bytes = entry_bytes.len();
                            let c_toc = toc_files_ref.get(path);
                            let has_unfrag = c_toc.is_some_and(|f| f.has_unfragmented_toc);
                            let use_frag = c_toc.is_some_and(|f| !f.frag_splits.is_empty());
                            let base = DocBase::of_member(path, zip_index_ref);
                            let result = preparse_spine_chapter(
                                entry_bytes,
                                base,
                                SectionToc {
                                    default_title: c_toc.map_or("", |f| f.default_title),
                                    book_title: book_title_ref,
                                    has_multiple_spine_files,
                                    fragment_splits: c_toc
                                        .map(|f| &f.frag_splits)
                                        .filter(|_| use_frag),
                                    has_unfragmented_toc: has_unfrag,
                                    allow_leading_continuation: false,
                                    skip_reading_system_navs: false,
                                },
                                manifest_css_ref,
                                opf_is_rtl,
                                base_budget_ref,
                            );
                            (offset, PreparsedSlot { read_bytes, result })
                        })
                        .collect();
                    chunk_slots.resize_with(chunk_len, || None);
                    for (offset, slot) in parsed_jobs {
                        chunk_slots[offset] = Some(slot);
                    }
                    next_chunk_start = actual_chunk_end;
                } else {
                    // Tight remaining book budget: finish sequentially for exact per-element accounting.
                    next_chunk_start = opf.spine.len();
                }
            }
            let Some(item) = opf.manifest.get(idref) else {
                if let Some(remote_href) = opf.remote_manifest_ids.get(idref) {
                    content_budget.add_spine_work(remote_href.len().max(1))?;
                    import_warnings.push_structured_with(|| {
                        StructuredWarning::from(WarningDetail::EpubRemoteSpineItemOmitted {
                            idref: short_path(idref).into_owned(),
                            url: short_path(remote_href).into_owned(),
                        })
                    });
                    continue;
                }
                // The book still imports when other spine items have content; with none left,
                // the empty-tree check below fails the import.
                content_budget.add_spine_work(idref.len().max(1))?;
                import_warnings.push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::EpubUnknownSpineIdref {
                        idref: short_path(idref).into_owned(),
                    })
                });
                continue;
            };
            if !seen_spine_idrefs.insert(idref.as_str()) {
                import_warnings.push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::EpubDuplicateSpineItem {
                        idref: short_path(idref).into_owned(),
                    })
                });
            }
            content_budget.add_spine_work(item.path.len().max(1))?;
            if !is_xhtml_media_type(&item.media_type) {
                continue;
            }

            if zip_index.resolve(&item.path).is_none() {
                if missing_spine_paths.insert(item.path.as_str()) {
                    import_warnings.push_structured_with(|| {
                        StructuredWarning::from(WarningDetail::EpubMissingSpineFile {
                            path: short_path(&item.path).into_owned(),
                        })
                    });
                }
                continue;
            }
            let base = DocBase::of_member(&item.path, &zip_index);
            let file_toc = toc_plan.files.get(item.path.as_str());
            let is_nav_document = opf.nav_path.as_deref() == Some(item.path.as_str());
            // A navigation document that no TOC entry points into holds only what surrounds
            // its lists; one that the TOC points into is the book body too.
            let nav_is_front_matter = is_nav_document && file_toc.is_none();

            let has_unfragmented_toc = file_toc.is_some_and(|f| f.has_unfragmented_toc);
            let use_fragment_splits = file_toc.is_some_and(|f| !f.frag_splits.is_empty());

            #[cfg(not(target_arch = "wasm32"))]
            let (pre_lowered, pre_built) = {
                let mut pre_lowered = None;
                let mut pre_built = None;
                let preparsed_slot = if parallel_enabled && !chunk_slots.is_empty() {
                    let slot_idx = spine_idx.saturating_sub(active_chunk_start);
                    chunk_slots.get_mut(slot_idx).and_then(Option::take)
                } else {
                    None
                };
                if let Some(pre) = preparsed_slot
                    && !cross_file_footnotes.has_read(&item.path)
                {
                    if pre.read_bytes > budget.remaining_total {
                        budget.remaining_total = 0;
                        return Err(ImportError::SizeLimit(format!(
                            "{}: archive exceeds aggregate decompressed size limit ({} bytes total)",
                            short_path(&item.path),
                            budget.max_total_bytes
                        )));
                    }
                    budget.remaining_total -= pre.read_bytes;
                    let (preparsed_doc, local_budget, local_warnings) = match pre.result {
                        Ok(ok) => ok,
                        Err(ImportError::Parse(_)) if has_drm_encryption => {
                            return Err(ImportError::Drm);
                        }
                        Err(err) => return Err(err),
                    };
                    content_budget.merge_since(&chunk_base_budget, &local_budget)?;
                    import_warnings.merge_from(local_warnings, None);
                    match preparsed_doc {
                        PreparsedSpineDoc::Lowered { sections, meta } => {
                            cross_file_footnotes.mark_parsed_empty(&item.path);
                            pre_lowered = Some((sections, meta));
                        }
                        PreparsedSpineDoc::Built(built) => {
                            pre_built = Some(SpineDoc::Built(built));
                        }
                    }
                }
                (pre_lowered, pre_built)
            };
            #[cfg(target_arch = "wasm32")]
            let (pre_lowered, pre_built): (
                Option<(Vec<xhtml::ParsedSection>, xhtml::XhtmlDocMeta)>,
                Option<SpineDoc>,
            ) = (None, None);

            let (sections, doc_meta) = if let Some(pair) = pre_lowered {
                pair
            } else {
                let doc = if let Some(built) = pre_built {
                    built
                } else {
                    let mut css = BookCss {
                        rules: &css_styles.rules,
                        cache: &mut shared_css_cache,
                    };
                    open_document(
                        base,
                        &mut archive,
                        &zip_index,
                        &mut css,
                        &mut cross_file_footnotes,
                        budget,
                        import_warnings,
                    )
                    .map_err(|err| match err {
                        ImportError::SizeLimit(_) => err,
                        _ if has_drm_encryption => ImportError::Drm,
                        _ => err,
                    })?
                };
                // A file the TOC points into, but not at its start, continues the node before it.
                let allow_leading_continuation = file_toc.is_some()
                    && !has_unfragmented_toc
                    && pending_nodes
                        .last()
                        .is_some_and(PendingNode::accepts_leading_continuation);

                match parse_xhtml_sections(
                    doc,
                    base,
                    SectionToc {
                        default_title: file_toc.map_or("", |f| f.default_title),
                        book_title: &work.metadata.title,
                        has_multiple_spine_files,
                        fragment_splits: file_toc
                            .map(|f| &f.frag_splits)
                            .filter(|_| use_fragment_splits),
                        has_unfragmented_toc,
                        allow_leading_continuation,
                        skip_reading_system_navs: is_nav_document,
                    },
                    None,
                    false,
                    &css_styles.rules,
                    &mut origin_alloc,
                    &mut shared_css_cache,
                    opf_is_rtl,
                    ImageSource::Zip {
                        archive: &mut archive,
                        zip_index: &zip_index,
                        zip_budget: budget,
                        manifest_by_path: &opf.manifest_by_path,
                    },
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
                        return Err(ImportError::Drm);
                    }
                    Err(err) => return Err(err),
                }
            };
            if doc_meta.has_vertical_style {
                any_vertical_css = true;
            }
            nav_lists_skipped += doc_meta.skipped_navs;
            missing_split_anchors += doc_meta.missing_split_anchors;
            images_moved_out_of_text += doc_meta.images_moved_out_of_text;
            notes += doc_meta.notes;
            if doc_meta.reopened_formatting_count > 0 {
                reopened_formatting_count =
                    reopened_formatting_count.saturating_add(doc_meta.reopened_formatting_count);
                reopened_formatting_files += 1;
            }
            unclosed_note_defs_at_eof =
                unclosed_note_defs_at_eof.saturating_add(doc_meta.unclosed_note_defs_at_eof);
            if let Some(hidden) = doc_meta.hidden_by_unclosed {
                import_warnings.push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::ImportTextHiddenByUnclosedTag {
                        path: short_path(&item.path).into_owned(),
                        element: hidden.element.into(),
                        words: hidden.words,
                    })
                });
            }
            let has_prose_blocks = sections.iter().any(|s| {
                s.blocks.iter().any(|b| {
                    matches!(
                        b,
                        Block::Paragraph { .. } | Block::BlockQuote(_) | Block::Preformatted { .. }
                    )
                })
            });
            match doc_meta.dir {
                Some(TextDirection::Rtl) => rtl_files += 1,
                Some(TextDirection::Ltr) => ltr_files += 1,
                None if has_prose_blocks => untagged_prose_files += 1,
                None => {}
            }
            if let Some(ref lang_raw) = doc_meta.lang
                && !names_no_language(lang_raw)
            {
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
                if sec.blocks.is_empty()
                    && ((sec.title.is_empty() && !sec.untitled) || is_nav_document)
                {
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
                    && let Some(prev) = pending_nodes.last_mut()
                    && prev.accepts_leading_continuation()
                {
                    prev.blocks.extend(sec.blocks);
                    prev.align_origins.extend(sec.align_origins);
                    continue;
                }
                // Merge an untitled linear spine file with no TOC entry (such as a chapter body
                // split across multiple XHTML files after a TOC chapter opener) into the preceding
                // TOC chapter instead of creating an orphan untitled chapter node.
                if sec_idx == 0
                    && file_toc.is_none()
                    && toc_plan.has_structure()
                    && !is_nav_document
                    && !opf.non_linear_indices.contains(&spine_idx)
                    && !sec.is_lightbox_wrapper
                    && !sec.is_explicit_frontmatter
                    && !sec.is_endnotes_section
                    && !sec.has_quire_chapter_title
                    && sec
                        .explicit_node_kind
                        .is_none_or(|k| k == NodeKind::Chapter)
                    && classify_node(&item.path, &sec.title, false) == NodeKind::Chapter
                    && let Some(prev) = pending_nodes.last_mut()
                    && prev.toc_entry
                    && prev.accepts_leading_continuation()
                    && (sec.title.is_empty()
                        || (sec.used_html_title_fallback
                            && (seen_titles.contains(&sec.title)
                                || (!prev.title.is_empty()
                                    && normalize_heading_compare(&sec.title)
                                        == normalize_heading_compare(&prev.title)))))
                {
                    prev.blocks.extend(sec.blocks);
                    prev.align_origins.extend(sec.align_origins);
                    joined_spine_files += 1;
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
                let (container_id, self_container_id) = if let Some(&(frag_c, frag_sc)) = sec
                    .matched_fragment
                    .as_deref()
                    .and_then(|frag| file_toc.and_then(|f| f.frag_containers.get(frag)))
                {
                    active_container_id = frag_sc.or(frag_c);
                    (frag_c, frag_sc)
                } else if sec_idx == 0
                    && let Some(f) = file_toc.filter(|f| f.starts_nodes())
                    && (f.has_unfragmented_toc || !use_fragment_splits || sections_len == 1)
                {
                    let c = f.default_container_id;
                    let sc = f.default_self_container_id;
                    active_container_id = sc.or(c);
                    (c, sc)
                } else if sec_idx == 0
                    && let Some(c) = file_toc.and_then(|f| f.default_container_id)
                {
                    active_container_id = Some(c);
                    (Some(c), None)
                } else {
                    (active_container_id, None)
                };

                if sec.has_quire_chapter_title {
                    any_quire_chapter_title = true;
                }
                let is_first_node = sec_idx == 0 && pending_nodes.is_empty();
                // Preserve explicit/structural non-chapter kinds: Quire-exported sections
                // honor `explicit_node_kind` directly; third-party titled sections preserve the
                // structural heuristic while untitled non-chapter sections (`FrontMatter`,
                // `BackMatter`, `Part`, `Book`, `Volume`) keep their structural kind and never
                // bump `"Chapter N"`.
                let structural_kind = if sec.has_quire_chapter_title
                    && let Some(explicit_kind) = sec.explicit_node_kind
                {
                    Some(explicit_kind)
                } else if sec.is_lightbox_wrapper || sec.is_endnotes_section {
                    Some(NodeKind::BackMatter)
                } else if sec.is_explicit_frontmatter || nav_is_front_matter {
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
                        toc_plan
                            .containers
                            .get(sc_id)
                            .map_or(NodeKind::Part, |c| c.kind)
                    } else {
                        structural_kind
                            .unwrap_or_else(|| classify_node(&item.path, "", is_first_node))
                    };
                    if inferred_kind == NodeKind::Chapter {
                        untitled_chapter_count += 1;
                        (String::new(), NodeKind::Chapter)
                    } else {
                        if matches!(
                            inferred_kind,
                            NodeKind::Part | NodeKind::Volume | NodeKind::Book
                        ) {
                            untitled_part_count += 1;
                        }
                        let fallback_title = if sec.is_explicit_frontmatter {
                            "Preface".to_string()
                        } else {
                            String::new()
                        };
                        content_budget.add_text_bytes(fallback_title.len())?;
                        (fallback_title, inferred_kind)
                    }
                };
                if !title.is_empty() {
                    seen_titles.insert(title.clone());
                }

                let toc_entry =
                    sec.matched_fragment.is_some() || (sec_idx == 0 && has_unfragmented_toc);
                content_budget.add_nodes(1)?;
                pending_nodes.push(PendingNode {
                    kind,
                    title,
                    blocks: sec.blocks,
                    align_origins: sec.align_origins,
                    has_quire_chapter_title: sec.has_quire_chapter_title,
                    container_id,
                    self_container_id,
                    toc_entry,
                });
            }
        }

        // A file outside the reading order prints nothing of its own, so a note there that a
        // reference names and that cannot move into the text gets a place after the book. The notes
        // of one such file can name more of them, there or in other files, so all are known before
        // the first one prints, and each file is lowered once.
        let after_the_book = cross_file_footnotes.reach_unprinted(|cross, path| {
            cross.read_note_file(
                DocBase::of_member(path, &zip_index),
                &mut ImageSource::Zip {
                    archive: &mut archive,
                    zip_index: &zip_index,
                    zip_budget: budget,
                    manifest_by_path: &opf.manifest_by_path,
                },
                &mut BookCss {
                    rules: &css_styles.rules,
                    cache: &mut shared_css_cache,
                },
                content_budget,
                import_warnings,
            )
        })?;
        for unprinted in after_the_book {
            let base = DocBase::of_member(&unprinted.path, &zip_index);
            let mut css = BookCss {
                rules: &css_styles.rules,
                cache: &mut shared_css_cache,
            };
            let doc = open_document(
                base,
                &mut archive,
                &zip_index,
                &mut css,
                &mut cross_file_footnotes,
                budget,
                import_warnings,
            )?;
            let (sections, doc_meta) = parse_xhtml_sections(
                doc,
                base,
                SectionToc {
                    book_title: &work.metadata.title,
                    has_multiple_spine_files: true,
                    ..SectionToc::default()
                },
                Some(&unprinted),
                false,
                &css_styles.rules,
                &mut origin_alloc,
                &mut shared_css_cache,
                opf_is_rtl,
                ImageSource::Zip {
                    archive: &mut archive,
                    zip_index: &zip_index,
                    zip_budget: budget,
                    manifest_by_path: &opf.manifest_by_path,
                },
                Some(&mut cross_file_footnotes),
                content_budget,
                &mut work.assets,
                &mut seen_assets,
                &mut failed_assets,
                &mut data_uri_seq,
                &mut linked_image_targets,
                import_warnings,
            )?;
            images_moved_out_of_text += doc_meta.images_moved_out_of_text;
            notes += doc_meta.notes;
            let (mut blocks, mut align_origins) = (Vec::new(), Vec::new());
            for sec in sections {
                blocks.extend(sec.blocks);
                align_origins.extend(sec.align_origins);
            }
            if blocks.is_empty() {
                continue;
            }
            content_budget.add_nodes(1)?;
            // The notes take no title from their file, which was never part of the book. One such as
            // "Contents" would leave them out of the default volume, and Quire labels a section
            // without a title in the language of the book.
            pending_nodes.push(PendingNode {
                kind: NodeKind::BackMatter,
                title: String::new(),
                blocks,
                align_origins,
                has_quire_chapter_title: false,
                container_id: None,
                self_container_id: None,
                toc_entry: false,
            });
        }
        notes.rich = cross_file_footnotes.kept_rich_notes();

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
                import_warnings.push_structured_summary(StructuredWarning::epub_language_mismatch(
                    work.metadata.language.clone().unwrap_or_default(),
                    top_raw.clone(),
                    rtl_files > 0,
                ));
            }
        }

        let node_containers: Vec<(Option<usize>, Option<usize>)> = pending_nodes
            .iter()
            .map(|pn| (pn.container_id, pn.self_container_id))
            .collect();
        let has_nav_containers = node_containers
            .iter()
            .any(|(c, sc)| c.is_some() || sc.is_some());

        // A book whose body is one chapter, with no Quire chapter titles, no TOC containers, and
        // no headings the TOC kept in-text, may split at its own headings below. That chapter
        // keeps its leading heading until the split decides, so the heading is never lost.
        let lone_chapter =
            (!any_quire_chapter_title && !has_nav_containers && !toc_plan.keeps_in_text_headings())
                .then(|| lone_leaf_chapter(&pending_nodes))
                .flatten();

        // Strip duplicate leading title blocks before counting surviving body paragraphs so
        // stripped title paragraphs never inflate dominant-class suppression thresholds.
        for (idx, pn) in pending_nodes.iter_mut().enumerate() {
            if Some(idx) != lone_chapter {
                strip_duplicate_leading_headings(std::slice::from_mut(pn), import_warnings);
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
        let heading_lead_images = finalize_pending_nodes_with_alignment(
            pending_nodes,
            origin_alloc.len(),
            book_is_rtl,
            &mut work.tree,
        );

        let heading_split = match lone_chapter {
            Some(idx) => split_lone_chapter_at_headings(
                &mut work,
                idx,
                &heading_lead_images[idx],
                content_budget,
                import_warnings,
            )?,
            None => None,
        };
        if let Some(split) = &heading_split {
            untitled_chapter_count = untitled_chapter_count
                .saturating_sub(split.lone_chapter_untitled)
                .saturating_add(split.decision.untitled_chapters);
            untitled_part_count = untitled_part_count.saturating_add(split.decision.untitled_parts);
        }
        ImportContentBudget::check_node_total(work.tree.len())?;

        // Upgrade inline thumbnails wrapped in `<a href="wrapper.xhtml"><img src="thumb"/></a>`
        // to their higher-resolution counterpart inside the lightbox wrapper page.
        upgrade_lightbox_thumbnails(&mut work, &linked_image_targets, &lightbox_full_images);

        // Nest the nodes in the containers the TOC opened (`Book`, `Volume`, `Part`, ...).
        if has_nav_containers {
            let flat = std::mem::take(&mut work.tree);
            work.tree = reconstruct_container_tree(
                flat,
                node_containers,
                &toc_plan.containers,
                content_budget,
            )?;
        }

        let decision = toc_plan.decision(
            &work.tree,
            heading_split.as_ref().map(|split| &split.decision),
            untitled_chapter_count,
            untitled_part_count,
            TocResolution {
                dangling_entries: missing_split_anchors,
                nav_lists_skipped,
                non_linear_items: opf.non_linear_spine_items,
                entries_over_limit: toc.labels_over_limit,
                joined_spine_files,
                ..TocResolution::default()
            },
        );
        // The decision records the policy that ran: `Auto` when `SingleChapter` was asked for,
        // or when there was no contents list to read. The notice names the reason the decision
        // records: without a contents list the spine files or headings set the chapters.
        if decision.policy != structure_policy {
            import_warnings.push_structured_summary(if toc_plan.has_structure() {
                StructuredWarning::from(WarningDetail::EpubStructurePolicyIgnored)
            } else {
                StructuredWarning::from(WarningDetail::EpubStructurePolicyWithoutToc)
            });
        }
        if let Some(counts) = toc_plan.level_counts()
            && let Some(notice) = policy_levels_notice(SourceFormat::Epub, decision.policy, counts)
        {
            import_warnings.push_structured_summary(notice);
        }
        if nav_lists_skipped > 0 {
            import_warnings.push_structured_summary(StructuredWarning::from(
                WarningDetail::EpubNavigationListsSkipped,
            ));
        }
        import_warnings.push_structured_summary(StructuredWarning::from(
            WarningDetail::ImportStructureSummary {
                format: SourceFormat::Epub,
                split_rule: decision.split_rule,
                part_count: decision.part_count,
                chapter_count: decision.chapter_count,
            },
        ));
        work.structure_decision = Some(Box::new(decision));

        if any_vertical_css {
            work.source_writing_mode = Some(SourceWritingMode::VerticalRl);
            import_warnings.push_structured_summary(
                StructuredWarning::import_vertical_writing_fallback(
                    opf.page_progression_direction == Some(PageDirection::Rtl),
                    "EPUB",
                ),
            );
        } else if rtl_majority
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalRtl)
            || is_rtl_language(&eff_lang)
        {
            work.source_writing_mode = Some(SourceWritingMode::HorizontalRtl);
        } else if ltr_files > 0
            || opf.primary_writing_mode == Some(SourceWritingMode::HorizontalLtr)
            || opf.page_progression_direction == Some(PageDirection::Ltr)
        {
            work.source_writing_mode = Some(SourceWritingMode::HorizontalLtr);
        }
        report_binding_conflict(&work, import_warnings);

        if untitled_chapter_count > 0 || untitled_part_count > 0 {
            import_warnings.push_structured_summary(StructuredWarning::from(
                WarningDetail::ImportUntitledHeadings {
                    untitled_chapters: untitled_chapter_count,
                    untitled_parts: untitled_part_count,
                },
            ));
        }
        if images_moved_out_of_text > 0 {
            import_warnings.push_structured_summary(StructuredWarning::from(
                WarningDetail::ImportInlineImagesMoved {
                    count: images_moved_out_of_text,
                },
            ));
        }
        notes.report(import_warnings);
        if reopened_formatting_count > 0 {
            let msg = if reopened_formatting_count == 1 {
                "Recovered 1 inline formatting tag reopened across a block boundary in 1 XHTML file."
                    .to_string()
            } else {
                format!(
                    "Recovered {reopened_formatting_count} inline formatting tags reopened across block boundaries in {reopened_formatting_files} XHTML file(s)."
                )
            };
            import_warnings.push_structured_summary(StructuredWarning::general(msg));
        }
        if unclosed_note_defs_at_eof > 0 {
            let msg = if unclosed_note_defs_at_eof == 1 {
                "Skipped indexing 1 unclosed note definition that reached end-of-file; its text remains in place."
                    .to_string()
            } else {
                format!(
                    "Skipped indexing {unclosed_note_defs_at_eof} unclosed note definitions that reached end-of-file; their text remains in place."
                )
            };
            import_warnings.push_structured_summary(StructuredWarning::general(msg));
        }

        if work.tree.is_empty() {
            if has_drm_encryption {
                return Err(ImportError::Drm);
            }
            return Err(ImportError::NoContent(
                "EPUB spine contains no readable XHTML chapters".into(),
            ));
        }
        if work.metadata.title.is_empty() {
            work.metadata.title = "Untitled".to_string();
        } else if let Some((truncated, orig_len)) = truncate_title(&work.metadata.title) {
            work.metadata.title = truncated;
            import_warnings.push_structured_summary(StructuredWarning::from(
                WarningDetail::EpubTitleTruncated {
                    original_len: orig_len,
                    max_len: MAX_TITLE_CHARS,
                },
            ));
        }

        // Some EPUBs declare artwork without including a cover page in the reading order.
        // Reuse an imported illustration where possible and never invent a printed page.
        if let Some(path) = opf.cover_path {
            let id = AssetId(path.clone());
            if work.assets.get(&id).is_none() && !failed_assets.contains(&path) {
                let mut bytes = Vec::new();
                if read_zip_into(&mut archive, &zip_index, &path, &mut bytes, budget).is_ok()
                    && quire_core::images::probe_image_intrinsic_dims("", &bytes).is_ok()
                {
                    work.assets.insert(path, "", bytes);
                }
            }
            if work.assets.get(&id).is_some() {
                work.assets.cover = Some(id);
            }
        }
        Ok(work)
    }
}

/// The document `base` names, for lowering: the one that an earlier pass built, when the cache kept
/// it, or its text. A document that was read before was reported on then, and one built before its
/// turn was charged then too, so neither counts twice.
fn open_document<R: std::io::Read + std::io::Seek>(
    base: DocBase<'_>,
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    css: &mut BookCss<'_>,
    cross: &mut CrossFileFootnotes,
    zip_budget: &mut ZipBudget,
    warnings: &mut ImportWarningLog,
) -> Result<SpineDoc, ImportError> {
    let path = base.file();
    if let Some(scanned) = cross.take_cached_file(path) {
        return Ok(SpineDoc::Scanned(scanned));
    }
    let is_charged = cross.take_charged_early(path);
    let mut raw = Vec::new();
    let mut spare = ZipBudget::new();
    let zip_budget = if is_charged { &mut spare } else { zip_budget };
    read_zip_into(archive, zip_index, path, &mut raw, zip_budget)?;
    let mut spare = ImportWarningLog::new();
    let warnings = if cross.has_read(path) {
        &mut spare
    } else {
        warnings
    };
    let xhtml = decode_xml_bytes(&raw, path, warnings);
    if is_charged {
        SpineDoc::build_spare(&xhtml, base, css)
    } else {
        Ok(SpineDoc::Text(xhtml))
    }
}

fn assign_preorder_ids(nodes: &mut [LiteraryNode], next_id: &mut u32) {
    for node in nodes {
        node.id = NodeId(*next_id);
        *next_id = next_id.saturating_add(1);
        assign_preorder_ids(&mut node.children, next_id);
    }
}

/// The index of the only chapter among `pending_nodes`, when there is exactly one.
fn lone_leaf_chapter(pending_nodes: &[PendingNode]) -> Option<usize> {
    let mut chapters = pending_nodes
        .iter()
        .enumerate()
        .filter(|(_, pn)| pn.kind == NodeKind::Chapter)
        .map(|(idx, _)| idx);
    let first = chapters.next()?;
    chapters.next().is_none().then_some(first)
}

/// What splitting the lone chapter at its headings ran.
struct HeadingSplit {
    decision: StructureDecision,
    /// The lone chapter had no title, and was counted as an untitled chapter before the split.
    lone_chapter_untitled: usize,
}

/// Splits the lone chapter `work.tree[idx]` at its own headings through the shared Outline IR
/// (`DA-12`). Each heading becomes its chapter's or part's title with its notes kept as text, and
/// nothing before, between, or after the splits is dropped. A leading heading that repeats the
/// book's title is the book's title, not text.
///
/// The flat level is 2 when the chapter has two `<h2>` headings with a title, else 1 when it has
/// two such `<h1>`. `StructurePolicy::Auto` runs first, as HTML and Markdown imports run it, and
/// its split stands when every heading of the flat level starts a node in it (so it may add Parts
/// above them, never fold them into one node). Otherwise the flat level's own policy runs
/// (`H2Chapters` or `H1Chapters`). Either split applies only when at least two nodes the headings
/// start hold text, so a list of bare headings (an in-text contents page) never splits the book.
/// When neither applies the chapter stays as imported, with a leading heading that repeats its
/// title stripped as every other chapter's is.
///
/// The attempts run on a spare budget; only the split that applies is charged, once.
fn split_lone_chapter_at_headings(
    work: &mut Work,
    idx: usize,
    lead_images: &[usize],
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<Option<HeadingSplit>, ImportError> {
    let book_title = work.metadata.title.as_str();
    let node = &mut work.tree[idx];
    let titled = |level: u8| {
        node.blocks
            .iter()
            .filter(|b| match b {
                Block::Heading {
                    level: l, content, ..
                } => *l == level && !split_heading_title_and_footnotes(content).0.is_empty(),
                _ => false,
            })
            .count()
    };
    let flat_level = [2u8, 1].into_iter().find(|&level| titled(level) >= 2);
    let attempt = |policy: StructurePolicy| {
        let mut items = Vec::new();
        push_outline_items(node.blocks.clone(), lead_images, &mut items);
        let built = build_outline_tree(
            items,
            OutlineMeta {
                // The split rule reports "HTML headings": the headings of the book's XHTML.
                source_format: SourceFormat::Html,
                explicit_title: Some(book_title),
                fallback_title: &node.title,
                format_policy_hint: None,
            },
            policy,
            &mut ImportContentBudget::new(),
        )?;
        let headed_with_text = built
            .tree
            .iter()
            .filter(|n| !n.blocks.is_empty() || !n.children.is_empty())
            .count()
            - usize::from(built.decision.preamble != PreambleDecision::None);
        Ok::<_, ImportError>((headed_with_text >= 2).then_some(built))
    };
    let mut chosen = None;
    if may_split_at_headings(&node.blocks) {
        chosen = attempt(StructurePolicy::Auto)?
            .filter(|built| flat_level.is_none_or(|level| splits_at_level(&built.decision, level)));
        if chosen.is_none()
            && let Some(level) = flat_level
        {
            let policy = if level == 2 {
                StructurePolicy::H2Chapters
            } else {
                StructurePolicy::H1Chapters
            };
            chosen = attempt(policy)?;
        }
    }
    let Some(built) = chosen else {
        strip_title_repeats(std::slice::from_mut(node), 0, warnings);
        return Ok(None);
    };
    fn count(nodes: &[LiteraryNode]) -> usize {
        nodes.iter().map(|n| 1 + count(&n.children)).sum()
    }
    content_budget.add_nodes(count(&built.tree))?;
    let lone_chapter_untitled = usize::from(node.title.is_empty());
    let mut split = built.tree;
    strip_title_repeats(&mut split, usize::MAX, warnings);
    work.tree.splice(idx..=idx, split);
    let mut next_id = 1u32;
    assign_preorder_ids(&mut work.tree, &mut next_id);
    Ok(Some(HeadingSplit {
        decision: built.decision,
        lone_chapter_untitled,
    }))
}

/// Whether every heading of `level` starts a node in the split `decision` records: it splits
/// at that level as chapters or as parts, or it mixes both tiers (no levels recorded).
fn splits_at_level(decision: &StructureDecision, level: u8) -> bool {
    decision.split_rule != ImportSplitRule::SingleChapter
        && (decision.chapter_level.is_none_or(|c| c == level) || decision.part_level == Some(level))
}

/// Strips the block that repeats a node's title right after its heading (`<h2>Chapter One</h2>
/// <p>Chapter One</p>`), as every other EPUB chapter strips it, past up to `max_lead_images`
/// images that opened the heading. A removed paragraph is reported in `warnings`.
fn strip_title_repeats(
    nodes: &mut [LiteraryNode],
    max_lead_images: usize,
    warnings: &mut ImportWarningLog,
) {
    for node in nodes {
        let lead = node
            .blocks
            .iter()
            .take(max_lead_images)
            .take_while(|b| matches!(b, Block::Image { .. }))
            .count();
        if let Some(range) = duplicate_leading_heading_range(&node.blocks[lead..], &node.title) {
            let range = range.start + lead..range.end + lead;
            if title_repeat_has_paragraph(&node.blocks, &range) {
                warnings.push_structured_with(|| {
                    StructuredWarning::from(WarningDetail::ImportTitleParagraphRemoved {
                        title: node.title.clone(),
                    })
                });
            }
            remove_title_repeat(&mut node.blocks, range);
        }
        strip_title_repeats(&mut node.children, max_lead_images, warnings);
    }
}

/// Whether the shared Outline IR could start two nodes in `blocks`: it splits only at level 1
/// and 2 headings, so it needs two of them.
fn may_split_at_headings(blocks: &[Block]) -> bool {
    blocks
        .iter()
        .filter(|b| matches!(b, Block::Heading { level: 1 | 2, .. }))
        .nth(1)
        .is_some()
}

/// Nests the flat nodes in the containers the TOC opened: each node names its enclosing
/// container, and a node that is a container's own content (`self_container_id`) becomes that
/// container. Bills container nodes against `content_budget` and reassigns
/// sequential pre-order `NodeId`s.
fn reconstruct_container_tree(
    flat_nodes: Vec<LiteraryNode>,
    node_containers: Vec<(Option<usize>, Option<usize>)>,
    toc_containers: &[ContainerNode],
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

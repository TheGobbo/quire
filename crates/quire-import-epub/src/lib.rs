mod budget;
mod opf;
mod xhtml;
mod zip_io;

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use zip::ZipArchive;

use quire_core::importer::postprocess::{
    classify_node, is_toc_title, split_single_file_heading_chapters,
    strip_duplicate_leading_heading,
};
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, Block, LiteraryNode, NodeId, NodeKind, PageDirection, SourceWritingMode, TextAlign,
    TextDirection, Work, is_rtl_language, primary_lang_subtag,
};

use budget::ImportContentBudget;
use opf::{
    TocEntry, check_drm_encryption, load_toc, parse_container_opf_path, parse_opf, scan_css_styles,
};
use xhtml::{BlockAlignOrigin, parse_xhtml_sections, upgrade_lightbox_thumbnails};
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
        let mut import_warnings: Vec<String> = Vec::new();
        let zip_index = ZipIndex::build(&archive, &mut import_warnings);
        let mut budget = ZipBudget::new();
        let mut content_budget = ImportContentBudget::new();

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

        let css_styles = scan_css_styles(
            &mut archive,
            &zip_index,
            &opf.manifest,
            &mut budget,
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
                && pending_nodes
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
                &css_styles.align_rules,
                opf_is_rtl,
                &mut archive,
                &zip_index,
                &mut budget,
                &mut content_budget,
                &opf.manifest_by_path,
                &mut work.assets,
                &mut seen_assets,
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
                    lightbox_full_images.insert(item.path.clone(), asset_id.clone());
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
                    file_stem(&item.path)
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
                import_warnings.push(format!(
                    "OPF metadata declares language '{}', but chapter XHTML declares '{top_raw}'{rtl_note}; using '{top_raw}' for typesetting",
                    work.metadata.language.as_deref().unwrap_or("")
                ));
            }
        }

        // Strip duplicate leading title blocks before counting surviving body paragraphs so
        // stripped title paragraphs never inflate dominant-class suppression thresholds.
        for pn in &mut pending_nodes {
            let before_len = pn.blocks.len();
            let blocks = strip_duplicate_leading_heading(std::mem::take(&mut pn.blocks), &pn.title);
            let removed = before_len.saturating_sub(blocks.len());
            if removed > 0 {
                let drain_n = removed.min(pn.align_origins.len());
                pn.align_origins.drain(..drain_n);
            }
            pn.blocks = blocks;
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
        let mut start_edge_class_counts: HashMap<String, usize> = HashMap::new();
        for pn in &pending_nodes {
            for (blk, origin) in pn.blocks.iter().zip(pn.align_origins.iter()) {
                match (blk, origin) {
                    (Block::Paragraph { align, .. }, BlockAlignOrigin::CssClass(cls)) => {
                        total_paragraphs += 1;
                        if *align == Some(start_edge) {
                            *start_edge_class_counts.entry(cls.clone()).or_insert(0) += 1;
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
                                    && let Some(cls) = co
                                {
                                    *start_edge_class_counts.entry(cls.clone()).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let suppressed_classes: HashSet<String> = if total_paragraphs >= 4 {
            start_edge_class_counts
                .into_iter()
                .filter(|(_, count)| count * 2 > total_paragraphs)
                .map(|(cls, _)| cls)
                .collect()
        } else {
            HashSet::new()
        };

        for mut pn in pending_nodes {
            if !suppressed_classes.is_empty() {
                for (blk, origin) in pn.blocks.iter_mut().zip(pn.align_origins.iter()) {
                    match (blk, origin) {
                        (
                            Block::Paragraph { align, .. } | Block::Heading { align, .. },
                            BlockAlignOrigin::CssClass(cls),
                        ) if *align == Some(start_edge) && suppressed_classes.contains(cls) => {
                            *align = None;
                        }
                        (Block::BlockQuote(children), BlockAlignOrigin::Quote(child_origins)) => {
                            for (cb, co) in children.iter_mut().zip(child_origins.iter()) {
                                if let (
                                    Block::Paragraph { align, .. } | Block::Heading { align, .. },
                                    Some(cls),
                                ) = (cb, co)
                                    && *align == Some(start_edge)
                                    && suppressed_classes.contains(cls)
                                {
                                    *align = None;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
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
        split_single_file_heading_chapters(&mut work);
        ImportContentBudget::check_node_total(work.tree.len())?;

        // Upgrade inline thumbnails wrapped in `<a href="wrapper.xhtml"><img src="thumb"/></a>`
        // to their higher-resolution counterpart inside the lightbox wrapper page.
        upgrade_lightbox_thumbnails(&mut work, &linked_image_targets, &lightbox_full_images);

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
        } else if rtl_majority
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opf::parse_ncx;
    use crate::zip_io::resolve_path;
    use base64::Engine as _;
    use quire_core::importer::postprocess::is_text_scene_break;
    use quire_core::model::Inline;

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
            Block::paragraph(vec![Inline::Text("Chapter 224: Title".into())]),
            Block::paragraph(vec![Inline::Text("Story begins.".into())]),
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
            Block::Paragraph {
                content: inlines, ..
            } => inlines,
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

        let Block::Paragraph {
            content: ref inlines,
            ..
        } = ja_work.tree[0].blocks[0]
        else {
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
            Block::heading(1, vec![Inline::Text("CHAPTER 1. THE BEGINNING".into())]),
            Block::heading(2, vec![Inline::Text("Chapter 1 — The Beginning".into())]),
            Block::paragraph(vec![Inline::Text("Actual opening paragraph.".into())]),
        ];
        let deduped_punct =
            strip_duplicate_leading_heading(blocks_punct, "Chapter 1: The Beginning");
        assert_eq!(deduped_punct.len(), 1);
        assert_eq!(deduped_punct[0].plain_text(), "Actual opening paragraph.");

        let blocks_two_part = vec![
            Block::heading(1, vec![Inline::Text("Chapter I.".into())]),
            Block::heading(2, vec![Inline::Text("Down the Rabbit-Hole".into())]),
            Block::paragraph(vec![Inline::Text(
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

    fn build_single_chapter_epub(body_html: &str, with_drm_xml: bool) -> Vec<u8> {
        use std::io::Write;
        use zip::CompressionMethod;
        use zip::write::SimpleFileOptions;

        let mut buf = Cursor::new(Vec::new());
        let mut zw = zip::ZipWriter::new(&mut buf);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zw.start_file("META-INF/container.xml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
        )
        .unwrap();

        if with_drm_xml {
            zw.start_file("META-INF/encryption.xml", opts).unwrap();
            zw.write_all(
                br#"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><EncryptedData xmlns="http://www.w3.org/2001/04/xmlenc#"><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/></EncryptedData></encryption>"#,
            )
            .unwrap();
        }

        zw.start_file("OEBPS/content.opf", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Budget Test</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();

        zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>Ch 1</title></head><body>"#,
        )
        .unwrap();
        zw.write_all(body_html.as_bytes()).unwrap();
        zw.write_all(b"</body></html>").unwrap();
        zw.finish().unwrap();
        buf.into_inner()
    }

    #[test]
    fn epub_importer_rejects_excessive_blocks_immediately() {
        let body = "<p>a</p>".repeat(550_000);
        let epub = build_single_chapter_epub(&body, true);
        let err = EpubImporter
            .import(&epub)
            .expect_err("550,000 paragraphs must exceed block budget");
        assert!(
            matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("500000")),
            "expected InvalidStructure block limit error (never masked as DRM), got: {err}"
        );
    }

    #[test]
    fn epub_importer_rejects_excessive_words_immediately() {
        let para = format!("<p>{}</p>", "w ".repeat(5_500));
        let body = para.repeat(1_000);
        let epub = build_single_chapter_epub(&body, false);
        let err = EpubImporter
            .import(&epub)
            .expect_err("5.5M words must exceed word budget");
        assert!(
            matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
            "expected InvalidStructure word limit error, got: {err}"
        );
    }

    #[test]
    fn epub_importer_rejects_excessive_inlines_in_body_and_footnotes() {
        let body = format!("<p>{}</p>", "<em>a</em>".repeat(1_050_000));
        let epub = build_single_chapter_epub(&body, false);
        let err = EpubImporter
            .import(&epub)
            .expect_err("2.1M inline elements in body must exceed inline budget");
        assert!(
            matches!(err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
            "expected InvalidStructure inline limit error, got: {err}"
        );

        let fn_body = format!(
            r##"<p>Ref<a epub:type="noteref" href="#fn1">1</a></p><aside id="fn1" epub:type="footnote"><p>{}</p></aside>"##,
            "<em>a</em>".repeat(1_050_000)
        );
        let fn_epub = build_single_chapter_epub(&fn_body, false);
        let fn_err = EpubImporter
            .import(&fn_epub)
            .expect_err("2.1M inline elements in footnote def must exceed inline budget");
        assert!(
            matches!(fn_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("2000000")),
            "expected InvalidStructure inline limit error from footnote pre-scan, got: {fn_err}"
        );

        // Footnote amplification: a single 600-word footnote referenced 10,000 times (~6M words)
        // must be rejected incrementally rather than bypassing the word budget via cloning.
        let amp_body = format!(
            r##"<p>{}</p><aside id="fn1" epub:type="footnote"><p>{}</p></aside>"##,
            r##"<a epub:type="noteref" href="#fn1">1</a>"##.repeat(10_000),
            "w ".repeat(600)
        );
        let amp_epub = build_single_chapter_epub(&amp_body, false);
        let amp_err = EpubImporter
            .import(&amp_epub)
            .expect_err("repeated footnote references exceeding word budget must be rejected");
        assert!(
            matches!(amp_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("5000000")),
            "expected InvalidStructure word limit error for footnote amplification, got: {amp_err}"
        );
    }

    #[test]
    fn epub_importer_rejects_excessive_nodes_from_spine_or_heading_splits() {
        use std::io::Write;
        use zip::CompressionMethod;
        use zip::write::SimpleFileOptions;

        // 1. Spine-driven node explosion (> 20,000 spine entries).
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zw.start_file("META-INF/container.xml", opts).unwrap();
            zw.write_all(
                br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
            )
            .unwrap();
            let spine_refs = r#"<itemref idref="c1"/>"#.repeat(20_005);
            let opf = format!(
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Many Spine Nodes</dc:title></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{spine_refs}</spine></package>"#
            );
            zw.start_file("OEBPS/content.opf", opts).unwrap();
            zw.write_all(opf.as_bytes()).unwrap();
            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch</title></head><body><p>Hi.</p></body></html>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let spine_err = EpubImporter
            .import(&buf.into_inner())
            .expect_err("20,005 spine nodes must exceed node budget");
        assert!(
            matches!(spine_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
            "expected InvalidStructure node limit error for spine, got: {spine_err}"
        );

        // 2. Single-file heading-split node explosion (> 20,000 h2 chapters in one XHTML file).
        let split_body = "<h2>Ch</h2><p>Body.</p>".repeat(20_005);
        let split_epub = build_single_chapter_epub(&split_body, false);
        let split_err = EpubImporter
            .import(&split_epub)
            .expect_err("20,005 h2 heading splits must exceed node budget");
        assert!(
            matches!(split_err, ImportError::InvalidStructure(ref msg) if msg.contains("exceeds import content limit") && msg.contains("20000")),
            "expected InvalidStructure node limit error for heading split, got: {split_err}"
        );
    }

    #[test]
    fn epub_importer_preserves_semantic_alignment_and_suppresses_dominant_body_boilerplate() {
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Aligned Book</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="styles.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/styles.css", opts).unwrap();
            zw.write_all(
                br#"
                body { text-align: left; }
                p { text-align: left; }
                .calibre1 { text-align: left; }
                .centered { text-align: center; }
                p.attr { text-align: right; }
                .just { text-align: justify; }
                .verse { text-align: left; }
                @media print { .centered { text-align: right; } }
                "#,
            )
            .unwrap();

            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Chapter One</title><style>.head-end { text-align: end; }</style></head><body>
                <h2 class="centered">Part One</h2>
                <center>To my dear reader</center>
                <blockquote>
                  <p><i>All happy families are alike.</i></p>
                  <p class="attr">-- Tolstoy</p>
                </blockquote>
                <p class="calibre1">Body paragraph one.</p>
                <p class="calibre1">Body paragraph two.</p>
                <p class="calibre1">Body paragraph three.</p>
                <p class="calibre1">Body paragraph four.</p>
                <p class="calibre1">Body paragraph five.</p>
                <p class="calibre1">Body paragraph six.</p>
                <p class="calibre1">Body paragraph seven.</p>
                <p class="calibre1">Body paragraph eight.</p>
                <p class="calibre1">Body paragraph nine.</p>
                <p class="calibre1">Body paragraph ten.</p>
                <p class="verse">Flush left verse line.</p>
                <p style="text-align: left">Explicit flush left.</p>
                <p class="just">Justified maps to inherit.</p>
                <p class="head-end">Dateline at end edge.</p>
                </body></html>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }

        let work = EpubImporter.import(&buf.into_inner()).expect("import ok");
        let ch = &work.tree[0];
        let by_text = |needle: &str| {
            ch.blocks
                .iter()
                .find(|b| b.plain_text().contains(needle))
                .unwrap_or_else(|| panic!("missing block containing {needle:?}"))
        };

        assert_eq!(by_text("Part One").align(), Some(TextAlign::Center));
        assert_eq!(
            by_text("To my dear reader").align(),
            Some(TextAlign::Center)
        );

        // Blockquote preserves nested right-aligned attribution while leaving epigraph inherit.
        let Block::BlockQuote(qblocks) = by_text("All happy families") else {
            panic!("expected blockquote");
        };
        assert_eq!(qblocks.len(), 2);
        assert_eq!(qblocks[0].align(), None);
        assert_eq!(qblocks[1].align(), Some(TextAlign::Right));

        // Dominant .calibre1 (>50% of paragraphs, start-edge Left) is suppressed to None.
        assert_eq!(by_text("Body paragraph one.").align(), None);
        assert_eq!(by_text("Body paragraph ten.").align(), None);

        // Minority .verse class, explicit inline style, and CSS end/justify behave accurately.
        assert_eq!(
            by_text("Flush left verse line.").align(),
            Some(TextAlign::Left)
        );
        assert_eq!(
            by_text("Explicit flush left.").align(),
            Some(TextAlign::Left)
        );
        assert_eq!(by_text("Justified maps to inherit.").align(), None);
        assert_eq!(
            by_text("Dateline at end edge.").align(),
            Some(TextAlign::Right)
        );
    }

    #[test]
    fn epub_importer_resolves_rtl_end_alignment_and_suppresses_rtl_body_boilerplate() {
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
                br#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>RTL Aligned</dc:title><dc:language>ar</dc:language></metadata><manifest><item id="css" href="styles.css" media-type="text/css"/><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="rtl"><itemref idref="c1"/></spine></package>"#,
            )
            .unwrap();

            zw.start_file("OEBPS/styles.css", opts).unwrap();
            zw.write_all(
                br#"
                .rtlbody { text-align: right; }
                .sig { text-align: end; }
                "#,
            )
            .unwrap();

            zw.start_file("OEBPS/ch1.xhtml", opts).unwrap();
            zw.write_all(
                r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" xml:lang="ar"><head><title>الفصل</title></head><body>
                <p class="rtlbody">فقرة أولى.</p>
                <p class="rtlbody">فقرة ثانية.</p>
                <p class="rtlbody">فقرة ثالثة.</p>
                <p class="rtlbody">فقرة رابعة.</p>
                <p class="sig">التوقيع</p>
                </body></html>"#
                    .as_bytes(),
            )
            .unwrap();
            zw.finish().unwrap();
        }

        let work = EpubImporter.import(&buf.into_inner()).expect("import ok");
        let ch = &work.tree[0];
        assert_eq!(ch.blocks[0].align(), None);
        assert_eq!(ch.blocks[3].align(), None);
        // In RTL, text-align: end resolves to Left (opposite edge).
        assert_eq!(ch.blocks[4].align(), Some(TextAlign::Left));
    }

    #[test]
    fn epub_importer_handles_css_quoted_braces_inherit_important_unclosed_p_entities_and_rtl_edges()
    {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let build_zip = |files: &[(&str, &str)]| -> Vec<u8> {
            let mut buf = Cursor::new(Vec::new());
            {
                let mut zw = zip::ZipWriter::new(&mut buf);
                let opts = SimpleFileOptions::default();
                zw.start_file("META-INF/container.xml", opts).unwrap();
                zw.write_all(
                    br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
                )
                .unwrap();
                for &(name, content) in files {
                    zw.start_file(name, opts).unwrap();
                    zw.write_all(content.as_bytes()).unwrap();
                }
                zw.finish().unwrap();
            }
            buf.into_inner()
        };

        // Case 1: CSS quoted "{", uppercase !IMPORTANT, text-align: inherit, unclosed <p>, bare <center>&ldquo;...
        let bytes1 = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>CSS Edge</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/s.css",
                r#".q::before { content: "{"; }
.after-brace { text-align: center; }
.imp { text-align: right!IMPORTANT; }"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p class="after-brace">After brace</p>
                <p class="imp">Important right</p>
                <div style="text-align: center"><p style="text-align: inherit">Inherited center</p></div>
                <p style="text-align: right">Unclosed aligned
                <p>Next closed para</p>
                <h2>Next heading</h2>
                <center>&ldquo;Quoted center&rdquo;</center>
                </body></html>"#,
            ),
        ]);
        let w1 = EpubImporter.import(&bytes1).expect("import 1 ok");
        let b1 = &w1.tree[0].blocks;
        assert_eq!(b1[0].align(), Some(TextAlign::Center));
        assert_eq!(b1[1].align(), Some(TextAlign::Right));
        assert_eq!(b1[2].align(), Some(TextAlign::Center));
        assert_eq!(b1[3].align(), Some(TextAlign::Right));
        assert_eq!(b1[4].align(), None, "unclosed <p> must not leak alignment");
        assert_eq!(
            b1[5].align(),
            None,
            "unclosed <p> must not leak into heading"
        );
        assert_eq!(b1[6].align(), Some(TextAlign::Center));
        assert_eq!(b1[6].plain_text(), "“Quoted center”");

        // Case 2: Minority dir="rtl" appendix inside a 4-chapter English EPUB keeps book LTR.
        let bytes2 = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Mixed</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/><item id="c3" href="c3.xhtml" media-type="application/xhtml+xml"/><item id="c4" href="c4.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/><itemref idref="c3"/><itemref idref="c4"/></spine></package>"#,
            ),
            ("OEBPS/s.css", ".body { text-align: left; }"),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p class="body">One.</p><p class="body">Two.</p></body></html>"#,
            ),
            (
                "OEBPS/c2.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 2</title></head><body><p class="body">Three.</p><p class="body">Four.</p></body></html>"#,
            ),
            (
                "OEBPS/c3.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 3</title></head><body><p class="body">Five.</p></body></html>"#,
            ),
            (
                "OEBPS/c4.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="ar"><head><title>Appendix</title></head><body><p>ملحق.</p></body></html>"#,
            ),
        ]);
        let w2 = EpubImporter.import(&bytes2).expect("import 2 ok");
        assert_ne!(
            w2.source_writing_mode,
            Some(SourceWritingMode::HorizontalRtl)
        );
        assert_eq!(
            w2.tree[0].blocks[0].align(),
            None,
            "dominant left class suppressed in LTR book"
        );

        // Case 3: RTL declared ONLY via <html lang="ar"> (no OPF language, no dir="rtl").
        let bytes3 = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Arabic HTML Lang Only</dc:title></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/s.css",
                ".rtlbody { text-align: right; } .rtlend { text-align: end; }",
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" lang="ar"><head><title>الفصل</title></head><body>
                <p class="rtlbody">أولى.</p>
                <p class="rtlbody">ثانية.</p>
                <p class="rtlbody">ثالثة.</p>
                <p class="rtlbody">رابعة.</p>
                <p class="rtlend">النهاية.</p>
                </body></html>"#,
            ),
        ]);
        let w3 = EpubImporter.import(&bytes3).expect("import 3 ok");
        assert_eq!(
            w3.source_writing_mode,
            Some(SourceWritingMode::HorizontalRtl)
        );
        assert_eq!(
            w3.tree[0].blocks[0].align(),
            None,
            "dominant right class suppressed in lang=ar book"
        );
        assert_eq!(
            w3.tree[0].blocks[4].align(),
            Some(TextAlign::Left),
            "end resolves to Left in lang=ar book"
        );
    }

    #[test]
    fn epub_importer_suppresses_inline_and_html_align_boilerplate_and_honors_tiebreak_dir_important_case()
     {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let build_zip = |files: &[(&str, &str)]| -> Vec<u8> {
            let mut buf = Cursor::new(Vec::new());
            {
                let mut zw = zip::ZipWriter::new(&mut buf);
                let opts = SimpleFileOptions::default();
                zw.start_file("META-INF/container.xml", opts).unwrap();
                zw.write_all(
                    br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#,
                )
                .unwrap();
                for &(name, content) in files {
                    zw.start_file(name, opts).unwrap();
                    zw.write_all(content.as_bytes()).unwrap();
                }
                zw.finish().unwrap();
            }
            buf.into_inner()
        };

        // Case 1: Dominant inline `style="text-align:left"` and HTML `align="left"` boilerplate are
        // suppressed (>50%, >=4 paragraphs), while minority overrides, `!important`, and case-sensitive classes hold.
        let bytes_inline = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Inline Boilerplate</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/s.css",
                r#".imp { text-align: center !important; }
.imp { text-align: right; }
.Upper { text-align: center; }"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p style="text-align:left">Boilerplate 1</p>
                <p style="text-align:left">Boilerplate 2</p>
                <p style="text-align:left">Boilerplate 3</p>
                <p style="text-align:left">Boilerplate 4</p>
                <p style="text-align:left">Boilerplate 5</p>
                <p style="text-align:left">Boilerplate 6</p>
                <p style="text-align:right">Explicit right</p>
                <p class="imp">Important wins</p>
                <p style="text-align: center !important; text-align: right">Inline important wins</p>
                <p class="Upper">Matches Upper</p>
                <p class="upper">Does not match Upper</p>
                </body></html>"#,
            ),
        ]);
        let w_inline = EpubImporter
            .import(&bytes_inline)
            .expect("import inline ok");
        let b_in = &w_inline.tree[0].blocks;
        assert_eq!(b_in[0].align(), None, "dominant inline left suppressed");
        assert_eq!(b_in[5].align(), None, "dominant inline left suppressed");
        assert_eq!(b_in[6].align(), Some(TextAlign::Right));
        assert_eq!(b_in[7].align(), Some(TextAlign::Center));
        assert_eq!(b_in[8].align(), Some(TextAlign::Center));
        assert_eq!(b_in[9].align(), Some(TextAlign::Center));
        assert_eq!(
            b_in[10].align(),
            None,
            "CSS class selectors must stay case-sensitive"
        );

        let bytes_attr = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Attr Boilerplate</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p align="left">Attr 1</p>
                <p align="left">Attr 2</p>
                <p align="left">Attr 3</p>
                <p align="left">Attr 4</p>
                <p align="center">Attr center</p>
                </body></html>"#,
            ),
        ]);
        let w_attr = EpubImporter.import(&bytes_attr).expect("import attr ok");
        assert_eq!(w_attr.tree[0].blocks[0].align(), None);
        assert_eq!(w_attr.tree[0].blocks[3].align(), None);
        assert_eq!(w_attr.tree[0].blocks[4].align(), Some(TextAlign::Center));

        // Case 2: 50/50 bilingual tie (1 EN + 1 HE) stays LTR and keeps OPF `en`.
        let bytes_tie = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Bilingual Tie</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/><item id="c2" href="c2.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" lang="en"><head><title>English</title></head><body><p>Hello world.</p></body></html>"#,
            ),
            (
                "OEBPS/c2.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="he"><head><title>Hebrew</title></head><body><p>שלום עולם.</p></body></html>"#,
            ),
        ]);
        let w_tie = EpubImporter.import(&bytes_tie).expect("import tie ok");
        assert_ne!(
            w_tie.source_writing_mode,
            Some(SourceWritingMode::HorizontalRtl),
            "50/50 EN/HE tie must stay LTR"
        );
        assert_eq!(w_tie.effective_language(), Some("en"));

        // Case 3: Element-level `dir="ltr"` inside an RTL book resolves `text-align: end` to Right.
        let bytes_dir = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Element Dir</dc:title><dc:language>he</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine page-progression-direction="rtl"><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml" dir="rtl" lang="he"><head><title>פרק</title></head><body>
                <p style="text-align:end">סוף עברי</p>
                <p dir="ltr" style="text-align:end">LTR end</p>
                </body></html>"#,
            ),
        ]);
        let w_dir = EpubImporter.import(&bytes_dir).expect("import dir ok");
        assert_eq!(w_dir.tree[0].blocks[0].align(), Some(TextAlign::Left));
        assert_eq!(w_dir.tree[0].blocks[1].align(), Some(TextAlign::Right));

        // Case 4: CSS cascade edges: sheet `!important` beats normal inline style, class beats HTML
        // `align` attribute, `! important` with whitespace is recognized, and unclosed `<p dir="rtl">`
        // does not corrupt `text-align: end` on the following paragraph.
        let bytes_cascade = build_zip(&[
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package version="3.0" xmlns="http://www.idpf.org/opf" xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Cascade Edges</dc:title><dc:language>en</dc:language></metadata><manifest><item id="css" href="s.css" media-type="text/css"/><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
            ),
            (
                "OEBPS/s.css",
                r#".imp { text-align: center ! important; }
.cls { text-align: center; }"#,
            ),
            (
                "OEBPS/c1.xhtml",
                r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body>
                <p class="imp" style="text-align: right">Sheet important beats inline</p>
                <p class="imp" style="text-align: right ! important">Inline important beats sheet</p>
                <p class="cls" align="right">Class beats align attr</p>
                <p dir="rtl">Unclosed RTL paragraph
                <p style="text-align: end">Following LTR end paragraph</p>
                </body></html>"#,
            ),
        ]);
        let w_cas = EpubImporter
            .import(&bytes_cascade)
            .expect("import cascade ok");
        let b_cas = &w_cas.tree[0].blocks;
        assert_eq!(b_cas[0].align(), Some(TextAlign::Center));
        assert_eq!(b_cas[1].align(), Some(TextAlign::Right));
        assert_eq!(b_cas[2].align(), Some(TextAlign::Center));
        assert_eq!(b_cas[4].align(), Some(TextAlign::Right));
    }
}

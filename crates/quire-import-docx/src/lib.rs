mod notes;
mod numbering;
mod opc;
mod parser;
mod styles;
mod tree;

use std::io::{Cursor, Read, Seek, SeekFrom};

use zip::ZipArchive;

use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::importer::outline::emit_structure_decision_warnings;
use quire_core::importer::zip_io::{
    ZipIndex, has_zip_magic, read_zip_string, sanitized_filename_stem,
};
use quire_core::importer::{
    ImportContext, ImportError, ImportStructureReason, Importer, ReadSeek, report_binding_conflict,
};
use quire_core::model::{
    AssetStore, PageDirection, SourceFormat, SourceWritingMode, Work, WorkMetadata, is_rtl_language,
};
use quire_core::policy::{MAX_TITLE_CHARS, truncate_title};

use notes::load_notes_part;
use numbering::{NumberingTable, parse_numbering_xml};
use opc::{
    CoreProperties, RelRole, archive_has_vba_macros, count_comments_xml, header_footer_has_content,
    load_optional_rels, parse_content_types_xml, parse_core_properties_xml, parse_rels_xml,
};
use parser::{DocxParseContext, DocxStats, parse_document_body};
use styles::{StyleSheet, parse_styles_xml};
use tree::build_tree_from_items;

/// Book-subset `.docx` importer supporting Transitional and Strict OOXML produced by Microsoft
/// Word, Google Docs, LibreOffice Writer, Apple Pages, Scrivener, and Pandoc.
pub struct DocxImporter;

impl Importer for DocxImporter {
    fn format_id(&self) -> &'static str {
        "docx"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["docx"]
    }

    fn can_import(&self, filename: &str, head: &[u8]) -> bool {
        has_zip_magic(head) && filename.to_ascii_lowercase().ends_with(".docx")
    }

    fn import_with_context(
        &self,
        bytes: &[u8],
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        ctx.zip_budget.check_container_bytes(bytes.len() as u64)?;
        let archive = quire_core::importer::zip_io::open_zip_archive(Cursor::new(bytes))
            .map_err(|e| ImportError::InvalidArchive(format!("invalid .docx archive: {e}")))?;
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
            .map_err(|e| ImportError::InvalidArchive(format!("invalid .docx archive: {e}")))?;
        let archive = quire_core::importer::zip_io::open_zip_archive(reader)
            .map_err(|e| ImportError::InvalidArchive(format!("invalid .docx archive: {e}")))?;
        self.import_zip_archive(archive, ctx)
    }
}

impl DocxImporter {
    fn import_zip_archive<R: Read + Seek>(
        &self,
        mut archive: ZipArchive<R>,
        ctx: &mut ImportContext<'_>,
    ) -> Result<Work, ImportError> {
        let zip_index = ZipIndex::build(&archive, ctx.warnings)?;

        // 1. Validate `[Content_Types].xml`.
        if zip_index.resolve("[Content_Types].xml").is_none() {
            return Err(ImportError::invalid_structure(
                ImportStructureReason::DocxStructure,
                "missing required [Content_Types].xml in .docx package",
            ));
        }
        let ct_xml = read_zip_string(
            &mut archive,
            &zip_index,
            "[Content_Types].xml",
            ctx.zip_budget,
            ctx.warnings,
        )?;
        let content_types = parse_content_types_xml(&ct_xml, ctx.content_budget)?;

        // 2. Parse root `_rels/.rels` to resolve `officeDocument` and optional `core-properties`.
        if zip_index.resolve("_rels/.rels").is_none() {
            return Err(ImportError::invalid_structure(
                ImportStructureReason::DocxStructure,
                "missing required _rels/.rels in .docx package",
            ));
        }
        let root_rels_xml = read_zip_string(
            &mut archive,
            &zip_index,
            "_rels/.rels",
            ctx.zip_budget,
            ctx.warnings,
        )?;
        let root_rels = parse_rels_xml(&root_rels_xml, "", "_rels/.rels", ctx.content_budget)?;

        let doc_path = root_rels
            .first_internal_by_role(RelRole::OfficeDocument)?
            .ok_or_else(|| {
                ImportError::invalid_structure(
                    ImportStructureReason::DocxStructure,
                    "missing officeDocument relationship in _rels/.rels",
                )
            })?;
        if zip_index.resolve(&doc_path).is_none() {
            return Err(ImportError::invalid_structure(
                ImportStructureReason::DocxStructure,
                format!("missing document part '{doc_path}' referenced by _rels/.rels"),
            ));
        }

        // 3. Warn and ignore embedded macros (`word/vbaProject.bin`) if present in a renamed `.docx`.
        let has_vba = archive_has_vba_macros(&archive);

        // 4. Parse `docProps/core.xml` metadata (if present).
        let core_path = root_rels
            .first_internal_by_role(RelRole::CoreProperties)?
            .or_else(|| {
                zip_index
                    .resolve("docProps/core.xml")
                    .map(|_| "docProps/core.xml".to_string())
            });
        let core_props = if let Some(ref cp) = core_path
            && zip_index.resolve(cp).is_some()
        {
            let xml = read_zip_string(&mut archive, &zip_index, cp, ctx.zip_budget, ctx.warnings)?;
            parse_core_properties_xml(&xml, cp, ctx.content_budget)?
        } else {
            CoreProperties::default()
        };

        // 5. Parse document relationships (`word/_rels/<doc>.rels`).
        let doc_rels = load_optional_rels(
            &mut archive,
            &zip_index,
            &doc_path,
            ctx.zip_budget,
            ctx.content_budget,
            ctx.warnings,
        )?;

        // 6. Parse optional `word/styles.xml`.
        let styles = if let Some(styles_path) = doc_rels.first_internal_by_role(RelRole::Styles)? {
            if zip_index.resolve(&styles_path).is_some() {
                let xml = read_zip_string(
                    &mut archive,
                    &zip_index,
                    &styles_path,
                    ctx.zip_budget,
                    ctx.warnings,
                )?;
                parse_styles_xml(&xml, &styles_path, ctx.content_budget)?
            } else {
                StyleSheet::default()
            }
        } else {
            StyleSheet::default()
        };

        // 7. Parse optional `word/numbering.xml`.
        let numbering =
            if let Some(num_path) = doc_rels.first_internal_by_role(RelRole::Numbering)? {
                if zip_index.resolve(&num_path).is_some() {
                    let xml = read_zip_string(
                        &mut archive,
                        &zip_index,
                        &num_path,
                        ctx.zip_budget,
                        ctx.warnings,
                    )?;
                    parse_numbering_xml(&xml, &num_path, &styles, ctx.content_budget)?
                } else {
                    NumberingTable::default()
                }
            } else {
                NumberingTable::default()
            };

        let mut stats = DocxStats::default();
        if let Some(ref lang) = styles.doc_default_r_pr.lang {
            stats.record_lang(lang);
        }

        // 8. Pre-parse optional `word/footnotes.xml` and `word/endnotes.xml`.
        let footnotes =
            if let Some(fn_path) = doc_rels.first_internal_by_role(RelRole::Footnotes)? {
                let fn_rels = load_optional_rels(
                    &mut archive,
                    &zip_index,
                    &fn_path,
                    ctx.zip_budget,
                    ctx.content_budget,
                    ctx.warnings,
                )?;
                load_notes_part(
                    &mut archive,
                    &zip_index,
                    &fn_path,
                    b"footnote",
                    &fn_rels,
                    &styles,
                    ctx.zip_budget,
                    ctx.content_budget,
                    ctx.warnings,
                    &mut stats,
                )?
            } else {
                Default::default()
            };

        let endnotes = if let Some(en_path) = doc_rels.first_internal_by_role(RelRole::Endnotes)? {
            let en_rels = load_optional_rels(
                &mut archive,
                &zip_index,
                &en_path,
                ctx.zip_budget,
                ctx.content_budget,
                ctx.warnings,
            )?;
            load_notes_part(
                &mut archive,
                &zip_index,
                &en_path,
                b"endnote",
                &en_rels,
                &styles,
                ctx.zip_budget,
                ctx.content_budget,
                ctx.warnings,
                &mut stats,
            )?
        } else {
            Default::default()
        };

        // 9. Scan-only parts: comments and headers/footers (never imported as prose).
        let mut comments_count = 0usize;
        for c_path in doc_rels.all_internal_by_role(RelRole::Comments)? {
            if zip_index.resolve(&c_path).is_some() {
                let xml = read_zip_string(
                    &mut archive,
                    &zip_index,
                    &c_path,
                    ctx.zip_budget,
                    ctx.warnings,
                )?;
                comments_count = comments_count.saturating_add(count_comments_xml(
                    &xml,
                    &c_path,
                    ctx.content_budget,
                )?);
            }
        }
        let mut headers_footers_count = 0usize;
        for hf_path in doc_rels
            .all_internal_by_role(RelRole::Header)?
            .into_iter()
            .chain(doc_rels.all_internal_by_role(RelRole::Footer)?)
        {
            if zip_index.resolve(&hf_path).is_some() {
                let xml = read_zip_string(
                    &mut archive,
                    &zip_index,
                    &hf_path,
                    ctx.zip_budget,
                    ctx.warnings,
                )?;
                if header_footer_has_content(&xml, &hf_path, &styles, ctx.content_budget)? {
                    headers_footers_count = headers_footers_count.saturating_add(1);
                }
            }
        }

        // 10. Parse main document body (`word/document.xml`).
        let doc_xml = read_zip_string(
            &mut archive,
            &zip_index,
            &doc_path,
            ctx.zip_budget,
            ctx.warnings,
        )?;
        let mut assets = AssetStore::default();
        let items = {
            let mut parse_ctx = DocxParseContext::new(
                &mut archive,
                &zip_index,
                &content_types,
                &doc_path,
                &doc_rels,
                &styles,
                &numbering,
                &footnotes,
                &endnotes,
                ctx.zip_budget,
                ctx.content_budget,
                ctx.warnings,
                &mut assets,
                &mut stats,
            );
            parse_document_body(&doc_xml, &mut parse_ctx)?
        };

        if items.is_empty() {
            return Err(ImportError::NoContent(
                "Word (.docx) document contains no readable text or images".into(),
            ));
        }

        // 11. Reconcile language, RTL direction, and build canonical `Work.tree`.
        let language = core_props.language.or_else(|| stats.dominant_language());
        let is_rtl = stats.is_rtl_document() || language.as_deref().is_some_and(is_rtl_language);

        let fallback_title = core_props
            .title
            .clone()
            .or_else(|| sanitized_filename_stem(ctx.filename))
            .unwrap_or_else(|| "Untitled".to_string());

        let built = build_tree_from_items(
            items,
            core_props.title.as_deref(),
            &fallback_title,
            is_rtl,
            ctx.structure_policy,
            ctx.content_budget,
        )?;

        let mut work_title = core_props
            .title
            .or(built.inferred_title)
            .unwrap_or(fallback_title);
        if let Some((truncated, orig_len)) = truncate_title(&work_title) {
            work_title = truncated;
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::EpubTitleTruncated {
                        original_len: orig_len,
                        max_len: MAX_TITLE_CHARS,
                    },
                ));
        }

        // 12. Emit explicit deduplicated dropped/flattened diagnostics (zero silent text loss).
        if has_vba {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(WarningDetail::DocxMacrosIgnored));
        }
        if stats.track_insertions > 0 || stats.track_deletions > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxTrackChangesResolved {
                        insertions: stats.track_insertions,
                        deletions: stats.track_deletions,
                    },
                ));
        }
        if comments_count > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxCommentsOmitted {
                        count: comments_count,
                    },
                ));
        }
        if headers_footers_count > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxHeadersFootersOmitted {
                        count: headers_footers_count,
                    },
                ));
        }
        if stats.fields_omitted > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxFieldsOmitted {
                        count: stats.fields_omitted,
                    },
                ));
        }
        if stats.fields_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxFieldsFlattened {
                        count: stats.fields_flattened,
                    },
                ));
        }
        if stats.links_stripped > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxLinksStripped {
                        count: stats.links_stripped,
                    },
                ));
        }
        if stats.hidden_text_omitted > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxHiddenTextOmitted {
                        count: stats.hidden_text_omitted,
                    },
                ));
        }
        if stats.drop_caps_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxDropCapsFlattened {
                        count: stats.drop_caps_flattened,
                    },
                ));
        }
        if stats.bidi_overrides_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxBidiOverridesFlattened {
                        count: stats.bidi_overrides_flattened,
                    },
                ));
        }
        if stats.text_casing_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxTextCasingFlattened {
                        count: stats.text_casing_flattened,
                    },
                ));
        }
        if stats.symbols_omitted > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxSymbolsOmitted {
                        count: stats.symbols_omitted,
                    },
                ));
        }
        if stats.text_boxes_dropped > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxTextBoxesDropped {
                        count: stats.text_boxes_dropped,
                    },
                ));
        }
        if stats.shapes_omitted > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxShapesOmitted {
                        count: stats.shapes_omitted,
                    },
                ));
        }
        if stats.equations_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxEquationsFlattened {
                        count: stats.equations_flattened,
                    },
                ));
        }
        if stats.floating_images_inlined > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxFloatingImagesInlined {
                        count: stats.floating_images_inlined,
                    },
                ));
        }
        if stats.unsupported_media.count > 0 {
            let formats = stats
                .unsupported_media
                .formats
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxUnsupportedMedia {
                        formats,
                        count: stats.unsupported_media.count,
                    },
                ));
        }
        if stats.complex_tables_simplified > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxComplexTablesSimplified {
                        count: stats.complex_tables_simplified,
                    },
                ));
        }
        if stats.nested_lists_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxNestedListsFlattened {
                        count: stats.nested_lists_flattened,
                    },
                ));
        }
        if stats.strikethrough_flattened > 0 {
            ctx.warnings
                .push_structured_summary(StructuredWarning::from(
                    WarningDetail::DocxStrikethroughFlattened {
                        count: stats.strikethrough_flattened,
                    },
                ));
        }
        emit_structure_decision_warnings(
            SourceFormat::Docx,
            &built.decision,
            built.no_headings,
            ctx.warnings,
        );

        let source_writing_mode = if stats.sect_vertical_rl {
            Some(SourceWritingMode::VerticalRl)
        } else if is_rtl {
            Some(SourceWritingMode::HorizontalRtl)
        } else {
            None
        };
        let source_page_direction = match stats.sect_rtl_gutter {
            Some(true) => Some(PageDirection::Rtl),
            Some(false) => Some(PageDirection::Ltr),
            None => (stats.sect_vertical_rl || is_rtl).then_some(PageDirection::Rtl),
        };

        let work = Work {
            metadata: WorkMetadata {
                title: work_title,
                authors: core_props.creators,
                language,
                identifier: None,
            },
            tree: built.tree,
            assets,
            source_format: Some(SourceFormat::Docx),
            source_page_direction,
            source_writing_mode,
            structure_decision: Some(Box::new(built.decision)),
            ..Work::default()
        };
        report_binding_conflict(&work, ctx.warnings);
        Ok(work)
    }
}

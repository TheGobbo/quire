use serde::{Deserialize, Serialize};

use crate::images::ImageRole;
use crate::model::{ImpositionFormat, SourceFormat};

/// Machine-readable warning classification emitted alongside human-readable warning strings
/// so the Studio UI and MCP agents can route fixes and i18n without fragile English regexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    TrimMarksSuppressed,
    PagesScaledDown,
    InnerGutterNarrow,
    OuterMarginsNarrow,
    MissingGlyphs,
    CreepExcessive,
    PageRangeApplied,
    PageRangeInvalid,
    CustomSignaturesMismatch,
    LeadingBlanksVersoStart,
    SheetOrientationMismatch,
    SpineThick,
    CollationMarksDense,
    VerticalWritingFallback,
    StaticIndexPages,
    LineOverflow,
    SourcePdfDamaged,
    MixedPageSizes,
    DroppedContent,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum OverflowSide {
    Left,
    Right,
}

/// Runtime page-range warning causes that can appear after syntax validation succeeds (for example
/// when a saved range outgrows a newly compiled document's page count).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PageRangeErrorKind {
    OutOfBounds,
    TooManyPages,
    Invalid,
}

/// Why a referenced native system font was skipped instead of embedded into a `.quire` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SystemFontSkipReason {
    RestrictedLicense,
    TooLarge,
}

/// Why a referenced font family was skipped instead of bundled into a Typst source `.zip` archive (`OD-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TypstFontSkipReason {
    LicenseNotEditable,
    SystemFontsExcluded,
    TooLarge,
}

/// Structural chapter-splitting rule selected during manuscript import (`Wave 4C` / `Wave 4D`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImportSplitRule {
    SingleChapter,
    MarkdownPartsAndChapters,
    MarkdownH1Chapters,
    MarkdownH2Chapters,
    PlainTextHashHeadings,
    HtmlHeadings,
    DocxQuireStyles,
    DocxPartsAndChapters,
    DocxH1Chapters,
    DocxH2Chapters,
    EpubTocPartsAndChapters,
    EpubTocChapters,
    EpubSpineFiles,
}

/// Structured payload attached to a [`StructuredWarning`] so adapters and the Studio UI can
/// render localized messages with locale-formatted numbers without parsing English prose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WarningDetail {
    TrimMarksSuppressed,
    PagesScaledDown {
        page_w_mm: f64,
        page_h_mm: f64,
        cell_w_mm: f64,
        cell_h_mm: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        format: Option<ImpositionFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        scale_percent: Option<f64>,
    },
    InnerGutterNarrow {
        inner_mm: f64,
        spine_mm: f64,
        recommended_mm: f64,
    },
    OuterMarginsNarrow {
        outer_mm: f64,
        top_mm: f64,
        bottom_mm: f64,
        min_mm: f64,
    },
    MissingGlyphs {
        distinct_count: usize,
        samples: String,
    },
    FontFallback {
        requested_font: String,
        loaded_fonts: String,
    },
    ChapterHeadingFontFallback {
        requested_font: String,
    },
    ChapterHeadingFontMissingGlyphs {
        font_family: String,
        count: usize,
        samples: String,
    },
    DropCapFontFallback {
        requested_font: String,
    },
    DropCapCursiveSkipped,
    FontMissingStyleFace {
        font_family: String,
        italic: bool,
    },
    UnreadableLayoutAsset {
        role: ImageRole,
        asset_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        letter: Option<String>,
    },
    CreepExcessive {
        creep_mm: f64,
        margin_inner_mm: f64,
    },
    PageRangeDuplicates {
        duplicate_count: usize,
        sample_pages: Vec<usize>,
    },
    PageRangeInvalid {
        reason: PageRangeErrorKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        limit: Option<usize>,
    },
    CustomSignaturesShort {
        requested_sheets: usize,
        needed_sheets: usize,
    },
    CustomSignaturesExtra {
        requested_sheets: usize,
        extra_sheets: usize,
        extra_blank_pages: usize,
        needed_sheets: usize,
    },
    LeadingBlanksVersoStart {
        leading_blank_pages: usize,
    },
    SheetOrientationMismatch {
        format: ImpositionFormat,
        sheet_w_mm: f64,
        sheet_h_mm: f64,
        page_w_mm: f64,
        page_h_mm: f64,
    },
    SpineThick {
        spine_mm: f64,
        limit_mm: f64,
        is_pdf: bool,
    },
    CollationMarksDense {
        signatures: usize,
        threshold: usize,
    },
    VerticalWritingFallback {
        right_bound: bool,
    },
    StaticIndexPages {
        node_id: u32,
        title: String,
    },
    LineOverflow {
        page: usize,
        overflow_mm: f64,
        clipped: bool,
        side: OverflowSide,
        snippet: String,
    },
    LineOverflowSummary {
        additional_pages: usize,
    },
    SourcePdfDamaged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        missing_pages: Option<usize>,
    },
    SourcePdfUnflattenedAnnotations {
        page: usize,
        count: usize,
    },
    SourcePdfUndecodableStreams {
        page: usize,
        count: usize,
    },
    MixedPageSizes {
        min_w_mm: f64,
        max_w_mm: f64,
        min_h_mm: f64,
        max_h_mm: f64,
    },
    DroppedContent {
        detail: String,
    },
    EpubDrmDetected,
    #[serde(alias = "epub_duplicate_archive_entry")]
    ArchiveDuplicateEntry {
        entry: String,
    },
    EpubLegacyEncoding {
        path: String,
    },
    EpubDuplicateSpineItem {
        idref: String,
    },
    EpubMissingSpineFile {
        path: String,
    },
    EpubUnknownSpineIdref {
        idref: String,
    },
    EpubLanguageMismatch {
        opf_lang: String,
        xhtml_lang: String,
    },
    EpubRtlDirectionConflict,
    EpubStructurePolicyIgnored,
    EpubStructurePolicyWithoutToc,
    HtmlStructurePolicyIgnored,
    EpubNavigationListsSkipped,
    EpubTitleTruncated {
        original_len: usize,
        max_len: usize,
    },
    EpubUnrecognizedDirection {
        value: String,
    },
    EpubUnrecognizedWritingMode {
        value: String,
    },
    EpubMalformedDataImage {
        path: String,
    },
    #[serde(alias = "epub_remote_image_omitted")]
    ImportRemoteImageOmitted {
        path: String,
        url: String,
    },
    #[serde(alias = "epub_missing_image")]
    ImportMissingImage {
        path: String,
        image_path: String,
    },
    MarkdownLocalImageOmitted {
        path: String,
    },
    MarkdownLinksStripped {
        count: usize,
    },
    MarkdownNestedListsFlattened {
        count: usize,
    },
    MarkdownCodeBlocksFlattened {
        count: usize,
    },
    ImportPreformattedBlocksFlattened {
        count: usize,
    },
    MarkdownStrikethroughFlattened {
        count: usize,
    },
    MarkdownUnresolvedFootnote {
        label: String,
    },
    MarkdownMalformedFrontmatter,
    MarkdownComplexTableTruncated {
        original_columns: usize,
        max_columns: usize,
    },
    DocxTrackChangesResolved {
        insertions: usize,
        deletions: usize,
    },
    DocxCommentsOmitted {
        count: usize,
    },
    DocxHeadersFootersOmitted {
        count: usize,
    },
    DocxFieldsOmitted {
        count: usize,
    },
    DocxFieldsFlattened {
        count: usize,
    },
    DocxLinksStripped {
        count: usize,
    },
    DocxHiddenTextOmitted {
        count: usize,
    },
    DocxDropCapsFlattened {
        count: usize,
    },
    DocxBidiOverridesFlattened {
        count: usize,
    },
    DocxTextCasingFlattened {
        count: usize,
    },
    DocxSymbolsOmitted {
        count: usize,
    },
    DocxTextBoxesDropped {
        count: usize,
    },
    DocxShapesOmitted {
        count: usize,
    },
    DocxEquationsFlattened {
        count: usize,
    },
    DocxFloatingImagesInlined {
        count: usize,
    },
    DocxUnsupportedMedia {
        formats: String,
        count: usize,
    },
    DocxComplexTablesSimplified {
        count: usize,
    },
    DocxNestedListsFlattened {
        count: usize,
    },
    DocxStrikethroughFlattened {
        count: usize,
    },
    DocxMacrosIgnored,
    DocxExportSvgCompatibility {
        count: usize,
    },
    ExportHiddenImagesOmitted {
        count: usize,
    },
    ExportWebpTranscodedToPng {
        count: usize,
    },
    ExportMarkdownContainersFlattened {
        count: usize,
    },
    ExportMarkdownImagesOmitted {
        count: usize,
    },
    ExportImageOmitted {
        asset_id: String,
    },
    TypstBundleFontSkipped {
        family: String,
        reason: TypstFontSkipReason,
    },
    PresetAssetNotLoaded {
        asset_id: String,
        role: String,
    },
    PresetAssetHashMismatch {
        asset_id: String,
        role: String,
    },
    PresetAssetShadowedByBook {
        asset_id: String,
        role: String,
    },
    PresetFontNotLoaded {
        font_family: String,
    },
    PresetNewerVersion {
        schema_version: u32,
        supported_version: u32,
    },
    PresetPdfTypographySkipped,
    PresetWarningsOmitted {
        count: usize,
    },
    CombineLanguageMismatch {
        primary_lang: String,
        other_lang: String,
    },
    CombineDirectionMismatch,
    UndoBudgetExceeded,
    EditFallbackPlain,
    EditLostRuby {
        count: usize,
    },
    EditLostFootnotes {
        count: usize,
    },
    EditLostFormatting {
        count: usize,
    },
    EditCaptionMasked {
        asset_id: String,
    },
    EditCaptionHidden {
        asset_id: String,
    },
    ImportNoHeadingsSingleChapter {
        format: SourceFormat,
    },
    ImportStructureSummary {
        format: SourceFormat,
        split_rule: ImportSplitRule,
        part_count: usize,
        chapter_count: usize,
    },
    ImportUntitledHeadings {
        untitled_chapters: usize,
        untitled_parts: usize,
    },
    EpubRemoteSpineItemOmitted {
        idref: String,
        url: String,
    },
    EpubComplexCssBudgetReached {
        path: String,
    },
    EpubCssRuleLimitReached {
        path: String,
    },
    EpubWarningsOmitted {
        count: usize,
    },
    BookRtlDirectionMismatch {
        lang: String,
        volume_id: u32,
    },
    BookRtlTextDirectionMismatch {
        lang: String,
    },
    BodyScriptDirectionMismatch {
        rtl_text: bool,
        rtl_letters: usize,
        ltr_letters: usize,
    },
    TextPageDirectionMismatch {
        rtl_text: bool,
    },
    BookCjkDefaultLtr {
        lang: String,
    },
    PlateCaptionLong {
        asset_id: String,
    },
    UnreadableImage {
        asset_id: String,
        chapter_title: String,
    },
    SvgIgnoresRasterSettings {
        asset_id: String,
    },
    UnassignedChapters {
        count: usize,
    },
    NudgeSamePageSkipped {
        before_count: usize,
        after_count: usize,
    },
    SystemFontNotEmbedded {
        family: String,
        reason: SystemFontSkipReason,
    },
    SplitContainerExceeded {
        container_title: String,
        estimated_pages: usize,
        target_pages: usize,
        volume_count: usize,
    },
    SplitVolumeOvershoot {
        volume_id: u32,
        estimated_pages: usize,
        target_pages: usize,
    },
    SplitCompileLimitExceeded {
        volume_id: u32,
        estimated_pages: usize,
        words: usize,
        max_pages: usize,
        max_words: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct StructuredWarning {
    pub code: WarningCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub detail: Option<WarningDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_file: Option<String>,
}

fn round1(v: f64) -> f64 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

/// Constructors for core-emitted structured warnings: each producer builds the code, the
/// English message, and the typed detail together at the source.
impl StructuredWarning {
    pub fn new(code: WarningCode, message: String, detail: Option<WarningDetail>) -> Self {
        Self {
            code,
            message,
            detail,
            source_file: None,
        }
    }

    pub fn with_source_file(mut self, source_file: Option<String>) -> Self {
        self.source_file = source_file;
        self
    }

    pub fn general(message: String) -> Self {
        Self::new(WarningCode::General, message, None)
    }

    pub(crate) fn trim_marks_suppressed() -> Self {
        Self::new(
            WarningCode::TrimMarksSuppressed,
            "trim_marks is enabled, but source pages fill the sheet cell with < 2.5 mm margin so corner trim marks were omitted (no trim allowance on full-bleed sheets)".into(),
            Some(WarningDetail::TrimMarksSuppressed),
        )
    }

    pub fn import_malformed_data_image(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("{path}: unsupported or malformed data: URI image was omitted"),
            Some(WarningDetail::EpubMalformedDataImage { path }),
        )
    }

    pub fn import_remote_image_omitted(path: String, url: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("{path}: remote image '{url}' is not fetched offline and was omitted"),
            Some(WarningDetail::ImportRemoteImageOmitted { path, url }),
        )
    }

    pub fn import_missing_image(path: String, image_path: String, in_epub_archive: bool) -> Self {
        let message = if in_epub_archive {
            format!("{path}: missing image '{image_path}' not found in EPUB archive")
        } else {
            format!("{path}: missing image '{image_path}' not found in source file")
        };
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::ImportMissingImage { path, image_path }),
        )
    }

    pub fn import_warnings_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("... and {count} additional import warning(s) omitted"),
            Some(WarningDetail::EpubWarningsOmitted { count }),
        )
    }

    pub fn import_legacy_encoding(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("{path}: non-UTF-8 bytes detected; decoded as Windows-1252/Latin-1"),
            Some(WarningDetail::EpubLegacyEncoding { path }),
        )
    }

    pub fn archive_duplicate_entry(entry: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("archive contains duplicate entry '{entry}'; using last occurrence"),
            Some(WarningDetail::ArchiveDuplicateEntry { entry }),
        )
    }

    pub fn epub_drm_detected() -> Self {
        Self::new(
            WarningCode::General,
            "EPUB contains META-INF/encryption.xml declaring encrypted/DRM content; protected chapters may fail to parse or render as unreadable text".into(),
            Some(WarningDetail::EpubDrmDetected),
        )
    }

    pub fn epub_duplicate_spine_item(idref: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("OPF spine repeats itemref '{idref}'; duplicate chapter content imported"),
            Some(WarningDetail::EpubDuplicateSpineItem { idref }),
        )
    }

    pub fn epub_missing_spine_file(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("spine file '{path}' is missing from the EPUB archive and was skipped"),
            Some(WarningDetail::EpubMissingSpineFile { path }),
        )
    }

    pub fn epub_unknown_spine_idref(idref: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("spine item '{idref}' is not in the OPF manifest and was skipped"),
            Some(WarningDetail::EpubUnknownSpineIdref { idref }),
        )
    }

    pub fn epub_remote_spine_item_omitted(idref: String, url: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "spine item '{idref}' references external resource '{url}' which is not fetched offline and was skipped"
            ),
            Some(WarningDetail::EpubRemoteSpineItemOmitted { idref, url }),
        )
    }

    pub fn epub_language_mismatch(opf_lang: String, xhtml_lang: String, rtl: bool) -> Self {
        let rtl_note = if rtl { " (dir=\"rtl\")" } else { "" };
        Self::new(
            WarningCode::General,
            format!(
                "OPF metadata declares language '{opf_lang}', but chapter XHTML declares '{xhtml_lang}'{rtl_note}; using '{xhtml_lang}' for typesetting"
            ),
            Some(WarningDetail::EpubLanguageMismatch {
                opf_lang,
                xhtml_lang,
            }),
        )
    }

    pub fn epub_rtl_direction_conflict() -> Self {
        Self::new(
            WarningCode::General,
            "EPUB OPF spine declares page-progression-direction='ltr', conflicting with RTL content; Quire defaults to RTL text and right-bound pages".into(),
            Some(WarningDetail::EpubRtlDirectionConflict),
        )
    }

    pub fn epub_structure_policy_ignored() -> Self {
        Self::new(
            WarningCode::General,
            "the single-chapter rule does not apply to EPUB; the table of contents set the chapters".into(),
            Some(WarningDetail::EpubStructurePolicyIgnored),
        )
    }

    pub fn epub_structure_policy_without_toc() -> Self {
        Self::new(
            WarningCode::General,
            "the EPUB has no usable table of contents, so the chosen structure rule was not applied"
                .into(),
            Some(WarningDetail::EpubStructurePolicyWithoutToc),
        )
    }

    pub fn html_structure_policy_ignored() -> Self {
        Self::new(
            WarningCode::General,
            "the chosen structure rule does not apply to HTML; the automatic rule set the chapters"
                .into(),
            Some(WarningDetail::HtmlStructurePolicyIgnored),
        )
    }

    pub fn epub_navigation_lists_skipped() -> Self {
        Self::new(
            WarningCode::General,
            "the contents lists in the EPUB navigation document were left out of the text".into(),
            Some(WarningDetail::EpubNavigationListsSkipped),
        )
    }

    pub fn epub_unrecognized_direction(value: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "OPF spine declares unrecognized page-progression-direction='{value}'; ignoring"
            ),
            Some(WarningDetail::EpubUnrecognizedDirection { value }),
        )
    }

    pub fn epub_unrecognized_writing_mode(origin: &str, value: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("{origin} declares unrecognized primary-writing-mode='{value}'; ignoring"),
            Some(WarningDetail::EpubUnrecognizedWritingMode { value }),
        )
    }

    pub fn epub_complex_css_budget_reached(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{path}: complex CSS alignment selector matching reached safety budget; remaining elements use simple class rules"
            ),
            Some(WarningDetail::EpubComplexCssBudgetReached { path }),
        )
    }

    pub fn epub_css_rule_limit_reached(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{path}: CSS alignment rule limit reached; remaining stylesheet alignment rules were skipped"
            ),
            Some(WarningDetail::EpubCssRuleLimitReached { path }),
        )
    }

    pub fn markdown_local_image_omitted(path: String) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "local image '{path}' is not loaded from disk; embed images as data URIs, package as .epub, or replace images in the project"
            ),
            Some(WarningDetail::MarkdownLocalImageOmitted { path }),
        )
    }

    pub fn markdown_links_stripped(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} external link URL(s) stripped (visible link text kept for print)"),
            Some(WarningDetail::MarkdownLinksStripped { count }),
        )
    }

    pub fn markdown_nested_lists_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} nested list item(s) flattened to a single list level"),
            Some(WarningDetail::MarkdownNestedListsFlattened { count }),
        )
    }

    pub fn markdown_code_blocks_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} fenced code block(s) imported as blockquotes"),
            Some(WarningDetail::MarkdownCodeBlocksFlattened { count }),
        )
    }

    pub fn import_preformatted_blocks_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} preformatted block(s) imported as blockquotes"),
            Some(WarningDetail::ImportPreformattedBlocksFlattened { count }),
        )
    }

    pub fn markdown_strikethrough_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} strikethrough span(s) imported as plain text"),
            Some(WarningDetail::MarkdownStrikethroughFlattened { count }),
        )
    }

    pub fn markdown_unresolved_footnote(label: String) -> Self {
        Self::new(
            WarningCode::General,
            format!("unresolved footnote reference '[^{label}]' kept as literal text"),
            Some(WarningDetail::MarkdownUnresolvedFootnote { label }),
        )
    }

    pub fn markdown_malformed_frontmatter() -> Self {
        Self::new(
            WarningCode::General,
            "malformed YAML frontmatter was skipped".into(),
            Some(WarningDetail::MarkdownMalformedFrontmatter),
        )
    }

    pub fn markdown_complex_table_truncated(original_columns: usize, max_columns: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "Markdown table with {original_columns} columns was truncated to {max_columns} columns for print"
            ),
            Some(WarningDetail::MarkdownComplexTableTruncated {
                original_columns,
                max_columns,
            }),
        )
    }

    pub fn docx_track_changes_resolved(insertions: usize, deletions: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "resolved {insertions} tracked insertion(s) (accepted) and {deletions} tracked deletion(s) (omitted) in Word document"
            ),
            Some(WarningDetail::DocxTrackChangesResolved {
                insertions,
                deletions,
            }),
        )
    }

    pub fn docx_comments_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("{count} Word comment(s) were omitted for print"),
            Some(WarningDetail::DocxCommentsOmitted { count }),
        )
    }

    pub fn docx_headers_footers_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "{count} Word header/footer part(s) were omitted (Quire generates running headers and page numbers)"
            ),
            Some(WarningDetail::DocxHeadersFootersOmitted { count }),
        )
    }

    pub fn docx_fields_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "{count} generated Word layout/index field(s) (such as TOC or page numbers) were omitted"
            ),
            Some(WarningDetail::DocxFieldsOmitted { count }),
        )
    }

    pub fn docx_fields_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} dynamic Word field(s) were flattened to their visible text"),
            Some(WarningDetail::DocxFieldsFlattened { count }),
        )
    }

    pub fn docx_links_stripped(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} hyperlink URL(s) stripped (visible link text kept for print)"),
            Some(WarningDetail::DocxLinksStripped { count }),
        )
    }

    pub fn docx_hidden_text_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("{count} hidden text run(s) marked vanished were omitted"),
            Some(WarningDetail::DocxHiddenTextOmitted { count }),
        )
    }

    pub fn docx_drop_caps_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} Word drop-cap frame(s) were merged into paragraph text (use drop-cap typography settings for print initials)"
            ),
            Some(WarningDetail::DocxDropCapsFlattened { count }),
        )
    }

    pub fn docx_bidi_overrides_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} explicit bidirectional override wrapper(s) were flattened to logical text order"
            ),
            Some(WarningDetail::DocxBidiOverridesFlattened { count }),
        )
    }

    pub fn docx_text_casing_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} all-caps or small-caps text run(s) kept their underlying letter casing"
            ),
            Some(WarningDetail::DocxTextCasingFlattened { count }),
        )
    }

    pub fn docx_symbols_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("{count} unmapped legacy Symbol/Wingdings character(s) were omitted"),
            Some(WarningDetail::DocxSymbolsOmitted { count }),
        )
    }

    pub fn docx_text_boxes_dropped(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("{count} Word text box(es) were omitted to preserve main reading order"),
            Some(WarningDetail::DocxTextBoxesDropped { count }),
        )
    }

    pub fn docx_shapes_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("{count} Word shape, SmartArt, or chart object(s) were omitted"),
            Some(WarningDetail::DocxShapesOmitted { count }),
        )
    }

    pub fn docx_equations_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} Word equation(s) were flattened to plain text"),
            Some(WarningDetail::DocxEquationsFlattened { count }),
        )
    }

    pub fn docx_floating_images_inlined(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} floating image(s) were placed inline in reading order"),
            Some(WarningDetail::DocxFloatingImagesInlined { count }),
        )
    }

    pub fn docx_unsupported_media(formats: String, count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "{count} embedded media file(s) in unsupported format(s) ({formats}) were omitted; convert to PNG, JPEG, or SVG first"
            ),
            Some(WarningDetail::DocxUnsupportedMedia { formats, count }),
        )
    }

    pub fn docx_complex_tables_simplified(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} complex Word table(s) (merged cells, nested tables, or over 64 columns) were simplified to a rectangular grid"
            ),
            Some(WarningDetail::DocxComplexTablesSimplified { count }),
        )
    }

    pub fn docx_nested_lists_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} nested list item(s) were flattened to a single list level"),
            Some(WarningDetail::DocxNestedListsFlattened { count }),
        )
    }

    pub fn docx_strikethrough_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("{count} strikethrough span(s) were imported as plain text"),
            Some(WarningDetail::DocxStrikethroughFlattened { count }),
        )
    }

    pub fn docx_macros_ignored() -> Self {
        Self::new(
            WarningCode::DroppedContent,
            "embedded Word macro project (vbaProject.bin) was ignored for security".into(),
            Some(WarningDetail::DocxMacrosIgnored),
        )
    }

    pub fn combine_language_mismatch(primary_lang: String, other_lang: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "combined files declare different languages ('{primary_lang}' vs '{other_lang}'); kept '{primary_lang}' as the book language"
            ),
            Some(WarningDetail::CombineLanguageMismatch {
                primary_lang,
                other_lang,
            }),
        )
    }

    pub fn combine_direction_mismatch() -> Self {
        Self::new(
            WarningCode::General,
            "combined files mix left-to-right and right-to-left writing directions; verify text and page direction settings".into(),
            Some(WarningDetail::CombineDirectionMismatch),
        )
    }

    pub fn undo_budget_exceeded() -> Self {
        Self::new(
            WarningCode::General,
            "undo/redo history exceeded the 128 MiB asset memory limit, so the oversized history entry was dropped".into(),
            Some(WarningDetail::UndoBudgetExceeded),
        )
    }

    pub(crate) fn edit_fallback_plain() -> Self {
        Self::new(
            WarningCode::General,
            "block structure could not be partially spliced; replaced block with plain text (use format='markup' for lossless inline edits)".into(),
            Some(WarningDetail::EditFallbackPlain),
        )
    }

    pub(crate) fn edit_lost_ruby(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "edited span overlapped {count} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved"
            ),
            Some(WarningDetail::EditLostRuby { count }),
        )
    }

    pub(crate) fn edit_lost_footnotes(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "edited span overlapped {count} inline footnote(s) which were flattened to plain text"
            ),
            Some(WarningDetail::EditLostFootnotes { count }),
        )
    }

    pub(crate) fn edit_lost_formatting(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "edited span crossed {count} inline formatting span(s) (emphasis, strong, super/subscript, or line break); use format='markup' for lossless inline edits"
            ),
            Some(WarningDetail::EditLostFormatting { count }),
        )
    }

    pub(crate) fn edit_caption_masked(asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "edited source caption is currently masked by an active caption_override on image '{asset_id}'; update or clear caption_override to display this change"
            ),
            Some(WarningDetail::EditCaptionMasked { asset_id }),
        )
    }

    pub(crate) fn edit_caption_hidden(asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "edited source caption belongs to hidden image '{asset_id}'; change image placement to display this change"
            ),
            Some(WarningDetail::EditCaptionHidden { asset_id }),
        )
    }

    pub fn import_title_truncated(original_len: usize, max_len: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "manuscript title was overly long ({original_len} chars) and was truncated to {max_len} characters for safe typesetting"
            ),
            Some(WarningDetail::EpubTitleTruncated {
                original_len,
                max_len,
            }),
        )
    }

    pub fn import_vertical_writing_fallback(right_bound: bool, source_label: &str) -> Self {
        let message = if right_bound {
            format!(
                "{source_label} declares vertical-rl (tategaki) writing mode with right-bound page progression; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally with right-bound pages (page_direction: 'rtl')"
            )
        } else {
            format!(
                "{source_label} declares vertical-rl (tategaki) writing mode; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally (set page_direction: 'rtl' if you want right-bound pages)"
            )
        };
        Self::new(
            WarningCode::VerticalWritingFallback,
            message,
            Some(WarningDetail::VerticalWritingFallback { right_bound }),
        )
    }

    pub fn import_no_headings_single_chapter(format: SourceFormat) -> Self {
        let message = match format {
            SourceFormat::PlainText => {
                "imported as 1 chapter because no '# ' headings were found; start chapter titles with '# ' on their own line to split chapters automatically"
            }
            SourceFormat::Markdown => {
                "imported as 1 chapter because no Markdown headings ('#' or '##') were found; add '#' headings to split chapters automatically"
            }
            SourceFormat::Html => {
                "imported as 1 chapter because no chapter headings were found; add <h1> or <h2> chapter headings to split chapters automatically"
            }
            SourceFormat::Docx => {
                "imported as 1 chapter because no heading styles were found; apply Heading 1 styles in Word, Google Docs, or LibreOffice to split chapters automatically"
            }
            _ => "imported as 1 chapter because no explicit chapter headings were found",
        };
        Self::new(
            WarningCode::General,
            message.into(),
            Some(WarningDetail::ImportNoHeadingsSingleChapter { format }),
        )
    }

    pub fn import_structure_summary(
        format: SourceFormat,
        split_rule: ImportSplitRule,
        part_count: usize,
        chapter_count: usize,
    ) -> Self {
        let fmt_label = match format {
            SourceFormat::Epub => "EPUB",
            SourceFormat::Docx => "DOCX",
            SourceFormat::Markdown => "Markdown",
            SourceFormat::PlainText => "Plain Text",
            SourceFormat::Html => "HTML",
            SourceFormat::Combined => "Combined",
        };
        let rule_label = match split_rule {
            ImportSplitRule::SingleChapter => "single chapter",
            ImportSplitRule::MarkdownPartsAndChapters => "# Parts, ## Chapters",
            ImportSplitRule::MarkdownH1Chapters => "# headings",
            ImportSplitRule::MarkdownH2Chapters => "## headings",
            ImportSplitRule::PlainTextHashHeadings => "# headings",
            ImportSplitRule::HtmlHeadings => "HTML headings",
            ImportSplitRule::DocxQuireStyles => "Quire styles",
            ImportSplitRule::DocxPartsAndChapters => "Heading 1 Parts, Heading 2 Chapters",
            ImportSplitRule::DocxH1Chapters => "Heading 1 chapters",
            ImportSplitRule::DocxH2Chapters => "Heading 2 chapters",
            ImportSplitRule::EpubTocPartsAndChapters => "contents parts and chapters",
            ImportSplitRule::EpubTocChapters => "contents chapters",
            ImportSplitRule::EpubSpineFiles => "one chapter per file",
        };
        let message = if part_count > 0 {
            format!(
                "imported {fmt_label} ({rule_label}): {part_count} part(s), {chapter_count} chapter(s)"
            )
        } else {
            format!("imported {fmt_label} ({rule_label}): {chapter_count} chapter(s)")
        };
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::ImportStructureSummary {
                format,
                split_rule,
                part_count,
                chapter_count,
            }),
        )
    }

    pub fn import_untitled_headings(untitled_chapters: usize, untitled_parts: usize) -> Self {
        let message = match (untitled_parts, untitled_chapters) {
            (0, 1) => {
                "1 chapter had an empty heading and was kept untitled (numbered at display and typeset time).".to_string()
            }
            (0, c) => format!(
                "{c} chapters had empty headings and were kept untitled (numbered at display and typeset time)."
            ),
            (1, 0) => {
                "1 part had an empty heading and was kept untitled (numbered at display and typeset time).".to_string()
            }
            (p, 0) => format!(
                "{p} parts had empty headings and were kept untitled (numbered at display and typeset time)."
            ),
            (p, c) => format!(
                "{p} part(s) and {c} chapter(s) had empty headings and were kept untitled (numbered at display and typeset time)."
            ),
        };
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::ImportUntitledHeadings {
                untitled_chapters,
                untitled_parts,
            }),
        )
    }

    pub(crate) fn pages_scaled_down_layout(
        page_w_mm: f64,
        page_h_mm: f64,
        cell_w_mm: f64,
        cell_h_mm: f64,
        format: ImpositionFormat,
    ) -> Self {
        let (page_w_mm, page_h_mm, cell_w_mm, cell_h_mm) = (
            round1(page_w_mm),
            round1(page_h_mm),
            round1(cell_w_mm),
            round1(cell_h_mm),
        );
        let cell_desc = format.layout().cell_desc_long;
        Self {
            code: WarningCode::PagesScaledDown,
            message: format!(
                "trim size ({page_w_mm:.1}×{page_h_mm:.1} mm) exceeds {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm); imposition will scale pages down instead of printing 1:1"
            ),
            detail: Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: None,
            }),
            source_file: None,
        }
    }

    pub(crate) fn pages_scaled_down_pdf(
        page_w_mm: f64,
        page_h_mm: f64,
        cell_w_mm: f64,
        cell_h_mm: f64,
        format: ImpositionFormat,
    ) -> Self {
        let (page_w_mm, page_h_mm, cell_w_mm, cell_h_mm) = (
            round1(page_w_mm),
            round1(page_h_mm),
            round1(cell_w_mm),
            round1(cell_h_mm),
        );
        let cell_desc = format.layout().cell_desc_long;
        Self {
            code: WarningCode::PagesScaledDown,
            message: format!(
                "PDF page size ({page_w_mm:.1}×{page_h_mm:.1} mm) exceeds {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm); imposition will scale pages down instead of printing 1:1"
            ),
            detail: Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: None,
            }),
            source_file: None,
        }
    }

    pub(crate) fn pages_scaled_down_impose(
        page_w_mm: f64,
        page_h_mm: f64,
        cell_w_mm: f64,
        cell_h_mm: f64,
        format: ImpositionFormat,
        scale_percent: f64,
    ) -> Self {
        let (page_w_mm, page_h_mm, cell_w_mm, cell_h_mm, scale_percent) = (
            round1(page_w_mm),
            round1(page_h_mm),
            round1(cell_w_mm),
            round1(cell_h_mm),
            round2(scale_percent),
        );
        let cell_desc = format.layout().cell_desc_short;
        Self {
            code: WarningCode::PagesScaledDown,
            message: format!(
                "source pages ({page_w_mm:.1}×{page_h_mm:.1} mm) exceed {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm) and were scaled down to {scale_percent:.2}%; adjust trim, sheet size, or switch Scaling to Fit"
            ),
            detail: Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: Some(scale_percent),
            }),
            source_file: None,
        }
    }

    pub(crate) fn inner_gutter_narrow(inner_mm: f64, spine_mm: f64, recommended_mm: f64) -> Self {
        let (inner_mm, spine_mm, recommended_mm) =
            (round1(inner_mm), round1(spine_mm), round1(recommended_mm));
        Self {
            code: WarningCode::InnerGutterNarrow,
            message: format!(
                "inner gutter margin ({inner_mm:.1} mm) is narrow for a {spine_mm:.1} mm spine (>= {recommended_mm:.1} mm recommended so text stays legible near the fold)"
            ),
            detail: Some(WarningDetail::InnerGutterNarrow {
                inner_mm,
                spine_mm,
                recommended_mm,
            }),
            source_file: None,
        }
    }

    pub(crate) fn outer_margins_narrow(
        outer_mm: f64,
        top_mm: f64,
        bottom_mm: f64,
        min_mm: f64,
    ) -> Self {
        let (outer_mm, top_mm, bottom_mm, min_mm) = (
            round1(outer_mm),
            round1(top_mm),
            round1(bottom_mm),
            round1(min_mm),
        );
        Self {
            code: WarningCode::OuterMarginsNarrow,
            message: format!(
                "outer/top/bottom margins ({outer_mm:.1}/{top_mm:.1}/{bottom_mm:.1} mm) are below {min_mm:.1} mm; text may reach the trim edge or unprintable printer dead zone"
            ),
            detail: Some(WarningDetail::OuterMarginsNarrow {
                outer_mm,
                top_mm,
                bottom_mm,
                min_mm,
            }),
            source_file: None,
        }
    }

    pub(crate) fn missing_glyphs(distinct_count: usize, samples: String) -> Self {
        Self {
            code: WarningCode::MissingGlyphs,
            message: format!(
                "{distinct_count} distinct character(s) have no glyph in loaded fonts (e.g. {samples}) and may render blank/tofu; register a font covering these scripts or choose another font family"
            ),
            detail: Some(WarningDetail::MissingGlyphs {
                distinct_count,
                samples,
            }),
            source_file: None,
        }
    }

    pub(crate) fn font_fallback(requested_font: String, loaded_fonts: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "requested font '{requested_font}' is not loaded (loaded: {loaded_fonts}); Typst fell back to another font"
            ),
            detail: Some(WarningDetail::FontFallback {
                requested_font,
                loaded_fonts,
            }),
            source_file: None,
        }
    }

    pub(crate) fn chapter_heading_font_fallback(requested_font: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "requested chapter-heading font '{requested_font}' is not loaded; Typst fell back to the body font"
            ),
            detail: Some(WarningDetail::ChapterHeadingFontFallback { requested_font }),
            source_file: None,
        }
    }

    pub(crate) fn chapter_heading_font_missing_glyphs(
        font_family: String,
        count: usize,
        samples: String,
    ) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "chapter-heading font '{font_family}' lacks {count} distinct character(s) used in headings (e.g. {samples}); those glyphs fall back to the body font"
            ),
            detail: Some(WarningDetail::ChapterHeadingFontMissingGlyphs {
                font_family,
                count,
                samples,
            }),
            source_file: None,
        }
    }

    pub(crate) fn drop_cap_font_fallback(requested_font: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "requested drop-cap font '{requested_font}' is not loaded; Typst fell back to another font"
            ),
            detail: Some(WarningDetail::DropCapFontFallback { requested_font }),
            source_file: None,
        }
    }

    pub(crate) fn drop_cap_cursive_skipped() -> Self {
        Self {
            code: WarningCode::General,
            message: "drop_cap skipped on chapter(s) starting with cursive-joining script (e.g. Arabic) to preserve letter joining and line alignment".into(),
            detail: Some(WarningDetail::DropCapCursiveSkipped),
            source_file: None,
        }
    }

    pub(crate) fn font_missing_style_face(font_family: String, italic: bool) -> Self {
        let message = if italic {
            format!(
                "font family '{font_family}' has no italic face loaded; italic text will render in regular style or fall back to another font"
            )
        } else {
            format!(
                "font family '{font_family}' has no bold face loaded; bold text will render in regular weight or fall back to another font"
            )
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::FontMissingStyleFace {
                font_family,
                italic,
            }),
            source_file: None,
        }
    }

    pub(crate) fn unreadable_layout_asset(
        role: ImageRole,
        asset_id: String,
        letter: Option<String>,
        node_id: Option<u32>,
        reason: &str,
    ) -> Self {
        let message = match role {
            ImageRole::ChapterHeadingOrnament => format!(
                "unreadable chapter_heading_ornament_asset '{asset_id}' ({reason}); fell back to plain chapter heading"
            ),
            ImageRole::SceneBreak => format!(
                "unreadable scene_break_asset '{asset_id}' ({reason}); fell back to text scene break"
            ),
            ImageRole::TitlePage => format!(
                "unreadable title_page_asset '{asset_id}' ({reason}); fell back to typographic title page"
            ),
            ImageRole::EndPage => format!(
                "unreadable end_page_asset '{asset_id}' ({reason}); fell back to typographic end page"
            ),
            ImageRole::DividerPage => match node_id {
                Some(nid) => format!(
                    "unreadable divider_page_asset '{asset_id}' for node {nid} ({reason}); fell back to typographic divider"
                ),
                None => format!(
                    "unreadable divider_page_asset '{asset_id}' ({reason}); fell back to typographic divider"
                ),
            },
            ImageRole::DropCap => format!(
                "unreadable woodcut drop-cap asset '{asset_id}' for letter '{}' ({reason}); fell back to regular opening paragraph",
                letter.as_deref().unwrap_or("")
            ),
            ImageRole::AddedPage => {
                format!("unreadable added page artwork '{asset_id}' ({reason}); skipped artwork")
            }
            ImageRole::Illustration => {
                format!("unreadable asset '{asset_id}' ({reason}); skipped with placeholder")
            }
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::UnreadableLayoutAsset {
                role,
                asset_id,
                letter,
            }),
            source_file: None,
        }
    }

    pub(crate) fn creep_excessive(creep_mm: f64, margin_inner_mm: f64) -> Self {
        let (creep_mm, margin_inner_mm) = (round2(creep_mm), round1(margin_inner_mm));
        Self {
            code: WarningCode::CreepExcessive,
            message: format!(
                "creep ({creep_mm:.2} mm) approaches or exceeds margin_inner_mm ({margin_inner_mm:.1} mm); innermost sheets are clipped at the spine fold and text near the gutter may clip"
            ),
            detail: Some(WarningDetail::CreepExcessive {
                creep_mm,
                margin_inner_mm,
            }),
            source_file: None,
        }
    }

    pub(crate) fn page_range_duplicates(duplicate_count: usize, sample_pages: Vec<usize>) -> Self {
        let sample: Vec<String> = sample_pages.iter().map(|p| format!("p. {p}")).collect();
        Self {
            code: WarningCode::PageRangeApplied,
            message: format!(
                "page_range selects {duplicate_count} duplicate page(s) (e.g. {}) which will print more than once",
                sample.join(", ")
            ),
            detail: Some(WarningDetail::PageRangeDuplicates {
                duplicate_count,
                sample_pages,
            }),
            source_file: None,
        }
    }

    pub(crate) fn page_range_invalid(
        reason: PageRangeErrorKind,
        limit: Option<usize>,
        message: String,
    ) -> Self {
        Self {
            code: WarningCode::PageRangeInvalid,
            message,
            detail: Some(WarningDetail::PageRangeInvalid { reason, limit }),
            source_file: None,
        }
    }

    pub(crate) fn custom_signatures_short(requested_sheets: usize, needed_sheets: usize) -> Self {
        Self {
            code: WarningCode::CustomSignaturesMismatch,
            message: format!(
                "custom_signatures sums to {requested_sheets} sheet(s), fewer than the {needed_sheets} sheet(s) required; added trailing signature(s) to fit all pages"
            ),
            detail: Some(WarningDetail::CustomSignaturesShort {
                requested_sheets,
                needed_sheets,
            }),
            source_file: None,
        }
    }

    pub(crate) fn custom_signatures_extra(
        requested_sheets: usize,
        extra_sheets: usize,
        extra_blank_pages: usize,
        needed_sheets: usize,
    ) -> Self {
        Self {
            code: WarningCode::CustomSignaturesMismatch,
            message: format!(
                "custom_signatures sums to {requested_sheets} sheet(s), adding {extra_sheets} extra blank sheet(s) ({extra_blank_pages} extra blank pages) beyond the {needed_sheets} sheet(s) needed"
            ),
            detail: Some(WarningDetail::CustomSignaturesExtra {
                requested_sheets,
                extra_sheets,
                extra_blank_pages,
                needed_sheets,
            }),
            source_file: None,
        }
    }

    pub(crate) fn leading_blanks_verso_start(leading_blank_pages: usize) -> Self {
        Self {
            code: WarningCode::LeadingBlanksVersoStart,
            message: format!(
                "blank placement puts {leading_blank_pages} leading blank page(s) before page 1, starting page 1 on a verso page; adjust blank placement to keep page 1 on a recto"
            ),
            detail: Some(WarningDetail::LeadingBlanksVersoStart {
                leading_blank_pages,
            }),
            source_file: None,
        }
    }

    pub(crate) fn sheet_orientation_mismatch(
        format: ImpositionFormat,
        sheet_w_mm: f64,
        sheet_h_mm: f64,
        page_w_mm: f64,
        page_h_mm: f64,
    ) -> Self {
        let (sheet_w_mm, sheet_h_mm, page_w_mm, page_h_mm) = (
            round1(sheet_w_mm),
            round1(sheet_h_mm),
            round1(page_w_mm),
            round1(page_h_mm),
        );
        let fmt_name = match format {
            ImpositionFormat::Quarto => "Quarto (4-up)",
            ImpositionFormat::Sextodecimo => "Sextodecimo (16-up)",
            ImpositionFormat::Folio => "Folio (2-up)",
            ImpositionFormat::Octavo => "Octavo (8-up)",
        };
        Self {
            code: WarningCode::SheetOrientationMismatch,
            message: format!(
                "{fmt_name} is configured on a landscape sheet ({sheet_w_mm:.1}×{sheet_h_mm:.1} mm) with portrait pages ({page_w_mm:.1}×{page_h_mm:.1} mm); switch the sheet to portrait orientation for upright folded leaves"
            ),
            detail: Some(WarningDetail::SheetOrientationMismatch {
                format,
                sheet_w_mm,
                sheet_h_mm,
                page_w_mm,
                page_h_mm,
            }),
            source_file: None,
        }
    }

    pub(crate) fn spine_thick(spine_mm: f64, limit_mm: f64, is_pdf: bool) -> Self {
        let (spine_mm, limit_mm) = (round1(spine_mm), round1(limit_mm));
        let advice = if is_pdf {
            "use a page range to bind in smaller volumes"
        } else {
            "consider splitting into smaller physical volumes"
        };
        Self {
            code: WarningCode::SpineThick,
            message: format!(
                "estimated spine thickness ({spine_mm:.1} mm) exceeds {} mm hand-binding comfort limit; {advice}",
                limit_mm.round() as u32
            ),
            detail: Some(WarningDetail::SpineThick {
                spine_mm,
                limit_mm,
                is_pdf,
            }),
            source_file: None,
        }
    }

    pub(crate) fn collation_marks_dense(signatures: usize, threshold: usize) -> Self {
        Self {
            code: WarningCode::CollationMarksDense,
            message: format!(
                "collation_marks enabled with {signatures} signatures (> {threshold}); stepped spine marks will pack closely and may become hard to distinguish visually"
            ),
            detail: Some(WarningDetail::CollationMarksDense {
                signatures,
                threshold,
            }),
            source_file: None,
        }
    }

    pub(crate) fn static_index_pages(node_id: u32, title: String) -> Self {
        Self {
            code: WarningCode::StaticIndexPages,
            message: format!(
                "node {node_id} ('{title}') appears to contain static page numbers from the source edition that will not match newly typeset pages; exclude it or update entries manually"
            ),
            detail: Some(WarningDetail::StaticIndexPages { node_id, title }),
            source_file: None,
        }
    }

    pub(crate) fn line_overflow(
        page: usize,
        overflow_mm: f64,
        clipped: bool,
        side: OverflowSide,
        snippet: String,
    ) -> Self {
        let overflow_mm = round1(overflow_mm);
        let side_label = match side {
            OverflowSide::Left => "left",
            OverflowSide::Right => "right",
        };
        let clipped_suffix = if clipped {
            " (clipped past trim edge)"
        } else {
            ""
        };
        Self {
            code: WarningCode::LineOverflow,
            message: format!(
                "page {page}: line overflows {side_label} margin by {overflow_mm:.1} mm{clipped_suffix}: \"{snippet}\""
            ),
            detail: Some(WarningDetail::LineOverflow {
                page,
                overflow_mm,
                clipped,
                side,
                snippet,
            }),
            source_file: None,
        }
    }

    pub(crate) fn line_overflow_summary(additional_pages: usize, max_reported: usize) -> Self {
        Self {
            code: WarningCode::LineOverflow,
            message: format!(
                "… and {additional_pages} more page(s) with line overflows (showing first {max_reported})"
            ),
            detail: Some(WarningDetail::LineOverflowSummary { additional_pages }),
            source_file: None,
        }
    }

    pub(crate) fn source_pdf_damaged(
        page: Option<usize>,
        missing_pages: Option<usize>,
        message: String,
    ) -> Self {
        Self {
            code: WarningCode::SourcePdfDamaged,
            message,
            detail: Some(WarningDetail::SourcePdfDamaged {
                page,
                missing_pages,
            }),
            source_file: None,
        }
    }

    pub(crate) fn mixed_page_sizes(
        min_w_mm: f64,
        max_w_mm: f64,
        min_h_mm: f64,
        max_h_mm: f64,
    ) -> Self {
        let (min_w_mm, max_w_mm, min_h_mm, max_h_mm) = (
            round1(min_w_mm),
            round1(max_w_mm),
            round1(min_h_mm),
            round1(max_h_mm),
        );
        Self {
            code: WarningCode::MixedPageSizes,
            message: format!(
                "source PDF contains mixed page sizes ({min_w_mm:.1}–{max_w_mm:.1} × {min_h_mm:.1}–{max_h_mm:.1} mm); each page will be scaled/placed individually inside its sheet cell"
            ),
            detail: Some(WarningDetail::MixedPageSizes {
                min_w_mm,
                max_w_mm,
                min_h_mm,
                max_h_mm,
            }),
            source_file: None,
        }
    }

    pub(crate) fn source_pdf_unflattened_annotations(page: usize, count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "source PDF page {page} has {count} printable annotation(s) without an appearance stream (/AP /N) that could not be flattened"
            ),
            detail: Some(WarningDetail::SourcePdfUnflattenedAnnotations { page, count }),
            source_file: None,
        }
    }

    pub(crate) fn source_pdf_undecodable_streams(page: usize, count: usize) -> Self {
        Self {
            code: WarningCode::SourcePdfDamaged,
            message: format!(
                "source PDF page {page} contained {count} undecodable content stream(s) that were skipped"
            ),
            detail: Some(WarningDetail::SourcePdfUndecodableStreams { page, count }),
            source_file: None,
        }
    }

    pub(crate) fn book_rtl_direction_mismatch(
        lang: String,
        volume_id: u32,
        text_rtl: bool,
        page_rtl: bool,
    ) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "book language '{lang}' is right-to-left, but volume {volume_id} is set to text_direction='{}', page_direction='{}'; update typography settings if loaded from an older archive",
                if text_rtl { "rtl" } else { "ltr" },
                if page_rtl { "rtl" } else { "ltr" },
            ),
            detail: Some(WarningDetail::BookRtlDirectionMismatch { lang, volume_id }),
            source_file: None,
        }
    }

    pub(crate) fn book_rtl_text_direction_mismatch(lang: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "book language '{lang}' is right-to-left, but text_direction is set to 'ltr'; set text_direction: 'rtl' and page_direction: 'rtl' for proper shaping and right-bound binding"
            ),
            detail: Some(WarningDetail::BookRtlTextDirectionMismatch { lang }),
            source_file: None,
        }
    }

    pub(crate) fn body_script_direction_mismatch(
        rtl_text: bool,
        rtl_letters: usize,
        ltr_letters: usize,
    ) -> Self {
        let message = if rtl_text {
            format!(
                "body text is predominantly right-to-left script ({rtl_letters} RTL vs {ltr_letters} LTR letters), but text_direction is 'ltr'; set text_direction: 'rtl' and page_direction: 'rtl' for proper shaping and right-bound binding"
            )
        } else {
            format!(
                "text_direction is 'rtl', but body text is predominantly left-to-right script ({ltr_letters} LTR vs {rtl_letters} RTL letters); punctuation and alignment may misbehave"
            )
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::BodyScriptDirectionMismatch {
                rtl_text,
                rtl_letters,
                ltr_letters,
            }),
            source_file: None,
        }
    }

    pub(crate) fn text_page_direction_mismatch(rtl_text: bool) -> Self {
        let message = if rtl_text {
            "text_direction is 'rtl' while page_direction is 'ltr' (left-bound); RTL books normally use right-bound pages (page_direction: 'rtl')".into()
        } else {
            "text_direction is 'ltr' while page_direction is 'rtl' (right-bound); verify this binding direction is intentional".into()
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::TextPageDirectionMismatch { rtl_text }),
            source_file: None,
        }
    }

    pub(crate) fn book_cjk_default_ltr(lang: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "book language '{lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout; set page_direction: 'rtl' if you prefer right-bound pages"
            ),
            detail: Some(WarningDetail::BookCjkDefaultLtr { lang }),
            source_file: None,
        }
    }

    pub(crate) fn plate_caption_long(asset_id: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "plate caption for '{asset_id}' is very long for this trim size and may clip at the bottom edge; shorten the caption or use a larger trim"
            ),
            detail: Some(WarningDetail::PlateCaptionLong { asset_id }),
            source_file: None,
        }
    }

    pub(crate) fn unreadable_image(asset_id: String, chapter_title: String, reason: &str) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "unreadable image '{asset_id}' in '{chapter_title}' ({reason}); skipped with placeholder; replace asset or set placement to 'hidden'"
            ),
            detail: Some(WarningDetail::UnreadableImage {
                asset_id,
                chapter_title,
            }),
            source_file: None,
        }
    }

    pub(crate) fn svg_ignores_raster_settings(asset_id: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "vector SVG '{asset_id}' ignores grayscale/levels raster settings and will print in its original SVG colors"
            ),
            detail: Some(WarningDetail::SvgIgnoresRasterSettings { asset_id }),
            source_file: None,
        }
    }

    pub(crate) fn unassigned_chapters(count: usize, sample_ids: &[u32]) -> Self {
        let sample: Vec<String> = sample_ids.iter().take(5).map(u32::to_string).collect();
        Self {
            code: WarningCode::General,
            message: format!(
                "{count} non-boilerplate chapter(s) are not assigned to any physical volume (e.g. node_id: {})",
                sample.join(", ")
            ),
            detail: Some(WarningDetail::UnassignedChapters { count }),
            source_file: None,
        }
    }

    pub(crate) fn nudge_same_page_skipped(before_count: usize, after_count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "chapter_start is 'same_page' and nudging did not reduce total short trailing pages ({before_count} -> {after_count}); skipped committing overrides to avoid reshuffling downstream chapters"
            ),
            detail: Some(WarningDetail::NudgeSamePageSkipped {
                before_count,
                after_count,
            }),
            source_file: None,
        }
    }

    pub(crate) fn system_font_not_embedded(family: String, reason: SystemFontSkipReason) -> Self {
        let message = match reason {
            SystemFontSkipReason::RestrictedLicense => format!(
                "system font '{family}' has restricted embedding permissions and was not embedded in this .quire archive; other devices without this font installed will fall back to another font"
            ),
            SystemFontSkipReason::TooLarge => format!(
                "system font '{family}' could not be embedded without exceeding the archive size limit; other devices without this font installed will fall back to another font"
            ),
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::SystemFontNotEmbedded { family, reason }),
            source_file: None,
        }
    }

    pub(crate) fn docx_export_svg_compatibility(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "embedded {count} SVG illustration(s) with raster PNG fallback placeholders for .docx compatibility; Word 2019+, LibreOffice, and Quire use the crisp SVG, while viewers without OOXML SVG support (such as older Word builds, Google Docs, Apple Pages, or Affinity) display the placeholder"
            ),
            detail: Some(WarningDetail::DocxExportSvgCompatibility { count }),
            source_file: None,
        }
    }

    pub(crate) fn export_hidden_images_omitted(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "omitted {count} illustration(s) marked hidden in image settings; enable include_hidden_images to include them"
            ),
            detail: Some(WarningDetail::ExportHiddenImagesOmitted { count }),
            source_file: None,
        }
    }

    pub(crate) fn export_webp_transcoded_to_png(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "transcoded {count} WebP illustration(s) to lossless PNG for .docx compatibility across Word, LibreOffice, and Affinity Publisher"
            ),
            detail: Some(WarningDetail::ExportWebpTranscodedToPng { count }),
            source_file: None,
        }
    }

    pub(crate) fn export_markdown_containers_flattened(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "flattened {count} nested container heading(s) into top-level '#' sections because Markdown ATX headings support a single container tier"
            ),
            detail: Some(WarningDetail::ExportMarkdownContainersFlattened { count }),
            source_file: None,
        }
    }

    pub(crate) fn export_markdown_images_omitted(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "omitted {count} illustration(s) from single-file Markdown export because image bundling is disabled"
            ),
            detail: Some(WarningDetail::ExportMarkdownImagesOmitted { count }),
            source_file: None,
        }
    }

    pub(crate) fn export_image_omitted(asset_id: String, reason: &str) -> Self {
        Self {
            code: WarningCode::DroppedContent,
            message: format!("skipped illustration '{asset_id}' during export ({reason})"),
            detail: Some(WarningDetail::ExportImageOmitted { asset_id }),
            source_file: None,
        }
    }

    pub(crate) fn typst_bundle_font_skipped(family: String, reason: TypstFontSkipReason) -> Self {
        let message = match reason {
            TypstFontSkipReason::LicenseNotEditable => format!(
                "font '{family}' was not bundled in this Typst source archive because its OpenType OS/2 embedding policy does not allow editable redistribution; supply it locally via --font-path"
            ),
            TypstFontSkipReason::SystemFontsExcluded => format!(
                "system font '{family}' was not bundled because include_system_fonts is false; supply it locally via --font-path"
            ),
            TypstFontSkipReason::TooLarge => format!(
                "font '{family}' could not be bundled in this Typst source archive without exceeding the archive size limit; supply it locally via --font-path"
            ),
        };
        Self {
            code: WarningCode::General,
            message,
            detail: Some(WarningDetail::TypstBundleFontSkipped { family, reason }),
            source_file: None,
        }
    }

    pub(crate) fn preset_asset_not_loaded(asset_id: String, role: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "preset artwork '{asset_id}' ({role}) is not loaded in this project's custom assets; cleared to typographic fallback"
            ),
            detail: Some(WarningDetail::PresetAssetNotLoaded { asset_id, role }),
            source_file: None,
        }
    }

    pub(crate) fn preset_asset_hash_mismatch(asset_id: String, role: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "preset artwork '{asset_id}' ({role}) did not match the loaded asset's SHA-256 digest; skipped to avoid binding wrong artwork"
            ),
            detail: Some(WarningDetail::PresetAssetHashMismatch { asset_id, role }),
            source_file: None,
        }
    }

    pub(crate) fn preset_asset_shadowed_by_book(asset_id: String, role: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "preset artwork '{asset_id}' ({role}) matched a custom asset shadowed by a book asset with the same ID; skipped to avoid binding book artwork"
            ),
            detail: Some(WarningDetail::PresetAssetShadowedByBook { asset_id, role }),
            source_file: None,
        }
    }

    pub(crate) fn preset_font_not_loaded(font_family: String) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "preset font '{font_family}' is not currently loaded; add it in Assets or choose another font"
            ),
            detail: Some(WarningDetail::PresetFontNotLoaded { font_family }),
            source_file: None,
        }
    }

    pub(crate) fn preset_newer_version(schema_version: u32, supported_version: u32) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "preset targets schema version {schema_version} (newer than supported version {supported_version}); unknown fields were ignored"
            ),
            detail: Some(WarningDetail::PresetNewerVersion {
                schema_version,
                supported_version,
            }),
            source_file: None,
        }
    }

    pub(crate) fn preset_pdf_typography_skipped() -> Self {
        Self {
            code: WarningCode::General,
            message: "pre-typeset PDF project: applied imposition and paper caliper settings only; typography and layout fields were skipped".into(),
            detail: Some(WarningDetail::PresetPdfTypographySkipped),
            source_file: None,
        }
    }

    pub(crate) fn preset_warnings_omitted(count: usize) -> Self {
        Self {
            code: WarningCode::General,
            message: format!("... and {count} additional preset warning(s) omitted"),
            detail: Some(WarningDetail::PresetWarningsOmitted { count }),
            source_file: None,
        }
    }

    pub(crate) fn split_container_exceeded(
        container_title: String,
        estimated_pages: usize,
        target_pages: usize,
        volume_count: usize,
    ) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "respect_containers: container '{container_title}' (~{estimated_pages} est. pages) exceeded target_pages ({target_pages}) and was split across {volume_count} physical volumes"
            ),
            detail: Some(WarningDetail::SplitContainerExceeded {
                container_title,
                estimated_pages,
                target_pages,
                volume_count,
            }),
            source_file: None,
        }
    }

    pub(crate) fn split_volume_overshoot(
        volume_id: u32,
        estimated_pages: usize,
        target_pages: usize,
    ) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "volume {volume_id} estimated size ({estimated_pages} pages) exceeds target_pages ({target_pages}) by more than 35% (large chapter or container boundary)"
            ),
            detail: Some(WarningDetail::SplitVolumeOvershoot {
                volume_id,
                estimated_pages,
                target_pages,
            }),
            source_file: None,
        }
    }

    pub(crate) fn split_compile_limit_exceeded(
        volume_id: u32,
        estimated_pages: usize,
        words: usize,
        max_pages: usize,
        max_words: usize,
    ) -> Self {
        Self {
            code: WarningCode::General,
            message: format!(
                "volume {volume_id} estimated size ({words} words, ~{estimated_pages} est. pages) exceeds the active compile limit ({max_words} words / {max_pages} pages)"
            ),
            detail: Some(WarningDetail::SplitCompileLimitExceeded {
                volume_id,
                estimated_pages,
                words,
                max_pages,
                max_words,
            }),
            source_file: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::impose::{
        ImpositionSpec, creep_excessive_structured_warning, imposition_plan_structured_warnings,
        plan_signatures_for_document, sheet_orientation_mismatch_structured_warning,
    };
    use crate::model::BlankPlacement;

    #[test]
    fn imposition_emitters_produce_exact_typed_details() {
        let dup_spec = ImpositionSpec {
            page_range: Some("1-4, 3-6".into()),
            custom_signatures: Some(vec![1]),
            ..Default::default()
        };
        let dup_warns = imposition_plan_structured_warnings(20, &dup_spec);
        assert_eq!(dup_warns[0].code, WarningCode::PageRangeApplied);
        assert_eq!(
            dup_warns[0].detail,
            Some(WarningDetail::PageRangeDuplicates {
                duplicate_count: 2,
                sample_pages: vec![3, 4],
            })
        );
        assert_eq!(dup_warns[1].code, WarningCode::CustomSignaturesMismatch);
        assert_eq!(
            dup_warns[1].detail,
            Some(WarningDetail::CustomSignaturesShort {
                requested_sheets: 1,
                needed_sheets: 2,
            })
        );

        let verso_spec = ImpositionSpec {
            blank_placement: BlankPlacement::AllAtFront,
            custom_signatures: Some(vec![3]),
            ..Default::default()
        };
        let verso_plan = plan_signatures_for_document(9, &verso_spec);
        let verso = imposition_plan_structured_warnings(9, &verso_spec)
            .into_iter()
            .find(|w| w.code == WarningCode::LeadingBlanksVersoStart)
            .expect("odd leading blanks");
        assert_eq!(
            verso.detail,
            Some(WarningDetail::LeadingBlanksVersoStart {
                leading_blank_pages: 3,
            })
        );

        let quarto_land = ImpositionSpec {
            format: ImpositionFormat::Quarto,
            sheet_width_mm: 297.0,
            sheet_height_mm: 210.0,
            ..Default::default()
        };
        let orient =
            sheet_orientation_mismatch_structured_warning(&quarto_land, Some((105.0, 148.0)), true)
                .expect(
                    "A4 landscape Quarto with A6 portrait pages shrinks and improves on portrait",
                );
        assert_eq!(
            orient.detail,
            Some(WarningDetail::SheetOrientationMismatch {
                format: ImpositionFormat::Quarto,
                sheet_w_mm: 297.0,
                sheet_h_mm: 210.0,
                page_w_mm: 105.0,
                page_h_mm: 148.0,
            })
        );
        let huge_land = ImpositionSpec {
            format: ImpositionFormat::Quarto,
            sheet_width_mm: 450.0,
            sheet_height_mm: 320.0,
            ..Default::default()
        };
        assert!(
            sheet_orientation_mismatch_structured_warning(&huge_land, Some((105.0, 148.0)), true)
                .is_none(),
            "landscape sheet where pages already fit 1:1 must not warn"
        );

        let creep_spec = ImpositionSpec {
            creep_mm: 6.5,
            ..Default::default()
        };
        let creep = creep_excessive_structured_warning(&creep_spec, 0.105, &verso_plan, 8.0)
            .expect("excessive creep");
        assert_eq!(
            creep.detail,
            Some(WarningDetail::CreepExcessive {
                creep_mm: 6.5,
                margin_inner_mm: 8.0,
            })
        );

        // Negative zero must never format as "-0.0 mm".
        let neg_zero = StructuredWarning::inner_gutter_narrow(-0.0, 20.0, 10.0);
        assert!(
            !neg_zero.message.contains("-0.0"),
            "negative zero leaked into message: {}",
            neg_zero.message
        );
    }

    #[test]
    fn import_image_warning_details_preserve_legacy_epub_wire_aliases() {
        let legacy_remote: WarningDetail = serde_json::from_str(
            r#"{"kind":"epub_remote_image_omitted","path":"ch1.xhtml","url":"https://example.test/a.png"}"#,
        )
        .expect("legacy epub_remote_image_omitted alias must deserialize");
        assert_eq!(
            legacy_remote,
            WarningDetail::ImportRemoteImageOmitted {
                path: "ch1.xhtml".into(),
                url: "https://example.test/a.png".into(),
            }
        );
        let wire_remote = serde_json::to_string(&legacy_remote).unwrap();
        assert!(wire_remote.contains(r#""kind":"import_remote_image_omitted""#));

        let legacy_missing: WarningDetail = serde_json::from_str(
            r#"{"kind":"epub_missing_image","path":"ch1.xhtml","image_path":"img/a.png"}"#,
        )
        .expect("legacy epub_missing_image alias must deserialize");
        assert_eq!(
            legacy_missing,
            WarningDetail::ImportMissingImage {
                path: "ch1.xhtml".into(),
                image_path: "img/a.png".into(),
            }
        );
        let wire_missing = serde_json::to_string(&legacy_missing).unwrap();
        assert!(wire_missing.contains(r#""kind":"import_missing_image""#));

        // Core diagnostic prose must never name a UI surface (W4C-16).
        let local_img = StructuredWarning::markdown_local_image_omitted("plate.png".into());
        assert!(!local_img.message.contains("Illustrations Studio"));

        let legacy_dup: WarningDetail = serde_json::from_str(
            r#"{"kind":"epub_duplicate_archive_entry","entry":"OEBPS/ch1.xhtml"}"#,
        )
        .expect("legacy epub_duplicate_archive_entry alias must deserialize");
        assert_eq!(
            legacy_dup,
            WarningDetail::ArchiveDuplicateEntry {
                entry: "OEBPS/ch1.xhtml".into(),
            }
        );
        let wire_dup = serde_json::to_string(&legacy_dup).unwrap();
        assert!(wire_dup.contains(r#""kind":"archive_duplicate_entry""#));

        // Mirror parity test: every import-emitted `WarningDetail` variant must round-trip cleanly
        // through `Work`'s zero-Value/zero-Content lenient deserializer (`model/work.rs`).
        let all_import_details = vec![
            WarningDetail::EpubDrmDetected,
            WarningDetail::ArchiveDuplicateEntry {
                entry: "OEBPS/ch1.xhtml".into(),
            },
            WarningDetail::EpubLegacyEncoding {
                path: "ch1.xhtml".into(),
            },
            WarningDetail::EpubDuplicateSpineItem { idref: "c1".into() },
            WarningDetail::EpubMissingSpineFile {
                path: "missing.xhtml".into(),
            },
            WarningDetail::EpubUnknownSpineIdref {
                idref: "ghost".into(),
            },
            WarningDetail::EpubLanguageMismatch {
                opf_lang: "en".into(),
                xhtml_lang: "fr".into(),
            },
            WarningDetail::EpubRtlDirectionConflict,
            WarningDetail::EpubStructurePolicyIgnored,
            WarningDetail::EpubStructurePolicyWithoutToc,
            WarningDetail::HtmlStructurePolicyIgnored,
            WarningDetail::EpubNavigationListsSkipped,
            WarningDetail::EpubTitleTruncated {
                original_len: 600,
                max_len: 500,
            },
            WarningDetail::EpubUnrecognizedDirection {
                value: "sideways".into(),
            },
            WarningDetail::EpubUnrecognizedWritingMode {
                value: "vertical-lr".into(),
            },
            WarningDetail::EpubMalformedDataImage {
                path: "ch1.md".into(),
            },
            WarningDetail::ImportRemoteImageOmitted {
                path: "ch1.md".into(),
                url: "https://example.test/a.png".into(),
            },
            WarningDetail::ImportMissingImage {
                path: "ch1.html".into(),
                image_path: "./img.png".into(),
            },
            WarningDetail::MarkdownLocalImageOmitted {
                path: "./plate.png".into(),
            },
            WarningDetail::MarkdownLinksStripped { count: 4 },
            WarningDetail::MarkdownNestedListsFlattened { count: 2 },
            WarningDetail::MarkdownCodeBlocksFlattened { count: 1 },
            WarningDetail::ImportPreformattedBlocksFlattened { count: 2 },
            WarningDetail::MarkdownStrikethroughFlattened { count: 3 },
            WarningDetail::MarkdownUnresolvedFootnote {
                label: "fn1".into(),
            },
            WarningDetail::MarkdownMalformedFrontmatter,
            WarningDetail::MarkdownComplexTableTruncated {
                original_columns: 100,
                max_columns: 64,
            },
            WarningDetail::DocxTrackChangesResolved {
                insertions: 3,
                deletions: 2,
            },
            WarningDetail::DocxCommentsOmitted { count: 4 },
            WarningDetail::DocxHeadersFootersOmitted { count: 2 },
            WarningDetail::DocxFieldsOmitted { count: 3 },
            WarningDetail::DocxFieldsFlattened { count: 5 },
            WarningDetail::DocxLinksStripped { count: 6 },
            WarningDetail::DocxHiddenTextOmitted { count: 1 },
            WarningDetail::DocxDropCapsFlattened { count: 2 },
            WarningDetail::DocxBidiOverridesFlattened { count: 1 },
            WarningDetail::DocxTextCasingFlattened { count: 3 },
            WarningDetail::DocxSymbolsOmitted { count: 2 },
            WarningDetail::DocxTextBoxesDropped { count: 1 },
            WarningDetail::DocxShapesOmitted { count: 2 },
            WarningDetail::DocxEquationsFlattened { count: 1 },
            WarningDetail::DocxFloatingImagesInlined { count: 2 },
            WarningDetail::DocxUnsupportedMedia {
                formats: "EMF, WMF".into(),
                count: 2,
            },
            WarningDetail::DocxComplexTablesSimplified { count: 1 },
            WarningDetail::DocxNestedListsFlattened { count: 4 },
            WarningDetail::DocxStrikethroughFlattened { count: 2 },
            WarningDetail::DocxMacrosIgnored,
            WarningDetail::DocxExportSvgCompatibility { count: 2 },
            WarningDetail::ExportHiddenImagesOmitted { count: 3 },
            WarningDetail::ExportWebpTranscodedToPng { count: 1 },
            WarningDetail::ExportMarkdownContainersFlattened { count: 2 },
            WarningDetail::ExportMarkdownImagesOmitted { count: 4 },
            WarningDetail::ExportImageOmitted {
                asset_id: "missing.png".into(),
            },
            WarningDetail::TypstBundleFontSkipped {
                family: "Sample Display".into(),
                reason: TypstFontSkipReason::LicenseNotEditable,
            },
            WarningDetail::PresetAssetNotLoaded {
                asset_id: "ornaments/fleur.svg".into(),
                role: "scene_break".into(),
            },
            WarningDetail::PresetAssetHashMismatch {
                asset_id: "ornaments/fleur.svg".into(),
                role: "chapter_heading_ornament".into(),
            },
            WarningDetail::PresetAssetShadowedByBook {
                asset_id: "ornaments/fleur.svg".into(),
                role: "scene_break".into(),
            },
            WarningDetail::PresetFontNotLoaded {
                font_family: "EB Garamond".into(),
            },
            WarningDetail::PresetNewerVersion {
                schema_version: 99,
                supported_version: 1,
            },
            WarningDetail::PresetPdfTypographySkipped,
            WarningDetail::PresetWarningsOmitted { count: 7 },
            WarningDetail::CombineLanguageMismatch {
                primary_lang: "en".into(),
                other_lang: "fr".into(),
            },
            WarningDetail::CombineDirectionMismatch,
            WarningDetail::UndoBudgetExceeded,
            WarningDetail::ImportNoHeadingsSingleChapter {
                format: SourceFormat::Html,
            },
            WarningDetail::ImportStructureSummary {
                format: SourceFormat::Markdown,
                split_rule: ImportSplitRule::MarkdownPartsAndChapters,
                part_count: 2,
                chapter_count: 8,
            },
            WarningDetail::ImportUntitledHeadings {
                untitled_chapters: 3,
                untitled_parts: 1,
            },
            WarningDetail::EpubRemoteSpineItemOmitted {
                idref: "ext".into(),
                url: "https://example.test/ext.xhtml".into(),
            },
            WarningDetail::EpubComplexCssBudgetReached {
                path: "ch1.xhtml".into(),
            },
            WarningDetail::EpubCssRuleLimitReached {
                path: "style.css".into(),
            },
            WarningDetail::EpubWarningsOmitted { count: 12 },
            WarningDetail::VerticalWritingFallback { right_bound: true },
            WarningDetail::SourcePdfDamaged {
                page: Some(3),
                missing_pages: None,
            },
        ];
        // Kinds a compile, imposition, edit, export, or structure report rebuilds on demand and a
        // `Work` never stores. `mixed_page_sizes` is stored but rebuilt from the PDF on load.
        const NOT_STORED: &[&str] = &[
            "body_script_direction_mismatch",
            "book_cjk_default_ltr",
            "book_rtl_direction_mismatch",
            "book_rtl_text_direction_mismatch",
            "chapter_heading_font_fallback",
            "chapter_heading_font_missing_glyphs",
            "collation_marks_dense",
            "creep_excessive",
            "custom_signatures_extra",
            "custom_signatures_short",
            "drop_cap_cursive_skipped",
            "drop_cap_font_fallback",
            "dropped_content",
            "edit_caption_hidden",
            "edit_caption_masked",
            "edit_fallback_plain",
            "edit_lost_footnotes",
            "edit_lost_formatting",
            "edit_lost_ruby",
            "font_fallback",
            "font_missing_style_face",
            "inner_gutter_narrow",
            "leading_blanks_verso_start",
            "line_overflow",
            "line_overflow_summary",
            "missing_glyphs",
            "mixed_page_sizes",
            "nudge_same_page_skipped",
            "outer_margins_narrow",
            "page_range_duplicates",
            "page_range_invalid",
            "pages_scaled_down",
            "plate_caption_long",
            "sheet_orientation_mismatch",
            "source_pdf_undecodable_streams",
            "source_pdf_unflattened_annotations",
            "spine_thick",
            "split_compile_limit_exceeded",
            "split_container_exceeded",
            "split_volume_overshoot",
            "static_index_pages",
            "svg_ignores_raster_settings",
            "system_font_not_embedded",
            "text_page_direction_mismatch",
            "trim_marks_suppressed",
            "unassigned_chapters",
            "unreadable_image",
            "unreadable_layout_asset",
        ];
        // serde lists every kind (and alias) in its unknown-variant error, so a new variant fails
        // here until it is either stored with a sample above or listed in `NOT_STORED`.
        let unknown = serde_json::from_str::<WarningDetail>(r#"{"kind":"?"}"#)
            .unwrap_err()
            .to_string();
        let all_kinds: std::collections::BTreeSet<&str> =
            unknown.split('`').skip(3).step_by(2).collect();
        let mut covered: std::collections::BTreeSet<String> = all_import_details
            .iter()
            .map(|d| {
                serde_json::to_value(d).unwrap()["kind"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        covered.extend(NOT_STORED.iter().map(|k| (*k).to_string()));
        // Legacy wire aliases of stored kinds, checked above.
        covered.extend(
            [
                "epub_duplicate_archive_entry",
                "epub_missing_image",
                "epub_remote_image_omitted",
            ]
            .map(String::from),
        );
        let missing: Vec<&&str> = all_kinds
            .iter()
            .filter(|k| !covered.contains(**k))
            .collect();
        assert!(
            missing.is_empty(),
            "classify these warning kinds: {missing:?}"
        );
        let mut work = crate::model::Work::default();
        for (idx, det) in all_import_details.iter().enumerate() {
            work.structured_import_warnings.push(StructuredWarning::new(
                WarningCode::General,
                format!("warn {idx}"),
                Some(det.clone()),
            ));
        }
        let json = serde_json::to_string(&work).unwrap();
        let roundtripped: crate::model::Work = serde_json::from_str(&json).unwrap();
        let got: Vec<Option<WarningDetail>> = roundtripped
            .structured_import_warnings
            .into_iter()
            .map(|w| w.detail)
            .collect();
        let expected: Vec<Option<WarningDetail>> =
            all_import_details.into_iter().map(Some).collect();
        assert_eq!(got, expected);
    }
}

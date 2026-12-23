use serde::{Deserialize, Serialize};

use crate::images::ImageRole;
use crate::importer::StructurePolicy;
use crate::model::{
    AddedPageKind, ImpositionFormat, ImpositionSpec, NumericBound, PageDirection, PhysicalBook,
    SourceFormat, TextDirection, is_cjk_traditionally_vertical_language, is_rtl_language,
};

/// Machine-readable warning classification emitted alongside human-readable warning strings
/// so the Studio UI and MCP agents can route fixes and i18n without fragile English regexes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WarningCode {
    TrimMarksSuppressed,
    MixedSizeMarksSuppressed,
    SpineBoundsSuppressed,
    /// The print offsets push marks past the sheet edge on the front, the back or both.
    BackMarksClipped,
    SewingTapeIgnored,
    PageSidesSwapped,
    CreepLimited,
    CreepClipsPage,
    /// The print offsets push a page past the sheet edge on the front, the back or both.
    BackPageClipped,
    SewingMarksSuppressed,
    PagesScaledDown,
    InnerGutterNarrow,
    OuterMarginsNarrow,
    NarrowTextColumn,
    MarginsHeldForText,
    MissingGlyphs,
    CreepExcessive,
    PageRangeApplied,
    PageRangeInvalid,
    CustomSignaturesMismatch,
    UniformSignaturePadding,
    EmptySignaturePass,
    SheetOrientationMismatch,
    CalibrationSheetTurned,
    /// The book's printer position was never checked with the calibration sheet.
    PrinterNotChecked,
    SpineThick,
    CollationMarksDense,
    CollationMarksObscured,
    VerticalWritingFallback,
    StaticIndexPages,
    LineOverflow,
    TextOutsideTrim,
    ChapterFolioOverlap,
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

/// The printed faces of a sheet a placement warning concerns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ClipSide {
    Front,
    #[default]
    Back,
    Both,
}

impl ClipSide {
    pub(crate) fn of(front: bool, back: bool) -> Option<Self> {
        match (front, back) {
            (true, true) => Some(Self::Both),
            (true, false) => Some(Self::Front),
            (false, true) => Some(Self::Back),
            (false, false) => None,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Back => "back",
            Self::Both => "front and back",
        }
    }
}

/// An imposition field that moves a printed side, named as in the spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub enum ImpositionShiftField {
    #[serde(rename = "print_offset_x_mm")]
    PrintOffsetX,
    #[serde(rename = "print_offset_y_mm")]
    PrintOffsetY,
    #[serde(rename = "back_offset_x_mm")]
    BackOffsetX,
    #[serde(rename = "back_offset_y_mm")]
    BackOffsetY,
}

impl ImpositionShiftField {
    /// The fields whose move toward zero shrinks a clip, given the axes
    /// `[horizontal, vertical]` each face is clipped on. A front moves by the
    /// print correction alone, so a nonzero one helps. A back moves by
    /// `side_offset_mm(true)`, so a field helps when its value pushes that
    /// translation the same way. A field at zero is never named.
    pub(crate) fn reducing(spec: &ImpositionSpec, front: [bool; 2], back: [bool; 2]) -> Vec<Self> {
        let (ux, uy) = spec.side_offset_mm(true);
        let same_way = |value: f64, moved: f64| value * moved > 0.0;
        let candidates = [
            (
                Self::PrintOffsetX,
                front[0] && spec.print_offset_x_mm != 0.0,
                back[0] && same_way(-spec.print_offset_x_mm, ux),
            ),
            (
                Self::PrintOffsetY,
                front[1] && spec.print_offset_y_mm != 0.0,
                back[1] && same_way(spec.print_offset_y_mm, uy),
            ),
            (
                Self::BackOffsetX,
                false,
                back[0] && same_way(spec.back_offset_x_mm, ux),
            ),
            (
                Self::BackOffsetY,
                false,
                back[1] && same_way(spec.back_offset_y_mm, uy),
            ),
        ];
        candidates
            .into_iter()
            .filter_map(|(field, front, back)| (front || back).then_some(field))
            .collect()
    }

    fn words(self) -> &'static str {
        match self {
            Self::PrintOffsetX => "image shift X",
            Self::PrintOffsetY => "image shift Y",
            Self::BackOffsetX => "back X offset",
            Self::BackOffsetY => "back Y offset",
        }
    }
}

/// The English advice for a clip, naming the fields that shrink it.
fn shift_fix_words(fields: &[ImpositionShiftField]) -> String {
    if fields.is_empty() {
        return "Reduce the print offsets.".into();
    }
    let names: Vec<_> = fields.iter().map(|f| f.words()).collect();
    format!("Move {} toward 0.", names.join(" or "))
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
    /// The `!` entries exclude every selected page.
    Empty,
}

/// Why a referenced native system font was skipped instead of embedded into a `.quire` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SystemFontSkipReason {
    RestrictedLicense,
    TooLarge,
}

/// Why a referenced font family was skipped instead of bundled into a Typst source `.zip` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TypstFontSkipReason {
    LicenseNotEditable,
    SystemFontsExcluded,
    TooLarge,
}

/// Structural chapter-splitting rule selected during manuscript import.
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

/// The tightest printed fold on one affected signature. Page and signature are one-based.
/// `uses_outer` indicates that the page selection put the original fore-edge against the fold.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SignatureMargin {
    pub signature: usize,
    pub page: usize,
    pub inner_mm: f64,
    pub uses_outer: bool,
}

/// Structured payload attached to a [`StructuredWarning`] so adapters and the Studio UI can
/// render localized messages with locale-formatted numbers without parsing English prose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WarningDetail {
    TrimMarksSuppressed,
    MixedSizeMarksSuppressed {
        trim: bool,
        spine: bool,
    },
    SpineBoundsSuppressed {
        head: bool,
        tail: bool,
    },
    BackPageClipped {
        // Older payloads only described backs.
        #[serde(default)]
        side: ClipSide,
        horizontal: bool,
        vertical: bool,
        hidden_signatures: Vec<usize>,
        /// The fields to move toward zero to shrink the clip. Older payloads leave it empty.
        #[serde(default)]
        fields: Vec<ImpositionShiftField>,
        /// Only the page box is known, not where the page prints (an imported PDF, or a book
        /// not yet typeset). Its blank margins usually take the clip, so unless a whole page
        /// is hidden the warning is a note. Older payloads count.
        #[serde(default)]
        ink_unknown: bool,
    },
    CreepClipsPage {
        loss_mm: f64,
        hidden_signatures: Vec<usize>,
    },
    CreepLimited {
        required_mm: f64,
        applied_mm: f64,
    },
    PageSidesSwapped,
    SewingTapeIgnored,
    BackMarksClipped {
        #[serde(default)]
        side: ClipSide,
        fold: bool,
        trim: bool,
        sewing: bool,
        /// Spine ticks and collation bars print only on the outer front.
        #[serde(default)]
        spine_bounds: bool,
        #[serde(default)]
        collation: bool,
        /// The fields to move toward zero to shrink the clip. Older payloads leave it empty.
        #[serde(default)]
        fields: Vec<ImpositionShiftField>,
    },
    SewingMarksSuppressed,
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
    PrintedGutterNarrow {
        inner_mm: f64,
        spine_mm: f64,
        recommended_mm: f64,
        signature_margins: Vec<SignatureMargin>,
    },
    OuterMarginsNarrow {
        outer_mm: f64,
        top_mm: f64,
        bottom_mm: f64,
        min_mm: f64,
    },
    /// The text block is narrower than `min_em` body ems.
    NarrowTextColumn {
        measure_em: f64,
        min_em: f64,
        /// The body size the measure is counted in.
        font_size_pt: f64,
        /// About how many letters a line holds, at `LETTERS_PER_EM`.
        letters: u32,
    },
    /// A Fit page keeps these margins below the proportions they were set in, to leave the text
    /// block its smallest size.
    MarginsHeldForText {
        horizontal: bool,
        vertical: bool,
        /// The text block size the held margins leave.
        text_mm: f64,
    },
    MissingGlyphs {
        distinct_count: usize,
        samples: String,
    },
    FallbackFontUsed {
        family: String,
        sample: String,
    },
    FontFallback {
        requested_font: String,
        loaded_fonts: String,
    },
    BodyFontNoCoverage {
        font_family: String,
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
    MonospaceFontFallback {
        requested_font: String,
    },
    MonospaceFontMissingGlyphs {
        font_family: String,
        count: usize,
        samples: String,
    },
    MonospaceFontNotFixedPitch {
        font_family: String,
    },
    PreformattedWithoutMonospaceFont,
    PreformattedLinesExceedMeasure {
        count: usize,
        widest_mm: f64,
        measure_mm: f64,
        /// Text from the widest affected line on the reported page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        sample: Option<String>,
    },
    RunningHeadTruncated {
        count: usize,
        sample: String,
    },
    DrawnSmallCaps {
        font_family: String,
    },
    ChapterTitleExceedsSink {
        count: usize,
        sample_title: String,
        title_height_mm: f64,
        sink_mm: f64,
    },
    ChapterLeadingLimited {
        node_id: u32,
        requested_pt: f64,
        effective_pt: f64,
    },
    HeadingOrnamentNotFaded {
        role: ImageRole,
        asset_id: String,
    },
    PresetUnknownEnumValue {
        field: String,
        value: String,
    },
    DropCapSkipped {
        node_id: u32,
        asset_id: String,
    },
    DropCapCursiveSkipped,
    VerseParagraphsSet {
        count: usize,
    },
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
    /// A preview of stock outside the thickness range a book can store.
    CaliperPreviewOnly {
        caliper_mm: f64,
        min_mm: f64,
        max_mm: f64,
    },
    PageRangeDuplicates {
        duplicate_count: usize,
        sample_pages: Vec<usize>,
    },
    PageRangeSelection {
        selected_pages: usize,
        total_pages: usize,
        reordered: bool,
        #[serde(default)]
        only_blank: bool,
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
    UniformSignaturePadding {
        extra_sheets: usize,
        extra_blank_pages: usize,
    },
    EmptySignaturePass {
        signature: usize,
        backs_only: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        additional_signatures: Vec<usize>,
    },
    BlankSignatureSelection {
        signatures: Vec<usize>,
    },
    SheetOrientationMismatch {
        format: ImpositionFormat,
        sheet_w_mm: f64,
        sheet_h_mm: f64,
        page_w_mm: f64,
        page_h_mm: f64,
    },
    /// The sheet turned away from the orientation its printer corrections were measured on.
    CalibrationSheetTurned {
        calibrated_portrait: bool,
    },
    /// The printer position was never checked, so the print may land off the middle of the
    /// paper and the back may not line up with the front.
    PrinterNotChecked,
    SpineThick {
        spine_mm: f64,
        limit_mm: f64,
        is_pdf: bool,
    },
    PrintedSpineThick {
        spine_mm: f64,
        limit_mm: f64,
        is_pdf: bool,
    },
    CollationMarksDense {
        signatures: usize,
        threshold: usize,
    },
    CollationMarksObscured {
        signatures: Vec<usize>,
    },
    VerticalWritingFallback {
        right_bound: bool,
    },
    LongWord {
        node_id: u32,
        block_index: usize,
        sample: String,
    },
    MissingSpace {
        node_id: u32,
        block_index: usize,
        sample: String,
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
    TextOutsideTrim {
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
    },
    ChapterFolioOverlap {
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
    },
    /// The text of an added page runs past the top or bottom of its text area, into the
    /// margin, while staying inside the trim (past the trim it is `TextOutsideTrim` instead).
    /// `sample` is the first line outside the text area; `added_page_id` names the page in
    /// `LayoutSpec::added_pages`. `signatures` lists the printed signatures that hold the page.
    AddedPageTextOverflow {
        added_page_id: String,
        page_kind: AddedPageKind,
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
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
    SourcePdfFormAppearance {
        page: usize,
        count: usize,
    },
    SourcePdfUnknownFilter {
        page: usize,
    },
    SourcePdfRecoveredStreams {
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
    /// Text after an HTML element whose content is raw text (`script`, `style`, `title`,
    /// `noscript`) and whose end tag is missing: the element hid `words` words of it.
    ImportTextHiddenByUnclosedTag {
        path: String,
        element: String,
        words: usize,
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
    /// No longer emitted (fenced code imports as preformatted text); older archives carry it.
    MarkdownCodeBlocksFlattened {
        count: usize,
    },
    /// No longer emitted (`<pre>` imports as preformatted text); older archives carry it.
    ImportPreformattedBlocksFlattened {
        count: usize,
    },
    /// Images that stood inside a sentence and were placed below its text.
    ImportInlineImagesMoved {
        count: usize,
    },
    /// Notes without note markup that print as footnotes on the evidence of their class, their
    /// place, or their links.
    ImportNotesInferred {
        count: usize,
    },
    /// "Notes" headings and sections left out because their notes all print as footnotes.
    ImportEmptiedNotesRemoved {
        count: usize,
    },
    /// Notes that a reference names and that stayed regular text because they hold an image, a
    /// table, a heading, or preformatted text.
    ImportRichNotesKept {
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
    /// A footnote or endnote reference whose note the document lacks, or that names none (`id` is
    /// `None`).
    DocxUnresolvedNote {
        endnote: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        id: Option<String>,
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
    ExportMarkdownPreformattedFlattened {
        count: usize,
    },
    ExportMarkdownAlignmentDropped {
        count: usize,
    },
    ExportMarkdownListNumberingDropped {
        count: usize,
    },
    ExportMarkdownTableHeaderAdded {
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
    /// The book was saved by a later release (`found`) than this one (`supported`). Settings that
    /// release added are not read, so saving here drops them.
    ArchiveNewerVersion {
        found: String,
        supported: String,
    },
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
    /// A chapter's first paragraph repeated its `title` word for word and was removed, so the
    /// title is not printed twice.
    ImportTitleParagraphRemoved {
        title: String,
    },
    /// The chosen `policy` splits at a level the source has nothing at. It was kept as chosen.
    /// `present_levels` are the levels the source has, in order: heading levels, or
    /// contents-list levels in an EPUB.
    ImportPolicyLevelsMissing {
        format: SourceFormat,
        policy: StructurePolicy,
        present_levels: Vec<u8>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        text_rtl: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        page_rtl: Option<bool>,
    },
    /// Older compile reports warned separately about text flow.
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
    FallbackFontsNotEmbedded,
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
    /// Draft-wide change in printed copies of user-added book pages.
    SplitAddedPagesChanged {
        removed: usize,
        added: usize,
    },
    BookPrintSelectionReset {
        volume_id: u32,
        page_range: bool,
        custom_signatures: bool,
    },
    SplitCompileLimitExceeded {
        volume_id: u32,
        estimated_pages: usize,
        words: usize,
        max_pages: usize,
        max_words: usize,
    },
}

impl WarningDetail {
    /// Whether the warning only records a decision an import or export made, with nothing for the
    /// user to fix. Surfaces list these notes beside the warnings but never count them as
    /// warnings. The match names every kind, so a new kind needs a decision here.
    pub fn is_informational(&self) -> bool {
        match self {
            Self::FallbackFontUsed { .. }
            | Self::EpubNavigationListsSkipped
            | Self::DocxMacrosIgnored
            | Self::ExportWebpTranscodedToPng { .. }
            | Self::ImportStructureSummary { .. }
            | Self::ImportTitleParagraphRemoved { .. }
            | Self::ImportNotesInferred { .. }
            | Self::ImportEmptiedNotesRemoved { .. }
            | Self::VerseParagraphsSet { .. }
            | Self::PreformattedWithoutMonospaceFont
            | Self::DrawnSmallCaps { .. } => true,
            Self::BackPageClipped {
                ink_unknown,
                hidden_signatures,
                ..
            } => *ink_unknown && hidden_signatures.is_empty(),
            Self::TrimMarksSuppressed
            | Self::MixedSizeMarksSuppressed { .. }
            | Self::SpineBoundsSuppressed { .. }
            | Self::CreepClipsPage { .. }
            | Self::CreepLimited { .. }
            | Self::PageSidesSwapped
            | Self::SewingTapeIgnored
            | Self::BackMarksClipped { .. }
            | Self::SewingMarksSuppressed
            | Self::PagesScaledDown { .. }
            | Self::InnerGutterNarrow { .. }
            | Self::PrintedGutterNarrow { .. }
            | Self::OuterMarginsNarrow { .. }
            | Self::NarrowTextColumn { .. }
            | Self::MarginsHeldForText { .. }
            | Self::MissingGlyphs { .. }
            | Self::FontFallback { .. }
            | Self::BodyFontNoCoverage { .. }
            | Self::ChapterHeadingFontFallback { .. }
            | Self::ChapterHeadingFontMissingGlyphs { .. }
            | Self::DropCapFontFallback { .. }
            | Self::MonospaceFontFallback { .. }
            | Self::MonospaceFontMissingGlyphs { .. }
            | Self::MonospaceFontNotFixedPitch { .. }
            | Self::PreformattedLinesExceedMeasure { .. }
            | Self::RunningHeadTruncated { .. }
            | Self::ChapterTitleExceedsSink { .. }
            | Self::ChapterLeadingLimited { .. }
            | Self::HeadingOrnamentNotFaded { .. }
            | Self::PresetUnknownEnumValue { .. }
            | Self::DropCapSkipped { .. }
            | Self::DropCapCursiveSkipped
            | Self::FontMissingStyleFace { .. }
            | Self::UnreadableLayoutAsset { .. }
            | Self::CreepExcessive { .. }
            | Self::CaliperPreviewOnly { .. }
            | Self::PageRangeDuplicates { .. }
            | Self::PageRangeSelection { .. }
            | Self::PageRangeInvalid { .. }
            | Self::CustomSignaturesShort { .. }
            | Self::CustomSignaturesExtra { .. }
            | Self::UniformSignaturePadding { .. }
            | Self::EmptySignaturePass { .. }
            | Self::BlankSignatureSelection { .. }
            | Self::SheetOrientationMismatch { .. }
            | Self::CalibrationSheetTurned { .. }
            | Self::PrinterNotChecked
            | Self::SpineThick { .. }
            | Self::PrintedSpineThick { .. }
            | Self::CollationMarksDense { .. }
            | Self::CollationMarksObscured { .. }
            | Self::VerticalWritingFallback { .. }
            | Self::LongWord { .. }
            | Self::MissingSpace { .. }
            | Self::StaticIndexPages { .. }
            | Self::LineOverflow { .. }
            | Self::TextOutsideTrim { .. }
            | Self::ChapterFolioOverlap { .. }
            | Self::AddedPageTextOverflow { .. }
            | Self::LineOverflowSummary { .. }
            | Self::SourcePdfDamaged { .. }
            | Self::SourcePdfUnflattenedAnnotations { .. }
            | Self::SourcePdfFormAppearance { .. }
            | Self::SourcePdfUnknownFilter { .. }
            | Self::SourcePdfRecoveredStreams { .. }
            | Self::SourcePdfUndecodableStreams { .. }
            | Self::MixedPageSizes { .. }
            | Self::DroppedContent { .. }
            | Self::EpubDrmDetected
            | Self::ArchiveDuplicateEntry { .. }
            | Self::EpubLegacyEncoding { .. }
            | Self::EpubDuplicateSpineItem { .. }
            | Self::EpubMissingSpineFile { .. }
            | Self::EpubUnknownSpineIdref { .. }
            | Self::EpubLanguageMismatch { .. }
            | Self::EpubRtlDirectionConflict
            | Self::EpubStructurePolicyIgnored
            | Self::EpubStructurePolicyWithoutToc
            | Self::HtmlStructurePolicyIgnored
            | Self::EpubTitleTruncated { .. }
            | Self::EpubUnrecognizedDirection { .. }
            | Self::EpubUnrecognizedWritingMode { .. }
            | Self::EpubMalformedDataImage { .. }
            | Self::ImportTextHiddenByUnclosedTag { .. }
            | Self::ImportRemoteImageOmitted { .. }
            | Self::ImportMissingImage { .. }
            | Self::MarkdownLocalImageOmitted { .. }
            | Self::MarkdownLinksStripped { .. }
            | Self::MarkdownNestedListsFlattened { .. }
            | Self::MarkdownCodeBlocksFlattened { .. }
            | Self::ImportPreformattedBlocksFlattened { .. }
            | Self::ImportInlineImagesMoved { .. }
            | Self::ImportRichNotesKept { .. }
            | Self::MarkdownStrikethroughFlattened { .. }
            | Self::MarkdownUnresolvedFootnote { .. }
            | Self::MarkdownMalformedFrontmatter
            | Self::MarkdownComplexTableTruncated { .. }
            | Self::DocxUnresolvedNote { .. }
            | Self::DocxTrackChangesResolved { .. }
            | Self::DocxCommentsOmitted { .. }
            | Self::DocxHeadersFootersOmitted { .. }
            | Self::DocxFieldsOmitted { .. }
            | Self::DocxFieldsFlattened { .. }
            | Self::DocxLinksStripped { .. }
            | Self::DocxHiddenTextOmitted { .. }
            | Self::DocxDropCapsFlattened { .. }
            | Self::DocxBidiOverridesFlattened { .. }
            | Self::DocxTextCasingFlattened { .. }
            | Self::DocxSymbolsOmitted { .. }
            | Self::DocxTextBoxesDropped { .. }
            | Self::DocxShapesOmitted { .. }
            | Self::DocxEquationsFlattened { .. }
            | Self::DocxFloatingImagesInlined { .. }
            | Self::DocxUnsupportedMedia { .. }
            | Self::DocxComplexTablesSimplified { .. }
            | Self::DocxNestedListsFlattened { .. }
            | Self::DocxStrikethroughFlattened { .. }
            | Self::DocxExportSvgCompatibility { .. }
            | Self::ExportHiddenImagesOmitted { .. }
            | Self::ExportMarkdownContainersFlattened { .. }
            | Self::ExportMarkdownImagesOmitted { .. }
            | Self::ExportMarkdownPreformattedFlattened { .. }
            | Self::ExportMarkdownAlignmentDropped { .. }
            | Self::ExportMarkdownListNumberingDropped { .. }
            | Self::ExportMarkdownTableHeaderAdded { .. }
            | Self::ExportImageOmitted { .. }
            | Self::TypstBundleFontSkipped { .. }
            | Self::PresetAssetNotLoaded { .. }
            | Self::PresetAssetHashMismatch { .. }
            | Self::PresetAssetShadowedByBook { .. }
            | Self::PresetFontNotLoaded { .. }
            | Self::PresetNewerVersion { .. }
            | Self::PresetPdfTypographySkipped
            | Self::PresetWarningsOmitted { .. }
            | Self::CombineLanguageMismatch { .. }
            | Self::CombineDirectionMismatch
            | Self::UndoBudgetExceeded
            | Self::ArchiveNewerVersion { .. }
            | Self::EditFallbackPlain
            | Self::EditLostRuby { .. }
            | Self::EditLostFootnotes { .. }
            | Self::EditLostFormatting { .. }
            | Self::EditCaptionMasked { .. }
            | Self::EditCaptionHidden { .. }
            | Self::ImportNoHeadingsSingleChapter { .. }
            | Self::ImportUntitledHeadings { .. }
            | Self::ImportPolicyLevelsMissing { .. }
            | Self::EpubRemoteSpineItemOmitted { .. }
            | Self::EpubComplexCssBudgetReached { .. }
            | Self::EpubCssRuleLimitReached { .. }
            | Self::EpubWarningsOmitted { .. }
            | Self::BookRtlDirectionMismatch { .. }
            | Self::BookRtlTextDirectionMismatch { .. }
            | Self::BodyScriptDirectionMismatch { .. }
            | Self::TextPageDirectionMismatch { .. }
            | Self::BookCjkDefaultLtr { .. }
            | Self::PlateCaptionLong { .. }
            | Self::UnreadableImage { .. }
            | Self::SvgIgnoresRasterSettings { .. }
            | Self::UnassignedChapters { .. }
            | Self::NudgeSamePageSkipped { .. }
            | Self::FallbackFontsNotEmbedded
            | Self::SystemFontNotEmbedded { .. }
            | Self::SplitContainerExceeded { .. }
            | Self::SplitVolumeOvershoot { .. }
            | Self::SplitAddedPagesChanged { .. }
            | Self::BookPrintSelectionReset { .. }
            | Self::SplitCompileLimitExceeded { .. } => false,
        }
    }
}

/// A top-level manuscript block, numbered from zero in the full chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct SourceBlock {
    pub node_id: crate::model::NodeId,
    pub block_index: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(from = "StoredStructuredWarning")]
pub struct StructuredWarning {
    pub code: WarningCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub detail: Option<WarningDetail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_file: Option<String>,
    /// Whether the warning only records a decision, with nothing to fix. Derived from the kind
    /// of `detail`: set by every constructor and recomputed when a warning is read back, so a
    /// stored value never decides it.
    informational: bool,
    // One-based page of the reported sample or first affected occurrence, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page: Option<usize>,
    // The block that produced the printed sample, when its source is unambiguous.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_block: Option<SourceBlock>,
}

/// The fields a stored warning is read from; the informational flag is derived, not read.
#[derive(Deserialize)]
struct StoredStructuredWarning {
    code: WarningCode,
    message: String,
    #[serde(default)]
    detail: Option<WarningDetail>,
    #[serde(default)]
    source_file: Option<String>,
    #[serde(default)]
    page: Option<usize>,
    #[serde(default)]
    source_block: Option<SourceBlock>,
}

impl From<StoredStructuredWarning> for StructuredWarning {
    fn from(stored: StoredStructuredWarning) -> Self {
        Self::new(stored.code, stored.message, stored.detail)
            .with_source_file(stored.source_file)
            .on_page(stored.page)
            .with_source_block(stored.source_block)
    }
}

fn round1(v: f64) -> f64 {
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

fn round2(v: f64) -> f64 {
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

// Keep a narrow margin visibly below the recommendation at the displayed precision.
fn gutter_measurements(inner: f64, spine: f64, recommended: f64) -> (f64, f64, f64) {
    let minimum = (recommended * 10.0 - 1e-9).ceil() / 10.0;
    // A PDF MediaBox has less precision than the layout. Ignore sub-micron noise at
    // half-tenths so the same fold rounds identically in the preview and the file.
    let shown = round1((inner * 10_000.0).round() / 10_000.0);
    let available = if inner < recommended && shown >= minimum {
        round1(minimum - 0.1)
    } else {
        shown
    };
    (available, round1(spine), minimum)
}

/// Constructors for core-emitted structured warnings: each producer builds the code, the
/// English message, and the typed detail together at the source.
impl StructuredWarning {
    pub fn new(code: WarningCode, message: String, detail: Option<WarningDetail>) -> Self {
        let page = match &detail {
            Some(
                WarningDetail::LineOverflow { page, .. }
                | WarningDetail::SourcePdfUnflattenedAnnotations { page, .. }
                | WarningDetail::SourcePdfFormAppearance { page, .. }
                | WarningDetail::SourcePdfUnknownFilter { page }
                | WarningDetail::SourcePdfRecoveredStreams { page, .. }
                | WarningDetail::SourcePdfUndecodableStreams { page, .. },
            ) => Some(*page),
            Some(WarningDetail::SourcePdfDamaged { page, .. }) => *page,
            _ => None,
        };
        Self {
            code,
            message,
            page: page.filter(|p| *p > 0),
            informational: detail.as_ref().is_some_and(WarningDetail::is_informational),
            detail,
            source_file: None,
            source_block: None,
        }
    }

    /// The warning only records a decision; see [`WarningDetail::is_informational`].
    pub fn is_informational(&self) -> bool {
        self.informational
    }

    /// One-based signatures where a whole source page falls outside the
    /// printed area. Other signatures can still be reprinted independently.
    pub fn hidden_page_signatures(&self) -> &[usize] {
        match &self.detail {
            Some(
                WarningDetail::BackPageClipped {
                    hidden_signatures, ..
                }
                | WarningDetail::CreepClipsPage {
                    hidden_signatures, ..
                },
            ) => hidden_signatures,
            _ => &[],
        }
    }

    pub(crate) fn on_page(mut self, page: Option<usize>) -> Self {
        self.page = self.page.or(page).filter(|p| *p > 0);
        self
    }

    pub(crate) fn with_source_block(mut self, block: Option<SourceBlock>) -> Self {
        self.source_block = block;
        self
    }

    pub fn with_source_file(mut self, source_file: Option<String>) -> Self {
        self.source_file = source_file;
        self
    }

    pub fn general(message: String) -> Self {
        Self::new(WarningCode::General, message, None)
    }

    pub(crate) fn mixed_size_marks_suppressed(page: usize, trim: bool, spine: bool) -> Self {
        let marks = if trim && spine {
            "Trim marks and spine ticks"
        } else if trim {
            "Trim marks"
        } else {
            "Spine ticks"
        };
        Self::new(
            WarningCode::MixedSizeMarksSuppressed,
            format!(
                "{marks} omitted. Page {page} extends beyond the book's reference trim. Check the cut on a proof before trimming the stack."
            ),
            Some(WarningDetail::MixedSizeMarksSuppressed { trim, spine }),
        )
        .on_page(Some(page))
    }

    pub(crate) fn spine_bounds_suppressed(head: bool, tail: bool) -> Self {
        let missing = if head && tail {
            "either spine tick"
        } else if head {
            "the head spine tick"
        } else {
            "the tail spine tick"
        };
        Self::new(
            WarningCode::SpineBoundsSuppressed,
            format!("No room for {missing}. Increase the sheet margin or sheet size."),
            Some(WarningDetail::SpineBoundsSuppressed { head, tail }),
        )
    }

    pub(crate) fn back_marks_clipped(
        side: ClipSide,
        fold: bool,
        trim: bool,
        sewing: bool,
        spine_bounds: bool,
        collation: bool,
        fields: Vec<ImpositionShiftField>,
    ) -> Self {
        let marks = [
            (fold, "fold"),
            (trim, "trim"),
            (sewing, "sewing"),
            (spine_bounds, "spine tick"),
            (collation, "collation"),
        ]
        .into_iter()
        .filter_map(|(clipped, name)| clipped.then_some(name))
        .collect::<Vec<_>>()
        .join(", ");
        Self::new(
            WarningCode::BackMarksClipped,
            format!(
                "Print offsets clip {} marks ({marks}). {}",
                side.words(),
                shift_fix_words(&fields)
            ),
            Some(WarningDetail::BackMarksClipped {
                side,
                fold,
                trim,
                sewing,
                spine_bounds,
                collation,
                fields,
            }),
        )
    }

    pub(crate) fn back_page_clipped(
        side: ClipSide,
        horizontal: bool,
        vertical: bool,
        hidden_signatures: Vec<usize>,
        fields: Vec<ImpositionShiftField>,
        ink_unknown: bool,
    ) -> Self {
        let effect = if !hidden_signatures.is_empty() {
            "hide an entire page"
        } else {
            "clip a page"
        };
        Self::new(
            WarningCode::BackPageClipped,
            format!(
                "Print offsets {effect} on the {}. {}",
                side.words(),
                shift_fix_words(&fields)
            ),
            Some(WarningDetail::BackPageClipped {
                side,
                horizontal,
                vertical,
                hidden_signatures,
                fields,
                ink_unknown,
            }),
        )
    }

    pub(crate) fn creep_clips_page(loss_mm: f64, hidden_signatures: Vec<usize>) -> Self {
        let rounded = round2(loss_mm);
        // Four decimals keep losses above the 0.001 pt edge tolerance visible in mm.
        let (loss_mm, shown) = if rounded == 0.0 {
            let small = (loss_mm * 10_000.0).round() / 10_000.0;
            (small, small.to_string())
        } else {
            (rounded, format!("{rounded:.2}"))
        };
        Self::new(
            WarningCode::CreepClipsPage,
            if !hidden_signatures.is_empty() {
                "Creep hides an entire page. Reduce creep or use a larger sheet.".into()
            } else {
                format!("Creep cuts {shown} mm from a page at the fold. Check the gutter.")
            },
            Some(WarningDetail::CreepClipsPage {
                loss_mm,
                hidden_signatures,
            }),
        )
    }

    pub(crate) fn creep_limited(required_mm: f64, applied_mm: f64) -> Self {
        let required_mm = round2(required_mm);
        Self::new(
            WarningCode::CreepLimited,
            format!(
                "Automatic creep needs {required_mm:.2} mm but stops at {applied_mm} mm. Use fewer sheets per signature."
            ),
            Some(WarningDetail::CreepLimited {
                required_mm,
                applied_mm,
            }),
        )
    }

    pub(crate) fn page_sides_swapped() -> Self {
        Self::new(
            WarningCode::PageSidesSwapped,
            "The page range puts outside margins at the fold. Check odd and even pages.".into(),
            Some(WarningDetail::PageSidesSwapped),
        )
    }

    pub(crate) fn sewing_tape_ignored() -> Self {
        Self::new(
            WarningCode::SewingTapeIgnored,
            "Two sewing stations leave no space for tapes. Use at least three stations or set tape width to zero.".into(),
            Some(WarningDetail::SewingTapeIgnored),
        )
    }

    pub(crate) fn sewing_marks_suppressed() -> Self {
        Self::new(
            WarningCode::SewingMarksSuppressed,
            "Sewing marks omitted because the holes would overlap. Adjust the end inset, station count or tape width.".into(),
            Some(WarningDetail::SewingMarksSuppressed),
        )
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

    pub fn import_text_hidden_by_unclosed_tag(path: String, element: String, words: usize) -> Self {
        let (count, it) = if words == 1 {
            ("1 word is".to_string(), "it")
        } else {
            (format!("{words} words are"), "them")
        };
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "{count} missing from '{path}': a <{element}> tag before {it} is never closed; close it in the file and import again"
            ),
            Some(WarningDetail::ImportTextHiddenByUnclosedTag {
                path,
                element,
                words,
            }),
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

    pub fn import_rtl_direction_conflict() -> Self {
        Self::new(
            WarningCode::General,
            "the source binds its pages on the left, but its text runs from right to left; the book starts with right-to-left text and right-bound pages".into(),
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
                "{path}: complex CSS selector matching reached safety budget; for the remaining elements, rules that combine classes or name surrounding elements no longer set alignment, italics, or bold, and other styles still apply"
            ),
            Some(WarningDetail::EpubComplexCssBudgetReached { path }),
        )
    }

    pub fn epub_css_rule_limit_reached(path: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{path}: CSS rule limit reached; further stylesheet rules may be skipped, including new properties for selectors already read, so some alignment, italics, or bold may be missing; rules already read and inline styles still apply"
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

    pub fn docx_unresolved_note(path: &str, endnote: bool, id: Option<String>) -> Self {
        let kind = if endnote { "endnote" } else { "footnote" };
        let name = id.as_ref().map(|id| format!(" '{id}'")).unwrap_or_default();
        Self::new(
            WarningCode::General,
            format!("{path}: unresolved {kind} reference{name} was omitted"),
            Some(WarningDetail::DocxUnresolvedNote { endnote, id }),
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

    pub(crate) fn archive_newer_version(found: &str) -> Self {
        let supported = crate::model::QUIRE_VERSION;
        Self::new(
            WarningCode::General,
            format!(
                "book was saved by Quire {found}, newer than this release ({supported}); settings added after {supported} are not kept when it is saved here"
            ),
            Some(WarningDetail::ArchiveNewerVersion {
                found: found.to_string(),
                supported: supported.to_string(),
            }),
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

    pub fn import_policy_levels_missing(
        format: SourceFormat,
        policy: StructurePolicy,
        present_levels: Vec<u8>,
    ) -> Self {
        let rule = match policy {
            StructurePolicy::H1PartsH2Chapters => "level 1 parts, level 2 chapters",
            StructurePolicy::H1Chapters => "level 1 chapters",
            StructurePolicy::H2Chapters => "level 2 chapters",
            StructurePolicy::Auto | StructurePolicy::SingleChapter => "automatic",
        };
        let numbers = present_levels
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let levels = if present_levels.len() == 1 {
            format!("level {numbers}")
        } else {
            format!("levels {numbers}")
        };
        let message = if format == SourceFormat::Epub {
            format!(
                "the chosen heading policy ({rule}) needs a contents-list level the book does not have; its contents list has {levels} only"
            )
        } else {
            format!(
                "the chosen heading policy ({rule}) needs a heading level the file does not have; its headings are at {levels} only"
            )
        };
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::ImportPolicyLevelsMissing {
                format,
                policy,
                present_levels,
            }),
        )
    }

    pub fn import_title_paragraph_removed(title: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "removed the first paragraph of chapter '{title}' because it repeats the chapter title"
            ),
            Some(WarningDetail::ImportTitleParagraphRemoved { title }),
        )
    }

    pub fn import_inline_images_moved(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} image(s) inside sentences were moved below that text; images print on their own line"
            ),
            Some(WarningDetail::ImportInlineImagesMoved { count }),
        )
    }

    pub fn import_notes_inferred(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} note(s) without note markup now print as footnotes, recognized by their class, their place, or their links"
            ),
            Some(WarningDetail::ImportNotesInferred { count }),
        )
    }

    pub fn import_emptied_notes_removed(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} notes heading(s) or section(s) were left out because all of their notes now print as footnotes"
            ),
            Some(WarningDetail::ImportEmptiedNotesRemoved { count }),
        )
    }

    pub fn import_rich_notes_kept(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} note(s) with an image, a table, a heading, or preformatted text were kept as regular text, because a footnote cannot hold that; the reference(s) to them are plain text"
            ),
            Some(WarningDetail::ImportRichNotesKept { count }),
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
        Self::new(
            WarningCode::PagesScaledDown,
            format!(
                "trim size ({page_w_mm:.1}×{page_h_mm:.1} mm) exceeds {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm); imposition will scale pages down instead of printing 1:1"
            ),
            Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: None,
            }),
        )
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
        Self::new(
            WarningCode::PagesScaledDown,
            format!(
                "PDF page size ({page_w_mm:.1}×{page_h_mm:.1} mm) exceeds {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm); imposition will scale pages down instead of printing 1:1"
            ),
            Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: None,
            }),
        )
    }

    pub(crate) fn pages_scaled_down_impose(
        page_w_mm: f64,
        page_h_mm: f64,
        cell_w_mm: f64,
        cell_h_mm: f64,
        format: ImpositionFormat,
        scale_percent: f64,
    ) -> Self {
        let (page_w_mm, page_h_mm, cell_w_mm, cell_h_mm) = (
            round1(page_w_mm),
            round1(page_h_mm),
            round1(cell_w_mm),
            round1(cell_h_mm),
        );
        let percent = if scale_percent < 0.01 {
            "<0.01".to_owned()
        } else {
            format!("{scale_percent:.2}")
        };
        let cell_desc = format.layout().cell_desc_short;
        Self::new(
            WarningCode::PagesScaledDown,
            format!(
                "source pages ({page_w_mm:.1}×{page_h_mm:.1} mm) exceed {cell_desc} ({cell_w_mm:.1}×{cell_h_mm:.1} mm) and were scaled down to {percent}%. Adjust trim or sheet size"
            ),
            Some(WarningDetail::PagesScaledDown {
                page_w_mm,
                page_h_mm,
                cell_w_mm,
                cell_h_mm,
                format: Some(format),
                scale_percent: Some(scale_percent),
            }),
        )
    }

    pub(crate) fn inner_gutter_narrow(inner_mm: f64, spine_mm: f64, recommended_mm: f64) -> Self {
        let (inner_mm, spine_mm, recommended_mm) =
            gutter_measurements(inner_mm, spine_mm, recommended_mm);
        Self::new(
            WarningCode::InnerGutterNarrow,
            format!(
                "Reading pages leave {inner_mm:.1} mm at the fold. Allow at least {recommended_mm:.1} mm for a {spine_mm:.1} mm spine."
            ),
            Some(WarningDetail::InnerGutterNarrow {
                inner_mm,
                spine_mm,
                recommended_mm,
            }),
        )
    }

    pub(crate) fn printed_gutter_narrow(
        inner_mm: f64,
        spine_mm: f64,
        recommended_mm: f64,
        margins: impl Iterator<Item = SignatureMargin>,
    ) -> Self {
        let signature_margins = margins
            .map(|margin| SignatureMargin {
                inner_mm: gutter_measurements(margin.inner_mm.max(0.0), spine_mm, recommended_mm).0,
                ..margin
            })
            .collect();
        let (inner_mm, spine_mm, recommended_mm) =
            gutter_measurements(inner_mm.max(0.0), spine_mm, recommended_mm);
        Self::new(
            WarningCode::InnerGutterNarrow,
            format!(
                "Printed sheets leave as little as {inner_mm:.1} mm at the fold. Allow at least {recommended_mm:.1} mm for a {spine_mm:.1} mm spine."
            ),
            Some(WarningDetail::PrintedGutterNarrow {
                inner_mm,
                spine_mm,
                recommended_mm,
                signature_margins,
            }),
        )
    }

    pub(crate) fn outer_margins_narrow(
        outer_mm: f64,
        top_mm: f64,
        bottom_mm: f64,
        min_mm: f64,
    ) -> Self {
        // Keep the configured values. Callers identify the affected edges by comparing
        // them with the minimum, including an edge less than half a tenth below it.
        Self::new(
            WarningCode::OuterMarginsNarrow,
            format!(
                "Margins below {min_mm} mm risk clipping. Outer {outer_mm} mm, top {top_mm} mm, bottom {bottom_mm} mm."
            ),
            Some(WarningDetail::OuterMarginsNarrow {
                outer_mm,
                top_mm,
                bottom_mm,
                min_mm,
            }),
        )
    }

    pub(crate) fn narrow_text_column(measure_em: f64, min_em: f64, font_size_pt: f64) -> Self {
        let letters = (measure_em * crate::policy::LETTERS_PER_EM)
            .round()
            .max(0.0) as u32;
        let measure_em = round1(measure_em);
        Self::new(
            WarningCode::NarrowTextColumn,
            format!(
                "The text block is {measure_em:.1} em wide, below {min_em} em. Justified lines this short open wide word gaps."
            ),
            Some(WarningDetail::NarrowTextColumn {
                measure_em,
                min_em,
                font_size_pt,
                letters,
            }),
        )
    }

    pub(crate) fn margins_held_for_text(horizontal: bool, vertical: bool) -> Self {
        let edges = match (horizontal, vertical) {
            (true, true) => "All margins are",
            (true, false) => "The inner and outer margins are",
            _ => "The top and bottom margins are",
        };
        Self::new(
            WarningCode::MarginsHeldForText,
            format!(
                "{edges} smaller than their proportions on this page, to leave the text block its smallest size."
            ),
            Some(WarningDetail::MarginsHeldForText {
                horizontal,
                vertical,
                text_mm: crate::model::bounds::TEXT_BLOCK_MIN_MM,
            }),
        )
    }

    pub(crate) fn missing_glyphs(distinct_count: usize, samples: String) -> Self {
        Self::new(
            WarningCode::MissingGlyphs,
            format!(
                "{distinct_count} distinct character(s) have no glyph in loaded fonts (e.g. {samples}) and may render blank/tofu; register a font covering these scripts or choose another font family"
            ),
            Some(WarningDetail::MissingGlyphs {
                distinct_count,
                samples,
            }),
        )
    }

    pub(crate) fn fallback_font_used(family: String, sample: String, page: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("Page {page} uses fallback font {family} for “{sample}”."),
            Some(WarningDetail::FallbackFontUsed { family, sample }),
        )
        .on_page(Some(page))
    }

    pub(crate) fn font_fallback(requested_font: String, loaded_fonts: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "requested font '{requested_font}' is not loaded (loaded: {loaded_fonts}); Typst fell back to another font"
            ),
            Some(WarningDetail::FontFallback {
                requested_font,
                loaded_fonts,
            }),
        )
    }

    pub(crate) fn body_font_no_coverage(font_family: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "body font '{font_family}' covers none of this book's text; Typst fell back to another font"
            ),
            Some(WarningDetail::BodyFontNoCoverage { font_family }),
        )
    }

    pub(crate) fn chapter_heading_font_fallback(requested_font: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "requested chapter-heading font '{requested_font}' is not loaded; Typst fell back to the body font"
            ),
            Some(WarningDetail::ChapterHeadingFontFallback { requested_font }),
        )
    }

    pub(crate) fn chapter_heading_font_missing_glyphs(
        font_family: String,
        count: usize,
        samples: String,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "chapter-heading font '{font_family}' lacks {count} distinct character(s) used in headings (e.g. {samples}); those glyphs fall back to the body font"
            ),
            Some(WarningDetail::ChapterHeadingFontMissingGlyphs {
                font_family,
                count,
                samples,
            }),
        )
    }

    pub(crate) fn monospace_font_fallback(requested_font: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "requested monospace font '{requested_font}' is not loaded. Preformatted text uses the body font"
            ),
            Some(WarningDetail::MonospaceFontFallback { requested_font }),
        )
    }

    pub(crate) fn monospace_font_missing_glyphs(
        font_family: String,
        count: usize,
        samples: String,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "monospace font '{font_family}' lacks {count} distinct character(s) used in preformatted text ({samples}). These characters may print in another font or be missing"
            ),
            Some(WarningDetail::MonospaceFontMissingGlyphs {
                font_family,
                count,
                samples,
            }),
        )
    }

    pub(crate) fn monospace_font_not_fixed_pitch(font_family: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "selected monospace font '{font_family}' is proportional. Columns in preformatted text may be misaligned"
            ),
            Some(WarningDetail::MonospaceFontNotFixedPitch { font_family }),
        )
    }

    pub(crate) fn preformatted_without_monospace_font() -> Self {
        Self::new(
            WarningCode::General,
            "preformatted text uses the body font. Choose a fixed-pitch font to keep columns aligned".into(),
            Some(WarningDetail::PreformattedWithoutMonospaceFont),
        )
    }

    pub(crate) fn preformatted_lines_exceed_measure(
        count: usize,
        widest_mm: f64,
        measure_mm: f64,
        sample: String,
    ) -> Self {
        // If the two would display as equal, round outwards to show which one is wider.
        let (widest_mm, measure_mm) = if round1(widest_mm) == round1(measure_mm) {
            (
                (widest_mm * 10.0).ceil() / 10.0,
                (measure_mm * 10.0).floor() / 10.0,
            )
        } else {
            (round1(widest_mm), round1(measure_mm))
        };
        Self::new(
            WarningCode::General,
            format!(
                "{count} preformatted line(s) exceed the text column. The widest (“{sample}”) measures {widest_mm:.1} mm in a {measure_mm:.1} mm column"
            ),
            Some(WarningDetail::PreformattedLinesExceedMeasure {
                count,
                widest_mm,
                measure_mm,
                sample: Some(sample),
            }),
        )
    }

    pub(crate) fn running_head_truncated(count: usize, sample: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} running head(s) were truncated with an ellipsis to fit the page width (e.g. '{sample}')"
            ),
            Some(WarningDetail::RunningHeadTruncated { count, sample }),
        )
    }

    pub(crate) fn drawn_small_caps(font_family: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "font '{font_family}' lacks native small-caps (smcp) glyphs; small caps are synthesized from scaled capitals"
            ),
            Some(WarningDetail::DrawnSmallCaps { font_family }),
        )
    }

    pub(crate) fn chapter_title_exceeds_sink(
        count: usize,
        sample_title: String,
        title_height_mm: f64,
        sink_mm: f64,
    ) -> Self {
        let title_height_mm = round1(title_height_mm);
        let sink_mm = round1(sink_mm);
        Self::new(
            WarningCode::General,
            format!(
                "{count} chapter title(s) wrap taller than the chapter top sink (e.g. '{sample_title}': {title_height_mm:.1} mm vs {sink_mm:.1} mm)"
            ),
            Some(WarningDetail::ChapterTitleExceedsSink {
                count,
                sample_title,
                title_height_mm,
                sink_mm,
            }),
        )
    }

    pub(crate) fn chapter_leading_limited(
        node_id: u32,
        requested_pt: f64,
        effective_pt: f64,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "chapter node {node_id} requested {requested_pt:.3} pt leading. The body type sets a minimum of {effective_pt:.3} pt. Reduce the chapter adjustment or increase the book's leading."
            ),
            Some(WarningDetail::ChapterLeadingLimited {
                node_id,
                requested_pt,
                effective_pt,
            }),
        )
    }

    pub(crate) fn heading_ornament_not_faded(role: ImageRole, asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "behind-title ornament '{asset_id}' could not be faded for print and prints at full strength"
            ),
            Some(WarningDetail::HeadingOrnamentNotFaded { role, asset_id }),
        )
    }

    pub(crate) fn verse_paragraphs_set(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} paragraph(s) with short line-broken lines were set line by line as verse"
            ),
            Some(WarningDetail::VerseParagraphsSet { count }),
        )
    }

    pub(crate) fn drop_cap_font_fallback(requested_font: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "requested drop-cap font '{requested_font}' is not loaded; Typst fell back to another font"
            ),
            Some(WarningDetail::DropCapFontFallback { requested_font }),
        )
    }

    pub(crate) fn drop_cap_skipped(node_id: u32, asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "Could not apply initial '{asset_id}' in chapter {node_id}. Check the opening paragraph and the letter on the artwork."
            ),
            Some(WarningDetail::DropCapSkipped { node_id, asset_id }),
        )
    }

    pub(crate) fn drop_cap_cursive_skipped() -> Self {
        Self::new(WarningCode::General, "drop_cap skipped on chapter(s) starting with cursive-joining script (e.g. Arabic) to preserve letter joining and line alignment".into(), Some(WarningDetail::DropCapCursiveSkipped))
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
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::FontMissingStyleFace {
                font_family,
                italic,
            }),
        )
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
            ImageRole::TitlePageOrnament => format!(
                "unreadable title_page_ornament.asset '{asset_id}' ({reason}); fell back to plain title page"
            ),
            ImageRole::DividerOrnament => format!(
                "unreadable divider_ornament.asset '{asset_id}' ({reason}); fell back to plain divider title"
            ),
            ImageRole::EndPageOrnament => format!(
                "unreadable end_page_ornament.asset '{asset_id}' ({reason}); fell back to plain end page"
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
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::UnreadableLayoutAsset {
                role,
                asset_id,
                letter,
            }),
        )
    }

    pub(crate) fn creep_excessive(creep_mm: f64, margin_inner_mm: f64) -> Self {
        let (creep_mm, margin_inner_mm) = (round2(creep_mm), round1(margin_inner_mm));
        Self::new(
            WarningCode::CreepExcessive,
            format!(
                "Creep ({creep_mm:.2} mm) leaves less than 2 mm of the printed gutter ({margin_inner_mm:.1} mm). Text may be clipped at the fold."
            ),
            Some(WarningDetail::CreepExcessive {
                creep_mm,
                margin_inner_mm,
            }),
        )
    }

    pub(crate) fn caliper_preview_only(caliper_mm: f64, saved: &NumericBound) -> Self {
        let (min_mm, max_mm) = (saved.min, saved.max);
        Self::new(
            WarningCode::General,
            format!(
                "Paper caliper {} mm is for this preview only. A book saves {min_mm:.2} to {max_mm:.2} mm.",
                crate::model::format_f64_compact(caliper_mm)
            ),
            Some(WarningDetail::CaliperPreviewOnly {
                caliper_mm,
                min_mm,
                max_mm,
            }),
        )
    }

    pub(crate) fn page_range_duplicates(duplicate_count: usize, sample_pages: Vec<usize>) -> Self {
        let sample: Vec<String> = sample_pages.iter().map(|p| format!("p. {p}")).collect();
        Self::new(
            WarningCode::PageRangeApplied,
            format!(
                "{duplicate_count} duplicate page selection(s) in the requested range (e.g. {})",
                sample.join(", ")
            ),
            Some(WarningDetail::PageRangeDuplicates {
                duplicate_count,
                sample_pages,
            }),
        )
    }

    pub(crate) fn page_range_selection(
        selected_pages: usize,
        total_pages: usize,
        reordered: bool,
        only_blank: bool,
    ) -> Self {
        let order = if reordered {
            " in a different order"
        } else {
            ""
        };
        let message = if only_blank {
            "the range selects only blank pages. Change or clear the range".into()
        } else {
            format!(
                "page range selects {selected_pages} of {total_pages} source pages{order}. Clear the range to include all pages in order"
            )
        };
        Self::new(
            WarningCode::PageRangeApplied,
            message,
            Some(WarningDetail::PageRangeSelection {
                selected_pages,
                total_pages,
                reordered,
                only_blank,
            }),
        )
    }

    pub(crate) fn page_range_invalid(
        reason: PageRangeErrorKind,
        limit: Option<usize>,
        message: String,
    ) -> Self {
        Self::new(
            WarningCode::PageRangeInvalid,
            message,
            Some(WarningDetail::PageRangeInvalid { reason, limit }),
        )
    }

    pub(crate) fn custom_signatures_short(requested_sheets: usize, needed_sheets: usize) -> Self {
        Self::new(
            WarningCode::CustomSignaturesMismatch,
            format!(
                "custom_signatures sums to {requested_sheets} sheet(s), fewer than the {needed_sheets} sheet(s) required; added trailing signature(s) to fit all pages"
            ),
            Some(WarningDetail::CustomSignaturesShort {
                requested_sheets,
                needed_sheets,
            }),
        )
    }

    pub(crate) fn custom_signatures_extra(
        requested_sheets: usize,
        extra_sheets: usize,
        extra_blank_pages: usize,
        needed_sheets: usize,
    ) -> Self {
        Self::new(
            WarningCode::CustomSignaturesMismatch,
            format!(
                "custom_signatures requests {requested_sheets} sheet(s), {needed_sheets} needed. The {extra_sheets} extra sheet(s) add {extra_blank_pages} blank pages."
            ),
            Some(WarningDetail::CustomSignaturesExtra {
                requested_sheets,
                extra_sheets,
                extra_blank_pages,
                needed_sheets,
            }),
        )
    }

    pub(crate) fn uniform_signature_padding(extra_sheets: usize, extra_blank_pages: usize) -> Self {
        Self::new(
            WarningCode::UniformSignaturePadding,
            format!(
                "Uniform signatures add {extra_sheets} extra sheet(s) to the book ({extra_blank_pages} blank pages)."
            ),
            Some(WarningDetail::UniformSignaturePadding {
                extra_sheets,
                extra_blank_pages,
            }),
        )
    }

    pub(crate) fn empty_signature_pass(
        signature: usize,
        backs_only: bool,
        additional_signatures: Vec<usize>,
    ) -> Self {
        let pass = if backs_only {
            "Backs only"
        } else {
            "Fronts only"
        };
        let target = if additional_signatures.is_empty() {
            format!("signature {signature}")
        } else {
            format!(
                "{} signatures, starting with {signature}",
                additional_signatures.len() + 1
            )
        };
        Self::new(
            WarningCode::EmptySignaturePass,
            format!("{pass} prints no book content for {target}. Keep blank sides for alignment."),
            Some(WarningDetail::EmptySignaturePass {
                signature,
                backs_only,
                additional_signatures,
            }),
        )
    }

    pub(crate) fn blank_signature_selection(signatures: Vec<usize>) -> Self {
        let subject = match signatures.as_slice() {
            [signature] => format!("Signature {signature} contains"),
            _ => format!("{} signatures contain", signatures.len()),
        };
        Self::new(
            WarningCode::EmptySignaturePass,
            format!("{subject} only blank book pages. Check the selected pages before printing."),
            Some(WarningDetail::BlankSignatureSelection { signatures }),
        )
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
        Self::new(
            WarningCode::SheetOrientationMismatch,
            format!(
                "{fmt_name} is configured on a landscape sheet ({sheet_w_mm:.1}×{sheet_h_mm:.1} mm) with portrait pages ({page_w_mm:.1}×{page_h_mm:.1} mm); switch the sheet to portrait orientation for upright folded leaves"
            ),
            Some(WarningDetail::SheetOrientationMismatch {
                format,
                sheet_w_mm,
                sheet_h_mm,
                page_w_mm,
                page_h_mm,
            }),
        )
    }

    pub(crate) fn calibration_sheet_turned(calibrated_portrait: bool) -> Self {
        let (was, now) = if calibrated_portrait {
            ("portrait", "landscape")
        } else {
            ("landscape", "portrait")
        };
        Self::new(
            WarningCode::CalibrationSheetTurned,
            format!(
                "The printer corrections were measured on a {was} sheet and the sheet is now {now}. Print a calibration sheet to check them."
            ),
            Some(WarningDetail::CalibrationSheetTurned {
                calibrated_portrait,
            }),
        )
    }

    pub(crate) fn printer_not_checked() -> Self {
        Self::new(
            WarningCode::PrinterNotChecked,
            "Printed sheets only: the printer position is not checked. Print a calibration sheet, set the print offsets from its readings, then set printer_checked to true.".into(),
            Some(WarningDetail::PrinterNotChecked),
        )
    }

    pub(crate) fn reading_spine_thick(spine_mm: f64, limit_mm: f64) -> Self {
        Self::new(
            WarningCode::SpineThick,
            format!(
                "Reading pages alone make a {spine_mm:.1} mm spine, above the {limit_mm:.0} mm hand-binding comfort limit. Consider splitting the book."
            ),
            Some(WarningDetail::SpineThick {
                spine_mm,
                limit_mm,
                is_pdf: false,
            }),
        )
    }

    pub(crate) fn printed_spine_thick(spine_mm: f64, limit_mm: f64, is_pdf: bool) -> Self {
        let advice = if is_pdf {
            "Use a page range to bind smaller volumes."
        } else {
            "Consider splitting the book."
        };
        Self::new(
            WarningCode::SpineThick,
            format!(
                "The printed spine is {spine_mm:.1} mm, above the {limit_mm:.0} mm hand-binding comfort limit. {advice}"
            ),
            Some(WarningDetail::PrintedSpineThick {
                spine_mm,
                limit_mm,
                is_pdf,
            }),
        )
    }

    pub(crate) fn collation_marks_dense(signatures: usize, threshold: usize) -> Self {
        Self::new(
            WarningCode::CollationMarksDense,
            format!(
                "collation_marks enabled with {signatures} signatures (> {threshold}); stepped spine marks will pack closely and may become hard to distinguish visually"
            ),
            Some(WarningDetail::CollationMarksDense {
                signatures,
                threshold,
            }),
        )
    }

    pub(crate) fn collation_marks_obscured(signatures: Vec<usize>) -> Self {
        let affected = match signatures.as_slice() {
            [n] => format!("signature {n}"),
            many => format!("{} signatures", many.len()),
        };
        Self::new(
            WarningCode::CollationMarksObscured,
            format!(
                "Sewing marks obscure the collation bar on {affected}. Move the sewing marks to the centerfold or space the stations farther apart."
            ),
            Some(WarningDetail::CollationMarksObscured { signatures }),
        )
    }

    pub(crate) fn static_index_pages(node_id: u32, title: String) -> Self {
        Self::new(
            WarningCode::StaticIndexPages,
            format!(
                "node {node_id} ('{title}') appears to contain static page numbers from the source edition that will not match newly typeset pages; exclude it or update entries manually"
            ),
            Some(WarningDetail::StaticIndexPages { node_id, title }),
        )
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
        Self::new(
            WarningCode::LineOverflow,
            format!(
                "page {page}: line overflows {side_label} margin by {overflow_mm:.1} mm{clipped_suffix}: \"{snippet}\""
            ),
            Some(WarningDetail::LineOverflow {
                page,
                overflow_mm,
                clipped,
                side,
                snippet,
            }),
        )
    }

    pub(crate) fn text_outside_trim(page: usize, sample: String) -> Self {
        Self::new(
            WarningCode::TextOutsideTrim,
            format!("text on page {page} extends past the trim edge ({sample}). Shorten the text or adjust the layout"),
            Some(WarningDetail::TextOutsideTrim { sample, signatures: Vec::new() }),
        ).on_page(Some(page))
    }

    pub(crate) fn chapter_folio_overlap(page: usize, sample: String) -> Self {
        Self::new(
            WarningCode::ChapterFolioOverlap,
            format!("a heading on page {page} overlaps the page number ({sample}). Reduce the heading size or chapter offset"),
            Some(WarningDetail::ChapterFolioOverlap { sample, signatures: Vec::new() }),
        ).on_page(Some(page))
    }

    pub(crate) fn added_page_text_overflow(
        page: usize,
        added_page_id: String,
        page_kind: AddedPageKind,
        sample: String,
    ) -> Self {
        let name = page_kind.default_name().to_lowercase();
        Self::new(
            WarningCode::LineOverflow,
            format!("the {name} text on page {page} is too long for its page and runs into the margin ({sample}). Shorten the text"),
            Some(WarningDetail::AddedPageTextOverflow {
                added_page_id,
                page_kind,
                sample,
                signatures: Vec::new(),
            }),
        )
        .on_page(Some(page))
    }

    pub(crate) fn line_overflow_summary(additional_pages: usize, max_reported: usize) -> Self {
        Self::new(
            WarningCode::LineOverflow,
            format!(
                "… and {additional_pages} more page(s) with line overflows (showing first {max_reported})"
            ),
            Some(WarningDetail::LineOverflowSummary { additional_pages }),
        )
    }

    pub(crate) fn source_pdf_damaged(
        page: Option<usize>,
        missing_pages: Option<usize>,
        message: String,
    ) -> Self {
        Self::new(
            WarningCode::SourcePdfDamaged,
            message,
            Some(WarningDetail::SourcePdfDamaged {
                page,
                missing_pages,
            }),
        )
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
        Self::new(
            WarningCode::MixedPageSizes,
            format!(
                "source PDF contains mixed page sizes ({min_w_mm:.1}–{max_w_mm:.1} × {min_h_mm:.1}–{max_h_mm:.1} mm); each page will be scaled/placed individually inside its sheet cell"
            ),
            Some(WarningDetail::MixedPageSizes {
                min_w_mm,
                max_w_mm,
                min_h_mm,
                max_h_mm,
            }),
        )
    }

    pub(crate) fn source_pdf_unflattened_annotations(page: usize, count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "page {page} is missing {count} printable annotation(s) without a usable appearance stream (/AP /N). Flatten annotations in the source PDF and try again"
            ),
            Some(WarningDetail::SourcePdfUnflattenedAnnotations { page, count }),
        )
    }

    pub(crate) fn source_pdf_form_appearance(page: usize, count: usize) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!(
                "page {page} has {count} form field(s) that may print blank or show an old value. Check the values and flatten the form in the source PDF before importing it again"
            ),
            Some(WarningDetail::SourcePdfFormAppearance { page, count }),
        )
    }

    pub(crate) fn source_pdf_unknown_filter(page: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("Quire couldn’t verify source page {page}. Check it before printing"),
            Some(WarningDetail::SourcePdfUnknownFilter { page }),
        )
    }

    pub(crate) fn source_pdf_recovered_streams(page: usize, count: usize) -> Self {
        Self::new(
            WarningCode::SourcePdfDamaged,
            format!(
                "recovered content on source PDF page {page} despite a checksum error. Check the page before printing"
            ),
            Some(WarningDetail::SourcePdfRecoveredStreams { page, count }),
        )
    }

    pub(crate) fn source_pdf_undecodable_streams(page: usize, count: usize) -> Self {
        Self::new(
            WarningCode::SourcePdfDamaged,
            format!(
                "source PDF page {page} may be incomplete. Could not decode {count} content stream(s) for imposition. Export a fresh PDF and import it again before printing"
            ),
            Some(WarningDetail::SourcePdfUndecodableStreams { page, count }),
        )
    }

    /// The one direction conflict a volume's settings show, if any: a right-to-left book language
    /// set to anything but right-to-left text on right-bound pages, or text that runs against the
    /// binding. Compile, preview and the volume settings all report it from here, so each describes
    /// a conflict identically and Studio can show it as soon as a direction changes.
    pub(crate) fn volume_direction_mismatch(lang: &str, book: &PhysicalBook) -> Option<Self> {
        if let Some(warning) = Self::book_rtl_direction_mismatch(lang, book) {
            return Some(warning);
        }
        match (book.layout.text_direction, book.layout.page_direction) {
            (TextDirection::Rtl, PageDirection::Ltr) => {
                Some(Self::text_page_direction_mismatch(true))
            }
            // Chinese, Japanese and Korean books are bound on the right with horizontal text too.
            (TextDirection::Ltr, PageDirection::Rtl)
                if !is_cjk_traditionally_vertical_language(lang) =>
            {
                Some(Self::text_page_direction_mismatch(false))
            }
            _ => None,
        }
    }

    pub(crate) fn book_rtl_direction_mismatch(lang: &str, book: &PhysicalBook) -> Option<Self> {
        let text_rtl = book.layout.text_direction == TextDirection::Rtl;
        let page_rtl = book.layout.page_direction == PageDirection::Rtl;
        if (text_rtl && page_rtl) || !is_rtl_language(lang) {
            return None;
        }
        let directions = if text_rtl {
            "text_direction is 'rtl' while page_direction is 'ltr'"
        } else if page_rtl {
            "text_direction is 'ltr' while page_direction is 'rtl'"
        } else {
            "both text_direction and page_direction are 'ltr'"
        };
        Some(Self::new(
            WarningCode::General,
            format!(
                "The book language '{lang}' is right-to-left. In volume {}, {directions}. Check these settings if loading an older archive.",
                book.id,
            ),
            Some(WarningDetail::BookRtlDirectionMismatch {
                lang: lang.into(),
                volume_id: book.id,
                text_rtl: Some(text_rtl),
                page_rtl: Some(page_rtl),
            }),
        ))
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
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::BodyScriptDirectionMismatch {
                rtl_text,
                rtl_letters,
                ltr_letters,
            }),
        )
    }

    pub(crate) fn text_page_direction_mismatch(rtl_text: bool) -> Self {
        let message = if rtl_text {
            "text_direction is 'rtl' while page_direction is 'ltr' (left-bound); RTL books normally use right-bound pages (page_direction: 'rtl')".into()
        } else {
            "text_direction is 'ltr' while page_direction is 'rtl' (right-bound); verify this binding direction is intentional".into()
        };
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::TextPageDirectionMismatch { rtl_text }),
        )
    }

    pub(crate) fn book_cjk_default_ltr(lang: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "book language '{lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout; set page_direction: 'rtl' if you prefer right-bound pages"
            ),
            Some(WarningDetail::BookCjkDefaultLtr { lang }),
        )
    }

    pub(crate) fn plate_caption_long(asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "plate caption for '{asset_id}' is very long for this trim size and may clip at the bottom edge; shorten the caption or use a larger trim"
            ),
            Some(WarningDetail::PlateCaptionLong { asset_id }),
        )
    }

    pub(crate) fn unreadable_image(asset_id: String, chapter_title: String, reason: &str) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "unreadable image '{asset_id}' in '{chapter_title}' ({reason}); skipped with placeholder; replace asset or set placement to 'hidden'"
            ),
            Some(WarningDetail::UnreadableImage {
                asset_id,
                chapter_title,
            }),
        )
    }

    pub(crate) fn svg_ignores_raster_settings(asset_id: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "vector SVG '{asset_id}' ignores grayscale/levels raster settings and will print in its original SVG colors"
            ),
            Some(WarningDetail::SvgIgnoresRasterSettings { asset_id }),
        )
    }

    pub(crate) fn unassigned_chapters(count: usize, sample_ids: &[u32]) -> Self {
        let sample: Vec<String> = sample_ids.iter().take(5).map(u32::to_string).collect();
        Self::new(
            WarningCode::General,
            format!(
                "{count} non-boilerplate chapter(s) are not assigned to any physical volume (e.g. node_id: {})",
                sample.join(", ")
            ),
            Some(WarningDetail::UnassignedChapters { count }),
        )
    }

    pub(crate) fn nudge_same_page_skipped(before_count: usize, after_count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "chapter_start is 'same_page' and nudging did not reduce total short trailing pages ({before_count} -> {after_count}); skipped committing overrides to avoid reshuffling downstream chapters"
            ),
            Some(WarningDetail::NudgeSamePageSkipped {
                before_count,
                after_count,
            }),
        )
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
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::SystemFontNotEmbedded { family, reason }),
        )
    }

    pub(crate) fn docx_export_svg_compatibility(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "embedded {count} SVG illustration(s) with raster PNG fallback placeholders for .docx compatibility; Word 2019+, LibreOffice, and Quire use the crisp SVG, while viewers without OOXML SVG support (such as older Word builds, Google Docs, Apple Pages, or Affinity) display the placeholder"
            ),
            Some(WarningDetail::DocxExportSvgCompatibility { count }),
        )
    }

    pub(crate) fn export_hidden_images_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "omitted {count} illustration(s) marked hidden in image settings; enable include_hidden_images to include them"
            ),
            Some(WarningDetail::ExportHiddenImagesOmitted { count }),
        )
    }

    pub(crate) fn export_webp_transcoded_to_png(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "transcoded {count} WebP illustration(s) to lossless PNG for .docx compatibility across Word, LibreOffice, and Affinity Publisher"
            ),
            Some(WarningDetail::ExportWebpTranscodedToPng { count }),
        )
    }

    pub(crate) fn export_markdown_containers_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "flattened {count} nested container heading(s) into top-level '#' sections because Markdown ATX headings support a single container tier"
            ),
            Some(WarningDetail::ExportMarkdownContainersFlattened { count }),
        )
    }

    pub(crate) fn export_markdown_preformatted_flattened(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} preformatted block(s) lost styling or footnotes in Markdown code fences, which hold plain text only"
            ),
            Some(WarningDetail::ExportMarkdownPreformattedFlattened { count }),
        )
    }

    pub(crate) fn export_markdown_alignment_dropped(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} aligned paragraph(s) or heading(s) lost their alignment because Markdown has none"
            ),
            Some(WarningDetail::ExportMarkdownAlignmentDropped { count }),
        )
    }

    pub(crate) fn export_markdown_list_numbering_dropped(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} list(s) numbered with letters or Roman numerals are numbered 1, 2, 3 because Markdown numbers lists with digits only"
            ),
            Some(WarningDetail::ExportMarkdownListNumberingDropped { count }),
        )
    }

    pub(crate) fn export_markdown_table_header_added(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "{count} table(s) without a header row got their first row as the header because Markdown tables require one"
            ),
            Some(WarningDetail::ExportMarkdownTableHeaderAdded { count }),
        )
    }

    pub(crate) fn export_markdown_images_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "omitted {count} illustration(s) from single-file Markdown export because image bundling is disabled"
            ),
            Some(WarningDetail::ExportMarkdownImagesOmitted { count }),
        )
    }

    pub(crate) fn export_image_omitted(asset_id: String, reason: &str) -> Self {
        Self::new(
            WarningCode::DroppedContent,
            format!("skipped illustration '{asset_id}' during export ({reason})"),
            Some(WarningDetail::ExportImageOmitted { asset_id }),
        )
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
        Self::new(
            WarningCode::General,
            message,
            Some(WarningDetail::TypstBundleFontSkipped { family, reason }),
        )
    }

    pub(crate) fn preset_asset_not_loaded(asset_id: String, role: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset artwork '{asset_id}' ({role}) is not loaded in this project's custom assets; cleared to typographic fallback"
            ),
            Some(WarningDetail::PresetAssetNotLoaded { asset_id, role }),
        )
    }

    pub(crate) fn preset_asset_hash_mismatch(asset_id: String, role: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset artwork '{asset_id}' ({role}) did not match the loaded asset's SHA-256 digest; skipped to avoid binding wrong artwork"
            ),
            Some(WarningDetail::PresetAssetHashMismatch { asset_id, role }),
        )
    }

    pub(crate) fn preset_asset_shadowed_by_book(asset_id: String, role: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset artwork '{asset_id}' ({role}) matched a custom asset shadowed by a book asset with the same ID; skipped to avoid binding book artwork"
            ),
            Some(WarningDetail::PresetAssetShadowedByBook { asset_id, role }),
        )
    }

    pub(crate) fn preset_font_not_loaded(font_family: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset font '{font_family}' is not currently loaded; load it or choose another font"
            ),
            Some(WarningDetail::PresetFontNotLoaded { font_family }),
        )
    }

    pub(crate) fn preset_unknown_enum_value(field: String, value: String) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset field '{field}' has unrecognized value '{value}'; default value was used"
            ),
            Some(WarningDetail::PresetUnknownEnumValue { field, value }),
        )
    }

    pub(crate) fn preset_newer_version(schema_version: u32, supported_version: u32) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "preset targets schema version {schema_version} (newer than supported version {supported_version}); unknown fields were ignored"
            ),
            Some(WarningDetail::PresetNewerVersion {
                schema_version,
                supported_version,
            }),
        )
    }

    pub(crate) fn preset_pdf_typography_skipped() -> Self {
        Self::new(WarningCode::General, "pre-typeset PDF project: applied imposition and paper caliper settings only; typography and layout fields were skipped".into(), Some(WarningDetail::PresetPdfTypographySkipped))
    }

    pub(crate) fn preset_warnings_omitted(count: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!("... and {count} additional preset warning(s) omitted"),
            Some(WarningDetail::PresetWarningsOmitted { count }),
        )
    }

    pub(crate) fn split_container_exceeded(
        container_title: String,
        estimated_pages: usize,
        target_pages: usize,
        volume_count: usize,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "respect_containers: container '{container_title}' (~{estimated_pages} est. pages) exceeded target_pages ({target_pages}) and was split across {volume_count} physical volumes"
            ),
            Some(WarningDetail::SplitContainerExceeded {
                container_title,
                estimated_pages,
                target_pages,
                volume_count,
            }),
        )
    }

    pub(crate) fn split_volume_overshoot(
        volume_id: u32,
        estimated_pages: usize,
        target_pages: usize,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "volume {volume_id} estimated size ({estimated_pages} pages) exceeds target_pages ({target_pages}) by more than 35% (large chapter or container boundary)"
            ),
            Some(WarningDetail::SplitVolumeOvershoot {
                volume_id,
                estimated_pages,
                target_pages,
            }),
        )
    }

    pub(crate) fn book_print_selection_reset(book: &crate::model::PhysicalBook) -> Option<Self> {
        let volume_id = book.id;
        let spec = &book.imposition;
        let page_range = spec
            .page_range
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let custom_signatures = spec
            .custom_signatures
            .as_deref()
            .is_some_and(|s| !s.is_empty());
        let fields = match (page_range, custom_signatures) {
            (true, true) => "page range and custom signatures",
            (true, false) => "page range",
            (false, true) => "custom signatures",
            (false, false) => return None,
        };
        Some(Self::new(
            WarningCode::General,
            format!("Book {volume_id} changed. Previous {fields} cleared."),
            Some(WarningDetail::BookPrintSelectionReset {
                volume_id,
                page_range,
                custom_signatures,
            }),
        ))
    }

    pub(crate) fn split_added_pages_changed(removed: usize, added: usize) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "this split changes which copies of added pages print ({removed} removed, {added} added). Review the inserts in each book"
            ),
            Some(WarningDetail::SplitAddedPagesChanged { removed, added }),
        )
    }

    pub(crate) fn split_compile_limit_exceeded(
        volume_id: u32,
        estimated_pages: usize,
        words: usize,
        max_pages: usize,
        max_words: usize,
    ) -> Self {
        Self::new(
            WarningCode::General,
            format!(
                "volume {volume_id} estimated size ({words} words, ~{estimated_pages} est. pages) exceeds the active compile limit ({max_words} words / {max_pages} pages)"
            ),
            Some(WarningDetail::SplitCompileLimitExceeded {
                volume_id,
                estimated_pages,
                words,
                max_pages,
                max_words,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::impose::{
        ImpositionSpec, imposition_plan_structured_warnings,
        sheet_orientation_mismatch_structured_warning,
    };

    /// A clip warning names exactly the fields that, moved toward zero, move
    /// the clipped face back: the face's translation on that axis shrinks. A
    /// field already at zero is never named.
    #[test]
    fn clip_fields_are_the_ones_that_pull_the_clipped_face_back() {
        use ImpositionShiftField::*;
        let values = [-5.0, -3.0, -0.5, 0.0, 2.0, 3.0, 5.0];
        let backs = [-25.0, -2.0, 0.0, 1.0, 2.0, 25.0];
        for (cx, cy) in values.iter().flat_map(|&x| values.map(|y| (x, y))) {
            for (bx, by) in backs.iter().flat_map(|&x| backs.map(|y| (x, y))) {
                let spec = ImpositionSpec {
                    print_offset_x_mm: cx,
                    print_offset_y_mm: cy,
                    back_offset_x_mm: bx,
                    back_offset_y_mm: by,
                    ..Default::default()
                };
                let nudged = |field: ImpositionShiftField| {
                    let mut moved = spec.clone();
                    let value = match field {
                        PrintOffsetX => &mut moved.print_offset_x_mm,
                        PrintOffsetY => &mut moved.print_offset_y_mm,
                        BackOffsetX => &mut moved.back_offset_x_mm,
                        BackOffsetY => &mut moved.back_offset_y_mm,
                    };
                    // A field at zero is already as close as it gets.
                    if *value != 0.0 {
                        *value -= value.signum() * 0.25;
                    }
                    moved
                };
                for (axis, fields) in [
                    (0, [PrintOffsetX, BackOffsetX]),
                    (1, [PrintOffsetY, BackOffsetY]),
                ] {
                    let mut clipped = [false; 2];
                    clipped[axis] = true;
                    let shift = |s: &ImpositionSpec, back: bool| {
                        let (x, y) = s.side_offset_mm(back);
                        [x, y][axis].abs()
                    };
                    let ctx = format!("centre ({cx}, {cy}) back ({bx}, {by}) axis {axis}");
                    let back = ImpositionShiftField::reducing(&spec, [false; 2], clipped);
                    let front = ImpositionShiftField::reducing(&spec, clipped, [false; 2]);
                    let both = ImpositionShiftField::reducing(&spec, clipped, clipped);
                    for field in fields {
                        let pulls =
                            |is_back| shift(&nudged(field), is_back) < shift(&spec, is_back);
                        let ctx = format!("{ctx}: {field:?}");
                        assert_eq!(front.contains(&field), pulls(false), "{ctx}");
                        assert_eq!(back.contains(&field), pulls(true), "{ctx}");
                        assert_eq!(both.contains(&field), pulls(false) || pulls(true), "{ctx}");
                    }
                }
            }
        }
        // Image shift X 3 and back X 2 move the back by -1 mm: image shift X causes the clip.
        let spec = ImpositionSpec {
            print_offset_x_mm: 3.0,
            back_offset_x_mm: 2.0,
            ..Default::default()
        };
        let fields = ImpositionShiftField::reducing(&spec, [false; 2], [true, false]);
        assert_eq!(fields, [PrintOffsetX]);
        let warning = StructuredWarning::back_page_clipped(
            ClipSide::Back,
            true,
            false,
            vec![],
            fields,
            false,
        );
        assert_eq!(
            warning.message,
            "Print offsets clip a page on the back. Move image shift X toward 0."
        );
    }

    /// A clip of a page box with unknown ink is a note, unless it hides a whole page. Known ink
    /// always counts, and an older payload without the flag counts.
    #[test]
    fn page_box_clip_is_a_note_unless_it_hides_a_page() {
        let clip = |hidden: Vec<usize>, ink_unknown| {
            StructuredWarning::back_page_clipped(
                ClipSide::Both,
                true,
                false,
                hidden,
                vec![],
                ink_unknown,
            )
            .is_informational()
        };
        assert!(clip(vec![], true));
        assert!(!clip(vec![2], true));
        assert!(!clip(vec![], false));
        assert!(!clip(vec![2], false));
        let older: WarningDetail = serde_json::from_value(serde_json::json!({
            "kind": "back_page_clipped", "side": "both", "horizontal": true, "vertical": false,
            "hidden_signatures": [],
        }))
        .unwrap();
        assert!(!older.is_informational());
    }

    /// Builds a sample of `kind` from serde's own errors: each missing field is added and its
    /// value tried as a number, a string, a boolean, a list, and the first variant an enum names.
    fn sample_detail(kind: &str) -> WarningDetail {
        let mut obj = serde_json::Map::new();
        obj.insert("kind".into(), kind.into());
        let mut last: Option<(String, usize)> = None;
        let candidates = [
            serde_json::json!(0),
            serde_json::json!(""),
            serde_json::json!(false),
            serde_json::json!([]),
        ];
        for _ in 0..64 {
            let err = match serde_json::from_value::<WarningDetail>(obj.clone().into()) {
                Ok(detail) => return detail,
                Err(err) => err.to_string(),
            };
            let quoted = |after: &str| {
                let rest = &err[err.find(after)? + after.len()..];
                Some(rest[..rest.find('`')?].to_string())
            };
            if let Some(field) = quoted("missing field `") {
                obj.insert(field.clone(), candidates[0].clone());
                last = Some((field, 0));
            } else if let (Some(variant), Some((field, _))) = (
                quoted("expected one of `").or_else(|| quoted("unknown variant ``, expected `")),
                &last,
            ) {
                obj.insert(field.clone(), variant.into());
            } else if let Some((field, idx)) = last.as_mut().filter(|(_, i)| *i + 1 < 4) {
                *idx += 1;
                obj.insert(field.clone(), candidates[*idx].clone());
            } else {
                panic!("{kind}: {err}");
            }
        }
        panic!("{kind}: no sample")
    }

    /// Every warning kind's informational value is pinned in this one table, which must name every
    /// kind serde knows, so a new kind needs a decision here as well as in the exhaustive match.
    /// The flag follows the kind through every constructor, and reading a warning back recomputes
    /// it whether the stored value is missing or stale, on the strict and the lenient path alike.
    #[test]
    fn informational_flag_is_pinned_for_every_kind_and_recomputed_on_read() {
        const TABLE: &[(&str, bool)] = &[
            ("archive_duplicate_entry", false),
            ("body_font_no_coverage", false),
            ("body_script_direction_mismatch", false),
            ("book_cjk_default_ltr", false),
            ("book_rtl_direction_mismatch", false),
            ("book_rtl_text_direction_mismatch", false),
            ("chapter_heading_font_fallback", false),
            ("chapter_heading_font_missing_glyphs", false),
            ("chapter_leading_limited", false),
            ("chapter_title_exceeds_sink", false),
            ("monospace_font_fallback", false),
            ("monospace_font_missing_glyphs", false),
            ("monospace_font_not_fixed_pitch", false),
            ("collation_marks_dense", false),
            ("collation_marks_obscured", false),
            ("combine_direction_mismatch", false),
            ("combine_language_mismatch", false),
            ("creep_excessive", false),
            ("caliper_preview_only", false),
            ("custom_signatures_extra", false),
            ("custom_signatures_short", false),
            ("empty_signature_pass", false),
            ("blank_signature_selection", false),
            ("uniform_signature_padding", false),
            ("docx_bidi_overrides_flattened", false),
            ("docx_comments_omitted", false),
            ("docx_complex_tables_simplified", false),
            ("docx_drop_caps_flattened", false),
            ("docx_equations_flattened", false),
            ("docx_export_svg_compatibility", false),
            ("docx_fields_flattened", false),
            ("docx_fields_omitted", false),
            ("docx_floating_images_inlined", false),
            ("docx_headers_footers_omitted", false),
            ("docx_hidden_text_omitted", false),
            ("docx_links_stripped", false),
            ("docx_macros_ignored", true),
            ("docx_nested_lists_flattened", false),
            ("docx_shapes_omitted", false),
            ("docx_strikethrough_flattened", false),
            ("docx_symbols_omitted", false),
            ("docx_text_boxes_dropped", false),
            ("docx_text_casing_flattened", false),
            ("docx_unresolved_note", false),
            ("docx_track_changes_resolved", false),
            ("docx_unsupported_media", false),
            ("drawn_small_caps", true),
            ("drop_cap_skipped", false),
            ("drop_cap_cursive_skipped", false),
            ("drop_cap_font_fallback", false),
            ("dropped_content", false),
            ("edit_caption_hidden", false),
            ("edit_caption_masked", false),
            ("edit_fallback_plain", false),
            ("edit_lost_footnotes", false),
            ("edit_lost_formatting", false),
            ("edit_lost_ruby", false),
            ("epub_complex_css_budget_reached", false),
            ("epub_css_rule_limit_reached", false),
            ("epub_drm_detected", false),
            ("epub_duplicate_spine_item", false),
            ("epub_language_mismatch", false),
            ("epub_legacy_encoding", false),
            ("epub_malformed_data_image", false),
            ("epub_missing_spine_file", false),
            ("epub_navigation_lists_skipped", true),
            ("epub_remote_spine_item_omitted", false),
            ("epub_rtl_direction_conflict", false),
            ("epub_structure_policy_ignored", false),
            ("epub_structure_policy_without_toc", false),
            ("epub_title_truncated", false),
            ("epub_unknown_spine_idref", false),
            ("epub_unrecognized_direction", false),
            ("epub_unrecognized_writing_mode", false),
            ("epub_warnings_omitted", false),
            ("export_hidden_images_omitted", false),
            ("export_image_omitted", false),
            ("export_markdown_alignment_dropped", false),
            ("export_markdown_containers_flattened", false),
            ("export_markdown_images_omitted", false),
            ("export_markdown_list_numbering_dropped", false),
            ("export_markdown_preformatted_flattened", false),
            ("export_markdown_table_header_added", false),
            ("export_webp_transcoded_to_png", true),
            ("fallback_font_used", true),
            ("font_fallback", false),
            ("font_missing_style_face", false),
            ("heading_ornament_not_faded", false),
            ("html_structure_policy_ignored", false),
            ("import_emptied_notes_removed", true),
            ("import_missing_image", false),
            ("import_no_headings_single_chapter", false),
            ("import_notes_inferred", true),
            ("import_policy_levels_missing", false),
            ("import_inline_images_moved", false),
            ("import_preformatted_blocks_flattened", false),
            ("import_remote_image_omitted", false),
            ("import_rich_notes_kept", false),
            ("import_structure_summary", true),
            ("import_text_hidden_by_unclosed_tag", false),
            ("import_title_paragraph_removed", true),
            ("import_untitled_headings", false),
            ("inner_gutter_narrow", false),
            ("printed_gutter_narrow", false),
            ("line_overflow", false),
            ("text_outside_trim", false),
            ("chapter_folio_overlap", false),
            ("added_page_text_overflow", false),
            ("line_overflow_summary", false),
            ("markdown_code_blocks_flattened", false),
            ("markdown_complex_table_truncated", false),
            ("markdown_links_stripped", false),
            ("markdown_local_image_omitted", false),
            ("markdown_malformed_frontmatter", false),
            ("markdown_nested_lists_flattened", false),
            ("markdown_strikethrough_flattened", false),
            ("markdown_unresolved_footnote", false),
            ("missing_glyphs", false),
            ("mixed_page_sizes", false),
            ("nudge_same_page_skipped", false),
            ("outer_margins_narrow", false),
            ("narrow_text_column", false),
            ("margins_held_for_text", false),
            ("calibration_sheet_turned", false),
            ("printer_not_checked", false),
            ("page_range_duplicates", false),
            ("page_range_selection", false),
            ("page_range_invalid", false),
            ("pages_scaled_down", false),
            ("plate_caption_long", false),
            ("preset_asset_hash_mismatch", false),
            ("preset_asset_not_loaded", false),
            ("preset_asset_shadowed_by_book", false),
            ("preset_font_not_loaded", false),
            ("preset_newer_version", false),
            ("preformatted_lines_exceed_measure", false),
            ("preformatted_without_monospace_font", true),
            ("preset_pdf_typography_skipped", false),
            ("preset_unknown_enum_value", false),
            ("preset_warnings_omitted", false),
            ("running_head_truncated", false),
            ("sheet_orientation_mismatch", false),
            ("source_pdf_damaged", false),
            ("source_pdf_form_appearance", false),
            ("source_pdf_unknown_filter", false),
            ("source_pdf_recovered_streams", false),
            ("source_pdf_undecodable_streams", false),
            ("source_pdf_unflattened_annotations", false),
            ("spine_thick", false),
            ("printed_spine_thick", false),
            ("split_added_pages_changed", false),
            ("book_print_selection_reset", false),
            ("split_compile_limit_exceeded", false),
            ("split_container_exceeded", false),
            ("split_volume_overshoot", false),
            ("long_word", false),
            ("missing_space", false),
            ("static_index_pages", false),
            ("svg_ignores_raster_settings", false),
            ("fallback_fonts_not_embedded", false),
            ("system_font_not_embedded", false),
            ("text_page_direction_mismatch", false),
            ("trim_marks_suppressed", false),
            ("mixed_size_marks_suppressed", false),
            ("spine_bounds_suppressed", false),
            ("back_page_clipped", false),
            ("creep_clips_page", false),
            ("creep_limited", false),
            ("page_sides_swapped", false),
            ("sewing_tape_ignored", false),
            ("back_marks_clipped", false),
            ("sewing_marks_suppressed", false),
            ("typst_bundle_font_skipped", false),
            ("unassigned_chapters", false),
            ("undo_budget_exceeded", false),
            ("archive_newer_version", false),
            ("unreadable_image", false),
            ("unreadable_layout_asset", false),
            ("verse_paragraphs_set", true),
            ("vertical_writing_fallback", false),
        ];
        const LEGACY_ALIASES: &[&str] = &[
            "epub_duplicate_archive_entry",
            "epub_missing_image",
            "epub_remote_image_omitted",
        ];
        let unknown = serde_json::from_str::<WarningDetail>(r#"{"kind":"?"}"#)
            .unwrap_err()
            .to_string();
        let all_kinds: std::collections::BTreeSet<&str> = unknown
            .split('`')
            .skip(3)
            .step_by(2)
            .filter(|k| !LEGACY_ALIASES.contains(k))
            .collect();
        let pinned: std::collections::BTreeSet<&str> = TABLE.iter().map(|(k, _)| *k).collect();
        assert_eq!(pinned, all_kinds, "pin every warning kind");
        assert!(!StructuredWarning::general("x".into()).is_informational());
        let mut stored = Vec::new();
        for &(kind, informational) in TABLE {
            let detail = sample_detail(kind);
            assert_eq!(detail.is_informational(), informational, "{kind}");
            let warning = StructuredWarning::new(WarningCode::General, kind.into(), Some(detail))
                .with_source_file(Some("ch1.xhtml".into()));
            assert_eq!(warning.is_informational(), informational, "{kind}");
            let mut json = serde_json::to_value(&warning).unwrap();
            assert_eq!(json["informational"], informational, "{kind}");
            json["informational"] = (!informational).into();
            let stale: StructuredWarning = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(stale, warning, "{kind}");
            json.as_object_mut().unwrap().remove("informational");
            let missing: StructuredWarning = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(missing, warning, "{kind}");
            json["informational"] = (!informational).into();
            stored.push((json, warning));
        }
        let mut work = serde_json::to_value(crate::model::Work::default()).unwrap();
        work["structured_import_warnings"] = stored.iter().map(|(json, _)| json.clone()).collect();
        // The lenient `Work` reader keeps only the kinds an import stores; whatever it keeps
        // carries the flag its kind gives, never the stale one.
        let read: crate::model::Work = serde_json::from_value(work).unwrap();
        assert_eq!(read.structured_import_warnings.len(), stored.len());
        for (got, (_, built)) in read.structured_import_warnings.iter().zip(&stored) {
            if got.detail.is_some() {
                assert_eq!(got, built);
            } else {
                assert!(!got.is_informational(), "{}", got.message);
            }
        }
        let flagged = |ws: &mut dyn Iterator<Item = &StructuredWarning>| {
            ws.filter(|w| w.is_informational())
                .map(|w| w.message.clone())
                .collect::<Vec<_>>()
        };
        // Notes a compile records on demand are never stored, so no reader meets them.
        const COMPILE_NOTES: &[&str] = &[
            "drawn_small_caps",
            "fallback_font_used",
            "preformatted_without_monospace_font",
            "verse_paragraphs_set",
        ];
        assert_eq!(
            flagged(&mut read.structured_import_warnings.iter()),
            flagged(
                &mut stored
                    .iter()
                    .map(|(_, w)| w)
                    .filter(|w| !COMPILE_NOTES.contains(&w.message.as_str()))
            ),
            "every informational kind but a compile note is one an import stores"
        );
    }

    #[test]
    fn imposition_emitters_produce_exact_typed_details() {
        let dup_spec = ImpositionSpec {
            page_range: Some("1-4, 3-6".into()),
            custom_signatures: Some(vec![1]),
            printer_checked: true,
            ..Default::default()
        };
        let plan = crate::impose::plan_signatures_for_document(20, &dup_spec);
        let dup_warns = imposition_plan_structured_warnings(20, &dup_spec, &plan, &[]);
        assert_eq!(dup_warns[0].code, WarningCode::PageRangeApplied);
        assert_eq!(
            dup_warns[0].detail,
            Some(WarningDetail::PageRangeDuplicates {
                duplicate_count: 2,
                sample_pages: vec![3, 4],
            })
        );
        assert_eq!(
            dup_warns[1].detail,
            Some(WarningDetail::PageRangeSelection {
                selected_pages: 6,
                total_pages: 20,
                reordered: false,
                only_blank: false,
            })
        );
        assert_eq!(dup_warns[2].code, WarningCode::CustomSignaturesMismatch);
        assert_eq!(
            dup_warns[2].detail,
            Some(WarningDetail::CustomSignaturesShort {
                requested_sheets: 1,
                needed_sheets: 2,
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

        let creep = StructuredWarning::creep_excessive(6.5, 8.0);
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
    fn narrow_margin_details_identify_exactly_the_edges_below_the_minimum() {
        for n in [4.94, 4.96, 4.999_99] {
            for mask in 1..8 {
                let edges = [1, 2, 4].map(|bit| if mask & bit != 0 { n } else { 5.0 });
                let [outer, top, bottom] = edges;
                let warning = StructuredWarning::outer_margins_narrow(outer, top, bottom, 5.0);
                let Some(WarningDetail::OuterMarginsNarrow {
                    outer_mm,
                    top_mm,
                    bottom_mm,
                    min_mm,
                }) = warning.detail
                else {
                    panic!("missing margin measurements");
                };
                assert_eq!([outer_mm, top_mm, bottom_mm], edges);
                assert_eq!(min_mm, 5.0);
            }
        }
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

        // Core diagnostic prose must never name a UI surface.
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
            WarningDetail::ImportTextHiddenByUnclosedTag {
                path: "ch1.xhtml".into(),
                element: "script".into(),
                words: 120,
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
            WarningDetail::ImportInlineImagesMoved { count: 2 },
            WarningDetail::ImportNotesInferred { count: 2 },
            WarningDetail::ImportEmptiedNotesRemoved { count: 1 },
            WarningDetail::ImportRichNotesKept { count: 1 },
            WarningDetail::MarkdownStrikethroughFlattened { count: 3 },
            WarningDetail::MarkdownUnresolvedFootnote {
                label: "fn1".into(),
            },
            WarningDetail::MarkdownMalformedFrontmatter,
            WarningDetail::MarkdownComplexTableTruncated {
                original_columns: 100,
                max_columns: 64,
            },
            WarningDetail::DocxUnresolvedNote {
                endnote: true,
                id: Some("7".into()),
            },
            WarningDetail::DocxUnresolvedNote {
                endnote: false,
                id: None,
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
            WarningDetail::ExportMarkdownPreformattedFlattened { count: 2 },
            WarningDetail::ExportMarkdownAlignmentDropped { count: 5 },
            WarningDetail::ExportMarkdownListNumberingDropped { count: 1 },
            WarningDetail::ExportMarkdownTableHeaderAdded { count: 2 },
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
            WarningDetail::ImportTitleParagraphRemoved {
                title: "Chapter One".into(),
            },
            WarningDetail::ImportPolicyLevelsMissing {
                format: SourceFormat::Markdown,
                policy: StructurePolicy::H1PartsH2Chapters,
                present_levels: vec![2, 3],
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
            "archive_newer_version",
            "body_font_no_coverage",
            "calibration_sheet_turned",
            "printer_not_checked",
            "margins_held_for_text",
            "narrow_text_column",
            "body_script_direction_mismatch",
            "book_cjk_default_ltr",
            "book_rtl_direction_mismatch",
            "book_rtl_text_direction_mismatch",
            "chapter_heading_font_fallback",
            "chapter_heading_font_missing_glyphs",
            "chapter_leading_limited",
            "chapter_title_exceeds_sink",
            "monospace_font_fallback",
            "monospace_font_missing_glyphs",
            "monospace_font_not_fixed_pitch",
            "collation_marks_dense",
            "collation_marks_obscured",
            "creep_excessive",
            "caliper_preview_only",
            "custom_signatures_extra",
            "custom_signatures_short",
            "empty_signature_pass",
            "blank_signature_selection",
            "uniform_signature_padding",
            "drawn_small_caps",
            "drop_cap_skipped",
            "drop_cap_cursive_skipped",
            "drop_cap_font_fallback",
            "dropped_content",
            "edit_caption_hidden",
            "edit_caption_masked",
            "edit_fallback_plain",
            "edit_lost_footnotes",
            "edit_lost_formatting",
            "edit_lost_ruby",
            "fallback_font_used",
            "font_fallback",
            "font_missing_style_face",
            "heading_ornament_not_faded",
            "inner_gutter_narrow",
            "printed_gutter_narrow",
            "line_overflow",
            "text_outside_trim",
            "chapter_folio_overlap",
            "added_page_text_overflow",
            "line_overflow_summary",
            "missing_glyphs",
            "mixed_page_sizes",
            "nudge_same_page_skipped",
            "outer_margins_narrow",
            "page_range_duplicates",
            "page_range_selection",
            "page_range_invalid",
            "pages_scaled_down",
            "plate_caption_long",
            "preformatted_lines_exceed_measure",
            "preformatted_without_monospace_font",
            "preset_unknown_enum_value",
            "running_head_truncated",
            "sheet_orientation_mismatch",
            "source_pdf_form_appearance",
            "source_pdf_unknown_filter",
            "source_pdf_recovered_streams",
            "source_pdf_undecodable_streams",
            "source_pdf_unflattened_annotations",
            "spine_thick",
            "printed_spine_thick",
            "split_added_pages_changed",
            "book_print_selection_reset",
            "split_compile_limit_exceeded",
            "split_container_exceeded",
            "split_volume_overshoot",
            "long_word",
            "missing_space",
            "static_index_pages",
            "svg_ignores_raster_settings",
            "fallback_fonts_not_embedded",
            "system_font_not_embedded",
            "text_page_direction_mismatch",
            "trim_marks_suppressed",
            "mixed_size_marks_suppressed",
            "spine_bounds_suppressed",
            "back_page_clipped",
            "creep_clips_page",
            "creep_limited",
            "page_sides_swapped",
            "sewing_tape_ignored",
            "back_marks_clipped",
            "sewing_marks_suppressed",
            "unassigned_chapters",
            "unreadable_image",
            "unreadable_layout_asset",
            "verse_paragraphs_set",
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

    #[test]
    fn preset_font_not_loaded_warning_stays_adapter_neutral() {
        let warn = StructuredWarning::preset_font_not_loaded("EB Garamond".into());
        assert!(
            !warn.message.contains("Assets"),
            "core warning must not name a Studio screen: {}",
            warn.message
        );
        assert_eq!(
            warn.detail,
            Some(WarningDetail::PresetFontNotLoaded {
                font_family: "EB Garamond".into(),
            })
        );
    }
}

use serde::{Deserialize, Serialize};

use crate::images::ImageRole;
use crate::importer::StructurePolicy;
use crate::model::{
    AddedPageKind, ImpositionFormat, ImpositionSpec, PageDirection, PhysicalBook, SourceFormat,
    TextDirection, format_f64_compact, is_cjk_traditionally_vertical_language, is_rtl_language,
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
///
/// Each kind carries its English message, so `WarningDetail::X { .. }.into()` is the whole
/// warning. Where the text also names something the detail does not store (a page, a file, a
/// reason), it is only the part the detail knows, and a [`StructuredWarning`] constructor
/// completes the sentence.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WarningDetail {
    #[error(
        "trim_marks is enabled, but source pages fill the sheet cell with < 2.5 mm margin so corner trim marks were omitted (no trim allowance on full-bleed sheets)"
    )]
    TrimMarksSuppressed,
    #[error("{} omitted.", misfit_marks(*.trim, *.spine))]
    MixedSizeMarksSuppressed { trim: bool, spine: bool },
    #[error(
        "No room for {}. Increase the sheet margin or sheet size.",
        missing_ticks(*.head, *.tail)
    )]
    SpineBoundsSuppressed { head: bool, tail: bool },
    #[error(
        "Print offsets {} on the {}. {}",
        if .hidden_signatures.is_empty() { "clip a page" } else { "hide an entire page" },
        .side.words(),
        shift_fix_words(.fields)
    )]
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
    #[error("{}", creep_clip_words(*.loss_mm, .hidden_signatures))]
    CreepClipsPage {
        loss_mm: f64,
        hidden_signatures: Vec<usize>,
    },
    #[error(
        "Automatic creep needs {required_mm:.2} mm but stops at {applied_mm} mm. Use fewer sheets per signature."
    )]
    CreepLimited { required_mm: f64, applied_mm: f64 },
    #[error("The page range puts outside margins at the fold. Check odd and even pages.")]
    PageSidesSwapped,
    #[error(
        "Two sewing stations leave no space for tapes. Use at least three stations or set tape width to zero."
    )]
    SewingTapeIgnored,
    #[error(
        "Print offsets clip {} marks ({}). {}",
        .side.words(),
        clipped_marks([*.fold, *.trim, *.sewing, *.spine_bounds, *.collation]),
        shift_fix_words(.fields)
    )]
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
    #[error(
        "Sewing marks omitted because the holes would overlap. Adjust the end inset, station count or tape width."
    )]
    SewingMarksSuppressed,
    #[error(
        "({page_w_mm:.1}×{page_h_mm:.1} mm) {}",
        scaled_down_words([*.cell_w_mm, *.cell_h_mm], *.format, *.scale_percent)
    )]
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
    #[error(
        "Reading pages leave {inner_mm:.1} mm at the fold. Allow at least {recommended_mm:.1} mm for a {spine_mm:.1} mm spine."
    )]
    InnerGutterNarrow {
        inner_mm: f64,
        spine_mm: f64,
        recommended_mm: f64,
    },
    #[error(
        "Printed sheets leave as little as {inner_mm:.1} mm at the fold. Allow at least {recommended_mm:.1} mm for a {spine_mm:.1} mm spine."
    )]
    PrintedGutterNarrow {
        inner_mm: f64,
        spine_mm: f64,
        recommended_mm: f64,
        signature_margins: Vec<SignatureMargin>,
    },
    #[error(
        "Margins below {min_mm} mm risk clipping. Outer {outer_mm} mm, top {top_mm} mm, bottom {bottom_mm} mm."
    )]
    // The configured values, unrounded: a reader finds the affected edges by comparing them
    // with the minimum, including an edge less than half a tenth below it.
    OuterMarginsNarrow {
        outer_mm: f64,
        top_mm: f64,
        bottom_mm: f64,
        min_mm: f64,
    },
    /// The text block is narrower than `min_em` body ems.
    #[error(
        "The text block is {measure_em:.1} em wide, below {min_em} em. Justified lines this short open wide word gaps."
    )]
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
    #[error(
        "{} smaller than their proportions on this page, to leave the text block its smallest size.",
        held_margins(*.horizontal, *.vertical)
    )]
    MarginsHeldForText {
        horizontal: bool,
        vertical: bool,
        /// The text block size the held margins leave.
        text_mm: f64,
    },
    #[error(
        "{distinct_count} distinct character(s) have no glyph in loaded fonts (e.g. {samples}) and may render blank/tofu; register a font covering these scripts or choose another font family"
    )]
    MissingGlyphs {
        distinct_count: usize,
        samples: String,
    },
    #[error("uses fallback font {family} for “{sample}”.")]
    FallbackFontUsed { family: String, sample: String },
    #[error(
        "requested font '{requested_font}' is not loaded (loaded: {loaded_fonts}); Typst fell back to another font"
    )]
    FontFallback {
        requested_font: String,
        loaded_fonts: String,
    },
    #[error(
        "body font '{font_family}' covers none of this book's text; Typst fell back to another font"
    )]
    BodyFontNoCoverage { font_family: String },
    #[error(
        "requested chapter-heading font '{requested_font}' is not loaded; Typst fell back to the body font"
    )]
    ChapterHeadingFontFallback { requested_font: String },
    #[error(
        "chapter-heading font '{font_family}' lacks {count} distinct character(s) used in headings (e.g. {samples}); those glyphs fall back to the body font"
    )]
    ChapterHeadingFontMissingGlyphs {
        font_family: String,
        count: usize,
        samples: String,
    },
    #[error(
        "requested drop-cap font '{requested_font}' is not loaded; Typst fell back to another font"
    )]
    DropCapFontFallback { requested_font: String },
    #[error(
        "requested monospace font '{requested_font}' is not loaded. Preformatted text uses the body font"
    )]
    MonospaceFontFallback { requested_font: String },
    #[error(
        "monospace font '{font_family}' lacks {count} distinct character(s) used in preformatted text ({samples}). These characters may print in another font or be missing"
    )]
    MonospaceFontMissingGlyphs {
        font_family: String,
        count: usize,
        samples: String,
    },
    #[error(
        "selected monospace font '{font_family}' is proportional. Columns in preformatted text may be misaligned"
    )]
    MonospaceFontNotFixedPitch { font_family: String },
    #[error(
        "preformatted text uses the body font. Choose a fixed-pitch font to keep columns aligned"
    )]
    PreformattedWithoutMonospaceFont,
    #[error(
        "{count} preformatted line(s) exceed the text column. The widest (“{}”) measures {widest_mm:.1} mm in a {measure_mm:.1} mm column",
        .sample.as_deref().unwrap_or_default()
    )]
    PreformattedLinesExceedMeasure {
        count: usize,
        widest_mm: f64,
        measure_mm: f64,
        /// Text from the widest affected line on the reported page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        sample: Option<String>,
    },
    #[error(
        "{count} running head(s) were truncated with an ellipsis to fit the page width (e.g. '{sample}')"
    )]
    RunningHeadTruncated { count: usize, sample: String },
    #[error(
        "font '{font_family}' lacks native small-caps (smcp) glyphs; small caps are synthesized from scaled capitals"
    )]
    DrawnSmallCaps { font_family: String },
    #[error(
        "{count} chapter title(s) wrap taller than the chapter top sink (e.g. '{sample_title}': {title_height_mm:.1} mm vs {sink_mm:.1} mm)"
    )]
    ChapterTitleExceedsSink {
        count: usize,
        sample_title: String,
        title_height_mm: f64,
        sink_mm: f64,
    },
    #[error(
        "chapter node {node_id} requested {requested_pt:.3} pt leading. The body type sets a minimum of {effective_pt:.3} pt. Reduce the chapter adjustment or increase the book's leading."
    )]
    ChapterLeadingLimited {
        node_id: u32,
        requested_pt: f64,
        effective_pt: f64,
    },
    #[error(
        "behind-title ornament '{asset_id}' could not be faded for print and prints at full strength"
    )]
    HeadingOrnamentNotFaded { role: ImageRole, asset_id: String },
    #[error("preset field '{field}' has unrecognized value '{value}'; default value was used")]
    PresetUnknownEnumValue { field: String, value: String },
    #[error(
        "Could not apply initial '{asset_id}' in chapter {node_id}. Check the opening paragraph and the letter on the artwork."
    )]
    DropCapSkipped { node_id: u32, asset_id: String },
    #[error(
        "drop_cap skipped on chapter(s) starting with cursive-joining script (e.g. Arabic) to preserve letter joining and line alignment"
    )]
    DropCapCursiveSkipped,
    #[error("{count} paragraph(s) with short line-broken lines were set line by line as verse")]
    VerseParagraphsSet { count: usize },
    #[error(
        "font family '{font_family}' has {} or fall back to another font",
        missing_face_words(*.italic)
    )]
    FontMissingStyleFace { font_family: String, italic: bool },
    #[error(
        "unreadable {} '{asset_id}'{}",
        layout_asset_words(*.role).0,
        drop_cap_letter(*.role, .letter)
    )]
    UnreadableLayoutAsset {
        role: ImageRole,
        asset_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        letter: Option<String>,
    },
    #[error(
        "Creep ({creep_mm:.2} mm) leaves less than 2 mm of the printed gutter ({margin_inner_mm:.1} mm). Text may be clipped at the fold."
    )]
    CreepExcessive { creep_mm: f64, margin_inner_mm: f64 },
    /// A preview of stock outside the thickness range a book can store.
    #[error(
        "Paper caliper {} mm is for this preview only. A book saves {min_mm:.2} to {max_mm:.2} mm.",
        format_f64_compact(*.caliper_mm)
    )]
    CaliperPreviewOnly {
        caliper_mm: f64,
        min_mm: f64,
        max_mm: f64,
    },
    #[error(
        "{duplicate_count} duplicate page selection(s) in the requested range (e.g. {})",
        page_list(.sample_pages)
    )]
    PageRangeDuplicates {
        duplicate_count: usize,
        sample_pages: Vec<usize>,
    },
    #[error("{}", page_selection_words(*.selected_pages, *.total_pages, *.reordered, *.only_blank))]
    PageRangeSelection {
        selected_pages: usize,
        total_pages: usize,
        reordered: bool,
        #[serde(default)]
        only_blank: bool,
    },
    #[error("page_range is invalid")]
    PageRangeInvalid {
        reason: PageRangeErrorKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        limit: Option<usize>,
    },
    #[error(
        "custom_signatures sums to {requested_sheets} sheet(s), fewer than the {needed_sheets} sheet(s) required; added trailing signature(s) to fit all pages"
    )]
    CustomSignaturesShort {
        requested_sheets: usize,
        needed_sheets: usize,
    },
    #[error(
        "custom_signatures requests {requested_sheets} sheet(s), {needed_sheets} needed. The {extra_sheets} extra sheet(s) add {extra_blank_pages} blank pages."
    )]
    CustomSignaturesExtra {
        requested_sheets: usize,
        extra_sheets: usize,
        extra_blank_pages: usize,
        needed_sheets: usize,
    },
    #[error(
        "Uniform signatures add {extra_sheets} extra sheet(s) to the book ({extra_blank_pages} blank pages)."
    )]
    UniformSignaturePadding {
        extra_sheets: usize,
        extra_blank_pages: usize,
    },
    #[error(
        "{} only prints no book content for {}. Keep blank sides for alignment.",
        if *.backs_only { "Backs" } else { "Fronts" },
        first_of_signatures(*.signature, .additional_signatures.len())
    )]
    EmptySignaturePass {
        signature: usize,
        backs_only: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
        additional_signatures: Vec<usize>,
    },
    #[error(
        "{} only blank book pages. Check the selected pages before printing.",
        match .signatures.as_slice() { [n] => format!("Signature {n} contains"), many => format!("{} signatures contain", many.len()) }
    )]
    BlankSignatureSelection { signatures: Vec<usize> },
    #[error(
        "{} is configured on a landscape sheet ({sheet_w_mm:.1}×{sheet_h_mm:.1} mm) with portrait pages ({page_w_mm:.1}×{page_h_mm:.1} mm); switch the sheet to portrait orientation for upright folded leaves",
        format_words(*.format)
    )]
    SheetOrientationMismatch {
        format: ImpositionFormat,
        sheet_w_mm: f64,
        sheet_h_mm: f64,
        page_w_mm: f64,
        page_h_mm: f64,
    },
    /// The sheet turned away from the orientation its printer corrections were measured on.
    #[error(
        "The printer corrections were measured on a {} sheet and the sheet is now {}. Print a calibration sheet to check them.",
        orientation(*.calibrated_portrait),
        orientation(!*.calibrated_portrait)
    )]
    CalibrationSheetTurned { calibrated_portrait: bool },
    /// The printer position was never checked, so the print may land off the middle of the
    /// paper and the back may not line up with the front.
    #[error(
        "Printed sheets only: the printer position is not checked. Print a calibration sheet, set the print offsets from its readings, then set printer_checked to true."
    )]
    PrinterNotChecked,
    #[error(
        "Reading pages alone make a {spine_mm:.1} mm spine, above the {limit_mm:.0} mm hand-binding comfort limit. Consider splitting the book."
    )]
    SpineThick {
        spine_mm: f64,
        limit_mm: f64,
        is_pdf: bool,
    },
    #[error(
        "The printed spine is {spine_mm:.1} mm, above the {limit_mm:.0} mm hand-binding comfort limit. {}",
        if *.is_pdf { "Use a page range to bind smaller volumes." } else { "Consider splitting the book." }
    )]
    PrintedSpineThick {
        spine_mm: f64,
        limit_mm: f64,
        is_pdf: bool,
    },
    #[error(
        "collation_marks enabled with {signatures} signatures (> {threshold}); stepped spine marks will pack closely and may become hard to distinguish visually"
    )]
    CollationMarksDense { signatures: usize, threshold: usize },
    #[error(
        "Sewing marks obscure the collation bar on {}. Move the sewing marks to the centerfold or space the stations farther apart.",
        match .signatures.as_slice() { [n] => format!("signature {n}"), many => format!("{} signatures", many.len()) }
    )]
    CollationMarksObscured { signatures: Vec<usize> },
    #[error(
        "declares vertical-rl (tategaki) writing mode{}; Typst 0.15 does not yet support native vertical text layout, so Quire will typeset horizontally {}",
        vertical_writing_words(*.right_bound).0,
        vertical_writing_words(*.right_bound).1
    )]
    VerticalWritingFallback { right_bound: bool },
    #[error("Unusually long word “{sample}”. Check for missing spaces.")]
    LongWord {
        node_id: u32,
        block_index: usize,
        sample: String,
    },
    #[error("Possible missing space after punctuation in “{sample}”.")]
    MissingSpace {
        node_id: u32,
        block_index: usize,
        sample: String,
    },
    #[error(
        "node {node_id} ('{title}') appears to contain static page numbers from the source edition that will not match newly typeset pages; exclude it or update entries manually"
    )]
    StaticIndexPages { node_id: u32, title: String },
    #[error(
        "page {page}: line overflows {} margin by {overflow_mm:.1} mm{}: \"{snippet}\"",
        if *.side == OverflowSide::Left { "left" } else { "right" },
        if *.clipped { " (clipped past trim edge)" } else { "" }
    )]
    LineOverflow {
        page: usize,
        overflow_mm: f64,
        clipped: bool,
        side: OverflowSide,
        snippet: String,
    },
    #[error("extends past the trim edge ({sample}). Shorten the text or adjust the layout")]
    TextOutsideTrim {
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
    },
    #[error("overlaps the page number ({sample}). Reduce the heading size or chapter offset")]
    ChapterFolioOverlap {
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
    },
    /// The text of an added page runs past the top or bottom of its text area, into the
    /// margin, while staying inside the trim (past the trim it is `TextOutsideTrim` instead).
    /// `sample` is the first line outside the text area; `added_page_id` names the page in
    /// `LayoutSpec::added_pages`. `signatures` lists the printed signatures that hold the page.
    #[error("is too long for its page and runs into the margin ({sample}). Shorten the text")]
    AddedPageTextOverflow {
        added_page_id: String,
        page_kind: AddedPageKind,
        sample: String,
        #[serde(default)]
        signatures: Vec<usize>,
    },
    #[error(
        "… and {additional_pages} more page(s) with line overflows (showing first {})",
        crate::diagnostics::MAX_REPORTED_OVERFLOWS
    )]
    LineOverflowSummary { additional_pages: usize },
    #[error("source PDF appears damaged or truncated")]
    SourcePdfDamaged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        page: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        missing_pages: Option<usize>,
    },
    #[error(
        "page {page} is missing {count} printable annotation(s) without a usable appearance stream (/AP /N). Flatten annotations in the source PDF and try again"
    )]
    SourcePdfUnflattenedAnnotations { page: usize, count: usize },
    #[error(
        "page {page} has {count} form field(s) that may print blank or show an old value. Check the values and flatten the form in the source PDF before importing it again"
    )]
    SourcePdfFormAppearance { page: usize, count: usize },
    #[error("Quire couldn’t verify source page {page}. Check it before printing")]
    SourcePdfUnknownFilter { page: usize },
    #[error(
        "recovered content on source PDF page {page} despite a checksum error. Check the page before printing"
    )]
    SourcePdfRecoveredStreams { page: usize, count: usize },
    #[error(
        "source PDF page {page} may be incomplete. Could not decode {count} content stream(s) for imposition. Export a fresh PDF and import it again before printing"
    )]
    SourcePdfUndecodableStreams { page: usize, count: usize },
    #[error(
        "source PDF contains mixed page sizes ({min_w_mm:.1}–{max_w_mm:.1} × {min_h_mm:.1}–{max_h_mm:.1} mm); each page will be scaled/placed individually inside its sheet cell"
    )]
    MixedPageSizes {
        min_w_mm: f64,
        max_w_mm: f64,
        min_h_mm: f64,
        max_h_mm: f64,
    },
    #[error("{detail}")]
    DroppedContent { detail: String },
    #[error(
        "EPUB contains META-INF/encryption.xml declaring encrypted/DRM content; protected chapters may fail to parse or render as unreadable text"
    )]
    EpubDrmDetected,
    #[error("archive contains duplicate entry '{entry}'; using last occurrence")]
    #[serde(alias = "epub_duplicate_archive_entry")]
    ArchiveDuplicateEntry { entry: String },
    #[error("{path}: non-UTF-8 bytes detected; decoded as Windows-1252/Latin-1")]
    EpubLegacyEncoding { path: String },
    #[error("OPF spine repeats itemref '{idref}'; duplicate chapter content imported")]
    EpubDuplicateSpineItem { idref: String },
    #[error("spine file '{path}' is missing from the EPUB archive and was skipped")]
    EpubMissingSpineFile { path: String },
    #[error("spine item '{idref}' is not in the OPF manifest and was skipped")]
    EpubUnknownSpineIdref { idref: String },
    #[error(
        "OPF metadata declares language '{opf_lang}', but chapter XHTML declares '{xhtml_lang}'"
    )]
    EpubLanguageMismatch {
        opf_lang: String,
        xhtml_lang: String,
    },
    #[error(
        "the source binds its pages on the left, but its text runs from right to left; the book starts with right-to-left text and right-bound pages"
    )]
    EpubRtlDirectionConflict,
    #[error(
        "the single-chapter rule does not apply to EPUB; the table of contents set the chapters"
    )]
    EpubStructurePolicyIgnored,
    #[error(
        "the EPUB has no usable table of contents, so the chosen structure rule was not applied"
    )]
    EpubStructurePolicyWithoutToc,
    #[error(
        "the chosen structure rule does not apply to HTML; the automatic rule set the chapters"
    )]
    HtmlStructurePolicyIgnored,
    #[error("the contents lists in the EPUB navigation document were left out of the text")]
    EpubNavigationListsSkipped,
    #[error(
        "manuscript title was overly long ({original_len} chars) and was truncated to {max_len} characters for safe typesetting"
    )]
    EpubTitleTruncated { original_len: usize, max_len: usize },
    #[error("OPF spine declares unrecognized page-progression-direction='{value}'; ignoring")]
    EpubUnrecognizedDirection { value: String },
    #[error("declares unrecognized primary-writing-mode='{value}'; ignoring")]
    EpubUnrecognizedWritingMode { value: String },
    #[error("{path}: unsupported or malformed data: URI image was omitted")]
    EpubMalformedDataImage { path: String },
    /// Text after an HTML element whose content is raw text (`script`, `style`, `title`,
    /// `noscript`) and whose end tag is missing: the element hid `words` words of it.
    #[error(
        "{words} {} missing from '{path}': a <{element}> tag before {} is never closed; close it in the file and import again",
        if *.words == 1 { "word is" } else { "words are" },
        if *.words == 1 { "it" } else { "them" }
    )]
    ImportTextHiddenByUnclosedTag {
        path: String,
        element: String,
        words: usize,
    },
    #[error("{path}: remote image '{url}' is not fetched offline and was omitted")]
    #[serde(alias = "epub_remote_image_omitted")]
    ImportRemoteImageOmitted { path: String, url: String },
    #[error("{path}: missing image '{image_path}'")]
    #[serde(alias = "epub_missing_image")]
    ImportMissingImage { path: String, image_path: String },
    #[error(
        "local image '{path}' is not loaded from disk; embed images as data URIs, package as .epub, or replace images in the project"
    )]
    MarkdownLocalImageOmitted { path: String },
    #[error("{count} external link URL(s) stripped (visible link text kept for print)")]
    MarkdownLinksStripped { count: usize },
    #[error("{count} nested list item(s) flattened to a single list level")]
    MarkdownNestedListsFlattened { count: usize },
    /// No longer emitted (fenced code imports as preformatted text); older archives carry it.
    #[error("{count} fenced code block(s) imported as blockquotes")]
    MarkdownCodeBlocksFlattened { count: usize },
    /// No longer emitted (`<pre>` imports as preformatted text); older archives carry it.
    #[error("{count} preformatted block(s) imported as blockquotes")]
    ImportPreformattedBlocksFlattened { count: usize },
    /// Images that stood inside a sentence and were placed below its text.
    #[error(
        "{count} image(s) inside sentences were moved below that text; images print on their own line"
    )]
    ImportInlineImagesMoved { count: usize },
    /// Notes without note markup that print as footnotes on the evidence of their class, their
    /// place, or their links.
    #[error(
        "{count} note(s) without note markup now print as footnotes, recognized by their class, their place, or their links"
    )]
    ImportNotesInferred { count: usize },
    /// "Notes" headings and sections left out because their notes all print as footnotes.
    #[error(
        "{count} notes heading(s) or section(s) were left out because all of their notes now print as footnotes"
    )]
    ImportEmptiedNotesRemoved { count: usize },
    /// Notes that a reference names and that stayed regular text because they hold an image, a
    /// table, a heading, or preformatted text.
    #[error(
        "{count} note(s) with an image, a table, a heading, or preformatted text were kept as regular text, because a footnote cannot hold that; the reference(s) to them are plain text"
    )]
    ImportRichNotesKept { count: usize },
    #[error("{count} strikethrough span(s) imported as plain text")]
    MarkdownStrikethroughFlattened { count: usize },
    #[error("unresolved footnote reference '[^{label}]' kept as literal text")]
    MarkdownUnresolvedFootnote { label: String },
    #[error("malformed YAML frontmatter was skipped")]
    MarkdownMalformedFrontmatter,
    #[error(
        "Markdown table with {original_columns} columns was truncated to {max_columns} columns for print"
    )]
    MarkdownComplexTableTruncated {
        original_columns: usize,
        max_columns: usize,
    },
    /// A footnote or endnote reference whose note the document lacks, or that names none (`id` is
    /// `None`).
    #[error(
        "unresolved {} reference{} was omitted",
        if *.endnote { "endnote" } else { "footnote" },
        .id.as_ref().map(|id| format!(" '{id}'")).unwrap_or_default()
    )]
    DocxUnresolvedNote {
        endnote: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        id: Option<String>,
    },
    #[error(
        "resolved {insertions} tracked insertion(s) (accepted) and {deletions} tracked deletion(s) (omitted) in Word document"
    )]
    DocxTrackChangesResolved { insertions: usize, deletions: usize },
    #[error("{count} Word comment(s) were omitted for print")]
    DocxCommentsOmitted { count: usize },
    #[error(
        "{count} Word header/footer part(s) were omitted (Quire generates running headers and page numbers)"
    )]
    DocxHeadersFootersOmitted { count: usize },
    #[error(
        "{count} generated Word layout/index field(s) (such as TOC or page numbers) were omitted"
    )]
    DocxFieldsOmitted { count: usize },
    #[error("{count} dynamic Word field(s) were flattened to their visible text")]
    DocxFieldsFlattened { count: usize },
    #[error("{count} hyperlink URL(s) stripped (visible link text kept for print)")]
    DocxLinksStripped { count: usize },
    #[error("{count} hidden text run(s) marked vanished were omitted")]
    DocxHiddenTextOmitted { count: usize },
    #[error(
        "{count} Word drop-cap frame(s) were merged into paragraph text (use drop-cap typography settings for print initials)"
    )]
    DocxDropCapsFlattened { count: usize },
    #[error(
        "{count} explicit bidirectional override wrapper(s) were flattened to logical text order"
    )]
    DocxBidiOverridesFlattened { count: usize },
    #[error("{count} all-caps or small-caps text run(s) kept their underlying letter casing")]
    DocxTextCasingFlattened { count: usize },
    #[error("{count} unmapped legacy Symbol/Wingdings character(s) were omitted")]
    DocxSymbolsOmitted { count: usize },
    #[error("{count} Word text box(es) were omitted to preserve main reading order")]
    DocxTextBoxesDropped { count: usize },
    #[error("{count} Word shape, SmartArt, or chart object(s) were omitted")]
    DocxShapesOmitted { count: usize },
    #[error("{count} Word equation(s) were flattened to plain text")]
    DocxEquationsFlattened { count: usize },
    #[error("{count} floating image(s) were placed inline in reading order")]
    DocxFloatingImagesInlined { count: usize },
    #[error(
        "{count} embedded media file(s) in unsupported format(s) ({formats}) were omitted; convert to PNG, JPEG, or SVG first"
    )]
    DocxUnsupportedMedia { formats: String, count: usize },
    #[error(
        "{count} complex Word table(s) (merged cells, nested tables, or over 64 columns) were simplified to a rectangular grid"
    )]
    DocxComplexTablesSimplified { count: usize },
    #[error("{count} nested list item(s) were flattened to a single list level")]
    DocxNestedListsFlattened { count: usize },
    #[error("{count} strikethrough span(s) were imported as plain text")]
    DocxStrikethroughFlattened { count: usize },
    #[error("embedded Word macro project (vbaProject.bin) was ignored for security")]
    DocxMacrosIgnored,
    #[error(
        "embedded {count} SVG illustration(s) with raster PNG fallback placeholders for .docx compatibility; Word 2019+, LibreOffice, and Quire use the crisp SVG, while viewers without OOXML SVG support (such as older Word builds, Google Docs, Apple Pages, or Affinity) display the placeholder"
    )]
    DocxExportSvgCompatibility { count: usize },
    #[error(
        "Word ties facing-page margins and odd/even headers to printed page numbers; starting at {first} or after reflowable unnumbered pages may flip facing sides in Word. Use PDF export for exact physical recto/verso parity."
    )]
    DocxExportPageNumberParity { first: u16 },
    #[error(
        "omitted {count} illustration(s) marked hidden in image settings; enable include_hidden_images to include them"
    )]
    ExportHiddenImagesOmitted { count: usize },
    #[error(
        "transcoded {count} WebP illustration(s) to lossless PNG for .docx compatibility across Word, LibreOffice, and Affinity Publisher"
    )]
    ExportWebpTranscodedToPng { count: usize },
    #[error(
        "flattened {count} nested container heading(s) into top-level '#' sections because Markdown ATX headings support a single container tier"
    )]
    ExportMarkdownContainersFlattened { count: usize },
    #[error(
        "omitted {count} illustration(s) from single-file Markdown export because image bundling is disabled"
    )]
    ExportMarkdownImagesOmitted { count: usize },
    #[error(
        "{count} preformatted block(s) lost styling or footnotes in Markdown code fences, which hold plain text only"
    )]
    ExportMarkdownPreformattedFlattened { count: usize },
    #[error(
        "{count} aligned paragraph(s) or heading(s) lost their alignment because Markdown has none"
    )]
    ExportMarkdownAlignmentDropped { count: usize },
    #[error(
        "{count} list(s) numbered with letters or Roman numerals are numbered 1, 2, 3 because Markdown numbers lists with digits only"
    )]
    ExportMarkdownListNumberingDropped { count: usize },
    #[error(
        "{count} table(s) without a header row got their first row as the header because Markdown tables require one"
    )]
    ExportMarkdownTableHeaderAdded { count: usize },
    #[error("skipped illustration '{asset_id}' during export")]
    ExportImageOmitted { asset_id: String },
    #[error("{}; supply it locally via --font-path", unbundled_font_words(.family, *.reason))]
    TypstBundleFontSkipped {
        family: String,
        reason: TypstFontSkipReason,
    },
    #[error(
        "preset artwork '{asset_id}' ({role}) is not loaded in this project's custom assets; cleared to typographic fallback"
    )]
    PresetAssetNotLoaded { asset_id: String, role: String },
    #[error(
        "preset artwork '{asset_id}' ({role}) did not match the loaded asset's SHA-256 digest; skipped to avoid binding wrong artwork"
    )]
    PresetAssetHashMismatch { asset_id: String, role: String },
    #[error(
        "preset artwork '{asset_id}' ({role}) matched a custom asset shadowed by a book asset with the same ID; skipped to avoid binding book artwork"
    )]
    PresetAssetShadowedByBook { asset_id: String, role: String },
    #[error("preset font '{font_family}' is not currently loaded; load it or choose another font")]
    PresetFontNotLoaded { font_family: String },
    #[error(
        "preset targets schema version {schema_version} (newer than supported version {supported_version}); unknown fields were ignored"
    )]
    PresetNewerVersion {
        schema_version: u32,
        supported_version: u32,
    },
    #[error(
        "pre-typeset PDF project: applied imposition and paper caliper settings only; typography and layout fields were skipped"
    )]
    PresetPdfTypographySkipped,
    #[error("... and {count} additional preset warning(s) omitted")]
    PresetWarningsOmitted { count: usize },
    #[error(
        "combined files declare different languages ('{primary_lang}' vs '{other_lang}'); kept '{primary_lang}' as the book language"
    )]
    CombineLanguageMismatch {
        primary_lang: String,
        other_lang: String,
    },
    #[error(
        "combined files mix left-to-right and right-to-left writing directions; verify text and page direction settings"
    )]
    CombineDirectionMismatch,
    #[error(
        "undo/redo history exceeded the 128 MiB asset memory limit, so the oversized history entry was dropped"
    )]
    UndoBudgetExceeded,
    /// The book was saved by a later release (`found`) than this one (`supported`). Settings that
    /// release added are not read, so saving here drops them.
    #[error(
        "book was saved by Quire {found}, newer than this release ({supported}); settings added after {supported} are not kept when it is saved here"
    )]
    ArchiveNewerVersion { found: String, supported: String },
    #[error(
        "block structure could not be partially spliced; replaced block with plain text (use format='markup' for lossless inline edits)"
    )]
    EditFallbackPlain,
    #[error(
        "edited span overlapped {count} ruby/furigana annotation(s) which were replaced by plain text; untouched ruby annotations in this block were preserved"
    )]
    EditLostRuby { count: usize },
    #[error("edited span overlapped {count} inline footnote(s) which were flattened to plain text")]
    EditLostFootnotes { count: usize },
    #[error(
        "edited span crossed {count} inline formatting span(s) (emphasis, strong, super/subscript, or line break); use format='markup' for lossless inline edits"
    )]
    EditLostFormatting { count: usize },
    #[error(
        "edited source caption is currently masked by an active caption_override on image '{asset_id}'; update or clear caption_override to display this change"
    )]
    EditCaptionMasked { asset_id: String },
    #[error(
        "edited source caption belongs to hidden image '{asset_id}'; change image placement to display this change"
    )]
    EditCaptionHidden { asset_id: String },
    #[error("imported as 1 chapter because no {}", no_headings_words(*.format))]
    ImportNoHeadingsSingleChapter { format: SourceFormat },
    #[error(
        "imported {} ({}): {}{chapter_count} chapter(s)",
        source_format_words(*.format),
        split_rule_words(*.split_rule),
        part_count_words(*.part_count)
    )]
    ImportStructureSummary {
        format: SourceFormat,
        split_rule: ImportSplitRule,
        part_count: usize,
        chapter_count: usize,
    },
    #[error(
        "{} kept untitled (numbered at display and typeset time).",
        untitled_words(*.untitled_parts, *.untitled_chapters)
    )]
    ImportUntitledHeadings {
        untitled_chapters: usize,
        untitled_parts: usize,
    },
    /// A chapter's first paragraph repeated its `title` word for word and was removed, so the
    /// title is not printed twice.
    #[error(
        "removed the first paragraph of chapter '{title}' because it repeats the chapter title"
    )]
    ImportTitleParagraphRemoved { title: String },
    /// The chosen `policy` splits at a level the source has nothing at. It was kept as chosen.
    /// `present_levels` are the levels the source has, in order: heading levels, or
    /// contents-list levels in an EPUB.
    #[error(
        "the chosen heading policy ({}) needs {} {} only",
        structure_policy_words(*.policy),
        missing_levels_words(*.format),
        level_list(.present_levels)
    )]
    ImportPolicyLevelsMissing {
        format: SourceFormat,
        policy: StructurePolicy,
        present_levels: Vec<u8>,
    },
    #[error(
        "spine item '{idref}' references external resource '{url}' which is not fetched offline and was skipped"
    )]
    EpubRemoteSpineItemOmitted { idref: String, url: String },
    #[error(
        "{path}: complex CSS selector matching reached safety budget; for the remaining elements, rules that combine classes or name surrounding elements no longer set alignment, italics, or bold, and other styles still apply"
    )]
    EpubComplexCssBudgetReached { path: String },
    #[error(
        "{path}: CSS rule limit reached; further stylesheet rules may be skipped, including new properties for selectors already read, so some alignment, italics, or bold may be missing; rules already read and inline styles still apply"
    )]
    EpubCssRuleLimitReached { path: String },
    #[error("... and {count} additional import warning(s) omitted")]
    EpubWarningsOmitted { count: usize },
    #[error(
        "The book language '{lang}' is right-to-left. In volume {volume_id}, {}. Check these settings if loading an older archive.",
        rtl_conflict_words(*.text_rtl, *.page_rtl)
    )]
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
    #[error("The book language '{lang}' is right-to-left, but text_direction is 'ltr'.")]
    BookRtlTextDirectionMismatch { lang: String },
    #[error("{}", body_script_words(*.rtl_text, *.rtl_letters, *.ltr_letters))]
    BodyScriptDirectionMismatch {
        rtl_text: bool,
        rtl_letters: usize,
        ltr_letters: usize,
    },
    #[error("text_direction is {}", page_direction_words(*.rtl_text))]
    TextPageDirectionMismatch { rtl_text: bool },
    #[error(
        "book language '{lang}' has no OPF page-progression-direction or vertical CSS; defaulting to horizontal left-bound (LTR) layout; set page_direction: 'rtl' if you prefer right-bound pages"
    )]
    BookCjkDefaultLtr { lang: String },
    #[error(
        "plate caption for '{asset_id}' is very long for this trim size and may clip at the bottom edge; shorten the caption or use a larger trim"
    )]
    PlateCaptionLong { asset_id: String },
    #[error("unreadable image '{asset_id}' in '{chapter_title}'")]
    UnreadableImage {
        asset_id: String,
        chapter_title: String,
    },
    #[error(
        "vector SVG '{asset_id}' ignores grayscale/levels raster settings and will print in its original SVG colors"
    )]
    SvgIgnoresRasterSettings { asset_id: String },
    #[error("{count} non-boilerplate chapter(s) are not assigned to any physical volume")]
    UnassignedChapters { count: usize },
    #[error(
        "chapter_start is 'same_page' and nudging did not reduce total short trailing pages ({before_count} -> {after_count}); skipped committing overrides to avoid reshuffling downstream chapters"
    )]
    NudgeSamePageSkipped {
        before_count: usize,
        after_count: usize,
    },
    #[error(
        "Automatic fallback fonts were omitted to fit the archive size limit. Check font coverage on other devices."
    )]
    FallbackFontsNotEmbedded,
    #[error(
        "system font '{family}' {}; other devices without this font installed will fall back to another font",
        unembedded_font_words(*.reason)
    )]
    SystemFontNotEmbedded {
        family: String,
        reason: SystemFontSkipReason,
    },
    #[error(
        "respect_containers: container '{container_title}' (~{estimated_pages} est. pages) exceeded target_pages ({target_pages}) and was split across {volume_count} physical volumes"
    )]
    SplitContainerExceeded {
        container_title: String,
        estimated_pages: usize,
        target_pages: usize,
        volume_count: usize,
    },
    #[error(
        "volume {volume_id} estimated size ({estimated_pages} pages) exceeds target_pages ({target_pages}) by more than 35% (large chapter or container boundary)"
    )]
    SplitVolumeOvershoot {
        volume_id: u32,
        estimated_pages: usize,
        target_pages: usize,
    },
    /// Draft-wide change in printed copies of user-added book pages.
    #[error(
        "this split changes which copies of added pages print ({removed} removed, {added} added). Review the inserts in each book"
    )]
    SplitAddedPagesChanged { removed: usize, added: usize },
    #[error(
        "Book {volume_id} changed. Previous {} cleared.",
        cleared_selection(*.page_range, *.custom_signatures)
    )]
    BookPrintSelectionReset {
        volume_id: u32,
        page_range: bool,
        custom_signatures: bool,
    },
    #[error(
        "Book {volume_id}: numbering anchor “{chapter_title}” was not matched in the incoming manuscript; numbering now starts at the first chapter."
    )]
    PageNumberStartReset {
        volume_id: u32,
        chapter_title: String,
    },
    #[error(
        "Book {volume_id}: page numbering anchor “{chapter_title}” was removed; numbering now starts at the first chapter."
    )]
    PageNumberAnchorRemoved {
        volume_id: u32,
        chapter_title: String,
    },
    #[error(
        "volume {volume_id} estimated size ({words} words, ~{estimated_pages} est. pages) exceeds the active compile limit ({max_words} words / {max_pages} pages)"
    )]
    SplitCompileLimitExceeded {
        volume_id: u32,
        estimated_pages: usize,
        words: usize,
        max_pages: usize,
        max_words: usize,
    },
}

impl WarningDetail {
    /// The broad class a surface routes on. A kind without a class of its own is `General`; the
    /// tests pin every kind.
    pub fn code(&self) -> WarningCode {
        match self {
            Self::TrimMarksSuppressed => WarningCode::TrimMarksSuppressed,
            Self::MixedSizeMarksSuppressed { .. } => WarningCode::MixedSizeMarksSuppressed,
            Self::SpineBoundsSuppressed { .. } => WarningCode::SpineBoundsSuppressed,
            Self::BackMarksClipped { .. } => WarningCode::BackMarksClipped,
            Self::SewingTapeIgnored => WarningCode::SewingTapeIgnored,
            Self::PageSidesSwapped => WarningCode::PageSidesSwapped,
            Self::CreepLimited { .. } => WarningCode::CreepLimited,
            Self::CreepClipsPage { .. } => WarningCode::CreepClipsPage,
            Self::BackPageClipped { .. } => WarningCode::BackPageClipped,
            Self::SewingMarksSuppressed => WarningCode::SewingMarksSuppressed,
            Self::PagesScaledDown { .. } => WarningCode::PagesScaledDown,
            Self::InnerGutterNarrow { .. } | Self::PrintedGutterNarrow { .. } => {
                WarningCode::InnerGutterNarrow
            }
            Self::OuterMarginsNarrow { .. } => WarningCode::OuterMarginsNarrow,
            Self::NarrowTextColumn { .. } => WarningCode::NarrowTextColumn,
            Self::MarginsHeldForText { .. } => WarningCode::MarginsHeldForText,
            Self::MissingGlyphs { .. } => WarningCode::MissingGlyphs,
            Self::CreepExcessive { .. } => WarningCode::CreepExcessive,
            Self::PageRangeDuplicates { .. } | Self::PageRangeSelection { .. } => {
                WarningCode::PageRangeApplied
            }
            Self::PageRangeInvalid { .. } => WarningCode::PageRangeInvalid,
            Self::CustomSignaturesShort { .. } | Self::CustomSignaturesExtra { .. } => {
                WarningCode::CustomSignaturesMismatch
            }
            Self::UniformSignaturePadding { .. } => WarningCode::UniformSignaturePadding,
            Self::EmptySignaturePass { .. } | Self::BlankSignatureSelection { .. } => {
                WarningCode::EmptySignaturePass
            }
            Self::SheetOrientationMismatch { .. } => WarningCode::SheetOrientationMismatch,
            Self::CalibrationSheetTurned { .. } => WarningCode::CalibrationSheetTurned,
            Self::PrinterNotChecked => WarningCode::PrinterNotChecked,
            Self::SpineThick { .. } | Self::PrintedSpineThick { .. } => WarningCode::SpineThick,
            Self::CollationMarksDense { .. } => WarningCode::CollationMarksDense,
            Self::CollationMarksObscured { .. } => WarningCode::CollationMarksObscured,
            Self::VerticalWritingFallback { .. } => WarningCode::VerticalWritingFallback,
            Self::StaticIndexPages { .. } => WarningCode::StaticIndexPages,
            Self::LineOverflow { .. }
            | Self::AddedPageTextOverflow { .. }
            | Self::LineOverflowSummary { .. } => WarningCode::LineOverflow,
            Self::TextOutsideTrim { .. } => WarningCode::TextOutsideTrim,
            Self::ChapterFolioOverlap { .. } => WarningCode::ChapterFolioOverlap,
            Self::SourcePdfDamaged { .. }
            | Self::SourcePdfRecoveredStreams { .. }
            | Self::SourcePdfUndecodableStreams { .. } => WarningCode::SourcePdfDamaged,
            Self::MixedPageSizes { .. } => WarningCode::MixedPageSizes,
            Self::DroppedContent { .. }
            | Self::ImportTextHiddenByUnclosedTag { .. }
            | Self::MarkdownLocalImageOmitted { .. }
            | Self::MarkdownComplexTableTruncated { .. }
            | Self::DocxCommentsOmitted { .. }
            | Self::DocxHeadersFootersOmitted { .. }
            | Self::DocxFieldsOmitted { .. }
            | Self::DocxHiddenTextOmitted { .. }
            | Self::DocxSymbolsOmitted { .. }
            | Self::DocxTextBoxesDropped { .. }
            | Self::DocxShapesOmitted { .. }
            | Self::DocxUnsupportedMedia { .. }
            | Self::DocxMacrosIgnored
            | Self::SourcePdfFormAppearance { .. }
            | Self::ExportImageOmitted { .. } => WarningCode::DroppedContent,
            _ => WarningCode::General,
        }
    }

    /// Whether a [`StructuredWarning`] constructor must build this kind, because it completes the
    /// sentence or rounds the numbers. Converting the detail directly would skip that.
    fn needs_constructor(&self) -> bool {
        matches!(
            self,
            Self::MixedSizeMarksSuppressed { .. }
                | Self::PagesScaledDown { .. }
                | Self::FallbackFontUsed { .. }
                | Self::UnreadableLayoutAsset { .. }
                | Self::PageRangeInvalid { .. }
                | Self::TextOutsideTrim { .. }
                | Self::ChapterFolioOverlap { .. }
                | Self::AddedPageTextOverflow { .. }
                | Self::SourcePdfDamaged { .. }
                | Self::UnreadableImage { .. }
                | Self::UnassignedChapters { .. }
                | Self::VerticalWritingFallback { .. }
                | Self::ImportMissingImage { .. }
                | Self::EpubLanguageMismatch { .. }
                | Self::EpubUnrecognizedWritingMode { .. }
                | Self::DocxUnresolvedNote { .. }
                | Self::ExportImageOmitted { .. }
                | Self::CreepClipsPage { .. }
                | Self::CreepLimited { .. }
                | Self::InnerGutterNarrow { .. }
                | Self::PrintedGutterNarrow { .. }
                | Self::NarrowTextColumn { .. }
                | Self::PreformattedLinesExceedMeasure { .. }
                | Self::ChapterTitleExceedsSink { .. }
                | Self::CreepExcessive { .. }
                | Self::SheetOrientationMismatch { .. }
                | Self::LineOverflow { .. }
                | Self::MixedPageSizes { .. }
        )
    }

    /// Whether the warning only records a decision an import or export made, with nothing for the
    /// user to fix. Surfaces list these notes beside the warnings but never count them as
    /// warnings. A new kind counts as a warning until it is named here; the tests pin every kind.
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
            _ => false,
        }
    }
}

// Wording the messages above choose from a field's value.

fn misfit_marks(trim: bool, spine: bool) -> &'static str {
    match (trim, spine) {
        (true, true) => "Trim marks and spine ticks",
        (true, false) => "Trim marks",
        _ => "Spine ticks",
    }
}

fn missing_ticks(head: bool, tail: bool) -> &'static str {
    match (head, tail) {
        (true, true) => "either spine tick",
        (true, false) => "the head spine tick",
        _ => "the tail spine tick",
    }
}

fn clipped_marks([fold, trim, sewing, spine_bounds, collation]: [bool; 5]) -> String {
    [
        (fold, "fold"),
        (trim, "trim"),
        (sewing, "sewing"),
        (spine_bounds, "spine tick"),
        (collation, "collation"),
    ]
    .into_iter()
    .filter_map(|(clipped, name)| clipped.then_some(name))
    .collect::<Vec<_>>()
    .join(", ")
}

fn creep_clip_words(loss_mm: f64, hidden_signatures: &[usize]) -> String {
    if !hidden_signatures.is_empty() {
        return "Creep hides an entire page. Reduce creep or use a larger sheet.".into();
    }
    // A loss too small for two decimals keeps the four it was stored with.
    let shown = if loss_mm != 0.0 && round2(loss_mm) == loss_mm {
        format!("{loss_mm:.2}")
    } else {
        loss_mm.to_string()
    };
    format!("Creep cuts {shown} mm from a page at the fold. Check the gutter.")
}

fn scaled_down_words(
    [w_mm, h_mm]: [f64; 2],
    format: Option<ImpositionFormat>,
    scale_percent: Option<f64>,
) -> String {
    let layout = format.unwrap_or_default().layout();
    let Some(percent) = scale_percent else {
        return format!(
            "exceeds {} ({w_mm:.1}×{h_mm:.1} mm); imposition will scale pages down instead of printing 1:1",
            layout.cell_desc_long
        );
    };
    let percent = if percent < 0.01 {
        "<0.01".to_owned()
    } else {
        format!("{percent:.2}")
    };
    format!(
        "exceed {} ({w_mm:.1}×{h_mm:.1} mm) and were scaled down to {percent}%. Adjust trim or sheet size",
        layout.cell_desc_short
    )
}

fn held_margins(horizontal: bool, vertical: bool) -> &'static str {
    match (horizontal, vertical) {
        (true, true) => "All margins are",
        (true, false) => "The inner and outer margins are",
        _ => "The top and bottom margins are",
    }
}

fn missing_face_words(italic: bool) -> &'static str {
    if italic {
        "no italic face loaded; italic text will render in regular style"
    } else {
        "no bold face loaded; bold text will render in regular weight"
    }
}

/// The setting that names a layout picture, and what prints when the picture is unreadable.
fn layout_asset_words(role: ImageRole) -> (&'static str, &'static str) {
    match role {
        ImageRole::ChapterHeadingOrnament => (
            "chapter_heading_ornament_asset",
            "fell back to plain chapter heading",
        ),
        ImageRole::TitlePageOrnament => {
            ("title_page_ornament.asset", "fell back to plain title page")
        }
        ImageRole::DividerOrnament => {
            ("divider_ornament.asset", "fell back to plain divider title")
        }
        ImageRole::EndPageOrnament => ("end_page_ornament.asset", "fell back to plain end page"),
        ImageRole::SceneBreak => ("scene_break_asset", "fell back to text scene break"),
        ImageRole::TitlePage => ("title_page_asset", "fell back to typographic title page"),
        ImageRole::EndPage => ("end_page_asset", "fell back to typographic end page"),
        ImageRole::DividerPage => ("divider_page_asset", "fell back to typographic divider"),
        ImageRole::DropCap => (
            "woodcut drop-cap asset",
            "fell back to regular opening paragraph",
        ),
        ImageRole::AddedPage => ("added page artwork", "skipped artwork"),
        ImageRole::Illustration => ("asset", "skipped with placeholder"),
    }
}

fn drop_cap_letter(role: ImageRole, letter: &Option<String>) -> String {
    match role {
        ImageRole::DropCap => format!(" for letter '{}'", letter.as_deref().unwrap_or("")),
        _ => String::new(),
    }
}

fn page_list(pages: &[usize]) -> String {
    let pages: Vec<String> = pages.iter().map(|p| format!("p. {p}")).collect();
    pages.join(", ")
}

fn page_selection_words(
    selected: usize,
    total: usize,
    reordered: bool,
    only_blank: bool,
) -> String {
    if only_blank {
        return "the range selects only blank pages. Change or clear the range".into();
    }
    let order = if reordered {
        " in a different order"
    } else {
        ""
    };
    format!(
        "page range selects {selected} of {total} source pages{order}. Clear the range to include all pages in order"
    )
}

fn first_of_signatures(first: usize, additional: usize) -> String {
    match additional {
        0 => format!("signature {first}"),
        n => format!("{} signatures, starting with {first}", n + 1),
    }
}

fn format_words(format: ImpositionFormat) -> &'static str {
    match format {
        ImpositionFormat::Folio => "Folio (2-up)",
        ImpositionFormat::Quarto => "Quarto (4-up)",
        ImpositionFormat::Octavo => "Octavo (8-up)",
        ImpositionFormat::Sextodecimo => "Sextodecimo (16-up)",
    }
}

fn orientation(portrait: bool) -> &'static str {
    if portrait { "portrait" } else { "landscape" }
}

fn vertical_writing_words(right_bound: bool) -> (&'static str, &'static str) {
    if right_bound {
        (
            " with right-bound page progression",
            "with right-bound pages (page_direction: 'rtl')",
        )
    } else {
        (
            "",
            "(set page_direction: 'rtl' if you want right-bound pages)",
        )
    }
}

fn unbundled_font_words(family: &str, reason: TypstFontSkipReason) -> String {
    match reason {
        TypstFontSkipReason::LicenseNotEditable => format!(
            "font '{family}' was not bundled in this Typst source archive because its OpenType OS/2 embedding policy does not allow editable redistribution"
        ),
        TypstFontSkipReason::SystemFontsExcluded => {
            format!("system font '{family}' was not bundled because include_system_fonts is false")
        }
        TypstFontSkipReason::TooLarge => format!(
            "font '{family}' could not be bundled in this Typst source archive without exceeding the archive size limit"
        ),
    }
}

fn unembedded_font_words(reason: SystemFontSkipReason) -> &'static str {
    match reason {
        SystemFontSkipReason::RestrictedLicense => {
            "has restricted embedding permissions and was not embedded in this .quire archive"
        }
        SystemFontSkipReason::TooLarge => {
            "could not be embedded without exceeding the archive size limit"
        }
    }
}

fn no_headings_words(format: SourceFormat) -> &'static str {
    match format {
        SourceFormat::PlainText => {
            "'# ' headings were found; start chapter titles with '# ' on their own line to split chapters automatically"
        }
        SourceFormat::Markdown => {
            "Markdown headings ('#' or '##') were found; add '#' headings to split chapters automatically"
        }
        SourceFormat::Html => {
            "chapter headings were found; add <h1> or <h2> chapter headings to split chapters automatically"
        }
        SourceFormat::Docx => {
            "heading styles were found; apply Heading 1 styles in Word, Google Docs, or LibreOffice to split chapters automatically"
        }
        _ => "explicit chapter headings were found",
    }
}

fn source_format_words(format: SourceFormat) -> &'static str {
    match format {
        SourceFormat::Epub => "EPUB",
        SourceFormat::Docx => "DOCX",
        SourceFormat::Markdown => "Markdown",
        SourceFormat::PlainText => "Plain Text",
        SourceFormat::Html => "HTML",
        SourceFormat::Combined => "Combined",
    }
}

fn split_rule_words(rule: ImportSplitRule) -> &'static str {
    match rule {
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
    }
}

fn part_count_words(parts: usize) -> String {
    match parts {
        0 => String::new(),
        n => format!("{n} part(s), "),
    }
}

fn untitled_words(parts: usize, chapters: usize) -> String {
    match (parts, chapters) {
        (0, 1) => "1 chapter had an empty heading and was".into(),
        (0, c) => format!("{c} chapters had empty headings and were"),
        (1, 0) => "1 part had an empty heading and was".into(),
        (p, 0) => format!("{p} parts had empty headings and were"),
        (p, c) => format!("{p} part(s) and {c} chapter(s) had empty headings and were"),
    }
}

fn structure_policy_words(policy: StructurePolicy) -> &'static str {
    match policy {
        StructurePolicy::H1PartsH2Chapters => "level 1 parts, level 2 chapters",
        StructurePolicy::H1Chapters => "level 1 chapters",
        StructurePolicy::H2Chapters => "level 2 chapters",
        StructurePolicy::Auto | StructurePolicy::SingleChapter => "automatic",
    }
}

fn missing_levels_words(format: SourceFormat) -> &'static str {
    match format {
        SourceFormat::Epub => "a contents-list level the book does not have; its contents list has",
        _ => "a heading level the file does not have; its headings are at",
    }
}

fn level_list(levels: &[u8]) -> String {
    let numbers: Vec<String> = levels.iter().map(u8::to_string).collect();
    let plural = if levels.len() == 1 { "" } else { "s" };
    format!("level{plural} {}", numbers.join(", "))
}

fn rtl_conflict_words(text_rtl: Option<bool>, page_rtl: Option<bool>) -> &'static str {
    if text_rtl == Some(true) {
        "text_direction is 'rtl' while page_direction is 'ltr'"
    } else if page_rtl == Some(true) {
        "text_direction is 'ltr' while page_direction is 'rtl'"
    } else {
        "both text_direction and page_direction are 'ltr'"
    }
}

fn body_script_words(rtl_text: bool, rtl: usize, ltr: usize) -> String {
    if rtl_text {
        format!(
            "body text is predominantly right-to-left script ({rtl} RTL vs {ltr} LTR letters), but text_direction is 'ltr'; set text_direction: 'rtl' and page_direction: 'rtl' for proper shaping and right-bound binding"
        )
    } else {
        format!(
            "text_direction is 'rtl', but body text is predominantly left-to-right script ({ltr} LTR vs {rtl} RTL letters); punctuation and alignment may misbehave"
        )
    }
}

fn page_direction_words(rtl_text: bool) -> &'static str {
    if rtl_text {
        "'rtl' while page_direction is 'ltr' (left-bound); RTL books normally use right-bound pages (page_direction: 'rtl')"
    } else {
        "'ltr' while page_direction is 'rtl' (right-bound); verify this binding direction is intentional"
    }
}

fn cleared_selection(page_range: bool, custom_signatures: bool) -> &'static str {
    match (page_range, custom_signatures) {
        (true, true) => "page range and custom signatures",
        (true, false) => "page range",
        _ => "custom signatures",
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

    fn built(detail: WarningDetail) -> Self {
        Self::new(detail.code(), detail.to_string(), Some(detail))
    }

    /// A warning whose text says more than its detail stores: `message` is the whole sentence.
    fn worded(detail: WarningDetail, message: impl FnOnce(&WarningDetail) -> String) -> Self {
        Self::new(detail.code(), message(&detail), Some(detail))
    }

    pub(crate) fn mixed_size_marks_suppressed(page: usize, trim: bool, spine: bool) -> Self {
        Self::worded(
            WarningDetail::MixedSizeMarksSuppressed { trim, spine },
            |marks_omitted| {
                format!(
                    "{marks_omitted} Page {page} extends beyond the book's reference trim. Check the cut on a proof before trimming the stack."
                )
            },
        )
        .on_page(Some(page))
    }

    pub(crate) fn creep_clips_page(loss_mm: f64, hidden_signatures: Vec<usize>) -> Self {
        // Four decimals keep losses above the 0.001 pt edge tolerance visible in mm.
        let rounded = round2(loss_mm);
        let loss_mm = if rounded == 0.0 {
            (loss_mm * 10_000.0).round() / 10_000.0
        } else {
            rounded
        };
        Self::built(WarningDetail::CreepClipsPage {
            loss_mm,
            hidden_signatures,
        })
    }

    pub(crate) fn creep_limited(required_mm: f64, applied_mm: f64) -> Self {
        Self::built(WarningDetail::CreepLimited {
            required_mm: round2(required_mm),
            applied_mm,
        })
    }

    pub fn import_missing_image(path: String, image_path: String, in_epub_archive: bool) -> Self {
        let place = if in_epub_archive {
            "EPUB archive"
        } else {
            "source file"
        };
        Self::worded(
            WarningDetail::ImportMissingImage { path, image_path },
            |missing| format!("{missing} not found in {place}"),
        )
    }

    pub fn epub_language_mismatch(opf_lang: String, xhtml_lang: String, rtl: bool) -> Self {
        let used = format!(
            "{}; using '{xhtml_lang}' for typesetting",
            if rtl { " (dir=\"rtl\")" } else { "" }
        );
        Self::worded(
            WarningDetail::EpubLanguageMismatch {
                opf_lang,
                xhtml_lang,
            },
            |mismatch| format!("{mismatch}{used}"),
        )
    }

    pub fn epub_unrecognized_writing_mode(origin: &str, value: String) -> Self {
        Self::worded(
            WarningDetail::EpubUnrecognizedWritingMode { value },
            |declares| format!("{origin} {declares}"),
        )
    }

    pub fn docx_unresolved_note(path: &str, endnote: bool, id: Option<String>) -> Self {
        Self::worded(
            WarningDetail::DocxUnresolvedNote { endnote, id },
            |unresolved| format!("{path}: {unresolved}"),
        )
    }

    pub(crate) fn archive_newer_version(found: &str) -> Self {
        WarningDetail::ArchiveNewerVersion {
            found: found.to_string(),
            supported: crate::model::QUIRE_VERSION.to_string(),
        }
        .into()
    }

    pub fn import_vertical_writing_fallback(right_bound: bool, source_label: &str) -> Self {
        Self::worded(
            WarningDetail::VerticalWritingFallback { right_bound },
            |declares| format!("{source_label} {declares}"),
        )
    }

    /// `subject` names the pages: a trim size, a PDF page size, or the source pages of a file
    /// already imposed at `scale_percent`.
    pub(crate) fn pages_scaled_down(
        subject: &str,
        [page_w_mm, page_h_mm]: [f64; 2],
        [cell_w_mm, cell_h_mm]: [f64; 2],
        format: ImpositionFormat,
        scale_percent: Option<f64>,
    ) -> Self {
        Self::worded(
            WarningDetail::PagesScaledDown {
                page_w_mm: round1(page_w_mm),
                page_h_mm: round1(page_h_mm),
                cell_w_mm: round1(cell_w_mm),
                cell_h_mm: round1(cell_h_mm),
                format: Some(format),
                scale_percent,
            },
            |scaled| format!("{subject} {scaled}"),
        )
    }

    pub(crate) fn inner_gutter_narrow(inner_mm: f64, spine_mm: f64, recommended_mm: f64) -> Self {
        let (inner_mm, spine_mm, recommended_mm) =
            gutter_measurements(inner_mm, spine_mm, recommended_mm);
        Self::built(WarningDetail::InnerGutterNarrow {
            inner_mm,
            spine_mm,
            recommended_mm,
        })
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
        Self::built(WarningDetail::PrintedGutterNarrow {
            inner_mm,
            spine_mm,
            recommended_mm,
            signature_margins,
        })
    }

    pub(crate) fn narrow_text_column(measure_em: f64, min_em: f64, font_size_pt: f64) -> Self {
        Self::built(WarningDetail::NarrowTextColumn {
            measure_em: round1(measure_em),
            min_em,
            font_size_pt,
            letters: (measure_em * crate::policy::LETTERS_PER_EM)
                .round()
                .max(0.0) as u32,
        })
    }

    pub(crate) fn fallback_font_used(family: String, sample: String, page: usize) -> Self {
        Self::worded(WarningDetail::FallbackFontUsed { family, sample }, |uses| {
            format!("Page {page} {uses}")
        })
        .on_page(Some(page))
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
        Self::built(WarningDetail::PreformattedLinesExceedMeasure {
            count,
            widest_mm,
            measure_mm,
            sample: Some(sample),
        })
    }

    pub(crate) fn chapter_title_exceeds_sink(
        count: usize,
        sample_title: String,
        title_height_mm: f64,
        sink_mm: f64,
    ) -> Self {
        Self::built(WarningDetail::ChapterTitleExceedsSink {
            count,
            sample_title,
            title_height_mm: round1(title_height_mm),
            sink_mm: round1(sink_mm),
        })
    }

    pub(crate) fn unreadable_layout_asset(
        role: ImageRole,
        asset_id: String,
        letter: Option<String>,
        node_id: Option<u32>,
        reason: &str,
    ) -> Self {
        let node = match (role, node_id) {
            (ImageRole::DividerPage, Some(id)) => format!(" for node {id}"),
            _ => String::new(),
        };
        let (_, fallback) = layout_asset_words(role);
        Self::worded(
            WarningDetail::UnreadableLayoutAsset {
                role,
                asset_id,
                letter,
            },
            |unreadable| format!("{unreadable}{node} ({reason}); {fallback}"),
        )
    }

    pub(crate) fn creep_excessive(creep_mm: f64, margin_inner_mm: f64) -> Self {
        Self::built(WarningDetail::CreepExcessive {
            creep_mm: round2(creep_mm),
            margin_inner_mm: round1(margin_inner_mm),
        })
    }

    pub(crate) fn page_range_invalid(
        reason: PageRangeErrorKind,
        limit: Option<usize>,
        message: String,
    ) -> Self {
        Self::worded(WarningDetail::PageRangeInvalid { reason, limit }, |_| {
            message
        })
    }

    pub(crate) fn sheet_orientation_mismatch(
        format: ImpositionFormat,
        sheet_w_mm: f64,
        sheet_h_mm: f64,
        page_w_mm: f64,
        page_h_mm: f64,
    ) -> Self {
        Self::built(WarningDetail::SheetOrientationMismatch {
            format,
            sheet_w_mm: round1(sheet_w_mm),
            sheet_h_mm: round1(sheet_h_mm),
            page_w_mm: round1(page_w_mm),
            page_h_mm: round1(page_h_mm),
        })
    }

    pub(crate) fn line_overflow(
        page: usize,
        overflow_mm: f64,
        clipped: bool,
        side: OverflowSide,
        snippet: String,
    ) -> Self {
        Self::built(WarningDetail::LineOverflow {
            page,
            overflow_mm: round1(overflow_mm),
            clipped,
            side,
            snippet,
        })
    }

    pub(crate) fn text_outside_trim(page: usize, sample: String) -> Self {
        Self::worded(
            WarningDetail::TextOutsideTrim {
                sample,
                signatures: Vec::new(),
            },
            |extends| format!("text on page {page} {extends}"),
        )
        .on_page(Some(page))
    }

    pub(crate) fn chapter_folio_overlap(page: usize, sample: String) -> Self {
        Self::worded(
            WarningDetail::ChapterFolioOverlap {
                sample,
                signatures: Vec::new(),
            },
            |overlaps| format!("a heading on page {page} {overlaps}"),
        )
        .on_page(Some(page))
    }

    pub(crate) fn added_page_text_overflow(
        page: usize,
        added_page_id: String,
        page_kind: AddedPageKind,
        sample: String,
    ) -> Self {
        let name = page_kind.default_name().to_lowercase();
        Self::worded(
            WarningDetail::AddedPageTextOverflow {
                added_page_id,
                page_kind,
                sample,
                signatures: Vec::new(),
            },
            |overflows| format!("the {name} text on page {page} {overflows}"),
        )
        .on_page(Some(page))
    }

    pub(crate) fn source_pdf_damaged(
        page: Option<usize>,
        missing_pages: Option<usize>,
        message: String,
    ) -> Self {
        Self::worded(
            WarningDetail::SourcePdfDamaged {
                page,
                missing_pages,
            },
            |_| message,
        )
    }

    pub(crate) fn mixed_page_sizes(
        min_w_mm: f64,
        max_w_mm: f64,
        min_h_mm: f64,
        max_h_mm: f64,
    ) -> Self {
        Self::built(WarningDetail::MixedPageSizes {
            min_w_mm: round1(min_w_mm),
            max_w_mm: round1(max_w_mm),
            min_h_mm: round1(min_h_mm),
            max_h_mm: round1(max_h_mm),
        })
    }

    pub(crate) fn volume_direction_mismatch(lang: &str, book: &PhysicalBook) -> Option<Self> {
        if let Some(warning) = Self::book_rtl_direction_mismatch(lang, book) {
            return Some(warning);
        }
        let rtl_text = match (book.layout.text_direction, book.layout.page_direction) {
            (TextDirection::Rtl, PageDirection::Ltr) => true,
            // Chinese, Japanese and Korean books are bound on the right with horizontal text too.
            (TextDirection::Ltr, PageDirection::Rtl)
                if !is_cjk_traditionally_vertical_language(lang) =>
            {
                false
            }
            _ => return None,
        };
        Some(WarningDetail::TextPageDirectionMismatch { rtl_text }.into())
    }

    pub(crate) fn book_rtl_direction_mismatch(lang: &str, book: &PhysicalBook) -> Option<Self> {
        let text_rtl = book.layout.text_direction == TextDirection::Rtl;
        let page_rtl = book.layout.page_direction == PageDirection::Rtl;
        if (text_rtl && page_rtl) || !is_rtl_language(lang) {
            return None;
        }
        Some(
            WarningDetail::BookRtlDirectionMismatch {
                lang: lang.into(),
                volume_id: book.id,
                text_rtl: Some(text_rtl),
                page_rtl: Some(page_rtl),
            }
            .into(),
        )
    }

    pub(crate) fn unreadable_image(asset_id: String, chapter_title: String, reason: &str) -> Self {
        Self::worded(
            WarningDetail::UnreadableImage {
                asset_id,
                chapter_title,
            },
            |unreadable| {
                format!(
                    "{unreadable} ({reason}); skipped with placeholder; replace asset or set placement to 'hidden'"
                )
            },
        )
    }

    pub(crate) fn unassigned_chapters(count: usize, sample_ids: &[u32]) -> Self {
        let sample: Vec<String> = sample_ids.iter().take(5).map(u32::to_string).collect();
        Self::worded(WarningDetail::UnassignedChapters { count }, |unassigned| {
            format!("{unassigned} (e.g. node_id: {})", sample.join(", "))
        })
    }

    pub(crate) fn export_image_omitted(asset_id: String, reason: &str) -> Self {
        Self::worded(WarningDetail::ExportImageOmitted { asset_id }, |skipped| {
            format!("{skipped} ({reason})")
        })
    }

    pub(crate) fn book_print_selection_reset(book: &PhysicalBook) -> Option<Self> {
        let spec = &book.imposition;
        let page_range = spec
            .page_range
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let custom_signatures = spec
            .custom_signatures
            .as_deref()
            .is_some_and(|s| !s.is_empty());
        (page_range || custom_signatures).then(|| {
            WarningDetail::BookPrintSelectionReset {
                volume_id: book.id,
                page_range,
                custom_signatures,
            }
            .into()
        })
    }
}

impl From<WarningDetail> for StructuredWarning {
    fn from(detail: WarningDetail) -> Self {
        debug_assert!(
            !detail.needs_constructor(),
            "build {detail:?} with its `StructuredWarning` constructor"
        );
        Self::built(detail)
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
        let warning = StructuredWarning::from(WarningDetail::BackPageClipped {
            side: ClipSide::Back,
            horizontal: true,
            vertical: false,
            hidden_signatures: vec![],
            fields,
            ink_unknown: false,
        });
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
            StructuredWarning::from(WarningDetail::BackPageClipped {
                side: ClipSide::Both,
                horizontal: true,
                vertical: false,
                hidden_signatures: hidden,
                fields: vec![],
                ink_unknown,
            })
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

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "with its `StructuredWarning` constructor")]
    fn a_detail_that_is_not_the_whole_warning_is_not_converted_directly() {
        let _ = StructuredWarning::from(WarningDetail::UnassignedChapters { count: 1 });
    }

    /// Every warning kind's code and informational value are pinned in this one table, which must
    /// name every kind serde knows, so a new kind needs a decision here.
    /// The flag follows the kind through every constructor, and reading a warning back recomputes
    /// it whether the stored value is missing or stale, on the strict and the lenient path alike.
    #[test]
    fn code_and_informational_flag_are_pinned_for_every_kind_and_recomputed_on_read() {
        use WarningCode::*;
        const TABLE: &[(&str, WarningCode, bool)] = &[
            ("archive_duplicate_entry", General, false),
            ("body_font_no_coverage", General, false),
            ("body_script_direction_mismatch", General, false),
            ("book_cjk_default_ltr", General, false),
            ("book_rtl_direction_mismatch", General, false),
            ("book_rtl_text_direction_mismatch", General, false),
            ("chapter_heading_font_fallback", General, false),
            ("chapter_heading_font_missing_glyphs", General, false),
            ("chapter_leading_limited", General, false),
            ("chapter_title_exceeds_sink", General, false),
            ("monospace_font_fallback", General, false),
            ("monospace_font_missing_glyphs", General, false),
            ("monospace_font_not_fixed_pitch", General, false),
            ("collation_marks_dense", CollationMarksDense, false),
            ("collation_marks_obscured", CollationMarksObscured, false),
            ("combine_direction_mismatch", General, false),
            ("combine_language_mismatch", General, false),
            ("creep_excessive", CreepExcessive, false),
            ("caliper_preview_only", General, false),
            ("custom_signatures_extra", CustomSignaturesMismatch, false),
            ("custom_signatures_short", CustomSignaturesMismatch, false),
            ("empty_signature_pass", EmptySignaturePass, false),
            ("blank_signature_selection", EmptySignaturePass, false),
            ("uniform_signature_padding", UniformSignaturePadding, false),
            ("docx_bidi_overrides_flattened", General, false),
            ("docx_comments_omitted", DroppedContent, false),
            ("docx_complex_tables_simplified", General, false),
            ("docx_drop_caps_flattened", General, false),
            ("docx_equations_flattened", General, false),
            ("docx_export_svg_compatibility", General, false),
            ("docx_export_page_number_parity", General, false),
            ("docx_fields_flattened", General, false),
            ("docx_fields_omitted", DroppedContent, false),
            ("docx_floating_images_inlined", General, false),
            ("docx_headers_footers_omitted", DroppedContent, false),
            ("docx_hidden_text_omitted", DroppedContent, false),
            ("docx_links_stripped", General, false),
            ("docx_macros_ignored", DroppedContent, true),
            ("docx_nested_lists_flattened", General, false),
            ("docx_shapes_omitted", DroppedContent, false),
            ("docx_strikethrough_flattened", General, false),
            ("docx_symbols_omitted", DroppedContent, false),
            ("docx_text_boxes_dropped", DroppedContent, false),
            ("docx_text_casing_flattened", General, false),
            ("docx_unresolved_note", General, false),
            ("docx_track_changes_resolved", General, false),
            ("docx_unsupported_media", DroppedContent, false),
            ("drawn_small_caps", General, true),
            ("drop_cap_skipped", General, false),
            ("drop_cap_cursive_skipped", General, false),
            ("drop_cap_font_fallback", General, false),
            ("dropped_content", DroppedContent, false),
            ("edit_caption_hidden", General, false),
            ("edit_caption_masked", General, false),
            ("edit_fallback_plain", General, false),
            ("edit_lost_footnotes", General, false),
            ("edit_lost_formatting", General, false),
            ("edit_lost_ruby", General, false),
            ("epub_complex_css_budget_reached", General, false),
            ("epub_css_rule_limit_reached", General, false),
            ("epub_drm_detected", General, false),
            ("epub_duplicate_spine_item", General, false),
            ("epub_language_mismatch", General, false),
            ("epub_legacy_encoding", General, false),
            ("epub_malformed_data_image", General, false),
            ("epub_missing_spine_file", General, false),
            ("epub_navigation_lists_skipped", General, true),
            ("epub_remote_spine_item_omitted", General, false),
            ("epub_rtl_direction_conflict", General, false),
            ("epub_structure_policy_ignored", General, false),
            ("epub_structure_policy_without_toc", General, false),
            ("epub_title_truncated", General, false),
            ("epub_unknown_spine_idref", General, false),
            ("epub_unrecognized_direction", General, false),
            ("epub_unrecognized_writing_mode", General, false),
            ("epub_warnings_omitted", General, false),
            ("export_hidden_images_omitted", General, false),
            ("export_image_omitted", DroppedContent, false),
            ("export_markdown_alignment_dropped", General, false),
            ("export_markdown_containers_flattened", General, false),
            ("export_markdown_images_omitted", General, false),
            ("export_markdown_list_numbering_dropped", General, false),
            ("export_markdown_preformatted_flattened", General, false),
            ("export_markdown_table_header_added", General, false),
            ("export_webp_transcoded_to_png", General, true),
            ("fallback_font_used", General, true),
            ("font_fallback", General, false),
            ("font_missing_style_face", General, false),
            ("heading_ornament_not_faded", General, false),
            ("html_structure_policy_ignored", General, false),
            ("import_emptied_notes_removed", General, true),
            ("import_inline_images_moved", General, false),
            ("import_missing_image", General, false),
            ("import_no_headings_single_chapter", General, false),
            ("import_notes_inferred", General, true),
            ("import_policy_levels_missing", General, false),
            ("import_preformatted_blocks_flattened", General, false),
            ("import_remote_image_omitted", General, false),
            ("import_rich_notes_kept", General, false),
            ("import_structure_summary", General, true),
            ("import_text_hidden_by_unclosed_tag", DroppedContent, false),
            ("import_title_paragraph_removed", General, true),
            ("import_untitled_headings", General, false),
            ("inner_gutter_narrow", InnerGutterNarrow, false),
            ("printed_gutter_narrow", InnerGutterNarrow, false),
            ("line_overflow", LineOverflow, false),
            ("text_outside_trim", TextOutsideTrim, false),
            ("chapter_folio_overlap", ChapterFolioOverlap, false),
            ("added_page_text_overflow", LineOverflow, false),
            ("line_overflow_summary", LineOverflow, false),
            ("markdown_code_blocks_flattened", General, false),
            ("markdown_complex_table_truncated", DroppedContent, false),
            ("markdown_links_stripped", General, false),
            ("markdown_local_image_omitted", DroppedContent, false),
            ("markdown_malformed_frontmatter", General, false),
            ("markdown_nested_lists_flattened", General, false),
            ("markdown_strikethrough_flattened", General, false),
            ("markdown_unresolved_footnote", General, false),
            ("missing_glyphs", MissingGlyphs, false),
            ("mixed_page_sizes", MixedPageSizes, false),
            ("nudge_same_page_skipped", General, false),
            ("outer_margins_narrow", OuterMarginsNarrow, false),
            ("narrow_text_column", NarrowTextColumn, false),
            ("margins_held_for_text", MarginsHeldForText, false),
            ("calibration_sheet_turned", CalibrationSheetTurned, false),
            ("printer_not_checked", PrinterNotChecked, false),
            ("page_range_duplicates", PageRangeApplied, false),
            ("page_range_selection", PageRangeApplied, false),
            ("page_range_invalid", PageRangeInvalid, false),
            ("pages_scaled_down", PagesScaledDown, false),
            ("plate_caption_long", General, false),
            ("preset_asset_hash_mismatch", General, false),
            ("preset_asset_not_loaded", General, false),
            ("preset_asset_shadowed_by_book", General, false),
            ("preset_font_not_loaded", General, false),
            ("preset_newer_version", General, false),
            ("preformatted_lines_exceed_measure", General, false),
            ("preformatted_without_monospace_font", General, true),
            ("preset_pdf_typography_skipped", General, false),
            ("preset_unknown_enum_value", General, false),
            ("preset_warnings_omitted", General, false),
            ("running_head_truncated", General, false),
            (
                "sheet_orientation_mismatch",
                SheetOrientationMismatch,
                false,
            ),
            ("source_pdf_damaged", SourcePdfDamaged, false),
            ("source_pdf_form_appearance", DroppedContent, false),
            ("source_pdf_unknown_filter", General, false),
            ("source_pdf_recovered_streams", SourcePdfDamaged, false),
            ("source_pdf_undecodable_streams", SourcePdfDamaged, false),
            ("source_pdf_unflattened_annotations", General, false),
            ("spine_thick", SpineThick, false),
            ("printed_spine_thick", SpineThick, false),
            ("split_added_pages_changed", General, false),
            ("book_print_selection_reset", General, false),
            ("page_number_start_reset", General, false),
            ("split_compile_limit_exceeded", General, false),
            ("split_container_exceeded", General, false),
            ("split_volume_overshoot", General, false),
            ("long_word", General, false),
            ("missing_space", General, false),
            ("static_index_pages", StaticIndexPages, false),
            ("svg_ignores_raster_settings", General, false),
            ("fallback_fonts_not_embedded", General, false),
            ("system_font_not_embedded", General, false),
            ("text_page_direction_mismatch", General, false),
            ("trim_marks_suppressed", TrimMarksSuppressed, false),
            (
                "mixed_size_marks_suppressed",
                MixedSizeMarksSuppressed,
                false,
            ),
            ("spine_bounds_suppressed", SpineBoundsSuppressed, false),
            ("back_page_clipped", BackPageClipped, false),
            ("creep_clips_page", CreepClipsPage, false),
            ("creep_limited", CreepLimited, false),
            ("page_sides_swapped", PageSidesSwapped, false),
            ("sewing_tape_ignored", SewingTapeIgnored, false),
            ("back_marks_clipped", BackMarksClipped, false),
            ("sewing_marks_suppressed", SewingMarksSuppressed, false),
            ("typst_bundle_font_skipped", General, false),
            ("unassigned_chapters", General, false),
            ("undo_budget_exceeded", General, false),
            ("archive_newer_version", General, false),
            ("unreadable_image", General, false),
            ("unreadable_layout_asset", General, false),
            ("verse_paragraphs_set", General, true),
            ("vertical_writing_fallback", VerticalWritingFallback, false),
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
        let pinned: std::collections::BTreeSet<&str> = TABLE.iter().map(|(k, ..)| *k).collect();
        assert_eq!(pinned, all_kinds, "pin every warning kind");
        assert!(!StructuredWarning::general("x".into()).is_informational());
        let mut stored = Vec::new();
        for &(kind, code, informational) in TABLE {
            let detail = sample_detail(kind);
            assert_eq!(detail.code(), code, "{kind}");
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
                let warning = StructuredWarning::from(WarningDetail::OuterMarginsNarrow {
                    outer_mm: outer,
                    top_mm: top,
                    bottom_mm: bottom,
                    min_mm: 5.0,
                });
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
        let local_img = StructuredWarning::from(WarningDetail::MarkdownLocalImageOmitted {
            path: "plate.png".into(),
        });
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
            WarningDetail::DocxExportPageNumberParity { first: 240 },
            WarningDetail::PageNumberStartReset {
                volume_id: 1,
                chapter_title: "Part I".into(),
            },
            WarningDetail::PageNumberAnchorRemoved {
                volume_id: 1,
                chapter_title: "Part I".into(),
            },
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
            "page_number_start_reset",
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
        let warn = StructuredWarning::from(WarningDetail::PresetFontNotLoaded {
            font_family: "EB Garamond".into(),
        });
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

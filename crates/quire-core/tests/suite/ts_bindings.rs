use std::fs;
use std::path::PathBuf;

use ts_rs::{Config, TS};

use quire_core::command::{
    ApplyBookAssetBatchCommand, CompileBookArgs, ConfigureImageArgs, CoreCommand,
    DiscardBookAssetBatchCommand, DiscardReplaceManuscriptArgs, EditTextCommand, GetTracesArgs,
    GetVolumeSettingsArgs, ImposePdfArgs, InspectImagesArgs, InspectStructureArgs,
    ListAcceptedWordsArgs, NudgeTrailingPagesArgs, OrganizeLiteraryCommand, PhysicalSplitsCommand,
    PreviewChapterArgs, PreviewImpositionArgs, ReadChapterArgs, ReplaceTextArgs,
    SessionLimitsReport, SetImpositionArgs, SetNodesExcludedArgs, SetSessionLimitsArgs,
    SetTypographyArgs, SmartTypographyArgs, SplitAtArgs,
};
use quire_core::diagnostics::{
    BookDiagnostics, BreakIssueKind, ChapterMetrics, ClipSide, FolioMark, ImportSplitRule,
    ImpositionShiftField, LineBounds, OverflowSide, PageRangeErrorKind, ShortTrailingPage,
    SignatureMargin, SourceBlock, SpecialPageKind, SpecialPageMarker, StructuredWarning,
    SystemFontSkipReason, TypstFontSkipReason, WarningCode, WarningDetail, WidowOrphanIssue,
};
use quire_core::edit::{
    BlockAlignPatch, BoilerplateCandidate, ChangeOccurrence, ChapterNeighbor, ChapterSeamKind,
    ChapterView, DiffMark, DiffRun, DiffSegment, EditBlockResult, NodeMatchCount,
    NodeTypographyCount, ReadableBlock, ReplaceOptions, ReplaceReport, RuleSamplePair,
    SampleLocationKind, SampleWindow, SmartRule, SmartTypographyOptions,
    SplitChapterUnavailableReason, TextFormat, TypographyCleanReport, TypographyDiffSample,
};
use quire_core::error::{
    ErrorCode, ErrorReason, MarginAxis, MarkupErrorDetail, OversizeErrorDetails, RangeUnit,
    RangeViolation, RoomShortfall, StructuredError,
};
use quire_core::export::{
    ApplyPresetArgs, CraftPreset, ExportManuscriptArgs, ExportManuscriptFormat, ExportPresetArgs,
    ExportScope, InspectPresetArgs, ManuscriptExportReport, PresetAccentTargets, PresetApplied,
    PresetAssetRef, PresetDirectionSpec, PresetDropCapSpec, PresetExported, PresetImpositionSpec,
    PresetInspection, PresetKeptSettings, PresetLayoutSpec, PresetPageArtworkFraming,
    PresetPageNumberStart, PresetPageOrnament, PresetTocConfig,
};
use quire_core::images::{
    AssetBatchApplyReport, AssetBatchDpi, AssetBatchFileRange, AssetBatchRow, AssetBatchRowStatus,
    AssetBatchSelectionReport, AssetBatchStageReport, DpiSeverity, ImageDiagnostic, ImageDpiMark,
    ImageHeldBy, ImageLimits, ImageOccurrenceCaption, ImageRole, RasterOverflow,
};
use quire_core::importer::{
    AppendOptions, CombineMode, CombineOptions, PreambleDecision, StructureDecision,
    StructurePolicy, TocResolution,
};
use quire_core::impose::{
    BlankPlacement, CollationLayout, CreepMode, DuplexMode, FlipEdge, ImpositionFormat,
    ImpositionPreviewQuery, ImpositionPreviewResult, ImpositionSpec, ImpositionSummary,
    LightTableGeometry, MarkBox, MarkLine, MarkLineStyle, MarkTone, PageFitFixes, PagePositioning,
    PlacedCellGeometry, PreviewSheetTarget, ScalingMode, SewingLayout, SewingMarkStyle,
    SewingMarksMode, SewingMarksSpec, SheetGeometry, SheetMarksGeometry, SheetPresetFit,
    SignaturePlan, SourceRotation, SourceTurnSuggestion, ThroughCellGeometry,
};
use quire_core::library_rules::FontRemovalTargets;
use quire_core::model::{
    AccentTargets, AccentTargetsPatch, AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart,
    AssetId, BookLanguage, ChapterHeadingOrnamentPosition, ChapterHeadingStyle, ChapterLabelMode,
    ChapterLabelWord, ChapterOverride, ChapterOverrideBounds, ChapterSplitBounds, ChapterStart,
    CompileBounds, CompileLimits, ContractBounds, DropCapStyle, EditBounds, ImageAlignment,
    ImageBounds, ImagePlacement, ImageRotation, ImageSpec, ImageSpecPatch, ImportBounds,
    ImpositionBounds, Inline, IntBound, LayoutBounds, LayoutSpec, MarginAnchor, NodeId, NodeKind,
    NudgeBounds, NumericBound, OpeningLeadIn, OpeningLeadInStyle, PageArtworkBounds,
    PageArtworkFit, PageArtworkFraming, PageArtworkFramingPatch, PageDesignBounds, PageDirection,
    PageNumberPosition, PageNumberStart, PageOrnamentBounds, PageOrnamentPatch, PageOrnamentSpec,
    PageSizeMode, PdfSourceInfo, PlainInlineSpan, PlainSpanKind, ProjectCapabilities,
    RunningHeadRecto, SourceFormat, SourceKind, SourceWritingMode, TextAlign, TextCase,
    TextDirection, TocConfig, TocStyle, TrimPreset,
};
use quire_core::session::{
    ApplyReplaceManuscriptArgs, ChapterOverridePatch, ChromeAssetAction, ChromeAssetMigrationItem,
    ChromeAssetPolicy, HistoryScope, ImpositionPatch, LiteraryMergeReport, NodeSummary,
    NudgeAction, NudgeReport, RedoReport, ReplaceImageConflict, ReplaceImageConflictPolicy,
    ReplaceManuscriptStageOptions, ReplaceManuscriptStageReport, ReplaceMatchDecision,
    ReplaceMatchEvidence, ReplaceMatchReviewKind, ReplaceMatchReviewRow, SewingMarksPatch,
    SplitChapterFact, SplitLiteraryResult, SplitsMigrationStatus, StructureReport, TocPatch,
    TrimPresetFit, TypographyPatch, TypographyPreviewReport, UndoReport, VolumeChapterRef,
    VolumeSettingsView,
};
use quire_core::structure::{
    BookPageEntry, BookPageFacing, BookPageInactiveReason, BookPageKey, ChapterBreakCandidate,
    ChapterBreakMatch, ChapterBreakNodeCount, ChapterBreakReport, ChapterBreakRule,
    FindChapterBreaksArgs, FormatBreakSignal, LeafSplitEstimate, PhysicalSplitSpec, SplitBlockKind,
    SplitPoint, SplitPreviewReport, SplitSuggestion, SplitSuggestionVolume, TocPreviewEntry,
    VolumeEstimate,
};
use quire_core::typeset::{
    ActiveFontRef, ChapterPreview, EndPageLines, FontAdmissionErrorCode, FontDecision,
    FontQuarantineState, MemoryProfile, PreviewFormat, PreviewPageKind, QuarantinedFontEntry,
    TitlePageLines,
};

fn export_decl<T: TS>(cfg: &Config, out: &mut String) {
    let decl = T::decl(cfg);
    out.push_str("export ");
    out.push_str(&decl);
    if !decl.ends_with('\n') {
        out.push('\n');
    }
    out.push('\n');
}

fn render_core_ts() -> String {
    let cfg = Config::default().with_large_int("number");
    let mut out = String::from(
        "// This file is auto-generated from Rust types in `crates/quire-core` via `ts-rs`.\n\
         // Do not edit manually; run `make ts-bindings` to regenerate.\n\n",
    );

    // Core identifiers & source model
    export_decl::<NodeId>(&cfg, &mut out);
    export_decl::<AssetId>(&cfg, &mut out);
    export_decl::<SourceKind>(&cfg, &mut out);
    export_decl::<SourceFormat>(&cfg, &mut out);
    export_decl::<CombineMode>(&cfg, &mut out);
    export_decl::<StructurePolicy>(&cfg, &mut out);
    export_decl::<PreambleDecision>(&cfg, &mut out);
    export_decl::<TocResolution>(&cfg, &mut out);
    export_decl::<StructureDecision>(&cfg, &mut out);
    export_decl::<CombineOptions>(&cfg, &mut out);
    export_decl::<AppendOptions>(&cfg, &mut out);
    export_decl::<ProjectCapabilities>(&cfg, &mut out);
    export_decl::<PdfSourceInfo>(&cfg, &mut out);
    export_decl::<NodeKind>(&cfg, &mut out);

    // Core numeric contract bounds
    export_decl::<NumericBound>(&cfg, &mut out);
    export_decl::<IntBound>(&cfg, &mut out);
    export_decl::<LayoutBounds>(&cfg, &mut out);
    export_decl::<NudgeBounds>(&cfg, &mut out);
    export_decl::<ChapterOverrideBounds>(&cfg, &mut out);
    export_decl::<ImageBounds>(&cfg, &mut out);
    export_decl::<PageArtworkBounds>(&cfg, &mut out);
    export_decl::<PageOrnamentBounds>(&cfg, &mut out);
    export_decl::<PageDesignBounds>(&cfg, &mut out);
    export_decl::<EditBounds>(&cfg, &mut out);
    export_decl::<ImportBounds>(&cfg, &mut out);
    export_decl::<ChapterBreakMatch>(&cfg, &mut out);
    export_decl::<ChapterSplitBounds>(&cfg, &mut out);
    export_decl::<ImpositionBounds>(&cfg, &mut out);
    export_decl::<CompileLimits>(&cfg, &mut out);
    export_decl::<CompileBounds>(&cfg, &mut out);
    export_decl::<ContractBounds>(&cfg, &mut out);
    export_decl::<TitlePageLines>(&cfg, &mut out);
    export_decl::<EndPageLines>(&cfg, &mut out);
    export_decl::<ChapterLabelWord>(&cfg, &mut out);
    export_decl::<BookLanguage>(&cfg, &mut out);

    // Layout & typography specs
    export_decl::<PageDirection>(&cfg, &mut out);
    export_decl::<TextDirection>(&cfg, &mut out);
    export_decl::<SourceWritingMode>(&cfg, &mut out);
    export_decl::<ChapterStart>(&cfg, &mut out);
    export_decl::<ChapterHeadingStyle>(&cfg, &mut out);
    export_decl::<ChapterHeadingOrnamentPosition>(&cfg, &mut out);
    export_decl::<PageNumberPosition>(&cfg, &mut out);
    export_decl::<PageNumberStart>(&cfg, &mut out);
    export_decl::<TextCase>(&cfg, &mut out);
    export_decl::<AccentTargets>(&cfg, &mut out);
    export_decl::<AccentTargetsPatch>(&cfg, &mut out);
    export_decl::<ChapterLabelMode>(&cfg, &mut out);
    export_decl::<OpeningLeadIn>(&cfg, &mut out);
    export_decl::<OpeningLeadInStyle>(&cfg, &mut out);
    export_decl::<RunningHeadRecto>(&cfg, &mut out);
    export_decl::<TocStyle>(&cfg, &mut out);
    export_decl::<TocConfig>(&cfg, &mut out);
    export_decl::<DropCapStyle>(&cfg, &mut out);
    export_decl::<ChapterOverride>(&cfg, &mut out);
    export_decl::<ImagePlacement>(&cfg, &mut out);
    export_decl::<ImageRotation>(&cfg, &mut out);
    export_decl::<ImageAlignment>(&cfg, &mut out);
    export_decl::<PageArtworkFit>(&cfg, &mut out);
    export_decl::<PageArtworkFraming>(&cfg, &mut out);
    export_decl::<PageArtworkFramingPatch>(&cfg, &mut out);
    export_decl::<PageOrnamentSpec>(&cfg, &mut out);
    export_decl::<PageOrnamentPatch>(&cfg, &mut out);
    export_decl::<ImageSpec>(&cfg, &mut out);
    export_decl::<ImageSpecPatch>(&cfg, &mut out);
    export_decl::<AddedPageKind>(&cfg, &mut out);
    export_decl::<AddedPageStart>(&cfg, &mut out);
    export_decl::<AddedPagePosition>(&cfg, &mut out);
    export_decl::<AddedPage>(&cfg, &mut out);
    export_decl::<LayoutSpec>(&cfg, &mut out);
    export_decl::<PageSizeMode>(&cfg, &mut out);
    export_decl::<MarginAnchor>(&cfg, &mut out);
    export_decl::<TrimPreset>(&cfg, &mut out);

    // Imposition specs & preview geometry
    let sheet_presets = serde_json::to_string(quire_core::impose::plan::SHEET_PRESETS)
        .expect("serialize standard sheet sizes");
    out.push_str(&format!(
        "export const SHEET_PRESETS = {sheet_presets} as const;\n\n"
    ));
    export_decl::<ImpositionFormat>(&cfg, &mut out);
    export_decl::<FlipEdge>(&cfg, &mut out);
    export_decl::<DuplexMode>(&cfg, &mut out);
    export_decl::<ScalingMode>(&cfg, &mut out);
    export_decl::<CreepMode>(&cfg, &mut out);
    export_decl::<PagePositioning>(&cfg, &mut out);
    export_decl::<MarkTone>(&cfg, &mut out);
    export_decl::<MarkLineStyle>(&cfg, &mut out);
    export_decl::<SewingMarkStyle>(&cfg, &mut out);
    export_decl::<SewingMarksMode>(&cfg, &mut out);
    export_decl::<SewingMarksSpec>(&cfg, &mut out);
    export_decl::<BlankPlacement>(&cfg, &mut out);
    export_decl::<SourceRotation>(&cfg, &mut out);
    export_decl::<ImpositionSpec>(&cfg, &mut out);
    export_decl::<SignaturePlan>(&cfg, &mut out);
    export_decl::<MarkLine>(&cfg, &mut out);
    export_decl::<MarkBox>(&cfg, &mut out);
    export_decl::<SheetMarksGeometry>(&cfg, &mut out);
    export_decl::<PlacedCellGeometry>(&cfg, &mut out);
    export_decl::<SheetGeometry>(&cfg, &mut out);
    export_decl::<SourceTurnSuggestion>(&cfg, &mut out);
    export_decl::<SewingLayout>(&cfg, &mut out);
    export_decl::<CollationLayout>(&cfg, &mut out);
    export_decl::<ImpositionSummary>(&cfg, &mut out);
    export_decl::<SheetPresetFit>(&cfg, &mut out);
    export_decl::<PageFitFixes>(&cfg, &mut out);
    export_decl::<PreviewSheetTarget>(&cfg, &mut out);
    export_decl::<ImpositionPreviewQuery>(&cfg, &mut out);
    export_decl::<ThroughCellGeometry>(&cfg, &mut out);
    export_decl::<LightTableGeometry>(&cfg, &mut out);
    export_decl::<ImpositionPreviewResult>(&cfg, &mut out);

    // Structure, editing, smart typography & image diagnostics
    export_decl::<PhysicalSplitSpec>(&cfg, &mut out);
    export_decl::<VolumeEstimate>(&cfg, &mut out);
    export_decl::<LeafSplitEstimate>(&cfg, &mut out);
    export_decl::<SplitSuggestionVolume>(&cfg, &mut out);
    export_decl::<SplitSuggestion>(&cfg, &mut out);
    export_decl::<SplitPreviewReport>(&cfg, &mut out);
    export_decl::<TocPreviewEntry>(&cfg, &mut out);
    export_decl::<BookPageFacing>(&cfg, &mut out);
    export_decl::<BookPageInactiveReason>(&cfg, &mut out);
    export_decl::<BookPageKey>(&cfg, &mut out);
    export_decl::<BookPageEntry>(&cfg, &mut out);
    export_decl::<BoilerplateCandidate>(&cfg, &mut out);
    export_decl::<NodeSummary>(&cfg, &mut out);
    export_decl::<LiteraryMergeReport>(&cfg, &mut out);
    export_decl::<SplitChapterFact>(&cfg, &mut out);
    export_decl::<SplitLiteraryResult>(&cfg, &mut out);
    export_decl::<SplitBlockKind>(&cfg, &mut out);
    export_decl::<ChapterBreakCandidate>(&cfg, &mut out);
    export_decl::<ChapterBreakNodeCount>(&cfg, &mut out);
    export_decl::<ChapterBreakReport>(&cfg, &mut out);
    export_decl::<StructureReport>(&cfg, &mut out);
    export_decl::<TextAlign>(&cfg, &mut out);
    export_decl::<TextFormat>(&cfg, &mut out);
    export_decl::<BlockAlignPatch>(&cfg, &mut out);
    export_decl::<PlainSpanKind>(&cfg, &mut out);
    export_decl::<PlainInlineSpan>(&cfg, &mut out);
    export_decl::<Inline>(&cfg, &mut out);
    export_decl::<SplitChapterUnavailableReason>(&cfg, &mut out);
    export_decl::<ReadableBlock>(&cfg, &mut out);
    export_decl::<ChapterSeamKind>(&cfg, &mut out);
    export_decl::<ChapterNeighbor>(&cfg, &mut out);
    export_decl::<ChapterView>(&cfg, &mut out);
    export_decl::<EditBlockResult>(&cfg, &mut out);
    export_decl::<SmartRule>(&cfg, &mut out);
    export_decl::<ChangeOccurrence>(&cfg, &mut out);
    export_decl::<SampleWindow>(&cfg, &mut out);
    export_decl::<DiffMark>(&cfg, &mut out);
    export_decl::<DiffRun>(&cfg, &mut out);
    export_decl::<DiffSegment>(&cfg, &mut out);
    export_decl::<SampleLocationKind>(&cfg, &mut out);
    export_decl::<TypographyDiffSample>(&cfg, &mut out);
    export_decl::<NodeMatchCount>(&cfg, &mut out);
    export_decl::<ReplaceReport>(&cfg, &mut out);
    export_decl::<RuleSamplePair>(&cfg, &mut out);
    export_decl::<NodeTypographyCount>(&cfg, &mut out);
    export_decl::<TypographyCleanReport>(&cfg, &mut out);
    export_decl::<HistoryScope>(&cfg, &mut out);
    export_decl::<UndoReport>(&cfg, &mut out);
    export_decl::<RedoReport>(&cfg, &mut out);
    export_decl::<DpiSeverity>(&cfg, &mut out);
    export_decl::<ImageRole>(&cfg, &mut out);
    export_decl::<ImageHeldBy>(&cfg, &mut out);
    export_decl::<ImageDpiMark>(&cfg, &mut out);
    export_decl::<ImageLimits>(&cfg, &mut out);
    export_decl::<ImageOccurrenceCaption>(&cfg, &mut out);
    export_decl::<RasterOverflow>(&cfg, &mut out);
    export_decl::<ImageDiagnostic>(&cfg, &mut out);
    export_decl::<AssetBatchRowStatus>(&cfg, &mut out);
    export_decl::<AssetBatchRow>(&cfg, &mut out);
    export_decl::<AssetBatchFileRange>(&cfg, &mut out);
    export_decl::<AssetBatchStageReport>(&cfg, &mut out);
    export_decl::<AssetBatchDpi>(&cfg, &mut out);
    export_decl::<AssetBatchSelectionReport>(&cfg, &mut out);
    export_decl::<AssetBatchApplyReport>(&cfg, &mut out);

    // Patches & session views
    export_decl::<TocPatch>(&cfg, &mut out);
    export_decl::<ChapterOverridePatch>(&cfg, &mut out);
    export_decl::<TypographyPatch>(&cfg, &mut out);
    export_decl::<SewingMarksPatch>(&cfg, &mut out);
    export_decl::<ImpositionPatch>(&cfg, &mut out);
    export_decl::<TrimPresetFit>(&cfg, &mut out);
    export_decl::<quire_core::session::MarginsHeld>(&cfg, &mut out);
    export_decl::<quire_core::session::SettingFields>(&cfg, &mut out);
    export_decl::<VolumeChapterRef>(&cfg, &mut out);
    export_decl::<VolumeSettingsView>(&cfg, &mut out);
    export_decl::<TypographyPreviewReport>(&cfg, &mut out);
    export_decl::<NudgeAction>(&cfg, &mut out);
    export_decl::<NudgeReport>(&cfg, &mut out);

    // Diagnostics, errors & typesetting
    export_decl::<ChapterMetrics>(&cfg, &mut out);
    export_decl::<ShortTrailingPage>(&cfg, &mut out);
    export_decl::<BreakIssueKind>(&cfg, &mut out);
    export_decl::<LineBounds>(&cfg, &mut out);
    export_decl::<FolioMark>(&cfg, &mut out);
    export_decl::<WidowOrphanIssue>(&cfg, &mut out);
    export_decl::<SpecialPageKind>(&cfg, &mut out);
    export_decl::<SpecialPageMarker>(&cfg, &mut out);
    export_decl::<WarningCode>(&cfg, &mut out);
    export_decl::<OverflowSide>(&cfg, &mut out);
    export_decl::<ClipSide>(&cfg, &mut out);
    export_decl::<ImpositionShiftField>(&cfg, &mut out);
    export_decl::<PageRangeErrorKind>(&cfg, &mut out);
    export_decl::<SystemFontSkipReason>(&cfg, &mut out);
    export_decl::<TypstFontSkipReason>(&cfg, &mut out);
    export_decl::<ImportSplitRule>(&cfg, &mut out);
    export_decl::<SignatureMargin>(&cfg, &mut out);
    export_decl::<WarningDetail>(&cfg, &mut out);
    export_decl::<SourceBlock>(&cfg, &mut out);
    export_decl::<StructuredWarning>(&cfg, &mut out);
    export_decl::<ExportManuscriptFormat>(&cfg, &mut out);
    export_decl::<ExportScope>(&cfg, &mut out);
    export_decl::<ExportManuscriptArgs>(&cfg, &mut out);
    export_decl::<ManuscriptExportReport>(&cfg, &mut out);
    export_decl::<PresetAssetRef>(&cfg, &mut out);
    export_decl::<PresetDirectionSpec>(&cfg, &mut out);
    export_decl::<PresetTocConfig>(&cfg, &mut out);
    export_decl::<PresetAccentTargets>(&cfg, &mut out);
    export_decl::<PresetPageArtworkFraming>(&cfg, &mut out);
    export_decl::<PresetPageOrnament>(&cfg, &mut out);
    export_decl::<PresetPageNumberStart>(&cfg, &mut out);
    export_decl::<PresetDropCapSpec>(&cfg, &mut out);
    export_decl::<PresetLayoutSpec>(&cfg, &mut out);
    export_decl::<PresetImpositionSpec>(&cfg, &mut out);
    export_decl::<CraftPreset>(&cfg, &mut out);
    export_decl::<ExportPresetArgs>(&cfg, &mut out);
    export_decl::<InspectPresetArgs>(&cfg, &mut out);
    export_decl::<PresetInspection>(&cfg, &mut out);
    export_decl::<PresetKeptSettings>(&cfg, &mut out);
    export_decl::<ApplyPresetArgs>(&cfg, &mut out);
    export_decl::<PresetExported>(&cfg, &mut out);
    export_decl::<PresetApplied>(&cfg, &mut out);
    export_decl::<ReplaceImageConflictPolicy>(&cfg, &mut out);
    export_decl::<ChromeAssetPolicy>(&cfg, &mut out);
    export_decl::<ReplaceMatchDecision>(&cfg, &mut out);
    export_decl::<ReplaceMatchReviewKind>(&cfg, &mut out);
    export_decl::<ReplaceMatchEvidence>(&cfg, &mut out);
    export_decl::<ReplaceMatchReviewRow>(&cfg, &mut out);
    export_decl::<ReplaceManuscriptStageOptions>(&cfg, &mut out);
    export_decl::<ApplyReplaceManuscriptArgs>(&cfg, &mut out);
    export_decl::<SplitsMigrationStatus>(&cfg, &mut out);
    export_decl::<ReplaceImageConflict>(&cfg, &mut out);
    export_decl::<ChromeAssetAction>(&cfg, &mut out);
    export_decl::<ChromeAssetMigrationItem>(&cfg, &mut out);
    export_decl::<ReplaceManuscriptStageReport>(&cfg, &mut out);
    export_decl::<ErrorCode>(&cfg, &mut out);
    export_decl::<OversizeErrorDetails>(&cfg, &mut out);
    export_decl::<MarkupErrorDetail>(&cfg, &mut out);
    export_decl::<ErrorReason>(&cfg, &mut out);
    export_decl::<FontAdmissionErrorCode>(&cfg, &mut out);
    export_decl::<RangeUnit>(&cfg, &mut out);
    export_decl::<RangeViolation>(&cfg, &mut out);
    export_decl::<StructuredError>(&cfg, &mut out);
    export_decl::<RoomShortfall>(&cfg, &mut out);
    export_decl::<MarginAxis>(&cfg, &mut out);
    export_decl::<BookDiagnostics>(&cfg, &mut out);
    export_decl::<MemoryProfile>(&cfg, &mut out);
    export_decl::<PreviewFormat>(&cfg, &mut out);
    export_decl::<PreviewPageKind>(&cfg, &mut out);
    export_decl::<ChapterPreview>(&cfg, &mut out);
    export_decl::<ActiveFontRef>(&cfg, &mut out);
    export_decl::<QuarantinedFontEntry>(&cfg, &mut out);
    export_decl::<FontDecision>(&cfg, &mut out);
    export_decl::<FontQuarantineState>(&cfg, &mut out);
    export_decl::<FontRemovalTargets>(&cfg, &mut out);

    // Command wire form
    export_decl::<InspectStructureArgs>(&cfg, &mut out);
    export_decl::<GetVolumeSettingsArgs>(&cfg, &mut out);
    export_decl::<SplitPoint>(&cfg, &mut out);
    export_decl::<SplitAtArgs>(&cfg, &mut out);
    export_decl::<OrganizeLiteraryCommand>(&cfg, &mut out);
    export_decl::<FormatBreakSignal>(&cfg, &mut out);
    export_decl::<ChapterBreakRule>(&cfg, &mut out);
    export_decl::<FindChapterBreaksArgs>(&cfg, &mut out);
    export_decl::<PhysicalSplitsCommand>(&cfg, &mut out);
    export_decl::<ReadChapterArgs>(&cfg, &mut out);
    export_decl::<SetNodesExcludedArgs>(&cfg, &mut out);
    export_decl::<ReplaceOptions>(&cfg, &mut out);
    export_decl::<SmartTypographyOptions>(&cfg, &mut out);
    export_decl::<quire_core::command::BlockRepairResult>(&cfg, &mut out);
    export_decl::<quire_core::command::MoveDirection>(&cfg, &mut out);
    export_decl::<quire_core::command::SplitParagraphArgs>(&cfg, &mut out);
    export_decl::<quire_core::command::JoinParagraphArgs>(&cfg, &mut out);
    export_decl::<quire_core::command::MoveFigureArgs>(&cfg, &mut out);
    export_decl::<ReplaceTextArgs>(&cfg, &mut out);
    export_decl::<SmartTypographyArgs>(&cfg, &mut out);
    export_decl::<EditTextCommand>(&cfg, &mut out);
    export_decl::<quire_core::spell::DictionaryInfo>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewCategory>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewReason>(&cfg, &mut out);
    export_decl::<quire_core::spell::review::SegmentScanOptions>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewOptions>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewSample>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewGroup>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordReviewReport>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordOccurrenceItem>(&cfg, &mut out);
    export_decl::<quire_core::spell::WordOccurrencesReport>(&cfg, &mut out);
    export_decl::<quire_core::command::ListWordOccurrencesArgs>(&cfg, &mut out);
    export_decl::<quire_core::command::AcceptWordsArgs>(&cfg, &mut out);
    export_decl::<quire_core::session::AcceptedWordsReport>(&cfg, &mut out);
    export_decl::<InspectImagesArgs>(&cfg, &mut out);
    export_decl::<ConfigureImageArgs>(&cfg, &mut out);
    export_decl::<quire_core::command::SetImageDpiCapsArgs>(&cfg, &mut out);
    export_decl::<quire_core::session::ImageDpiCapsReport>(&cfg, &mut out);
    export_decl::<ApplyBookAssetBatchCommand>(&cfg, &mut out);
    export_decl::<DiscardBookAssetBatchCommand>(&cfg, &mut out);
    export_decl::<DiscardReplaceManuscriptArgs>(&cfg, &mut out);
    export_decl::<SetTypographyArgs>(&cfg, &mut out);
    export_decl::<SetImpositionArgs>(&cfg, &mut out);
    export_decl::<quire_core::command::ResetSettingsArgs>(&cfg, &mut out);
    export_decl::<PreviewImpositionArgs>(&cfg, &mut out);
    export_decl::<NudgeTrailingPagesArgs>(&cfg, &mut out);
    export_decl::<PreviewChapterArgs>(&cfg, &mut out);
    export_decl::<CompileBookArgs>(&cfg, &mut out);
    export_decl::<ImposePdfArgs>(&cfg, &mut out);
    export_decl::<SetSessionLimitsArgs>(&cfg, &mut out);
    export_decl::<SessionLimitsReport>(&cfg, &mut out);
    export_decl::<GetTracesArgs>(&cfg, &mut out);
    export_decl::<ListAcceptedWordsArgs>(&cfg, &mut out);
    export_decl::<CoreCommand>(&cfg, &mut out);

    out
}

#[test]
fn ts_bindings_are_up_to_date() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target = manifest_dir.join("../../web/src/client/generated/core.ts");
    let generated = render_core_ts();

    if std::env::var("QUIRE_UPDATE_TS_BINDINGS").as_deref() == Ok("1") {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("create web/src/client/generated");
        }
        fs::write(&target, &generated).expect("write web/src/client/generated/core.ts");
        return;
    }

    let existing = fs::read_to_string(&target).unwrap_or_else(|e| {
        panic!(
            "failed to read {}: {e}. Run `make ts-bindings` to generate TypeScript contracts.",
            target.display()
        )
    });
    assert_eq!(
        existing, generated,
        "web/src/client/generated/core.ts is out of date with crates/quire-core; run `make ts-bindings`"
    );
}

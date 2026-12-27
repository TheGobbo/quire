use serde::{Deserialize, Serialize};

use crate::batch_zip::{MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES, MAX_BATCH_ZIP_ENTRIES};
use crate::error::{RangeUnit, RangeViolation, SpecError};
use crate::images::MAX_IMAGE_ASSET_BYTES;
use crate::typeset::MemoryProfile;

use super::DEFAULT_PAPER_CALIPER_MM;
use super::imposition::{
    MAX_CREEP_MM, MAX_FLYLEAVES, MAX_SEWING_STATIONS, MAX_SHEETS_PER_SIGNATURE,
};
use super::layout::MAX_IMAGE_CAPTION_CHARS;

// ---- Layout & Book Options bounds ----
pub const TRIM_WIDTH_MIN_MM: f64 = 50.0;
pub const TRIM_WIDTH_MAX_MM: f64 = 500.0;
/// Half the width of the default A4 landscape sheet: the page a new book's Folio fits.
pub const TRIM_WIDTH_DEFAULT_MM: f64 = 148.5;

pub const TRIM_HEIGHT_MIN_MM: f64 = 50.0;
pub const TRIM_HEIGHT_MAX_MM: f64 = 600.0;
pub const TRIM_HEIGHT_DEFAULT_MM: f64 = 210.0;

pub const MARGIN_MIN_MM: f64 = 0.0;
pub const MARGIN_H_MAX_MM: f64 = 480.0;
pub const MARGIN_V_MAX_MM: f64 = 580.0;
pub const MARGIN_INNER_DEFAULT_MM: f64 = 18.0;
pub const MARGIN_OUTER_DEFAULT_MM: f64 = 14.0;
pub const MARGIN_TOP_DEFAULT_MM: f64 = 16.0;
pub const MARGIN_BOTTOM_DEFAULT_MM: f64 = 18.0;
/// Text block width and height that opposite margins must leave on the page.
pub const TEXT_BLOCK_MIN_MM: f64 = 20.0;

pub const FONT_SIZE_MIN_PT: f64 = 4.0;
pub const FONT_SIZE_MAX_PT: f64 = 72.0;
pub const FONT_SIZE_DEFAULT_PT: f64 = 10.0;

pub const LEADING_DEFAULT_PT: f64 = 13.5;
pub const LEADING_RATIO: NumericBound = NumericBound {
    min: 1.0,
    max: 4.0,
    default: LEADING_DEFAULT_PT / FONT_SIZE_DEFAULT_PT,
};
pub const LEADING_MIN_PT: f64 = FONT_SIZE_MIN_PT * LEADING_RATIO.min;
pub const LEADING_MAX_PT: f64 = FONT_SIZE_MAX_PT * LEADING_RATIO.max;

pub const INDENT_MIN_EM: f64 = 0.0;
pub const INDENT_MAX_EM: f64 = 10.0;
pub const INDENT_DEFAULT_EM: f64 = 1.2;

pub const CHAPTER_TOP_SPACE_MIN_MM: f64 = 0.0;
pub const CHAPTER_TOP_SPACE_MAX_MM: f64 = 120.0;
pub const CHAPTER_TOP_SPACE_DEFAULT_MM: f64 = 14.0;

pub const CHAPTER_BREAK_SPACE_MIN_MM: f64 = 0.0;
pub const CHAPTER_BREAK_SPACE_MAX_MM: f64 = 100.0;
pub const CHAPTER_BREAK_SPACE_DEFAULT_MM: f64 = 12.0;
/// Minimum vertical gap (mm) emitted before a same-page continuation chapter.
pub const CHAPTER_BREAK_SPACE_FLOOR_MM: f64 = 2.0;

pub const CHAPTER_HEADING_ORNAMENT_HEIGHT_MIN_MM: f64 = 3.0;
pub const CHAPTER_HEADING_ORNAMENT_HEIGHT_MAX_MM: f64 = 60.0;
pub const CHAPTER_HEADING_ORNAMENT_HEIGHT_DEFAULT_MM: f64 = 8.0;

pub const CHAPTER_HEADING_ORNAMENT_OPACITY_MIN: f64 = 0.1;
pub const CHAPTER_HEADING_ORNAMENT_OPACITY_MAX: f64 = 1.0;
pub const CHAPTER_HEADING_ORNAMENT_OPACITY_DEFAULT: f64 = 1.0;

pub const CHAPTER_TITLE_SIZE_MIN_PT: f64 = 10.0;
pub const CHAPTER_TITLE_SIZE_MAX_PT: f64 = 36.0;
pub const CHAPTER_TITLE_SIZE_DEFAULT_PT: f64 = 15.0;

pub const CHAPTER_TITLE_TRACKING_MIN_EM: f64 = 0.0;
pub const CHAPTER_TITLE_TRACKING_MAX_EM: f64 = 0.4;
pub const CHAPTER_TITLE_TRACKING_DEFAULT_EM: f64 = 0.04;

pub const MAX_CHAPTER_LABEL_CHARS: usize = 40;

pub const CHAPTER_ORNAMENT_GAP_MIN_MM: f64 = 1.0;
pub const CHAPTER_ORNAMENT_GAP_MAX_MM: f64 = 24.0;
pub const CHAPTER_ORNAMENT_GAP_DEFAULT_MM: f64 = 2.5;

pub const CHAPTER_AFTER_SPACE_MIN_MM: f64 = 2.0;
pub const CHAPTER_AFTER_SPACE_MAX_MM: f64 = 36.0;
pub const CHAPTER_AFTER_SPACE_DEFAULT_MM: f64 = 8.0;

pub const OPENING_LEAD_IN_WORDS_MIN: usize = 2;
pub const OPENING_LEAD_IN_WORDS_MAX: usize = 12;
pub const OPENING_LEAD_IN_WORDS_DEFAULT: usize = 4;

pub const RUNNING_HEAD_SIZE_MIN_PT: f64 = 6.5;
pub const RUNNING_HEAD_SIZE_MAX_PT: f64 = 12.0;
pub const RUNNING_HEAD_SIZE_DEFAULT_PT: f64 = 8.0;

pub const PAGE_NUMBER_SIZE_MIN_PT: f64 = 6.5;
pub const PAGE_NUMBER_SIZE_MAX_PT: f64 = 12.0;
pub const PAGE_NUMBER_SIZE_DEFAULT_PT: f64 = 8.5;

pub const PAGE_NUMBER_FIRST_MIN: usize = 1;
pub const PAGE_NUMBER_FIRST_MAX: usize = 9999;
pub const PAGE_NUMBER_FIRST_DEFAULT: usize = 1;

pub const RUNNING_HEAD_TRACKING_MIN_EM: f64 = 0.0;
pub const RUNNING_HEAD_TRACKING_MAX_EM: f64 = 0.3;
pub const RUNNING_HEAD_TRACKING_DEFAULT_EM: f64 = 0.0;

pub const SCENE_BREAK_HEIGHT_MIN_MM: f64 = 4.0;
pub const SCENE_BREAK_HEIGHT_MAX_MM: f64 = 35.0;
pub const SCENE_BREAK_HEIGHT_DEFAULT_MM: f64 = 10.0;

pub const PAGE_ORNAMENT_HEIGHT_MIN_MM: f64 = 3.0;
pub const PAGE_ORNAMENT_HEIGHT_MAX_MM: f64 = 60.0;
pub const PAGE_ORNAMENT_HEIGHT_DEFAULT_MM: f64 = 14.0;

pub const PAGE_ORNAMENT_OPACITY_MIN: f64 = 0.1;
pub const PAGE_ORNAMENT_OPACITY_MAX: f64 = 1.0;
pub const PAGE_ORNAMENT_OPACITY_DEFAULT: f64 = 1.0;

pub const PAGE_ORNAMENT_GAP_MIN_MM: f64 = 0.0;
pub const PAGE_ORNAMENT_GAP_MAX_MM: f64 = 20.0;
pub const PAGE_ORNAMENT_GAP_DEFAULT_MM: f64 = 4.0;
/// The rule of an end page has always printed 5 mm under its lines, besides the space of a paragraph.
pub const END_PAGE_ORNAMENT_GAP_DEFAULT_MM: f64 = 5.0;

pub const DROP_CAP_LINES_MIN: usize = 2;
pub const DROP_CAP_LINES_MAX: usize = 5;
pub const DROP_CAP_LINES_DEFAULT: usize = 3;

pub const DROP_CAP_GAP_MIN_MM: f64 = 0.0;
pub const DROP_CAP_GAP_MAX_MM: f64 = 20.0;
pub const DROP_CAP_GAP_DEFAULT_MM: f64 = 2.0;

pub const TOC_DEPTH_MIN: usize = 1;
pub const TOC_DEPTH_MAX: usize = 3;
pub const TOC_DEPTH_DEFAULT: usize = 1;

// ---- Nudge & Chapter Override bounds (unified range, zero silent clamp) ----
pub const NUDGE_MIN_LEADING_PT: f64 = 0.0;
pub const NUDGE_MAX_LEADING_PT: f64 = 1.2;
pub const NUDGE_DEFAULT_LEADING_PT: f64 = 0.5;

pub const NUDGE_MIN_TRACKING_EM: f64 = 0.0;
pub const NUDGE_MAX_TRACKING_EM: f64 = 0.025;
pub const NUDGE_DEFAULT_TRACKING_EM: f64 = 0.01;

pub const CHAPTER_OVERRIDE_LEADING_MIN_PT: f64 = -4.0;
pub const CHAPTER_OVERRIDE_LEADING_MAX_PT: f64 = 4.0;
pub const CHAPTER_OVERRIDE_LEADING_DEFAULT_PT: f64 = 0.0;

pub const CHAPTER_OVERRIDE_TRACKING_MIN_EM: f64 = -0.1;
pub const CHAPTER_OVERRIDE_TRACKING_MAX_EM: f64 = 0.2;
pub const CHAPTER_OVERRIDE_TRACKING_DEFAULT_EM: f64 = 0.0;

// ---- Image bounds ----
pub const IMAGE_WIDTH_MIN_PCT: f64 = 5.0;
pub const IMAGE_WIDTH_MAX_PCT: f64 = 100.0;
pub const IMAGE_WIDTH_DEFAULT_PCT: f64 = 85.0;

pub const IMAGE_ZOOM_MIN: f64 = 1.0;
pub const IMAGE_ZOOM_MAX: f64 = 3.0;
pub const IMAGE_ZOOM_DEFAULT: f64 = 1.0;

pub const IMAGE_OFFSET_MIN: f64 = -1.0;
pub const IMAGE_OFFSET_MAX: f64 = 1.0;
pub const IMAGE_OFFSET_DEFAULT: f64 = 0.0;

pub const IMAGE_CONTRAST_MIN: f64 = 0.1;
pub const IMAGE_CONTRAST_MAX: f64 = 5.0;
pub const IMAGE_CONTRAST_DEFAULT: f64 = 1.0;

pub const IMAGE_BRIGHTNESS_MIN: f64 = -1.0;
pub const IMAGE_BRIGHTNESS_MAX: f64 = 1.0;
pub const IMAGE_BRIGHTNESS_DEFAULT: f64 = 0.0;

// ---- Page Artwork Framing & Book Pages bounds ----
pub const PAGE_ARTWORK_ZOOM_MIN: f64 = 0.25;
pub const PAGE_ARTWORK_ZOOM_MAX: f64 = 3.0;
pub const PAGE_ARTWORK_ZOOM_DEFAULT: f64 = 1.0;
pub const PAGE_ARTWORK_COVER_ZOOM_MIN: f64 = 1.0;

pub const MAX_ADDED_PAGES: usize = 32;
pub const MAX_PAGE_TITLE_CHARS: usize = 300;
pub const MAX_PAGE_SUBTITLE_CHARS: usize = 500;
pub const MAX_ADDED_PAGE_NAME_CHARS: usize = 120;
pub const MAX_ADDED_PAGE_TEXT_CHARS: usize = 4_000;
pub const MAX_ADDED_PAGE_SOURCE_CHARS: usize = 300;

// ---- Edit Proofing bounds ----
pub const MAX_FIND_REPLACE_CHARS: usize = 4_096;

// ---- Import bounds ----
pub const MAX_COMBINE_FILES: usize = 200;
pub const MAX_COMBINE_INPUT_BYTES: usize = crate::policy::MAX_ARCHIVE_TOTAL_BYTES;

// ---- Split bounds ----
pub const SPLIT_TARGET_PAGES_MIN: usize = 24;
pub const SPLIT_TARGET_PAGES_MAX: usize = 1200;
pub const SPLIT_TARGET_PAGES_DEFAULT: usize = 300;

// ---- Chapter preview bounds ----
pub const PREVIEW_PAGES_MIN: usize = 1;
pub const PREVIEW_PAGES_MAX: usize = 20;
pub const PREVIEW_PAGES_DEFAULT: usize = 4;

// ---- Imposition bounds ----
pub const SHEET_DIM_MIN_MM: f64 = 100.0;
pub const SHEET_DIM_MAX_MM: f64 = 1000.0;
pub const SHEET_WIDTH_DEFAULT_MM: f64 = 297.0;
pub const SHEET_HEIGHT_DEFAULT_MM: f64 = 210.0;

pub const SHEETS_PER_SIG_MIN: usize = 1;
pub const SHEETS_PER_SIG_DEFAULT: usize = 4;

pub const BACK_OFFSET_MIN_MM: f64 = -25.0;
pub const BACK_OFFSET_MAX_MM: f64 = 25.0;
pub const PRINT_OFFSET_MIN_MM: f64 = -5.0;
pub const PRINT_OFFSET_MAX_MM: f64 = 5.0;
pub const SHEET_MARGIN_MIN_MM: f64 = 0.0;
pub const SHEET_MARGIN_MAX_MM: f64 = 40.0;

pub const PAPER_CALIPER_MIN_MM: f64 = 0.04;
pub const PAPER_CALIPER_MAX_MM: f64 = 0.4;
/// Stock a preview can try out. It is wider than what a book stores, for paper still being chosen.
pub const PREVIEW_CALIPER_MIN_MM: f64 = 0.01;
pub const PREVIEW_CALIPER_MAX_MM: f64 = 2.0;

pub const SEWING_STATIONS_MIN: usize = 2;
pub const SEWING_STATIONS_DEFAULT: usize = 5;
pub const SEWING_MARGIN_MIN_MM: f64 = 2.0;
pub const SEWING_MARGIN_MAX_MM: f64 = 60.0;
pub const SEWING_MARGIN_DEFAULT_MM: f64 = 15.0;
pub const SEWING_TAPE_MIN_MM: f64 = 0.0;
pub const SEWING_TAPE_MAX_MM: f64 = 25.0;
pub const SEWING_TAPE_DEFAULT_MM: f64 = 0.0;

/// Authoritative min/max/default for a floating-point core setting.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NumericBound {
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

impl NumericBound {
    /// The nearest value inside `min..=max`, for output built from settings no one validated.
    /// A value that is not finite has no nearest one and reads as the default.
    pub fn clamp(self, value: f64) -> f64 {
        if value.is_finite() {
            value.clamp(self.min, self.max)
        } else {
            self.default
        }
    }

    /// Rejects a value that is not finite or lies outside `min..=max`.
    pub fn check(self, field: &str, value: f64, unit: Option<RangeUnit>) -> Result<(), SpecError> {
        if value.is_finite() && (self.min..=self.max).contains(&value) {
            return Ok(());
        }
        Err(SpecError::Range(RangeViolation {
            field: field.to_string(),
            min: self.min,
            max: self.max,
            unit,
            got: value,
        }))
    }
}

/// Authoritative min/max/default for an integer core setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct IntBound {
    pub min: usize,
    pub max: usize,
    pub default: usize,
}

impl IntBound {
    pub fn check(
        self,
        field: &str,
        value: usize,
        unit: Option<RangeUnit>,
    ) -> Result<(), SpecError> {
        if (self.min..=self.max).contains(&value) {
            return Ok(());
        }
        Err(SpecError::Range(RangeViolation {
            field: field.to_string(),
            min: self.min as f64,
            max: self.max as f64,
            unit,
            got: value as f64,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct LayoutBounds {
    pub trim_width_mm: NumericBound,
    pub trim_height_mm: NumericBound,
    pub margin_inner_mm: NumericBound,
    pub margin_outer_mm: NumericBound,
    pub margin_top_mm: NumericBound,
    pub margin_bottom_mm: NumericBound,
    pub font_size_pt: NumericBound,
    pub leading_pt: NumericBound,
    // Leading in multiples of the current body size.
    pub leading_ratio: NumericBound,
    pub indent_em: NumericBound,
    pub chapter_top_space_mm: NumericBound,
    pub chapter_break_space_mm: NumericBound,
    pub chapter_heading_ornament_height_mm: NumericBound,
    pub chapter_heading_ornament_opacity: NumericBound,
    pub chapter_title_size_pt: NumericBound,
    pub chapter_title_tracking_em: NumericBound,
    pub chapter_label_max_chars: usize,
    pub chapter_ornament_gap_mm: NumericBound,
    pub chapter_after_space_mm: NumericBound,
    pub opening_lead_in_words: IntBound,
    pub running_head_size_pt: NumericBound,
    pub running_head_tracking_em: NumericBound,
    pub page_number_size_pt: NumericBound,
    pub page_number_first: IntBound,
    pub scene_break_height_mm: NumericBound,
    pub drop_cap_lines: IntBound,
    pub drop_cap_gap_mm: NumericBound,
    pub toc_depth: IntBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct NudgeBounds {
    pub max_leading_delta_pt: NumericBound,
    pub max_tracking_em: NumericBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterOverrideBounds {
    pub leading_delta_pt: NumericBound,
    pub tracking_em: NumericBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageBounds {
    pub width_percent: NumericBound,
    pub zoom: NumericBound,
    pub offset_x: NumericBound,
    pub offset_y: NumericBound,
    pub contrast: NumericBound,
    pub brightness: NumericBound,
    pub max_caption_chars: usize,
    pub max_asset_bytes: usize,
    pub max_batch_files: usize,
    pub max_batch_input_bytes: usize,
    pub max_batch_zip_entries: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PageDesignBounds {
    pub max_added_pages: usize,
    pub max_title_chars: usize,
    pub max_subtitle_chars: usize,
    pub max_added_page_name_chars: usize,
    pub max_added_page_text_chars: usize,
    pub max_added_page_source_chars: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct EditBounds {
    pub max_find_replace_chars: usize,
    pub max_word_filter_chars: usize,
    pub max_block_bytes: usize,
    pub max_undo_depth: usize,
}

/// Limits of finding chapter breaks and splitting chapters (`DA-09`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ChapterSplitBounds {
    /// Longest block text, in characters, that text and format rules read.
    pub max_chars: IntBound,
    /// Longest title a split may take from a block.
    pub max_title_chars: usize,
    /// Longest prefix or pattern a rule accepts, in characters.
    pub max_pattern_chars: usize,
    /// Most candidates a report lists, and most points one split takes.
    pub max_candidates: usize,
    /// What `max_chars` and `include_headings` apply to: a rule, or a format rule's signal.
    #[cfg_attr(feature = "ts-rs", ts(as = "Vec<crate::structure::ChapterBreakMatch>"))]
    pub text_matches: [crate::structure::ChapterBreakMatch; 6],
}

/// Active runtime import size bounds:
/// - `max_source_pdf_bytes`: `128 MiB` on Browser WASM, `2 GiB` on 64-bit native.
/// - `max_archive_total_bytes`: `256 MiB` on Browser WASM, `2,112 MiB` on 64-bit native.
/// - `max_archive_container_bytes`: `max_archive_total_bytes` plus `32 MiB` ZIP framing slack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImportBounds {
    pub max_combine_files: usize,
    pub max_combine_input_bytes: usize,
    pub max_preset_json_bytes: usize,
    pub max_source_pdf_bytes: usize,
    pub max_archive_total_bytes: usize,
    pub max_archive_container_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PageArtworkBounds {
    pub zoom: NumericBound,
    pub cover_zoom_min: f64,
    pub offset_x: NumericBound,
    pub offset_y: NumericBound,
}

/// Ranges of `PageOrnamentSpec`. The gap of an end page starts wider than `gap_mm.default`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PageOrnamentBounds {
    pub height_mm: NumericBound,
    pub opacity: NumericBound,
    pub gap_mm: NumericBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImpositionBounds {
    pub sheet_width_mm: NumericBound,
    pub sheet_height_mm: NumericBound,
    pub sheets_per_signature: IntBound,
    pub creep_mm: NumericBound,
    pub back_offset_x_mm: NumericBound,
    pub back_offset_y_mm: NumericBound,
    pub print_offset_x_mm: NumericBound,
    pub print_offset_y_mm: NumericBound,
    pub sheet_margin_mm: NumericBound,
    pub front_flyleaves: IntBound,
    pub back_flyleaves: IntBound,
    pub paper_caliper_mm: NumericBound,
    /// Range `preview_imposition` accepts. Only `paper_caliper_mm` can be saved.
    pub preview_caliper_mm: NumericBound,
    pub default_sewing_mode: super::SewingMarksMode,
    pub default_sewing_style: super::SewingMarkStyle,
    pub sewing_stations: IntBound,
    pub sewing_margin_mm: NumericBound,
    pub sewing_tape_width_mm: NumericBound,
}

/// Authoritative numeric validation ranges and defaults exported from `quire-core` so UI forms,
/// MCP schemas, and core validators share one source of truth (Mirror Rule L3).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ContractBounds {
    pub layout: LayoutBounds,
    pub nudge: NudgeBounds,
    pub chapter_override: ChapterOverrideBounds,
    pub image: ImageBounds,
    pub page_artwork: PageArtworkBounds,
    pub page_ornament: PageOrnamentBounds,
    pub page_design: PageDesignBounds,
    pub edit: EditBounds,
    pub import: ImportBounds,
    pub chapter_split: ChapterSplitBounds,
    pub split_target_pages: IntBound,
    /// Pages one chapter preview renders.
    pub preview_pages: IntBound,
    pub imposition: ImpositionBounds,
    pub compile: CompileBounds,
}

/// Pre-compile size guard of one memory profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CompileLimits {
    pub max_words: usize,
    pub max_pages: usize,
}

impl CompileLimits {
    const fn of(profile: MemoryProfile) -> Self {
        Self {
            max_words: profile.max_compile_words(),
            max_pages: profile.max_compile_est_pages(),
        }
    }
}

/// Pre-compile size guards per memory profile. A page-limit override `n` scales the word guard
/// proportionally at `n * words_per_override_page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct CompileBounds {
    pub low_memory: CompileLimits,
    pub balanced: CompileLimits,
    pub fast: CompileLimits,
    pub words_per_override_page: usize,
}

/// Words per page the compile guard allows when the user overrides the page limit
/// (matching every memory profile's 300 words/page baseline ratio).
pub const WORDS_PER_OVERRIDE_PAGE: usize = 300;

/// The bounds every core validator checks against.
pub const BOUNDS: ContractBounds = ContractBounds::current();

impl Default for ContractBounds {
    fn default() -> Self {
        Self::current()
    }
}

impl ContractBounds {
    pub const fn current() -> Self {
        Self {
            layout: LayoutBounds {
                trim_width_mm: NumericBound {
                    min: TRIM_WIDTH_MIN_MM,
                    max: TRIM_WIDTH_MAX_MM,
                    default: TRIM_WIDTH_DEFAULT_MM,
                },
                trim_height_mm: NumericBound {
                    min: TRIM_HEIGHT_MIN_MM,
                    max: TRIM_HEIGHT_MAX_MM,
                    default: TRIM_HEIGHT_DEFAULT_MM,
                },
                margin_inner_mm: NumericBound {
                    min: MARGIN_MIN_MM,
                    max: MARGIN_H_MAX_MM,
                    default: MARGIN_INNER_DEFAULT_MM,
                },
                margin_outer_mm: NumericBound {
                    min: MARGIN_MIN_MM,
                    max: MARGIN_H_MAX_MM,
                    default: MARGIN_OUTER_DEFAULT_MM,
                },
                margin_top_mm: NumericBound {
                    min: MARGIN_MIN_MM,
                    max: MARGIN_V_MAX_MM,
                    default: MARGIN_TOP_DEFAULT_MM,
                },
                margin_bottom_mm: NumericBound {
                    min: MARGIN_MIN_MM,
                    max: MARGIN_V_MAX_MM,
                    default: MARGIN_BOTTOM_DEFAULT_MM,
                },
                font_size_pt: NumericBound {
                    min: FONT_SIZE_MIN_PT,
                    max: FONT_SIZE_MAX_PT,
                    default: FONT_SIZE_DEFAULT_PT,
                },
                leading_pt: NumericBound {
                    min: LEADING_MIN_PT,
                    max: LEADING_MAX_PT,
                    default: LEADING_DEFAULT_PT,
                },
                leading_ratio: LEADING_RATIO,
                indent_em: NumericBound {
                    min: INDENT_MIN_EM,
                    max: INDENT_MAX_EM,
                    default: INDENT_DEFAULT_EM,
                },
                chapter_top_space_mm: NumericBound {
                    min: CHAPTER_TOP_SPACE_MIN_MM,
                    max: CHAPTER_TOP_SPACE_MAX_MM,
                    default: CHAPTER_TOP_SPACE_DEFAULT_MM,
                },
                chapter_break_space_mm: NumericBound {
                    min: CHAPTER_BREAK_SPACE_MIN_MM,
                    max: CHAPTER_BREAK_SPACE_MAX_MM,
                    default: CHAPTER_BREAK_SPACE_DEFAULT_MM,
                },
                chapter_heading_ornament_height_mm: NumericBound {
                    min: CHAPTER_HEADING_ORNAMENT_HEIGHT_MIN_MM,
                    max: CHAPTER_HEADING_ORNAMENT_HEIGHT_MAX_MM,
                    default: CHAPTER_HEADING_ORNAMENT_HEIGHT_DEFAULT_MM,
                },
                chapter_heading_ornament_opacity: NumericBound {
                    min: CHAPTER_HEADING_ORNAMENT_OPACITY_MIN,
                    max: CHAPTER_HEADING_ORNAMENT_OPACITY_MAX,
                    default: CHAPTER_HEADING_ORNAMENT_OPACITY_DEFAULT,
                },
                chapter_title_size_pt: NumericBound {
                    min: CHAPTER_TITLE_SIZE_MIN_PT,
                    max: CHAPTER_TITLE_SIZE_MAX_PT,
                    default: CHAPTER_TITLE_SIZE_DEFAULT_PT,
                },
                chapter_title_tracking_em: NumericBound {
                    min: CHAPTER_TITLE_TRACKING_MIN_EM,
                    max: CHAPTER_TITLE_TRACKING_MAX_EM,
                    default: CHAPTER_TITLE_TRACKING_DEFAULT_EM,
                },
                chapter_label_max_chars: MAX_CHAPTER_LABEL_CHARS,
                chapter_ornament_gap_mm: NumericBound {
                    min: CHAPTER_ORNAMENT_GAP_MIN_MM,
                    max: CHAPTER_ORNAMENT_GAP_MAX_MM,
                    default: CHAPTER_ORNAMENT_GAP_DEFAULT_MM,
                },
                chapter_after_space_mm: NumericBound {
                    min: CHAPTER_AFTER_SPACE_MIN_MM,
                    max: CHAPTER_AFTER_SPACE_MAX_MM,
                    default: CHAPTER_AFTER_SPACE_DEFAULT_MM,
                },
                opening_lead_in_words: IntBound {
                    min: OPENING_LEAD_IN_WORDS_MIN,
                    max: OPENING_LEAD_IN_WORDS_MAX,
                    default: OPENING_LEAD_IN_WORDS_DEFAULT,
                },
                running_head_size_pt: NumericBound {
                    min: RUNNING_HEAD_SIZE_MIN_PT,
                    max: RUNNING_HEAD_SIZE_MAX_PT,
                    default: RUNNING_HEAD_SIZE_DEFAULT_PT,
                },
                running_head_tracking_em: NumericBound {
                    min: RUNNING_HEAD_TRACKING_MIN_EM,
                    max: RUNNING_HEAD_TRACKING_MAX_EM,
                    default: RUNNING_HEAD_TRACKING_DEFAULT_EM,
                },
                page_number_size_pt: NumericBound {
                    min: PAGE_NUMBER_SIZE_MIN_PT,
                    max: PAGE_NUMBER_SIZE_MAX_PT,
                    default: PAGE_NUMBER_SIZE_DEFAULT_PT,
                },
                page_number_first: IntBound {
                    min: PAGE_NUMBER_FIRST_MIN,
                    max: PAGE_NUMBER_FIRST_MAX,
                    default: PAGE_NUMBER_FIRST_DEFAULT,
                },
                scene_break_height_mm: NumericBound {
                    min: SCENE_BREAK_HEIGHT_MIN_MM,
                    max: SCENE_BREAK_HEIGHT_MAX_MM,
                    default: SCENE_BREAK_HEIGHT_DEFAULT_MM,
                },
                drop_cap_lines: IntBound {
                    min: DROP_CAP_LINES_MIN,
                    max: DROP_CAP_LINES_MAX,
                    default: DROP_CAP_LINES_DEFAULT,
                },
                drop_cap_gap_mm: NumericBound {
                    min: DROP_CAP_GAP_MIN_MM,
                    max: DROP_CAP_GAP_MAX_MM,
                    default: DROP_CAP_GAP_DEFAULT_MM,
                },
                toc_depth: IntBound {
                    min: TOC_DEPTH_MIN,
                    max: TOC_DEPTH_MAX,
                    default: TOC_DEPTH_DEFAULT,
                },
            },
            nudge: NudgeBounds {
                max_leading_delta_pt: NumericBound {
                    min: NUDGE_MIN_LEADING_PT,
                    max: NUDGE_MAX_LEADING_PT,
                    default: NUDGE_DEFAULT_LEADING_PT,
                },
                max_tracking_em: NumericBound {
                    min: NUDGE_MIN_TRACKING_EM,
                    max: NUDGE_MAX_TRACKING_EM,
                    default: NUDGE_DEFAULT_TRACKING_EM,
                },
            },
            chapter_override: ChapterOverrideBounds {
                leading_delta_pt: NumericBound {
                    min: CHAPTER_OVERRIDE_LEADING_MIN_PT,
                    max: CHAPTER_OVERRIDE_LEADING_MAX_PT,
                    default: CHAPTER_OVERRIDE_LEADING_DEFAULT_PT,
                },
                tracking_em: NumericBound {
                    min: CHAPTER_OVERRIDE_TRACKING_MIN_EM,
                    max: CHAPTER_OVERRIDE_TRACKING_MAX_EM,
                    default: CHAPTER_OVERRIDE_TRACKING_DEFAULT_EM,
                },
            },
            image: ImageBounds {
                width_percent: NumericBound {
                    min: IMAGE_WIDTH_MIN_PCT,
                    max: IMAGE_WIDTH_MAX_PCT,
                    default: IMAGE_WIDTH_DEFAULT_PCT,
                },
                zoom: NumericBound {
                    min: IMAGE_ZOOM_MIN,
                    max: IMAGE_ZOOM_MAX,
                    default: IMAGE_ZOOM_DEFAULT,
                },
                offset_x: NumericBound {
                    min: IMAGE_OFFSET_MIN,
                    max: IMAGE_OFFSET_MAX,
                    default: IMAGE_OFFSET_DEFAULT,
                },
                offset_y: NumericBound {
                    min: IMAGE_OFFSET_MIN,
                    max: IMAGE_OFFSET_MAX,
                    default: IMAGE_OFFSET_DEFAULT,
                },
                contrast: NumericBound {
                    min: IMAGE_CONTRAST_MIN,
                    max: IMAGE_CONTRAST_MAX,
                    default: IMAGE_CONTRAST_DEFAULT,
                },
                brightness: NumericBound {
                    min: IMAGE_BRIGHTNESS_MIN,
                    max: IMAGE_BRIGHTNESS_MAX,
                    default: IMAGE_BRIGHTNESS_DEFAULT,
                },
                max_caption_chars: MAX_IMAGE_CAPTION_CHARS,
                max_asset_bytes: MAX_IMAGE_ASSET_BYTES,
                max_batch_files: MAX_BATCH_FILES,
                max_batch_input_bytes: MAX_BATCH_INPUT_BYTES,
                max_batch_zip_entries: MAX_BATCH_ZIP_ENTRIES,
            },
            page_artwork: PageArtworkBounds {
                zoom: NumericBound {
                    min: PAGE_ARTWORK_ZOOM_MIN,
                    max: PAGE_ARTWORK_ZOOM_MAX,
                    default: PAGE_ARTWORK_ZOOM_DEFAULT,
                },
                cover_zoom_min: PAGE_ARTWORK_COVER_ZOOM_MIN,
                offset_x: NumericBound {
                    min: IMAGE_OFFSET_MIN,
                    max: IMAGE_OFFSET_MAX,
                    default: IMAGE_OFFSET_DEFAULT,
                },
                offset_y: NumericBound {
                    min: IMAGE_OFFSET_MIN,
                    max: IMAGE_OFFSET_MAX,
                    default: IMAGE_OFFSET_DEFAULT,
                },
            },
            page_ornament: PageOrnamentBounds {
                height_mm: NumericBound {
                    min: PAGE_ORNAMENT_HEIGHT_MIN_MM,
                    max: PAGE_ORNAMENT_HEIGHT_MAX_MM,
                    default: PAGE_ORNAMENT_HEIGHT_DEFAULT_MM,
                },
                opacity: NumericBound {
                    min: PAGE_ORNAMENT_OPACITY_MIN,
                    max: PAGE_ORNAMENT_OPACITY_MAX,
                    default: PAGE_ORNAMENT_OPACITY_DEFAULT,
                },
                gap_mm: NumericBound {
                    min: PAGE_ORNAMENT_GAP_MIN_MM,
                    max: PAGE_ORNAMENT_GAP_MAX_MM,
                    default: PAGE_ORNAMENT_GAP_DEFAULT_MM,
                },
            },
            page_design: PageDesignBounds {
                max_added_pages: MAX_ADDED_PAGES,
                max_title_chars: MAX_PAGE_TITLE_CHARS,
                max_subtitle_chars: MAX_PAGE_SUBTITLE_CHARS,
                max_added_page_name_chars: MAX_ADDED_PAGE_NAME_CHARS,
                max_added_page_text_chars: MAX_ADDED_PAGE_TEXT_CHARS,
                max_added_page_source_chars: MAX_ADDED_PAGE_SOURCE_CHARS,
            },
            edit: EditBounds {
                max_find_replace_chars: MAX_FIND_REPLACE_CHARS,
                max_word_filter_chars: crate::policy::MAX_WORD_FILTER_CHARS,
                max_block_bytes: crate::edit::MAX_MARKUP_BYTES,
                max_undo_depth: crate::policy::MAX_UNDO_DEPTH,
            },
            import: ImportBounds {
                max_combine_files: MAX_COMBINE_FILES,
                max_combine_input_bytes: MAX_COMBINE_INPUT_BYTES,
                max_preset_json_bytes: crate::policy::MAX_PRESET_JSON_BYTES,
                max_source_pdf_bytes: crate::policy::runtime_max_source_pdf_bytes(),
                max_archive_total_bytes: crate::policy::runtime_max_archive_total_bytes(),
                max_archive_container_bytes: crate::policy::runtime_max_archive_container_bytes(),
            },
            chapter_split: ChapterSplitBounds {
                max_chars: IntBound {
                    min: 1,
                    max: crate::policy::MAX_TITLE_CHARS,
                    default: crate::policy::DEFAULT_SPLIT_MAX_CHARS,
                },
                max_title_chars: crate::policy::MAX_TITLE_CHARS,
                max_pattern_chars: crate::policy::MAX_SPLIT_PATTERN_CHARS,
                max_candidates: crate::policy::MAX_SPLIT_CANDIDATES,
                text_matches: crate::structure::TEXT_MATCHES,
            },
            split_target_pages: IntBound {
                min: SPLIT_TARGET_PAGES_MIN,
                max: SPLIT_TARGET_PAGES_MAX,
                default: SPLIT_TARGET_PAGES_DEFAULT,
            },
            preview_pages: IntBound {
                min: PREVIEW_PAGES_MIN,
                max: PREVIEW_PAGES_MAX,
                default: PREVIEW_PAGES_DEFAULT,
            },
            imposition: ImpositionBounds {
                sheet_width_mm: NumericBound {
                    min: SHEET_DIM_MIN_MM,
                    max: SHEET_DIM_MAX_MM,
                    default: SHEET_WIDTH_DEFAULT_MM,
                },
                sheet_height_mm: NumericBound {
                    min: SHEET_DIM_MIN_MM,
                    max: SHEET_DIM_MAX_MM,
                    default: SHEET_HEIGHT_DEFAULT_MM,
                },
                sheets_per_signature: IntBound {
                    min: SHEETS_PER_SIG_MIN,
                    max: MAX_SHEETS_PER_SIGNATURE,
                    default: SHEETS_PER_SIG_DEFAULT,
                },
                creep_mm: NumericBound {
                    min: 0.0,
                    max: MAX_CREEP_MM,
                    default: 0.0,
                },
                back_offset_x_mm: NumericBound {
                    min: BACK_OFFSET_MIN_MM,
                    max: BACK_OFFSET_MAX_MM,
                    default: 0.0,
                },
                back_offset_y_mm: NumericBound {
                    min: BACK_OFFSET_MIN_MM,
                    max: BACK_OFFSET_MAX_MM,
                    default: 0.0,
                },
                print_offset_x_mm: NumericBound {
                    min: PRINT_OFFSET_MIN_MM,
                    max: PRINT_OFFSET_MAX_MM,
                    default: 0.0,
                },
                print_offset_y_mm: NumericBound {
                    min: PRINT_OFFSET_MIN_MM,
                    max: PRINT_OFFSET_MAX_MM,
                    default: 0.0,
                },
                sheet_margin_mm: NumericBound {
                    min: SHEET_MARGIN_MIN_MM,
                    max: SHEET_MARGIN_MAX_MM,
                    default: 0.0,
                },
                front_flyleaves: IntBound {
                    min: 0,
                    max: MAX_FLYLEAVES,
                    default: 0,
                },
                back_flyleaves: IntBound {
                    min: 0,
                    max: MAX_FLYLEAVES,
                    default: 0,
                },
                paper_caliper_mm: NumericBound {
                    min: PAPER_CALIPER_MIN_MM,
                    max: PAPER_CALIPER_MAX_MM,
                    default: DEFAULT_PAPER_CALIPER_MM,
                },
                preview_caliper_mm: NumericBound {
                    min: PREVIEW_CALIPER_MIN_MM,
                    max: PREVIEW_CALIPER_MAX_MM,
                    default: DEFAULT_PAPER_CALIPER_MM,
                },
                default_sewing_mode: super::SewingMarksMode::None,
                default_sewing_style: super::SewingMarkStyle::Ring,
                sewing_stations: IntBound {
                    min: SEWING_STATIONS_MIN,
                    max: MAX_SEWING_STATIONS,
                    default: SEWING_STATIONS_DEFAULT,
                },
                sewing_margin_mm: NumericBound {
                    min: SEWING_MARGIN_MIN_MM,
                    max: SEWING_MARGIN_MAX_MM,
                    default: SEWING_MARGIN_DEFAULT_MM,
                },
                sewing_tape_width_mm: NumericBound {
                    min: SEWING_TAPE_MIN_MM,
                    max: SEWING_TAPE_MAX_MM,
                    default: SEWING_TAPE_DEFAULT_MM,
                },
            },
            compile: CompileBounds {
                low_memory: CompileLimits::of(MemoryProfile::LowMemory),
                balanced: CompileLimits::of(MemoryProfile::Balanced),
                fast: CompileLimits::of(MemoryProfile::Fast),
                words_per_override_page: WORDS_PER_OVERRIDE_PAGE,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::ImageRole;
    use crate::model::{
        AssetId, ChapterHeadingOrnamentPosition, ChapterOverride, DropCapStyle, ImageSpec,
        ImpositionSpec, LayoutSpec, NodeId, PageArtworkFraming, PageOrnamentSpec, SewingMarksSpec,
        TocConfig,
    };

    #[test]
    fn contract_bounds_defaults_match_model_defaults() {
        let b = ContractBounds::current();
        let layout = LayoutSpec::default();
        let toc = TocConfig::default();
        let img = ImageSpec::default();
        let framing = PageArtworkFraming::default();
        let imp = ImpositionSpec::default();
        let sew = SewingMarksSpec::default();
        let ov = ChapterOverride::default();

        assert_eq!(b.layout.trim_width_mm.default, layout.trim_width_mm);
        assert_eq!(b.layout.trim_height_mm.default, layout.trim_height_mm);
        assert_eq!(b.layout.margin_inner_mm.default, layout.margin_inner_mm);
        assert_eq!(b.layout.margin_outer_mm.default, layout.margin_outer_mm);
        assert_eq!(b.layout.margin_top_mm.default, layout.margin_top_mm);
        assert_eq!(b.layout.margin_bottom_mm.default, layout.margin_bottom_mm);
        assert_eq!(b.layout.font_size_pt.default, layout.font_size_pt);
        assert_eq!(b.layout.leading_pt.default, layout.leading_pt);
        assert_eq!(
            b.layout.leading_ratio.default,
            layout.leading_pt / layout.font_size_pt
        );
        assert_eq!(b.layout.indent_em.default, layout.indent_em);
        assert_eq!(
            b.layout.chapter_top_space_mm.default,
            layout.chapter_top_space_mm
        );
        assert_eq!(
            b.layout.chapter_break_space_mm.default,
            layout.chapter_break_space_mm
        );
        assert_eq!(
            b.layout.chapter_heading_ornament_height_mm.default,
            layout.chapter_heading_ornament_height_mm
        );
        assert_eq!(
            b.layout.scene_break_height_mm.default,
            layout.scene_break_height_mm
        );
        assert_eq!(b.layout.toc_depth.default, toc.depth as usize);
        let pairs: [(NumericBound, f64, &str); 8] = [
            (
                b.layout.chapter_heading_ornament_opacity,
                layout.chapter_heading_ornament_opacity,
                "chapter_heading_ornament_opacity",
            ),
            (
                b.layout.chapter_title_size_pt,
                layout.chapter_title_size_pt,
                "chapter_title_size_pt",
            ),
            (
                b.layout.chapter_title_tracking_em,
                layout.chapter_title_tracking_em,
                "chapter_title_tracking_em",
            ),
            (
                b.layout.chapter_ornament_gap_mm,
                layout.chapter_ornament_gap_mm,
                "chapter_ornament_gap_mm",
            ),
            (
                b.layout.chapter_after_space_mm,
                layout.chapter_after_space_mm,
                "chapter_after_space_mm",
            ),
            (
                b.layout.running_head_size_pt,
                layout.running_head_size_pt,
                "running_head_size_pt",
            ),
            (
                b.layout.running_head_tracking_em,
                layout.running_head_tracking_em,
                "running_head_tracking_em",
            ),
            (
                b.layout.scene_break_height_mm,
                layout.scene_break_height_mm,
                "scene_break_height_mm",
            ),
        ];
        for (bound, model, name) in pairs {
            assert_eq!(bound.default, model, "{name}");
        }
        assert_eq!(
            b.layout.opening_lead_in_words.default,
            usize::from(layout.opening_lead_in_words)
        );

        assert_eq!(
            b.chapter_override.leading_delta_pt.default,
            ov.leading_delta_pt
        );
        assert_eq!(b.chapter_override.tracking_em.default, ov.tracking_em);

        assert_eq!(b.image.width_percent.default, img.width_percent);
        assert_eq!(b.image.zoom.default, img.zoom);
        assert_eq!(b.image.offset_x.default, img.offset_x);
        assert_eq!(b.image.offset_y.default, img.offset_y);
        assert_eq!(b.image.contrast.default, img.contrast);
        assert_eq!(b.image.brightness.default, img.brightness);

        for (page, ornament, gap_mm) in [
            (
                "title",
                &layout.title_page_ornament,
                PAGE_ORNAMENT_GAP_DEFAULT_MM,
            ),
            (
                "divider",
                &layout.divider_ornament,
                PAGE_ORNAMENT_GAP_DEFAULT_MM,
            ),
            (
                "end",
                &layout.end_page_ornament,
                END_PAGE_ORNAMENT_GAP_DEFAULT_MM,
            ),
        ] {
            assert_eq!(
                b.page_ornament.height_mm.default, ornament.height_mm,
                "{page}"
            );
            assert_eq!(b.page_ornament.opacity.default, ornament.opacity, "{page}");
            assert_eq!(gap_mm, ornament.gap_mm, "{page}");
        }

        assert_eq!(b.page_artwork.zoom.default, framing.zoom);
        assert_eq!(b.page_artwork.offset_x.default, framing.offset_x);
        assert_eq!(b.page_artwork.offset_y.default, framing.offset_y);

        assert_eq!(b.imposition.sheet_width_mm.default, imp.sheet_width_mm);
        assert_eq!(b.imposition.sheet_height_mm.default, imp.sheet_height_mm);
        assert_eq!(
            b.imposition.sheets_per_signature.default,
            imp.sheets_per_signature
        );
        assert_eq!(b.imposition.creep_mm.default, imp.creep_mm);
        assert_eq!(b.imposition.back_offset_x_mm.default, imp.back_offset_x_mm);
        assert_eq!(b.imposition.back_offset_y_mm.default, imp.back_offset_y_mm);
        assert_eq!(
            b.imposition.print_offset_x_mm.default,
            imp.print_offset_x_mm
        );
        assert_eq!(
            b.imposition.print_offset_y_mm.default,
            imp.print_offset_y_mm
        );
        assert_eq!(b.imposition.sheet_margin_mm.default, imp.sheet_margin_mm);
        assert_eq!(b.imposition.front_flyleaves.default, imp.front_flyleaves);
        assert_eq!(b.imposition.back_flyleaves.default, imp.back_flyleaves);
        assert_eq!(
            b.imposition.paper_caliper_mm.default,
            DEFAULT_PAPER_CALIPER_MM
        );
        assert_eq!(b.imposition.default_sewing_style, sew.style);
        assert_eq!(b.imposition.default_sewing_mode, sew.mode);
        assert_eq!(b.imposition.sewing_stations.default, sew.stations);
        assert_eq!(b.imposition.sewing_margin_mm.default, sew.margin_mm);
        assert_eq!(b.imposition.sewing_tape_width_mm.default, sew.tape_width_mm);
    }

    #[test]
    fn opposing_margins_must_leave_twenty_millimetres_for_text_on_both_axes() {
        let b = BOUNDS.layout;
        for (width, height) in [
            (b.trim_width_mm.min, b.trim_height_mm.min),
            (b.trim_width_mm.default, b.trim_height_mm.default),
            (b.trim_width_mm.max, b.trim_height_mm.max),
        ] {
            let page = LayoutSpec {
                trim_width_mm: width,
                trim_height_mm: height,
                margin_inner_mm: 10.0,
                margin_outer_mm: width - 30.0,
                margin_top_mm: 11.0,
                margin_bottom_mm: height - 31.0,
                ..LayoutSpec::default()
            };
            assert!(page.validate(None, None).is_ok());
            for (inner, top) in [(10.01, 11.0), (10.0, 11.01)] {
                let overflow = LayoutSpec {
                    margin_inner_mm: inner,
                    margin_top_mm: top,
                    ..page.clone()
                };
                let Err(SpecError::Room(room)) = overflow.validate(None, None) else {
                    panic!("{width}×{height}: margins past the text floor must name their room");
                };
                let edited = if inner > 10.0 {
                    "margin_inner_mm"
                } else {
                    "margin_top_mm"
                };
                assert!(room.fields().iter().any(|f| f == edited), "{room:?}");
            }
        }
    }

    /// Output can be built from a layout no one validated, so its numbers have to be printable.
    #[test]
    fn a_clamp_gives_a_finite_value_inside_its_bounds_whatever_it_reads() {
        let (b, page) = (BOUNDS.layout, BOUNDS.page_ornament);
        for bound in [
            b.chapter_heading_ornament_opacity,
            page.opacity,
            page.height_mm,
            page.gap_mm,
        ] {
            for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, bound.default] {
                assert_eq!(bound.clamp(value), bound.default, "{value}");
            }
            assert_eq!(bound.clamp(bound.min - 1.0), bound.min);
            assert_eq!(bound.clamp(bound.max + 1.0), bound.max);
        }

        let asset = Some(AssetId("vine".into()));
        for (opacity, faded) in [
            (f64::NAN, None),
            (-3.0, Some(0.1)),
            (0.0, Some(0.1)),
            (0.4, Some(0.4)),
            (7.0, None),
        ] {
            let on_page = |spec: PageOrnamentSpec| PageOrnamentSpec {
                asset: asset.clone(),
                position: ChapterHeadingOrnamentPosition::Behind,
                height_mm: f64::NAN,
                opacity,
                ..spec
            };
            let layout = LayoutSpec {
                chapter_heading_ornament_asset: asset.clone(),
                chapter_heading_ornament_position: ChapterHeadingOrnamentPosition::Behind,
                chapter_heading_ornament_height_mm: f64::NAN,
                chapter_heading_ornament_opacity: opacity,
                title_page_ornament: on_page(PageOrnamentSpec::title_page_default()),
                divider_ornament: on_page(PageOrnamentSpec::divider_default()),
                end_page_ornament: on_page(PageOrnamentSpec::end_page_default()),
                ..LayoutSpec::default()
            };
            let printed: Vec<_> = layout
                .title_ornaments()
                .map(|ornament| (ornament.role, ornament.fade(), ornament.height_mm))
                .collect();
            let page_height = page.height_mm.default;
            let expected = [
                (
                    ImageRole::ChapterHeadingOrnament,
                    b.chapter_heading_ornament_height_mm.default,
                ),
                (ImageRole::TitlePageOrnament, page_height),
                (ImageRole::DividerOrnament, page_height),
                (ImageRole::EndPageOrnament, page_height),
            ];
            assert_eq!(
                printed,
                expected.map(|(role, height)| (role, faded, height)),
                "opacity {opacity}"
            );
        }
    }

    #[test]
    fn leading_limits_follow_the_body_size_across_the_layout_range() {
        let b = BOUNDS.layout;
        let ratio = b.leading_ratio;
        for font_size_pt in [
            b.font_size_pt.min,
            b.font_size_pt.default,
            11.25,
            b.font_size_pt.max,
        ] {
            let min = font_size_pt * ratio.min;
            let max = font_size_pt * ratio.max;
            for (leading_pt, valid) in [
                (min.next_down(), false),
                (min, true),
                (font_size_pt * ratio.default, true),
                (max, true),
                (max.next_up(), false),
            ] {
                let layout = LayoutSpec {
                    font_size_pt,
                    leading_pt,
                    ..LayoutSpec::default()
                };
                assert_eq!(
                    layout.validate(None, None).is_ok(),
                    valid,
                    "size {font_size_pt}, leading {leading_pt}"
                );
            }
        }
    }

    #[test]
    fn contract_bounds_min_max_boundaries_match_validators() {
        let b = ContractBounds::current();
        let eps = 0.01;

        // LayoutSpec scalar bounds
        let check_layout_f64 =
            |bound: NumericBound, base: LayoutSpec, set: fn(&mut LayoutSpec, f64), name: &str| {
                let mut at_min = base.clone();
                set(&mut at_min, bound.min);
                assert!(
                    at_min.validate(None, None).is_ok(),
                    "{name} min ({}) should be accepted",
                    bound.min
                );
                let mut below_min = base.clone();
                set(&mut below_min, bound.min - eps);
                assert!(
                    below_min.validate(None, None).is_err(),
                    "{name} below min ({}) should be rejected",
                    bound.min - eps
                );
                let mut at_max = base.clone();
                set(&mut at_max, bound.max);
                assert!(
                    at_max.validate(None, None).is_ok(),
                    "{name} max ({}) should be accepted",
                    bound.max
                );
                let mut above_max = base;
                set(&mut above_max, bound.max + eps);
                assert!(
                    above_max.validate(None, None).is_err(),
                    "{name} above max ({}) should be rejected",
                    bound.max + eps
                );
            };

        let zero_margins = LayoutSpec {
            margin_inner_mm: 0.0,
            margin_outer_mm: 0.0,
            margin_top_mm: 0.0,
            margin_bottom_mm: 0.0,
            ..LayoutSpec::default()
        };
        check_layout_f64(
            b.layout.trim_width_mm,
            zero_margins.clone(),
            |l, v| l.trim_width_mm = v,
            "trim_width_mm",
        );
        check_layout_f64(
            b.layout.trim_height_mm,
            zero_margins.clone(),
            |l, v| l.trim_height_mm = v,
            "trim_height_mm",
        );

        let max_trim = LayoutSpec {
            trim_width_mm: b.layout.trim_width_mm.max,
            trim_height_mm: b.layout.trim_height_mm.max,
            margin_inner_mm: 0.0,
            margin_outer_mm: 0.0,
            margin_top_mm: 0.0,
            margin_bottom_mm: 0.0,
            ..LayoutSpec::default()
        };
        check_layout_f64(
            b.layout.margin_inner_mm,
            max_trim.clone(),
            |l, v| l.margin_inner_mm = v,
            "margin_inner_mm",
        );
        check_layout_f64(
            b.layout.margin_outer_mm,
            max_trim.clone(),
            |l, v| l.margin_outer_mm = v,
            "margin_outer_mm",
        );
        check_layout_f64(
            b.layout.margin_top_mm,
            max_trim.clone(),
            |l, v| l.margin_top_mm = v,
            "margin_top_mm",
        );
        check_layout_f64(
            b.layout.margin_bottom_mm,
            max_trim,
            |l, v| l.margin_bottom_mm = v,
            "margin_bottom_mm",
        );

        // font_size_pt (keep leading_pt coupled within [font_size, 4x font_size])
        for (val, expect_ok) in [
            (b.layout.font_size_pt.min, true),
            (b.layout.font_size_pt.min - eps, false),
            (b.layout.font_size_pt.max, true),
            (b.layout.font_size_pt.max + eps, false),
        ] {
            let l = LayoutSpec {
                font_size_pt: val,
                leading_pt: val.max(1.0) * 1.2,
                ..LayoutSpec::default()
            };
            assert_eq!(
                l.validate(None, None).is_ok(),
                expect_ok,
                "font_size_pt={val}"
            );
        }

        // leading_pt global bounds: min at min font_size, max at max font_size
        let l_min_ok = LayoutSpec {
            font_size_pt: b.layout.font_size_pt.min,
            leading_pt: b.layout.leading_pt.min,
            ..LayoutSpec::default()
        };
        assert!(l_min_ok.validate(None, None).is_ok());
        let l_min_err = LayoutSpec {
            leading_pt: b.layout.leading_pt.min - eps,
            ..l_min_ok
        };
        assert!(l_min_err.validate(None, None).is_err());

        let l_max_ok = LayoutSpec {
            font_size_pt: b.layout.font_size_pt.max,
            leading_pt: b.layout.leading_pt.max,
            ..LayoutSpec::default()
        };
        assert!(l_max_ok.validate(None, None).is_ok());
        let l_max_err = LayoutSpec {
            leading_pt: b.layout.leading_pt.max + eps,
            ..l_max_ok
        };
        assert!(l_max_err.validate(None, None).is_err());

        check_layout_f64(
            b.layout.indent_em,
            LayoutSpec::default(),
            |l, v| l.indent_em = v,
            "indent_em",
        );
        check_layout_f64(
            b.layout.chapter_top_space_mm,
            LayoutSpec::default(),
            |l, v| l.chapter_top_space_mm = v,
            "chapter_top_space_mm",
        );
        check_layout_f64(
            b.layout.chapter_break_space_mm,
            LayoutSpec::default(),
            |l, v| l.chapter_break_space_mm = v,
            "chapter_break_space_mm",
        );
        check_layout_f64(
            b.layout.chapter_heading_ornament_height_mm,
            LayoutSpec::default(),
            |l, v| l.chapter_heading_ornament_height_mm = v,
            "chapter_heading_ornament_height_mm",
        );
        check_layout_f64(
            b.layout.scene_break_height_mm,
            LayoutSpec::default(),
            |l, v| l.scene_break_height_mm = v,
            "scene_break_height_mm",
        );

        type LayoutF64 = fn(&mut LayoutSpec, f64);
        let crafted: [(NumericBound, LayoutF64, &str); 7] = [
            (
                b.layout.chapter_heading_ornament_opacity,
                |l, v| l.chapter_heading_ornament_opacity = v,
                "chapter_heading_ornament_opacity",
            ),
            (
                b.layout.chapter_title_size_pt,
                |l, v| l.chapter_title_size_pt = v,
                "chapter_title_size_pt",
            ),
            (
                b.layout.chapter_title_tracking_em,
                |l, v| l.chapter_title_tracking_em = v,
                "chapter_title_tracking_em",
            ),
            (
                b.layout.chapter_ornament_gap_mm,
                |l, v| l.chapter_ornament_gap_mm = v,
                "chapter_ornament_gap_mm",
            ),
            (
                b.layout.chapter_after_space_mm,
                |l, v| l.chapter_after_space_mm = v,
                "chapter_after_space_mm",
            ),
            (
                b.layout.running_head_size_pt,
                |l, v| l.running_head_size_pt = v,
                "running_head_size_pt",
            ),
            (
                b.layout.running_head_tracking_em,
                |l, v| l.running_head_tracking_em = v,
                "running_head_tracking_em",
            ),
        ];
        for (bound, set, name) in crafted {
            check_layout_f64(bound, LayoutSpec::default(), set, name);
        }
        let words = b.layout.opening_lead_in_words;
        for (n, expect_ok) in [
            (words.min, true),
            (words.min - 1, false),
            (words.max, true),
            (words.max + 1, false),
        ] {
            let l = LayoutSpec {
                opening_lead_in_words: n as u8,
                ..LayoutSpec::default()
            };
            assert_eq!(
                l.validate(None, None).is_ok(),
                expect_ok,
                "opening_lead_in_words={n}"
            );
        }
        for (len, expect_ok) in [
            (b.layout.chapter_label_max_chars, true),
            (b.layout.chapter_label_max_chars + 1, false),
        ] {
            let l = LayoutSpec {
                chapter_label_text: Some("x".repeat(len)),
                ..LayoutSpec::default()
            };
            assert_eq!(
                l.validate(None, None).is_ok(),
                expect_ok,
                "chapter_label_text length {len}"
            );
        }

        // DropCap bounds
        for (lines, expect_ok) in [
            (b.layout.drop_cap_lines.min, true),
            (b.layout.drop_cap_lines.min - 1, false),
            (b.layout.drop_cap_lines.max, true),
            (b.layout.drop_cap_lines.max + 1, false),
        ] {
            let l = LayoutSpec {
                drop_cap: DropCapStyle::Typographic {
                    font_family: None,
                    lines: lines as u8,
                    gap_mm: b.layout.drop_cap_gap_mm.default,
                },
                ..LayoutSpec::default()
            };
            assert_eq!(
                l.validate(None, None).is_ok(),
                expect_ok,
                "drop_cap_lines={lines}"
            );
        }
        check_layout_f64(
            b.layout.drop_cap_gap_mm,
            LayoutSpec {
                drop_cap: DropCapStyle::Typographic {
                    font_family: None,
                    lines: b.layout.drop_cap_lines.default as u8,
                    gap_mm: b.layout.drop_cap_gap_mm.default,
                },
                ..LayoutSpec::default()
            },
            |l, v| {
                if let DropCapStyle::Typographic { gap_mm, .. } = &mut l.drop_cap {
                    *gap_mm = v;
                }
            },
            "drop_cap_gap_mm",
        );

        // TocConfig depth bounds
        for (depth, expect_ok) in [
            (b.layout.toc_depth.min, true),
            (b.layout.toc_depth.min - 1, false),
            (b.layout.toc_depth.max, true),
            (b.layout.toc_depth.max + 1, false),
        ] {
            let t = TocConfig {
                depth: depth as u8,
                ..TocConfig::default()
            };
            assert_eq!(t.validate().is_ok(), expect_ok, "toc_depth={depth}");
        }

        // ChapterOverride bounds
        check_layout_f64(
            b.chapter_override.leading_delta_pt,
            LayoutSpec::default(),
            |l, v| {
                l.chapter_overrides.insert(
                    NodeId(1),
                    ChapterOverride {
                        leading_delta_pt: v,
                        ..ChapterOverride::default()
                    },
                );
            },
            "chapter_override.leading_delta_pt",
        );
        check_layout_f64(
            b.chapter_override.tracking_em,
            LayoutSpec::default(),
            |l, v| {
                l.chapter_overrides.insert(
                    NodeId(1),
                    ChapterOverride {
                        tracking_em: v,
                        ..ChapterOverride::default()
                    },
                );
            },
            "chapter_override.tracking_em",
        );

        // ImageSpec bounds
        let check_img = |bound: NumericBound, set: fn(&mut ImageSpec, f64), name: &str| {
            for (val, expect_ok) in [
                (bound.min, true),
                (bound.min - eps, false),
                (bound.max, true),
                (bound.max + eps, false),
            ] {
                let mut img = ImageSpec::default();
                set(&mut img, val);
                assert_eq!(img.validate().is_ok(), expect_ok, "image.{name}={val}");
            }
        };
        check_img(
            b.image.width_percent,
            |i, v| i.width_percent = v,
            "width_percent",
        );
        check_img(b.image.zoom, |i, v| i.zoom = v, "zoom");
        check_img(b.image.offset_x, |i, v| i.offset_x = v, "offset_x");
        check_img(b.image.offset_y, |i, v| i.offset_y = v, "offset_y");
        check_img(b.image.contrast, |i, v| i.contrast = v, "contrast");
        check_img(b.image.brightness, |i, v| i.brightness = v, "brightness");

        // PageArtworkFraming bounds
        let check_art = |bound: NumericBound, set: fn(&mut PageArtworkFraming, f64), name: &str| {
            for (val, expect_ok) in [
                (bound.min, true),
                (bound.min - eps, false),
                (bound.max, true),
                (bound.max + eps, false),
            ] {
                let mut f = PageArtworkFraming::default();
                set(&mut f, val);
                assert_eq!(
                    f.validate("art").is_ok(),
                    expect_ok,
                    "page_artwork.{name}={val}"
                );
            }
        };
        check_art(b.page_artwork.zoom, |f, v| f.zoom = v, "zoom");
        check_art(b.page_artwork.offset_x, |f, v| f.offset_x = v, "offset_x");
        check_art(b.page_artwork.offset_y, |f, v| f.offset_y = v, "offset_y");

        // PageOrnamentSpec bounds, on each page that holds one
        type Page = fn(&mut LayoutSpec) -> &mut PageOrnamentSpec;
        type Field = fn(&mut PageOrnamentSpec) -> &mut f64;
        let pages: [(&str, Page); 3] = [
            ("title_page_ornament", |l| &mut l.title_page_ornament),
            ("divider_ornament", |l| &mut l.divider_ornament),
            ("end_page_ornament", |l| &mut l.end_page_ornament),
        ];
        let fields: [(&str, NumericBound, Field); 3] = [
            ("height_mm", b.page_ornament.height_mm, |o| &mut o.height_mm),
            ("opacity", b.page_ornament.opacity, |o| &mut o.opacity),
            ("gap_mm", b.page_ornament.gap_mm, |o| &mut o.gap_mm),
        ];
        for (page_name, page) in pages {
            for (name, bound, field) in fields {
                for (val, expect_ok) in [
                    (bound.min, true),
                    (bound.min - eps, false),
                    (bound.max, true),
                    (bound.max + eps, false),
                ] {
                    let mut l = LayoutSpec::default();
                    *field(page(&mut l)) = val;
                    match l.validate(None, None) {
                        Ok(()) => assert!(expect_ok, "{page_name}.{name}={val}"),
                        Err(SpecError::Range(range)) => {
                            assert!(!expect_ok, "{page_name}.{name}={val}");
                            assert_eq!(range.field, format!("{page_name}.{name}"));
                        }
                        Err(other) => panic!("{page_name}.{name}={val}: {other}"),
                    }
                }
            }
        }

        // ImpositionSpec bounds
        let check_imp_f64 = |bound: NumericBound, set: fn(&mut ImpositionSpec, f64), name: &str| {
            for (val, expect_ok) in [
                (bound.min, true),
                (bound.min - eps, false),
                (bound.max, true),
                (bound.max + eps, false),
            ] {
                let mut imp = ImpositionSpec::default();
                set(&mut imp, val);
                assert_eq!(imp.validate().is_ok(), expect_ok, "imposition.{name}={val}");
            }
        };
        let check_imp_usize = |bound: IntBound, set: fn(&mut ImpositionSpec, usize), name: &str| {
            let mut at_min = ImpositionSpec::default();
            set(&mut at_min, bound.min);
            assert!(at_min.validate().is_ok(), "imposition.{name} min");
            if bound.min > 0 {
                let mut below = ImpositionSpec::default();
                set(&mut below, bound.min - 1);
                assert!(below.validate().is_err(), "imposition.{name} below min");
            }
            let mut at_max = ImpositionSpec::default();
            set(&mut at_max, bound.max);
            assert!(at_max.validate().is_ok(), "imposition.{name} max");
            let mut above = ImpositionSpec::default();
            set(&mut above, bound.max + 1);
            assert!(above.validate().is_err(), "imposition.{name} above max");
        };

        check_imp_f64(
            b.imposition.sheet_width_mm,
            |i, v| i.sheet_width_mm = v,
            "sheet_width_mm",
        );
        check_imp_f64(
            b.imposition.sheet_height_mm,
            |i, v| i.sheet_height_mm = v,
            "sheet_height_mm",
        );
        check_imp_usize(
            b.imposition.sheets_per_signature,
            |i, v| i.sheets_per_signature = v,
            "sheets_per_signature",
        );
        check_imp_f64(b.imposition.creep_mm, |i, v| i.creep_mm = v, "creep_mm");
        check_imp_f64(
            b.imposition.back_offset_x_mm,
            |i, v| i.back_offset_x_mm = v,
            "back_offset_x_mm",
        );
        check_imp_f64(
            b.imposition.back_offset_y_mm,
            |i, v| i.back_offset_y_mm = v,
            "back_offset_y_mm",
        );
        check_imp_f64(
            b.imposition.print_offset_x_mm,
            |i, v| i.print_offset_x_mm = v,
            "print_offset_x_mm",
        );
        check_imp_f64(
            b.imposition.print_offset_y_mm,
            |i, v| i.print_offset_y_mm = v,
            "print_offset_y_mm",
        );
        check_imp_f64(
            b.imposition.sheet_margin_mm,
            |i, v| i.sheet_margin_mm = v,
            "sheet_margin_mm",
        );
        check_imp_usize(
            b.imposition.front_flyleaves,
            |i, v| i.front_flyleaves = v,
            "front_flyleaves",
        );
        check_imp_usize(
            b.imposition.back_flyleaves,
            |i, v| i.back_flyleaves = v,
            "back_flyleaves",
        );
        check_imp_usize(
            b.imposition.sewing_stations,
            |i, v| i.sewing_marks.stations = v,
            "sewing_stations",
        );
        check_imp_f64(
            b.imposition.sewing_margin_mm,
            |i, v| i.sewing_marks.margin_mm = v,
            "sewing_margin_mm",
        );
        check_imp_f64(
            b.imposition.sewing_tape_width_mm,
            |i, v| i.sewing_marks.tape_width_mm = v,
            "sewing_tape_width_mm",
        );
    }
}

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, Cursor, Read};
use std::sync::OnceLock;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, DynamicImage, GrayImage, ImageFormat, Luma, Rgb, Rgba};
use serde::{Deserialize, Serialize};
use typst::diag::{FileError, FileResult, LoadedWithin};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::loading::{LoadSource, Loaded};
use typst::syntax::{FileId, RootedPath, Source, Spanned, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::visualize::SvgImage;
use typst::{Library, World};

use crate::batch_zip::{MAX_BATCH_FILES, MAX_BATCH_INPUT_BYTES};
use crate::diagnostics::StructuredWarning;
use crate::error::{ErrorReason, SessionError};
use crate::model::bounds::{
    IMAGE_WIDTH_MAX_PCT, IMAGE_WIDTH_MIN_PCT, IMAGE_ZOOM_MAX, IMAGE_ZOOM_MIN,
};
use crate::model::{
    Asset, AssetId, AssetStore, Block, ImageAlignment, ImagePlacement, ImageRotation, ImageSpec,
    LayoutSpec, LiteraryNode, NodeId, PageArtworkFit, Work, image_source_caption,
};

mod artwork;
mod batch_dpi;
mod illustration;
pub use artwork::inspect_layout_artwork;
pub(crate) use artwork::{PrintedDecorations, inspect_placed_artwork, prints_ornament};
pub(crate) use batch_dpi::{BatchTarget, measure_batch_dpi};
pub(crate) use illustration::inspect_image_with_occurrences_for_volume;
pub use illustration::{inspect_image, inspect_image_with_caption, inspect_image_with_occurrences};

const MM_PER_INCH: f64 = 25.4;

fn default_diag_plate_fit() -> PageArtworkFit {
    PageArtworkFit::Margins
}

fn default_diag_zoom() -> f64 {
    1.0
}

/// Maximum allowed single image asset size (matches `.quire` archive per-entry cap: 64 MiB).
pub const MAX_IMAGE_ASSET_BYTES: usize = crate::archive::MAX_ARCHIVE_ENTRY_BYTES;
/// The corpus peaks at 28.12 MP in EPUBs and 43.12 MP in loose manuscript art.
/// 64 MP leaves headroom for scans and costs 244 MiB for one RGBA8 buffer alone.
pub const MAX_IMAGE_PIXELS: u64 = 64_000_000;

/// Recommended print resolution threshold (DPI); below this classifies as `Low`.
pub const DPI_OK_THRESHOLD: f64 = 200.0;
/// Critical print resolution threshold and natural-size cap floor (DPI); below this classifies as `Critical`.
pub const DPI_LOW_THRESHOLD: f64 = 150.0;
/// Minimum printed width (mm) enforced by `effective_inline_width_mm` when natural-size cap applies.
pub const INLINE_MIN_WIDTH_MM: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageHeldBy {
    None,
    NaturalDpi,
    PageHeight,
    MinimumSize,
}

/// One DPI threshold mark reported in `ImageLimits`, highest DPI first.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageDpiMark {
    pub dpi: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub zoom: Option<f64>,
    pub severity_below: DpiSeverity,
    pub is_cap: bool,
}

/// Resolution and geometry limit marks computed by the core for an illustration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageLimits {
    pub dpi_marks: Vec<ImageDpiMark>,
    pub column_width_mm: f64,
    /// Intrinsic SVG width and height used by the typesetter, in viewport units, not pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub svg_viewport: Option<(f64, f64)>,
    /// Width and height of this plate's clip box after reserving its caption.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub plate_frame_mm: Option<(f64, f64)>,
    /// The other inline height ceiling while adding or removing a caption.
    /// Omitted when neither ceiling can constrain this illustration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_pct_caption_toggle: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_pct_page_height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_pct_minimum: Option<f64>,
    pub min_width_mm: f64,
    pub held_by: ImageHeldBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub visible_px: Option<f64>,
}

impl ImageLimits {
    fn geometry(dims: Option<ImageIntrinsicDims>, column_width_mm: f64, min_width_mm: f64) -> Self {
        Self {
            dpi_marks: Vec::new(),
            column_width_mm,
            svg_viewport: dims
                .filter(|d| matches!(d, ImageIntrinsicDims::Svg { .. }))
                .map(ImageIntrinsicDims::aspect_dims),
            plate_frame_mm: None,
            width_pct_caption_toggle: None,
            width_pct_page_height: None,
            width_pct_minimum: None,
            min_width_mm,
            held_by: ImageHeldBy::None,
            visible_px: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DpiSeverity {
    Ok,
    Low,
    Critical,
}

/// Where an inspected image prints: a chapter illustration, or one of the book's layout artwork
/// slots (custom title, divider and end pages, the ornaments of chapter headings, of those pages
/// and of scene breaks, woodcut drop-cap initial).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ImageRole {
    #[default]
    Illustration,
    TitlePage,
    DividerPage,
    EndPage,
    AddedPage,
    ChapterHeadingOrnament,
    TitlePageOrnament,
    DividerOrnament,
    EndPageOrnament,
    SceneBreak,
    DropCap,
}

/// One figure occurrence of a book illustration, carrying its own source/override caption.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageOccurrenceCaption {
    /// Stable key matching `ImageSpec::occurrence_caption_overrides` (`"{node_id}:{block_index}"`,
    /// or `"{node_id}:{outer}.{inner}"` inside nested blockquotes).
    pub occurrence_key: String,
    pub node_id: NodeId,
    pub block_index: usize,
    pub node_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub caption_override: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_caption: Option<String>,
    /// A caption can change the printed size of one use of a shared image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_dpi: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub severity: Option<DpiSeverity>,
    /// Supplied only for a use whose geometry differs from the representative figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub limits: Option<Box<ImageLimits>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_width_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct ImageDiagnostic {
    #[serde(default)]
    pub role: ImageRole,
    /// The divider page's container, or the chapter whose override sets a drop-cap initial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub node_id: Option<NodeId>,
    /// The added page's stable ID when `role == ImageRole::AddedPage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub added_page_id: Option<String>,
    /// Reading-order literary node IDs where this book illustration is referenced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub used_in_node_ids: Vec<NodeId>,
    /// The in-volume occurrence used for the DPI, page and geometry below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub occurrence_key: Option<String>,
    /// Every figure occurrence of this illustration in reading order with its own caption.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub occurrences: Vec<ImageOccurrenceCaption>,
    pub asset_id: AssetId,
    pub mime: String,
    /// A failed decode stays visible in the gallery even when the image is hidden from print.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub unreadable: bool,
    pub size_bytes: usize,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_px: Option<u32>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub height_px: Option<u32>,
    pub placement: ImagePlacement,
    pub grayscale: bool,
    pub contrast: f64,
    pub brightness: f64,
    pub width_percent: f64,
    pub cap_to_natural_size: bool,
    /// In the illustration inventory, this asset is included by set_image_dpi_caps.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub dpi_cap_eligible: bool,
    #[serde(default)]
    pub rotation: ImageRotation,
    #[serde(default)]
    pub alignment: ImageAlignment,
    #[serde(default = "default_diag_plate_fit")]
    pub plate_fit: PageArtworkFit,
    #[serde(default = "default_diag_zoom")]
    pub zoom: f64,
    #[serde(default)]
    pub offset_x: f64,
    #[serde(default)]
    pub offset_y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub caption_override: Option<String>,
    /// The caption the image carries from its source: its own caption, else a paired
    /// figure-caption paragraph. `caption_override` replaces or hides it in print.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_caption: Option<String>,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_dpi: Option<f64>,
    /// Printed width as a percentage of the body column for inline illustrations, after
    /// the natural-size cap and the page-height budget. Below `width_percent` when either applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub effective_width_percent: Option<f64>,
    pub severity: DpiSeverity,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub note: Option<String>,
    /// Export filename written by `"Download all"` (`export_book_assets_zip`), populated by
    /// `inspect_images` for book illustrations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub export_name: Option<String>,
    /// One-based page of the lowest-resolution use, or the first use for equal resolutions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page: Option<usize>,
    /// DPI limit marks and column/page-height geometry ceilings, populated for
    /// book illustrations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub limits: Option<Box<ImageLimits>>,
    /// Non-fatal operation warnings (for example undo history budget exceeded on asset replace).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Machine-readable counterpart to `warnings`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub raster_overflow: Option<RasterOverflow>,
}

/// Per-row outcome computed by the core during staged batch illustration replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AssetBatchRowStatus {
    Matched,
    Unchanged,
    TooLarge,
    Unreadable,
    Ambiguous,
    Unmatched,
}

/// One incoming file evaluated against the book's illustrations during `stage_book_asset_batch`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetBatchRow {
    pub index: usize,
    /// Sanitized display filename (control and bidi-control chars stripped, capped at 128 chars).
    pub filename: String,
    pub status: AssetBatchRowStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub matched_asset_id: Option<AssetId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub matched_export_name: Option<String>,
    /// The export stem can move to another asset after reordering or a format change.
    /// Ask for explicit selection before replacing this match.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub review_target: bool,
    pub size_bytes: usize,
    /// Signed byte delta (`new_bytes - existing_bytes`) for `matched` rows, else `0`.
    pub size_delta_bytes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub width_px: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub height_px: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dpi_before: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub severity_before: Option<DpiSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dpi_after: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub severity_after: Option<DpiSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub raster_overflow: Option<RasterOverflow>,
}

/// Summary and per-row report returned by `stage_book_asset_batch`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetBatchStageReport {
    pub batch_id: String,
    pub volume_id: u32,
    pub state_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_zip_name: Option<String>,
    pub total_files: usize,
    pub matched_count: usize,
    pub unchanged_count: usize,
    pub too_large_count: usize,
    pub unreadable_count: usize,
    pub ambiguous_count: usize,
    pub unmatched_count: usize,
    pub unmatched_omitted: usize,
    /// Remaining archive-wide budget in bytes for required uncompressed content.
    /// Automatic fallback fonts are optional and can vary by host.
    pub project_headroom_bytes: i64,
    /// Signed change in required uncompressed bytes, including replacement metadata.
    pub projected_delta_bytes: i64,
    /// Additional bytes over the project.json or total limit for all matched rows.
    pub over_limit_bytes: usize,
    pub rows: Vec<AssetBatchRow>,
}

/// Archive impact of the selected illustrations using the same required content
/// as staging. Optional automatic fallback fonts can be omitted at save time.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetBatchSelectionReport {
    pub batch_id: String,
    pub state_version: u64,
    /// Signed change in required uncompressed bytes, including replacement metadata.
    pub projected_delta_bytes: i64,
    /// Additional bytes over the project.json or total limit for the selected rows.
    pub over_limit_bytes: usize,
    /// Every matched illustration of the batch, selected or not, in the order of its rows.
    pub dpi: Vec<AssetBatchDpi>,
}

/// Print resolution of an illustration with the file it has, and with the one of its batch once the
/// selected files are in place. A side that is not printed has neither value.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetBatchDpi {
    pub asset_id: AssetId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dpi_before: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub severity_before: Option<DpiSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub dpi_after: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub severity_after: Option<DpiSeverity>,
}

impl AssetBatchDpi {
    fn not_printed(asset_id: AssetId) -> Self {
        Self {
            asset_id,
            dpi_before: None,
            severity_before: None,
            dpi_after: None,
            severity_after: None,
        }
    }
}

/// Result returned by `apply_book_asset_batch`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AssetBatchApplyReport {
    pub replaced_count: usize,
    pub replaced_asset_ids: Vec<AssetId>,
    pub diagnostics: Vec<ImageDiagnostic>,
    pub state_version: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structured_warnings: Vec<StructuredWarning>,
}

/// One loose file passed into `stage_book_asset_batch`.
#[derive(Debug, Clone)]
pub struct StagedBatchFileInput {
    pub filename: String,
    pub bytes: Vec<u8>,
    pub mime: Option<String>,
    /// Optional pre-read file size when a client skipped reading an oversized file (> 64 MiB).
    pub declared_size_bytes: Option<usize>,
}

/// Input payload accepted by `stage_book_asset_batch`: either one unopened ZIP or loose files.
#[derive(Debug, Clone)]
pub enum AssetBatchPayload {
    Zip {
        filename: Option<String>,
        bytes: Vec<u8>,
    },
    Files(Vec<StagedBatchFileInput>),
}

/// One ordered slice of a batch of named files. A skipped oversize file occupies no bytes.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct AssetBatchFileRange {
    pub filename: String,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub mime: Option<String>,
    pub byte_offset: usize,
    pub byte_len: usize,
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub declared_size_bytes: Option<usize>,
}

/// A complete partition of one bounded input, validated before allocating any file buffers.
#[derive(Debug)]
pub struct AssetBatchManifest(Vec<AssetBatchFileRange>);

impl AssetBatchManifest {
    pub fn new(files: Vec<AssetBatchFileRange>, source_size: usize) -> Result<Self, String> {
        if files.len() > MAX_BATCH_FILES {
            return Err(format!(
                "batch exceeds the maximum of {MAX_BATCH_FILES} files"
            ));
        }
        if source_size > MAX_BATCH_INPUT_BYTES {
            return Err(format!(
                "batch input exceeds the {} MiB limit",
                MAX_BATCH_INPUT_BYTES / (1024 * 1024)
            ));
        }
        let mut offset = 0;
        for file in &files {
            if file.byte_offset != offset || file.byte_len > source_size - offset {
                return Err("batch file ranges must be contiguous and within the input".into());
            }
            if let Some(declared) = file.declared_size_bytes
                && declared != file.byte_len
                && !(file.byte_len == 0 && declared > MAX_IMAGE_ASSET_BYTES)
            {
                return Err("batch file size does not match its byte length".into());
            }
            offset += file.byte_len;
        }
        if offset != source_size {
            return Err("batch file ranges must cover the entire input".into());
        }
        Ok(Self(files))
    }

    pub fn read(self, mut source: impl Read) -> io::Result<AssetBatchPayload> {
        let mut files = Vec::with_capacity(self.0.len());
        for file in self.0 {
            let mut bytes = vec![0; file.byte_len];
            source.read_exact(&mut bytes)?;
            files.push(StagedBatchFileInput {
                filename: file.filename,
                mime: file.mime,
                bytes,
                declared_size_bytes: file.declared_size_bytes,
            });
        }
        if source.read(&mut [0])? != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected trailing batch bytes",
            ));
        }
        Ok(AssetBatchPayload::Files(files))
    }
}

/// Keep the dimensions for diagnostics even when the pixels may never be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[error("{width_px} × {height_px} pixels exceeds the {max_pixels} pixel limit")]
pub struct RasterOverflow {
    pub width_px: u32,
    pub height_px: u32,
    pub max_pixels: u32,
}

/// Validated intrinsic dimensions: exact raster pixels, or SVG viewport units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageIntrinsicDims {
    Raster { width_px: u32, height_px: u32 },
    Svg { width: f64, height: f64 },
}

impl ImageIntrinsicDims {
    pub fn check_pixels(self) -> Result<(), RasterOverflow> {
        if let Self::Raster {
            width_px,
            height_px,
        } = self
            && u64::from(width_px) * u64::from(height_px) > MAX_IMAGE_PIXELS
        {
            return Err(RasterOverflow {
                width_px,
                height_px,
                max_pixels: MAX_IMAGE_PIXELS as u32,
            });
        }
        Ok(())
    }

    pub fn aspect_dims(self) -> (f64, f64) {
        match self {
            Self::Raster {
                width_px,
                height_px,
            } => (f64::from(width_px.max(1)), f64::from(height_px.max(1))),
            Self::Svg { width, height } => (width.max(1e-3), height.max(1e-3)),
        }
    }

    pub fn raster_px(self) -> Option<(u32, u32)> {
        match self {
            Self::Raster {
                width_px,
                height_px,
            } => Some((width_px, height_px)),
            Self::Svg { .. } => None,
        }
    }
}

/// Exact millimeter placement of a rotated, scaled, and focal-positioned image inside a clipped
/// frame box of `(frame_w_mm, frame_h_mm)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FramedImageGeometry {
    pub frame_w_mm: f64,
    pub frame_h_mm: f64,
    pub vis_w_mm: f64,
    pub vis_h_mm: f64,
    pub pre_rot_w_mm: f64,
    pub pre_rot_h_mm: f64,
    pub dx_mm: f64,
    pub dy_mm: f64,
    pub rotation: ImageRotation,
}

/// Computes the effective inline print width (mm) for a raster image,
/// capping tiny images so they never upscale below 150 DPI when `spec.cap_to_natural_size` is true.
/// `w_px` is the visual horizontal pixel count (already accounting for quarter-turn rotation).
pub fn effective_inline_width_mm(w_px: Option<u32>, body_w_mm: f64, spec: &ImageSpec) -> f64 {
    let pct_w = body_w_mm
        * (spec
            .width_percent
            .clamp(IMAGE_WIDTH_MIN_PCT, IMAGE_WIDTH_MAX_PCT)
            / 100.0);
    if spec.cap_to_natural_size
        && let Some(px) = w_px
        && px > 0
    {
        let eff_zoom = spec.zoom.clamp(IMAGE_ZOOM_MIN, IMAGE_ZOOM_MAX);
        let visible_px = f64::from(px) / eff_zoom;
        let natural_150dpi_mm =
            (visible_px / DPI_LOW_THRESHOLD * MM_PER_INCH).max(INLINE_MIN_WIDTH_MM);
        pct_w.min(natural_150dpi_mm)
    } else {
        pct_w
    }
}

fn inline_height_mm(body_h_mm: f64, has_caption: bool) -> f64 {
    (body_h_mm * if has_caption { 0.74 } else { 0.82 }).max(24.0)
}

fn inline_box(
    width_mm: f64,
    max_height_mm: f64,
    rotated: Option<(f64, f64)>,
) -> (f64, Option<f64>) {
    match rotated {
        Some((w, h)) if w > 0.0 && h > 0.0 => {
            let aspect = h / w;
            let height = (width_mm * aspect).min(max_height_mm);
            ((height / aspect).min(width_mm), Some(height))
        }
        _ => (width_mm.min(max_height_mm * 2.0), None),
    }
}

/// Computes the exact inline print box `(width_mm, height_mm)` bounded to BOTH column width
/// and body text height so tall illustrations never overflow into the bottom margin or page number,
/// and `inspect_images` DPI matches the exact printed dimensions.
pub fn effective_inline_box_mm(
    w_px: Option<u32>,
    h_px: Option<u32>,
    body_w_mm: f64,
    body_h_mm: f64,
    spec: &ImageSpec,
    has_caption: bool,
) -> (f64, Option<f64>) {
    let (rot_w, rot_h) = match (w_px, h_px) {
        (Some(wp), Some(hp)) => {
            let (rw, rh) = spec.rotation.rotated_dims_u32(wp, hp);
            (Some(rw), Some(rh))
        }
        (w, h) => (w, h),
    };
    inline_box(
        effective_inline_width_mm(rot_w, body_w_mm, spec),
        inline_height_mm(body_h_mm, has_caption),
        rot_w.zip(rot_h).map(|(w, h)| (f64::from(w), f64::from(h))),
    )
}

/// Same as `effective_inline_box_mm`, but accepts floating-point intrinsic dimensions (such as SVG
/// viewport units) when raster pixel dimensions are absent.
pub fn effective_inline_box_f64(
    intrinsic: Option<(f64, f64)>,
    raster_px: Option<(u32, u32)>,
    body_w_mm: f64,
    body_h_mm: f64,
    spec: &ImageSpec,
    has_caption: bool,
) -> (f64, Option<f64>) {
    if let Some((wp, hp)) = raster_px {
        return effective_inline_box_mm(
            Some(wp),
            Some(hp),
            body_w_mm,
            body_h_mm,
            spec,
            has_caption,
        );
    }
    inline_box(
        effective_inline_width_mm(None, body_w_mm, spec),
        inline_height_mm(body_h_mm, has_caption),
        intrinsic.map(|(w, h)| spec.rotation.rotated_dims_f64(w, h)),
    )
}

/// The `(width_mm, height_mm)` an image of `w` x `h` takes when fitted with `fit: "contain"`
/// inside a `box_w_mm` x `box_h_mm` box.
pub fn fit_contain_f64(w: f64, h: f64, box_w_mm: f64, box_h_mm: f64) -> (f64, f64) {
    let aspect = h.max(1e-6) / w.max(1e-6);
    if box_w_mm * aspect <= box_h_mm {
        (box_w_mm, box_w_mm * aspect)
    } else {
        (box_h_mm / aspect, box_h_mm)
    }
}

/// The `(width_mm, height_mm)` an image of `w` x `h` takes when fitted with `fit: "cover"`
/// inside a `box_w_mm` x `box_h_mm` box.
pub fn fit_cover_f64(w: f64, h: f64, box_w_mm: f64, box_h_mm: f64) -> (f64, f64) {
    let aspect = h.max(1e-6) / w.max(1e-6);
    if box_w_mm * aspect >= box_h_mm {
        (box_w_mm, box_w_mm * aspect)
    } else {
        (box_h_mm / aspect, box_h_mm)
    }
}

/// The `(width_mm, height_mm)` an image of `w_px` x `h_px` takes when fitted with `fit: "contain"`
/// inside a `box_w_mm` x `box_h_mm` box.
pub fn fit_contain_mm(w_px: u32, h_px: u32, box_w_mm: f64, box_h_mm: f64) -> (f64, f64) {
    fit_contain_f64(
        f64::from(w_px.max(1)),
        f64::from(h_px.max(1)),
        box_w_mm,
        box_h_mm,
    )
}

/// Single-source-of-truth millimeter geometry for placing a rotated, zoomed, and focal-positioned
/// image inside a clipped frame `(frame_w_mm, frame_h_mm)`.
#[allow(clippy::too_many_arguments)]
pub fn compute_framed_geometry(
    src_w: f64,
    src_h: f64,
    frame_w_mm: f64,
    frame_h_mm: f64,
    fit: PageArtworkFit,
    rotation: ImageRotation,
    zoom: f64,
    min_zoom: f64,
    offset_x: f64,
    offset_y: f64,
) -> FramedImageGeometry {
    let (rot_w, rot_h) = rotation.rotated_dims_f64(src_w.max(1e-6), src_h.max(1e-6));
    let (base_w, base_h, eff_zoom) = match fit {
        PageArtworkFit::Cover => {
            let (bw, bh) = fit_cover_f64(rot_w, rot_h, frame_w_mm, frame_h_mm);
            (bw, bh, zoom.clamp(1.0, 3.0))
        }
        PageArtworkFit::Contain | PageArtworkFit::Margins => {
            let (bw, bh) = fit_contain_f64(rot_w, rot_h, frame_w_mm, frame_h_mm);
            (bw, bh, zoom.clamp(min_zoom, 3.0))
        }
    };
    let vis_w_mm = base_w * eff_zoom;
    let vis_h_mm = base_h * eff_zoom;
    let (pre_rot_w_mm, pre_rot_h_mm) = if rotation.swaps_dimensions() {
        (vis_h_mm, vis_w_mm)
    } else {
        (vis_w_mm, vis_h_mm)
    };
    let u = (offset_x.clamp(-1.0, 1.0) + 1.0) * 0.5;
    let v = (offset_y.clamp(-1.0, 1.0) + 1.0) * 0.5;
    let dx_mm = (frame_w_mm - vis_w_mm) * u;
    let dy_mm = (frame_h_mm - vis_h_mm) * v;
    FramedImageGeometry {
        frame_w_mm,
        frame_h_mm,
        vis_w_mm,
        vis_h_mm,
        pre_rot_w_mm,
        pre_rot_h_mm,
        dx_mm,
        dy_mm,
        rotation,
    }
}

/// Frame dimensions `(width_mm, height_mm)` for full-page custom artwork (title, divider, end page).
pub fn page_artwork_frame_mm(layout: &LayoutSpec, fit: PageArtworkFit) -> (f64, f64) {
    match fit {
        PageArtworkFit::Margins => (body_width_mm(layout), body_height_mm(layout)),
        PageArtworkFit::Contain | PageArtworkFit::Cover => {
            (layout.trim_width_mm, layout.trim_height_mm)
        }
    }
}

/// Conservative line-count estimate for an 8.5 pt italic plate caption within `body_w_mm`.
pub fn estimate_caption_lines(caption: &str, body_w_mm: f64) -> usize {
    let trimmed = caption.trim();
    if trimmed.is_empty() {
        return 0;
    }
    // 8.5 pt italic averages ~1.35-1.55 mm/char; 1.65 mm keeps wrapping estimates conservative
    // so the reserved band does not slice long captions at the bottom trim edge.
    let cpl = (body_w_mm / 1.65).floor().max(8.0) as usize;
    let mut total_lines = 0usize;
    for raw_line in trimmed.split('\n') {
        let mut line_len = 0usize;
        let mut lines = 1usize;
        for word in raw_line.split_whitespace() {
            let wlen = word.chars().count();
            if line_len == 0 {
                lines += wlen.saturating_sub(1) / cpl;
                line_len = ((wlen - 1) % cpl) + 1;
            } else if line_len + 1 + wlen <= cpl {
                line_len += 1 + wlen;
            } else {
                lines += 1;
                lines += wlen.saturating_sub(1) / cpl;
                line_len = ((wlen - 1) % cpl) + 1;
            }
        }
        total_lines += lines;
    }
    total_lines.max(1)
}

fn caption_line_pitch_mm(layout: &LayoutSpec) -> f64 {
    let leading_gap_pt = (layout.leading_pt - layout.font_size_pt).max(1.5);
    (8.5 + leading_gap_pt) * MM_PER_INCH / 72.0
}

/// Frame dimensions `(width_mm, height_mm)` for a chapter `FullPagePlate` given its resolved
/// caption text, plus a boolean indicating whether the caption still exceeds the maximum 55%
/// reserved band so the compiler can emit a warning.
pub fn plate_frame_mm_with_caption(
    layout: &LayoutSpec,
    fit: PageArtworkFit,
    caption: Option<&str>,
) -> ((f64, f64), bool) {
    let cap = caption.map(str::trim).filter(|s| !s.is_empty());
    let body_w = body_width_mm(layout);
    let body_h = body_height_mm(layout);
    let Some(text) = cap else {
        return match fit {
            PageArtworkFit::Margins => ((body_w, body_h * 0.94), false),
            PageArtworkFit::Contain | PageArtworkFit::Cover => {
                ((layout.trim_width_mm, layout.trim_height_mm), false)
            }
        };
    };
    let lines = estimate_caption_lines(text, body_w) as f64;
    let text_h = lines * caption_line_pitch_mm(layout);
    match fit {
        PageArtworkFit::Margins => {
            let baseline_reserve = body_h * 0.14;
            let needed = text_h + 2.5 + 3.0;
            let max_reserve = body_h * 0.55;
            let reserve = needed.max(baseline_reserve).min(max_reserve);
            ((body_w, (body_h - reserve).max(20.0)), needed > max_reserve)
        }
        PageArtworkFit::Contain | PageArtworkFit::Cover => {
            let baseline_reserve = (layout.margin_bottom_mm + 14.0).max(24.0);
            let needed = layout.margin_bottom_mm + 2.5 + text_h + 4.0;
            let max_reserve = layout.trim_height_mm * 0.55;
            let reserve = needed.max(baseline_reserve).min(max_reserve);
            (
                (
                    layout.trim_width_mm,
                    (layout.trim_height_mm - reserve).max(20.0),
                ),
                needed > max_reserve,
            )
        }
    }
}

/// The lower of the horizontal and vertical print DPI, rounded to 0.1 DPI.
pub fn compute_effective_dpi(w_px: u32, h_px: u32, target_w_mm: f64, target_h_mm: f64) -> f64 {
    let dpi = unrounded_dpi(w_px, h_px, target_w_mm, target_h_mm);
    // Rounding before the threshold comparison keeps an exact 150.0 DPI image out of
    // `Critical` when IEEE-754 noise yields 149.99999.
    (dpi * 10.0).round() / 10.0
}

fn unrounded_dpi(w_px: u32, h_px: u32, target_w_mm: f64, target_h_mm: f64) -> f64 {
    // A one-pixel rule at 300 DPI is only 0.085 mm thick. A minimum
    // physical size would make it look low-resolution at every scale.
    let dpi_x = f64::from(w_px) * MM_PER_INCH / target_w_mm.max(f64::EPSILON);
    let dpi_y = f64::from(h_px) * MM_PER_INCH / target_h_mm.max(f64::EPSILON);
    dpi_x.min(dpi_y)
}

pub fn classify_dpi(dpi: f64) -> DpiSeverity {
    if dpi < DPI_LOW_THRESHOLD {
        DpiSeverity::Critical
    } else if dpi < DPI_OK_THRESHOLD {
        DpiSeverity::Low
    } else {
        DpiSeverity::Ok
    }
}

/// Computes core resolution and geometry limit marks from the exact same DPI
/// thresholds and box math as `classify_dpi` and `effective_inline_box_mm`.
/// Keep these ratios unrounded. A drag interpolates DPI from them before
/// rounding once, at the same precision as the saved measurement.
pub fn compute_image_limits(
    raster_px: Option<(u32, u32)>,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    resolved_caption: Option<&str>,
) -> ImageLimits {
    let dims = raster_px
        .filter(|&(w, h)| w > 0 && h > 0)
        .map(|(width_px, height_px)| ImageIntrinsicDims::Raster {
            width_px,
            height_px,
        });
    placement_limits(dims, spec, layout, resolved_caption)
}

fn placement_limits(
    dims: Option<ImageIntrinsicDims>,
    spec: &ImageSpec,
    layout: &LayoutSpec,
    resolved_caption: Option<&str>,
) -> ImageLimits {
    let column_width_mm = body_width_mm(layout);
    let as_pct = |mm: f64| mm / column_width_mm * 100.0;
    let rotated_px = dims
        .and_then(ImageIntrinsicDims::raster_px)
        .map(|(w, h)| spec.rotation.rotated_dims_u32(w, h));
    let zoom = spec.zoom.clamp(IMAGE_ZOOM_MIN, IMAGE_ZOOM_MAX);
    let visible_px = rotated_px.map(|(w, _)| f64::from(w) / zoom);
    let thresholds = [
        (DPI_OK_THRESHOLD, DpiSeverity::Low, false),
        (DPI_LOW_THRESHOLD, DpiSeverity::Critical, true),
    ];
    let mut limits = ImageLimits {
        dpi_marks: thresholds
            .into_iter()
            .map(|(dpi, severity_below, is_cap)| ImageDpiMark {
                dpi,
                severity_below,
                is_cap,
                width_pct: None,
                zoom: None,
            })
            .collect(),
        visible_px: visible_px.map(|px| (px * 10.0).round() / 10.0),
        ..ImageLimits::geometry(dims, column_width_mm, INLINE_MIN_WIDTH_MM)
    };
    let Some(dims) = dims else { return limits };
    let (w, h) = dims.aspect_dims();
    match spec.placement {
        ImagePlacement::Hidden => {}
        ImagePlacement::Inline => {
            let (rot_w, rot_h) = spec.rotation.rotated_dims_f64(w, h);
            let has_caption = resolved_caption.is_some_and(|c| !c.trim().is_empty());
            let height_limit =
                |caption| inline_height_mm(body_height_mm(layout), caption) / (rot_h / rot_w);
            let page_mm = height_limit(has_caption);
            let other_mm = height_limit(!has_caption);
            limits.width_pct_page_height = Some(as_pct(page_mm));
            if page_mm.min(other_mm) < column_width_mm {
                limits.width_pct_caption_toggle = Some(as_pct(other_mm));
            }
            let requested = effective_inline_width_mm(None, column_width_mm, spec);
            let uncapped = requested.min(page_mm);
            if page_mm + 1e-6 < requested {
                limits.held_by = ImageHeldBy::PageHeight;
            }
            if let Some(px) = visible_px {
                limits.width_pct_minimum = Some(as_pct(INLINE_MIN_WIDTH_MM));
                let natural = px / DPI_LOW_THRESHOLD * MM_PER_INCH;
                let capped = natural.max(INLINE_MIN_WIDTH_MM);
                if spec.cap_to_natural_size && capped + 1e-6 < requested && capped <= page_mm + 1e-6
                {
                    limits.held_by = if natural + 1e-6 < INLINE_MIN_WIDTH_MM {
                        ImageHeldBy::MinimumSize
                    } else {
                        ImageHeldBy::NaturalDpi
                    };
                }
                for mark in &mut limits.dpi_marks {
                    mark.width_pct = Some(as_pct(px / mark.dpi * MM_PER_INCH));
                    mark.zoom = Some(rot_w * MM_PER_INCH / (mark.dpi * uncapped));
                }
            }
        }
        ImagePlacement::FullPagePlate => {
            let (frame, _) = plate_frame_mm_with_caption(layout, spec.plate_fit, resolved_caption);
            limits.plate_frame_mm = Some(frame);
            if let Some((rot_w, rot_h)) = rotated_px {
                let geom = compute_framed_geometry(
                    w,
                    h,
                    frame.0,
                    frame.1,
                    spec.plate_fit,
                    spec.rotation,
                    IMAGE_ZOOM_MIN,
                    IMAGE_ZOOM_MIN,
                    spec.offset_x,
                    spec.offset_y,
                );
                let dpi_at_1 = unrounded_dpi(rot_w, rot_h, geom.vis_w_mm, geom.vis_h_mm);
                for mark in &mut limits.dpi_marks {
                    mark.zoom = Some(dpi_at_1 / mark.dpi);
                }
            }
        }
    }
    limits
}

/// Looks an asset up in the same order the typesetter does: book assets, then custom assets.
pub fn resolve_asset<'a>(
    id: &AssetId,
    work_assets: &'a AssetStore,
    extra_assets: &'a AssetStore,
) -> Option<&'a Asset> {
    work_assets.get(id).or_else(|| extra_assets.get(id))
}

/// The file with this ID when it can print, or the reason why it cannot.
pub(crate) fn printable_asset<'a>(
    id: &AssetId,
    work_assets: &'a AssetStore,
    extra_assets: &'a AssetStore,
) -> Result<(&'a Asset, ImageIntrinsicDims), &'a str> {
    let asset =
        resolve_asset(id, work_assets, extra_assets).ok_or("missing from project assets")?;
    Ok((asset, asset.cached_intrinsic_dims()?))
}

/// Whether the typesetter can print the file with this ID. Page artwork without one falls back to
/// the words of its page.
pub(crate) fn asset_loads(
    id: &AssetId,
    work_assets: &AssetStore,
    extra_assets: &AssetStore,
) -> bool {
    printable_asset(id, work_assets, extra_assets).is_ok()
}

/// Maximum length of the type or subtype token in a sanitized MIME essence.
const MAX_MIME_TOKEN_LEN: usize = 64;

fn is_mime_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
        )
}

fn looks_like_svg_bytes(bytes: &[u8]) -> bool {
    let prefix = &bytes[..bytes.len().min(1024)];
    let valid = match std::str::from_utf8(prefix) {
        Ok(s) => s,
        Err(e) => {
            if e.error_len().is_some() {
                return false;
            }
            match std::str::from_utf8(&prefix[..e.valid_up_to()]) {
                Ok(s) => s,
                Err(_) => return false,
            }
        }
    };
    let trimmed = valid.trim_start_matches('\u{feff}').trim_start();
    if !trimmed.starts_with('<') {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_svg_boundary = |rest: &str| {
        rest.is_empty()
            || rest
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_whitespace() || matches!(*b, b'>' | b'/'))
    };
    if let Some(rest) = lower.strip_prefix("<svg") {
        return has_svg_boundary(rest);
    }
    if (lower.starts_with("<?xml") || lower.starts_with("<!doctype svg"))
        && let Some(pos) = lower.find("<svg")
    {
        return has_svg_boundary(&lower[pos + 4..]);
    }
    false
}

pub(crate) fn sniff_safe_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if let Ok(fmt) = image::guess_format(bytes) {
        return match fmt {
            ImageFormat::Png => Some("image/png"),
            ImageFormat::Jpeg => Some("image/jpeg"),
            ImageFormat::Gif => Some("image/gif"),
            ImageFormat::WebP => Some("image/webp"),
            _ => None,
        };
    }
    if looks_like_svg_bytes(bytes) {
        return Some("image/svg+xml");
    }
    None
}

/// Extracts and lowercases a strict RFC 9110 `type/subtype` MIME essence (parameters after `;`
/// stripped). Rejects any CR, LF, NUL, or other ASCII control byte anywhere in `raw`, empty or
/// >64-byte tokens, and any character outside `[A-Za-z0-9!#$&^_.+-]`.
pub fn sanitize_mime_essence(raw: &str) -> Option<String> {
    if raw
        .bytes()
        .any(|b| b == b'\r' || b == b'\n' || b == b'\0' || (b < 0x20 && b != b'\t') || b == 0x7F)
    {
        return None;
    }
    let trimmed = raw.trim_matches(|c: char| matches!(c, ' ' | '\t'));
    let essence = trimmed
        .split(';')
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| matches!(c, ' ' | '\t'));
    let (ty, sub) = essence.split_once('/')?;
    if ty.is_empty()
        || sub.is_empty()
        || ty.len() > MAX_MIME_TOKEN_LEN
        || sub.len() > MAX_MIME_TOKEN_LEN
    {
        return None;
    }
    if !ty.bytes().all(is_mime_token_byte) || !sub.bytes().all(is_mime_token_byte) {
        return None;
    }
    Some(essence.to_ascii_lowercase())
}

/// Sanitizes an untrusted MIME type into a strict lowercase RFC 9110 `type/subtype` essence.
/// Falls back to safe image magic-byte sniffing (`image/png`, `image/jpeg`, `image/gif`,
/// `image/webp`, `image/svg+xml`) or `"application/octet-stream"` when `raw` is empty or invalid.
pub fn sanitize_mime_type(raw: &str, bytes: &[u8]) -> String {
    if let Some(essence) = sanitize_mime_essence(raw) {
        if (essence.starts_with("image/") || essence == "application/octet-stream")
            && let Some(sniffed) = sniff_safe_image_mime(bytes)
        {
            return sniffed.to_string();
        }
        return essence;
    }
    sniff_safe_image_mime(bytes)
        .unwrap_or("application/octet-stream")
        .to_string()
}

/// Maps a canonical image MIME type to its lowercase file extension (`"bin"` if unrecognized).
pub fn image_mime_to_ext(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "image/webp" => "webp",
        _ => "bin",
    }
}

/// Why image bytes were refused as an asset.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageRejection {
    #[error("empty image file (0 bytes)")]
    Empty,
    #[error("image file exceeds maximum size of {MAX_IMAGE_ASSET_BYTES} bytes")]
    TooLarge,
    #[error(transparent)]
    PixelLimit(#[from] RasterOverflow),
    #[error("{0}")]
    Invalid(String),
}

impl From<String> for ImageRejection {
    fn from(reason: String) -> Self {
        Self::Invalid(reason)
    }
}

impl ImageRejection {
    pub(crate) fn reason(&self) -> ErrorReason {
        match self {
            Self::Empty => ErrorReason::EmptyFile,
            Self::TooLarge => ErrorReason::ImageTooLarge,
            Self::PixelLimit(_) => ErrorReason::ImagePixelLimit,
            Self::Invalid(_) => ErrorReason::InvalidImage,
        }
    }
}

impl From<ImageRejection> for SessionError {
    fn from(err: ImageRejection) -> Self {
        SessionError::Rejected {
            reason: err.reason(),
            message: err.to_string(),
        }
    }
}

/// Import keeps the original and its place in the manuscript even when raster
/// decoding is unsafe, probing headers without decoding full pixel buffers (matching EPUB and
/// DOCX import speed). Direct asset replacement uses strict admission instead.
pub(crate) fn manuscript_image(
    mime: &str,
    bytes: &[u8],
) -> Option<(&'static str, ImageIntrinsicDims)> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_ASSET_BYTES {
        return None;
    }
    let canonical = if let Ok(fmt) = image::guess_format(bytes) {
        match fmt {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
            ImageFormat::WebP => "image/webp",
            _ => return None,
        }
    } else {
        let clean_hint = sanitize_mime_type(mime, bytes);
        if clean_hint == "image/svg+xml"
            || looks_like_svg_bytes(bytes)
            || (clean_hint == "application/octet-stream"
                && std::str::from_utf8(bytes).ok().is_some_and(|s| {
                    s.trim_start_matches('\u{feff}')
                        .trim_start()
                        .starts_with('<')
                }))
        {
            "image/svg+xml"
        } else {
            match clean_hint.as_str() {
                "image/png" => "image/png",
                "image/jpeg" | "image/jpg" => "image/jpeg",
                "image/gif" => "image/gif",
                "image/webp" => "image/webp",
                _ => return None,
            }
        }
    };
    match probe_image_intrinsic_dims(canonical, bytes) {
        Ok(dims) => Some((canonical, dims)),
        Err(ImageRejection::PixelLimit(RasterOverflow {
            width_px,
            height_px,
            ..
        })) => Some((
            // A nested raster may have exceeded the limit within an SVG whose
            // XML preamble is longer than the sniffing window.
            sniff_safe_image_mime(bytes).unwrap_or("image/svg+xml"),
            ImageIntrinsicDims::Raster {
                width_px,
                height_px,
            },
        )),
        Err(_) => None,
    }
}

/// Validates image bytes, sniffs canonical MIME from content (never trusting extension/MIME
/// alone), enforces `MAX_IMAGE_ASSET_BYTES`, and decodes intrinsic dimensions in one pass.
pub fn validate_and_decode_image_asset(
    mime_hint: &str,
    bytes: &[u8],
) -> Result<(&'static str, ImageIntrinsicDims), ImageRejection> {
    if bytes.is_empty() {
        return Err(ImageRejection::Empty);
    }
    if bytes.len() > MAX_IMAGE_ASSET_BYTES {
        return Err(ImageRejection::TooLarge);
    }
    // Sniff raster magic bytes first so a valid PNG/JPEG/GIF/WebP misnamed `.svg` still
    // decodes cleanly instead of failing UTF-8 SVG validation.
    if let Ok(fmt) = image::guess_format(bytes) {
        let canonical = match fmt {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Gif => "image/gif",
            ImageFormat::WebP => "image/webp",
            other => {
                return Err(format!(
                    "unsupported raster image format {other:?}; use PNG, JPEG, WebP, GIF, or SVG"
                )
                .into());
            }
        };
        let dims = validate_raster(canonical, bytes)?;
        return Ok((canonical, dims));
    }
    let clean_hint = sanitize_mime_type(mime_hint, bytes);
    if clean_hint == "image/svg+xml"
        || looks_like_svg_bytes(bytes)
        || (clean_hint == "application/octet-stream"
            && std::str::from_utf8(bytes).ok().is_some_and(|s| {
                s.trim_start_matches('\u{feff}')
                    .trim_start()
                    .starts_with('<')
            }))
    {
        let dims = probe_image_intrinsic_dims("image/svg+xml", bytes)?;
        return Ok(("image/svg+xml", dims));
    }
    let canonical = match clean_hint.as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/gif" => "image/gif",
        "image/webp" => "image/webp",
        other => {
            return Err(format!(
                "unsupported image MIME type '{other}'; use PNG, JPEG, WebP, GIF, or SVG"
            )
            .into());
        }
    };
    let dims = validate_raster(canonical, bytes)?;
    Ok((canonical, dims))
}

/// Validates image bytes and normalizes their MIME type to a canonical value matching the
/// decoded payload (PNG, JPEG, GIF, WebP, or SVG).
pub fn canonical_image_mime(mime_hint: &str, bytes: &[u8]) -> Result<&'static str, String> {
    validate_and_decode_image_asset(mime_hint, bytes)
        .map(|(mime, _)| mime)
        .map_err(|e| e.to_string())
}

/// Empty virtual Typst `World` used solely to parse SVGs through Typst's exact `usvg` + linked-image
/// resolver before storing them, preventing compile-breaking SVGs from entering the project.
struct SvgValidationWorld {
    library: &'static LazyHash<Library>,
    book: LazyHash<FontBook>,
    main: FileId,
    source: Source,
}

impl SvgValidationWorld {
    fn shared() -> &'static Self {
        static WORLD: OnceLock<SvgValidationWorld> = OnceLock::new();
        WORLD.get_or_init(|| {
            let vpath = VirtualPath::new("svg-validate.typ").expect("valid virtual path");
            let main = RootedPath::new(VirtualRoot::Project, vpath).intern();
            Self {
                library: crate::typeset::shared_library(),
                book: LazyHash::new(FontBook::new()),
                main,
                source: Source::new(main, String::new()),
            }
        })
    }
}

impl World for SvgValidationWorld {
    fn library(&self) -> &LazyHash<Library> {
        self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        Err(FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, _index: usize) -> Option<Font> {
        None
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None
    }
}

fn validate_svg_dimensions(bytes: &[u8]) -> Result<(f64, f64), String> {
    let txt =
        std::str::from_utf8(bytes).map_err(|_| "SVG asset is not valid UTF-8 text".to_string())?;
    let trimmed = txt.trim_start_matches('\u{feff}').trim();
    if !trimmed.starts_with('<') {
        return Err("SVG asset is not valid XML markup".into());
    }
    let data = Bytes::new(bytes.to_vec());
    let world = SvgValidationWorld::shared();
    let tracked = comemo::Track::track(world as &dyn World);
    let svg = SvgImage::with_fonts_images(data.clone(), tracked, &[], Some(world.main())).map_err(
        |err| {
            let diag = err.within(&Loaded::new(Spanned::detached(LoadSource::Bytes), data));
            format!("invalid SVG image: {}", diag.message)
        },
    )?;
    let w = svg.width();
    let h = svg.height();
    let dims = if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
        (w, h)
    } else {
        (1.0, 1.0)
    };
    Ok(dims)
}

/// Validates image headers and returns intrinsic dimensions without decoding raster pixels.
/// Used by manuscript importers (e.g. DOCX) so importing image-heavy books avoids paying a full
/// raster decode up front while still catching corrupt headers, zero dimensions, and malformed SVGs.
pub fn probe_image_intrinsic_dims(
    mime: &str,
    bytes: &[u8],
) -> Result<ImageIntrinsicDims, ImageRejection> {
    if bytes.is_empty() {
        return Err(ImageRejection::Empty);
    }
    if mime.eq_ignore_ascii_case("image/svg+xml") && image::guess_format(bytes).is_err() {
        crate::svg_images::check_svg_images(bytes)?;
        let (width, height) = validate_svg_dimensions(bytes)?;
        return Ok(ImageIntrinsicDims::Svg { width, height });
    }
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("failed to probe raster image format: {e}"))?;
    let fmt = reader
        .format()
        .ok_or_else(|| "unrecognized raster image format".to_string())?;
    if !matches!(
        fmt,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return Err(format!("unsupported raster image format {fmt:?}").into());
    }
    if fmt == ImageFormat::Png {
        // On wasm32 the `image` crate can reject the output buffer size before returning
        // dimensions. `png::Decoder::read_header_info()` validates signature, IHDR CRC, and
        // reaches IDAT in a single pass without decoding pixels.
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        let header = decoder
            .read_header_info()
            .map_err(|e| format!("failed to read PNG header: {e}"))?;
        if header.width == 0 || header.height == 0 {
            return Err(ImageRejection::Invalid(
                "raster image has zero width or height".into(),
            ));
        }
        let dims = ImageIntrinsicDims::Raster {
            width_px: header.width,
            height_px: header.height,
        };
        if dims.check_pixels().is_err() {
            return Ok(dims);
        }
        // `read_header_info()` stops right before the first IDAT; confirm an IDAT marker exists
        // for permitted frames without re-parsing the PNG header from scratch.
        if decoder.read_info().is_err() {
            return Err("failed to read raster image dimensions".to_string().into());
        }
        return Ok(dims);
    }
    let (width_px, height_px) = reader
        .into_dimensions()
        .map_err(|e| format!("failed to read raster image dimensions: {e}"))?;
    if width_px == 0 || height_px == 0 {
        return Err(ImageRejection::Invalid(
            "raster image has zero width or height".into(),
        ));
    }
    Ok(ImageIntrinsicDims::Raster {
        width_px,
        height_px,
    })
}

/// Browser previews use the same pixel limit as print. Raw downloads remain available.
/// Do not send SVG through the layout parser a second time for a thumbnail.
pub fn check_image_preview(mime: &str, bytes: &[u8]) -> Result<(), ImageRejection> {
    if image::guess_format(bytes).is_ok() {
        probe_image_intrinsic_dims(mime, bytes)?.check_pixels()?;
    } else if mime.eq_ignore_ascii_case("image/svg+xml") || looks_like_svg_bytes(bytes) {
        crate::svg_images::check_svg_images(bytes)?;
    }
    Ok(())
}

fn validate_raster(mime: &str, bytes: &[u8]) -> Result<ImageIntrinsicDims, ImageRejection> {
    let dims = probe_image_intrinsic_dims(mime, bytes)?;
    dims.check_pixels()?;
    let decoded = image::load_from_memory(bytes)
        .map_err(|e| format!("failed to decode raster image: {e}"))?;
    if Some((decoded.width(), decoded.height())) != dims.raster_px() {
        return Err("raster image dimensions differ from its header"
            .to_string()
            .into());
    }
    Ok(dims)
}

/// Validates the whole payload for rendering, unlike the header-only import probe.
pub fn validate_image_intrinsic_dims(
    mime: &str,
    bytes: &[u8],
) -> Result<ImageIntrinsicDims, String> {
    if mime.eq_ignore_ascii_case("image/svg+xml") && image::guess_format(bytes).is_err() {
        return probe_image_intrinsic_dims(mime, bytes).map_err(|e| e.to_string());
    }
    validate_raster(mime, bytes).map_err(|e| e.to_string())
}

/// Estimates the peak decoded RGBA buffer footprint of `asset` using only header probing
/// (falling back to 64 MiB for unknown payloads) so parallel native image loops can bound
/// simultaneous decoded pixel memory instead of multiplying peak RAM by CPU core count.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn estimate_decoded_rgba_bytes(asset: &Asset) -> usize {
    const FALLBACK_BYTES: usize = 64 * 1024 * 1024;
    if asset.mime.eq_ignore_ascii_case("image/svg+xml") {
        return asset.bytes.len().saturating_mul(4).max(1024 * 1024);
    }
    match probe_image_intrinsic_dims(&asset.mime, &asset.bytes) {
        Ok(dims) => dims
            .raster_px()
            .map(|(w, h)| (w as usize).saturating_mul(h as usize).saturating_mul(4))
            .unwrap_or(FALLBACK_BYTES),
        Err(_) => FALLBACK_BYTES,
    }
}

/// Runs `work` over `items` in parallel batches bounded by an estimated aggregate decoded-RGBA
/// byte ceiling (`256 MiB` per batch), or strictly sequentially when `parallel` is `false`
/// (e.g. under `MemoryProfile::LowMemory`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn par_map_rgba_budgeted<T, R, W, F>(
    items: Vec<T>,
    parallel: bool,
    weight_of: W,
    work: F,
) -> Vec<R>
where
    T: Send,
    R: Send,
    W: Fn(&T) -> usize,
    F: Fn(T) -> R + Sync,
{
    const MAX_CONCURRENT_RGBA_BYTES: usize = 256 * 1024 * 1024;
    if !parallel || items.len() <= 1 {
        return items.into_iter().map(work).collect();
    }
    use rayon::prelude::*;
    let mut out = Vec::with_capacity(items.len());
    let mut batch: Vec<T> = Vec::new();
    let mut batch_bytes = 0usize;
    for item in items {
        let w = weight_of(&item);
        if !batch.is_empty() && batch_bytes.saturating_add(w) > MAX_CONCURRENT_RGBA_BYTES {
            let chunk = std::mem::take(&mut batch);
            if chunk.len() == 1 {
                out.extend(chunk.into_iter().map(&work));
            } else {
                out.par_extend(chunk.into_par_iter().map(&work));
            }
            batch_bytes = 0;
        }
        batch_bytes = batch_bytes.saturating_add(w);
        batch.push(item);
    }
    if !batch.is_empty() {
        if batch.len() == 1 {
            out.extend(batch.into_iter().map(&work));
        } else {
            out.par_extend(batch.into_par_iter().map(&work));
        }
    }
    out
}

/// Verifies that raw image bytes can actually be decoded cleanly (catching truncated PNGs,
/// garbage JPEGs, unsupported CMYK JPEGs, and malformed SVGs before Typst compile).
/// Returns `Ok(Some((w, h)))` for valid raster images, `Ok(None)` for valid SVG, or `Err(reason)`.
pub fn validate_image_bytes(mime: &str, bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
    validate_image_intrinsic_dims(mime, bytes).map(ImageIntrinsicDims::raster_px)
}

pub fn body_width_mm(layout: &LayoutSpec) -> f64 {
    (layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm).max(10.0)
}

pub fn body_height_mm(layout: &LayoutSpec) -> f64 {
    (layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm).max(10.0)
}

/// Decodes the asset for inspection. `Ok` carries raster pixel dimensions; `Err` carries the
/// finished diagnostic for an SVG (resolution-independent) or for bytes that do not decode,
/// where `raster_fix` is the advice appended to the undecodable-raster note.
fn decode_or_finish(
    asset: &Asset,
    base: &ImageDiagnostic,
    raster_fix: &str,
) -> Result<(u32, u32), Box<ImageDiagnostic>> {
    let is_svg = asset.mime.eq_ignore_ascii_case("image/svg+xml");
    let failure = if base.placement == ImagePlacement::Hidden {
        DpiSeverity::Ok
    } else {
        DpiSeverity::Critical
    };
    match asset
        .cached_intrinsic_dims()
        .map(ImageIntrinsicDims::raster_px)
    {
        Ok(Some(dims)) => Ok(dims),
        Ok(None) => Err(Box::new(ImageDiagnostic {
            note: Some("vector SVG (resolution-independent)".into()),
            ..base.clone()
        })),
        Err(_)
            if let Err(ImageRejection::PixelLimit(limit)) =
                check_image_preview(&asset.mime, &asset.bytes) =>
        {
            Err(Box::new(ImageDiagnostic {
                severity: failure,
                unreadable: true,
                raster_overflow: Some(limit),
                note: Some(format!("{limit}; {raster_fix}")),
                ..base.clone()
            }))
        }
        Err(reason) if is_svg => Err(Box::new(ImageDiagnostic {
            severity: failure,
            unreadable: true,
            note: Some(format!("unreadable SVG image: {reason}")),
            ..base.clone()
        })),
        Err(reason) => Err(Box::new(ImageDiagnostic {
            severity: failure,
            unreadable: true,
            note: Some(format!("undecodable raster image ({reason}); {raster_fix}")),
            ..base.clone()
        })),
    }
}

fn encode_fast_png(img: &DynamicImage) -> Option<Vec<u8>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let bpp = usize::from(img.color().bytes_per_pixel());
    let mut out = Cursor::new(Vec::with_capacity((w * h * bpp / 2).max(1024)));
    let encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Sub);
    img.write_with_encoder(encoder).ok()?;
    Some(out.into_inner())
}

fn encode_print_jpeg(img: &DynamicImage) -> Option<Vec<u8>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut out = Vec::with_capacity((w * h / 6).max(1024));
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
    match img {
        DynamicImage::ImageLuma8(gray) => {
            encoder
                .encode(
                    gray.as_raw(),
                    gray.width(),
                    gray.height(),
                    image::ExtendedColorType::L8,
                )
                .ok()?;
        }
        DynamicImage::ImageRgb8(rgb) => {
            encoder
                .encode(
                    rgb.as_raw(),
                    rgb.width(),
                    rgb.height(),
                    image::ExtendedColorType::Rgb8,
                )
                .ok()?;
        }
        _ => return None,
    }
    Some(out)
}

/// Applies B&W laser grayscale conversion (compositing alpha over white paper) and
/// brightness/contrast levels cleanup while preserving channel compactness.
/// Returns `(mime, bytes)` ready for Typst embedding.
pub fn prepare_image_for_print(asset: &Asset, spec: &ImageSpec) -> (String, Vec<u8>) {
    let needs_processing =
        spec.grayscale || (spec.contrast - 1.0).abs() > 1e-3 || spec.brightness.abs() > 1e-3;

    if !needs_processing || asset.mime.eq_ignore_ascii_case("image/svg+xml") {
        return (asset.mime.clone(), asset.bytes.to_vec());
    }

    if check_image_preview(&asset.mime, &asset.bytes).is_err() {
        return (asset.mime.clone(), asset.bytes.to_vec());
    }
    let Ok(img) = image::load_from_memory(&asset.bytes) else {
        return (asset.mime.clone(), asset.bytes.to_vec());
    };

    let contrast = spec.contrast.clamp(0.1, 5.0) as f32;
    let brightness = (spec.brightness.clamp(-1.0, 1.0) * 255.0) as f32;

    // Precompute the 256-entry tone curve once instead of running float math per pixel channel.
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let centered = (i as f32 - 128.0) * contrast + 128.0 + brightness;
        *slot = centered.clamp(0.0, 255.0).round() as u8;
    }

    let processed: DynamicImage = if spec.grayscale {
        if matches!(img.color(), ColorType::L8 | ColorType::L16) {
            let mut gray = img.to_luma8();
            for p in gray.as_mut() {
                *p = lut[*p as usize];
            }
            DynamicImage::ImageLuma8(gray)
        } else if !img.color().has_alpha() {
            let rgb = img.to_rgb8();
            let (w, h) = rgb.dimensions();
            let mut gray: GrayImage = image::ImageBuffer::new(w, h);
            for (dst, Rgb([r, g, b])) in gray.as_mut().iter_mut().zip(rgb.pixels()) {
                let luma =
                    ((2126 * u32::from(*r) + 7152 * u32::from(*g) + 722 * u32::from(*b) + 5000)
                        / 10_000)
                        .min(255) as usize;
                *dst = lut[luma];
            }
            DynamicImage::ImageLuma8(gray)
        } else {
            // Composite any alpha channel onto white paper (#FFFFFF) before luminance conversion
            // so transparent PNGs print on clean white paper instead of solid black toner blocks.
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut gray: GrayImage = image::ImageBuffer::new(w, h);
            for (dst, Rgba([r, g, b, a])) in gray.as_mut().iter_mut().zip(rgba.pixels()) {
                let luma = if *a == 255 {
                    ((2126 * u32::from(*r) + 7152 * u32::from(*g) + 722 * u32::from(*b) + 5000)
                        / 10_000)
                        .min(255) as usize
                } else if *a == 0 {
                    255
                } else {
                    let alpha = f32::from(*a) / 255.0;
                    let inv = 1.0 - alpha;
                    let rr = f32::from(*r) * alpha + 255.0 * inv;
                    let gg = f32::from(*g) * alpha + 255.0 * inv;
                    let bb = f32::from(*b) * alpha + 255.0 * inv;
                    (0.2126 * rr + 0.7152 * gg + 0.0722 * bb)
                        .clamp(0.0, 255.0)
                        .round() as usize
                };
                *dst = lut[luma];
            }
            DynamicImage::ImageLuma8(gray)
        }
    } else if matches!(img.color(), ColorType::L8 | ColorType::L16) {
        // Preserve 1-channel grayscale when applying levels without forcing grayscale=true.
        let mut gray = img.to_luma8();
        for Luma([p]) in gray.pixels_mut() {
            *p = lut[*p as usize];
        }
        DynamicImage::ImageLuma8(gray)
    } else if !img.color().has_alpha() {
        // Preserve 3-channel RGB without fabricating an unused alpha channel.
        let mut rgb = img.to_rgb8();
        for ch in rgb.as_mut() {
            *ch = lut[*ch as usize];
        }
        DynamicImage::ImageRgb8(rgb)
    } else {
        let mut rgba = img.to_rgba8();
        for Rgba([r, g, b, _]) in rgba.pixels_mut() {
            *r = lut[*r as usize];
            *g = lut[*g as usize];
            *b = lut[*b as usize];
        }
        DynamicImage::ImageRgba8(rgba)
    };

    let is_jpeg_source = asset.mime.eq_ignore_ascii_case("image/jpeg")
        || asset.mime.eq_ignore_ascii_case("image/jpg");
    if is_jpeg_source
        && !processed.color().has_alpha()
        && let Some(jpeg) = encode_print_jpeg(&processed)
    {
        return ("image/jpeg".to_string(), jpeg);
    }

    if let Some(png) = encode_fast_png(&processed) {
        ("image/png".to_string(), png)
    } else {
        (asset.mime.clone(), asset.bytes.to_vec())
    }
}

/// Returns a copy of a print-ready image drawn at `opacity`, as `(mime, bytes)`: raster images
/// gain a scaled alpha channel (PNG), and an SVG wraps its content in one group with that
/// opacity. `None` leaves the image as it is, and the caller prints it at full strength: an SVG
/// that is not UTF-8 text with one `<svg>` root element (a compressed SVG, for example), or
/// raster bytes that do not decode.
pub(crate) fn fade_image_for_print(
    mime: &str,
    bytes: &[u8],
    opacity: f64,
) -> Option<(String, Vec<u8>)> {
    let opacity = opacity.clamp(0.0, 1.0);
    if mime.eq_ignore_ascii_case("image/svg+xml") {
        return fade_svg(bytes, opacity).map(|svg| ("image/svg+xml".to_string(), svg));
    }
    check_image_preview(mime, bytes).ok()?;
    let img = image::load_from_memory(bytes).ok()?;
    let mut alpha_lut = [0u8; 256];
    for (i, slot) in alpha_lut.iter_mut().enumerate() {
        *slot = (i as f64 * opacity).round() as u8;
    }
    let faded = if matches!(
        img.color(),
        ColorType::L8 | ColorType::L16 | ColorType::La8 | ColorType::La16
    ) {
        let mut gray = img.to_luma_alpha8();
        for px in gray.pixels_mut() {
            px.0[1] = alpha_lut[px.0[1] as usize];
        }
        DynamicImage::ImageLumaA8(gray)
    } else {
        let mut rgba = img.to_rgba8();
        for px in rgba.pixels_mut() {
            px.0[3] = alpha_lut[px.0[3] as usize];
        }
        DynamicImage::ImageRgba8(rgba)
    };
    Some(("image/png".to_string(), encode_fast_png(&faded)?))
}

/// Wraps everything inside the root `<svg>` element in `<g opacity="...">`. A namespaced root
/// such as `<svg:svg>` gets a group with the same prefix, and the closing tag is the root's own,
/// found past any trailing comments or processing instructions.
fn fade_svg(bytes: &[u8], opacity: f64) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    // Skip the prolog (XML declaration, comments, doctype) to the root element's start tag.
    let mut pos = 0;
    let open = loop {
        let at = pos + text[pos..].find('<')?;
        let rest = &text[at..];
        if rest.starts_with("<!--") {
            pos = at + rest.find("-->")? + 3;
        } else if rest.starts_with("<?") {
            pos = at + rest.find("?>")? + 2;
        } else if rest.starts_with("<!") {
            pos = at + rest.find('>')? + 1;
        } else {
            break at;
        }
    };
    let name_len =
        text[open + 1..].find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')?;
    let name = &text[open + 1..open + 1 + name_len];
    let prefix = name.strip_suffix("svg")?;
    if !(prefix.is_empty() || prefix.ends_with(':')) {
        return None;
    }
    let mut quote = None;
    let mut tag_end = None;
    for (offset, ch) in text[open..].char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '>') => {
                tag_end = Some(open + offset);
                break;
            }
            _ => {}
        }
    }
    let tag_end = tag_end?;
    if text[..tag_end].ends_with('/') {
        return None;
    }
    // Walk back over trailing misc (comments, processing instructions, space) to the end tag.
    let mut end = text.len();
    loop {
        let tail = text[..end].trim_end();
        end = tail.len();
        if tail.ends_with("-->") {
            end = tail.rfind("<!--")?;
        } else if tail.ends_with("?>") {
            end = tail.rfind("<?")?;
        } else {
            break;
        }
    }
    let close = text[..end].rfind("</")?;
    let closing_name = text[close + 2..end].strip_suffix('>')?.trim_end();
    if closing_name != name || close <= tag_end {
        return None;
    }
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(&text[..=tag_end]);
    out.push_str(&format!("<{prefix}g opacity=\"{opacity:.3}\">"));
    out.push_str(&text[tag_end + 1..close]);
    out.push_str(&format!("</{prefix}g>"));
    out.push_str(&text[close..]);
    Some(out.into_bytes())
}

/// Records `node_id` against every image `AssetId` referenced in `blocks` (including inside
/// blockquotes), preserving reading order and deduplicating per asset.
pub fn collect_image_usages(
    node_id: NodeId,
    blocks: &[Block],
    out: &mut BTreeMap<AssetId, Vec<NodeId>>,
) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                let nodes = out.entry(asset_id.clone()).or_default();
                if nodes.last() != Some(&node_id) && !nodes.contains(&node_id) {
                    nodes.push(node_id);
                }
            }
            Block::BlockQuote(inner) => collect_image_usages(node_id, inner, out),
            _ => {}
        }
    }
}

/// Collects each referenced image's first non-empty source caption.
pub fn collect_source_captions(blocks: &[Block], out: &mut BTreeMap<AssetId, Option<String>>) {
    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Image { asset_id, .. } => {
                let entry = out.entry(asset_id.clone()).or_default();
                if entry.is_none() {
                    *entry = image_source_caption(blocks, idx).map(|c| c.plain_text());
                }
            }
            Block::BlockQuote(inner) => collect_source_captions(inner, out),
            _ => {}
        }
    }
}

/// Collects every figure occurrence of every referenced image in `node` in reading order.
pub fn collect_image_occurrences(
    node: &LiteraryNode,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    out: &mut BTreeMap<AssetId, Vec<ImageOccurrenceCaption>>,
) {
    collect_image_occurrences_with_title(node, &node.title, overrides, out);
}

/// Collects every figure occurrence of every referenced image in `node` using `display_title`
/// so untitled chapters carry their resolved display label in Illustrations (`DA-12`).
pub fn collect_image_occurrences_with_title(
    node: &LiteraryNode,
    display_title: &str,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    out: &mut BTreeMap<AssetId, Vec<ImageOccurrenceCaption>>,
) {
    fn walk(
        node_id: NodeId,
        node_title: &str,
        blocks: &[Block],
        path_prefix: &[usize],
        overrides: &BTreeMap<AssetId, ImageSpec>,
        out: &mut BTreeMap<AssetId, Vec<ImageOccurrenceCaption>>,
    ) {
        for (idx, block) in blocks.iter().enumerate() {
            match block {
                Block::Image { asset_id, .. } => {
                    let occurrence_key = ImageSpec::occurrence_key_at(node_id, path_prefix, idx);
                    let block_index = path_prefix.first().copied().unwrap_or(idx);
                    let source = image_source_caption(blocks, idx);
                    let source_caption = source.map(|c| c.plain_text());
                    let spec = overrides.get(asset_id);
                    let caption_override = spec.and_then(|s| {
                        s.occurrence_caption_overrides
                            .get(&occurrence_key)
                            .cloned()
                            .or_else(|| s.caption_override.clone())
                    });
                    let effective_caption = match spec {
                        Some(s) => s.resolve_caption_for_key(&occurrence_key, source),
                        None => source,
                    }
                    .map(|c| c.plain_text());
                    out.entry(asset_id.clone())
                        .or_default()
                        .push(ImageOccurrenceCaption {
                            occurrence_key,
                            node_id,
                            block_index,
                            node_title: node_title.to_string(),
                            source_caption,
                            caption_override,
                            effective_caption,
                            effective_dpi: None,
                            severity: None,
                            limits: None,
                            effective_width_percent: None,
                        });
                }
                Block::BlockQuote(inner) => {
                    let mut next = Vec::with_capacity(path_prefix.len() + 1);
                    next.extend_from_slice(path_prefix);
                    next.push(idx);
                    walk(node_id, node_title, inner, &next, overrides, out);
                }
                _ => {}
            }
        }
    }

    walk(node.id, display_title, &node.blocks, &[], overrides, out);
}

/// Inspects each referenced image asset (see `collect_source_captions`).
pub fn inspect_referenced_images(
    referenced: &BTreeMap<AssetId, Option<String>>,
    assets: &crate::model::AssetStore,
    overrides: &BTreeMap<AssetId, ImageSpec>,
    layout: &LayoutSpec,
) -> Vec<ImageDiagnostic> {
    referenced
        .iter()
        .filter_map(|(id, source_caption)| {
            let asset = assets.get(id)?;
            let spec = overrides.get(id).cloned().unwrap_or_default();
            Some(inspect_image_with_caption(
                id,
                asset,
                &spec,
                layout,
                source_caption.clone(),
            ))
        })
        .collect()
}

fn collect_referenced_book_asset_ids<'a>(
    blocks: &'a [Block],
    assets: &'a AssetStore,
    seen: &mut BTreeSet<&'a AssetId>,
    out: &mut Vec<&'a AssetId>,
) {
    for block in blocks {
        match block {
            Block::Image { asset_id, .. } => {
                if let Some((stored_id, _)) = assets.items.get_key_value(asset_id)
                    && seen.insert(stored_id)
                {
                    out.push(stored_id);
                }
            }
            Block::BlockQuote(inner) => collect_referenced_book_asset_ids(inner, assets, seen, out),
            _ => {}
        }
    }
}

/// Computes the deterministic, collision-free ZIP export filename for every asset in `work.assets`
/// in reading-order-first sequence. Shared by `export_book_assets_zip` and `inspect_images`.
pub fn compute_book_asset_export_names(work: &Work) -> Vec<(AssetId, String)> {
    book_asset_names(work, |_, _| {})
}

/// Reading order and MIME decide who currently owns a name. A returning file can come
/// from an earlier order or format, so review every owner of a shared stem.
pub(crate) fn batch_export_names(work: &Work) -> (Vec<(AssetId, String)>, HashSet<AssetId>) {
    let mut groups: BTreeMap<String, (Vec<&AssetId>, bool)> = BTreeMap::new();
    let exports = book_asset_names(work, |id, stem| {
        groups
            .entry(stem.to_ascii_lowercase())
            .or_default()
            .0
            .push(id);
    });
    let mut review = HashSet::new();
    // A generated suffix can also be a real stem. Prefixes sort before their
    // suffixed forms, so even a chain of displaced names needs only one pass.
    while let Some((stem, (ids, displaced))) = groups.pop_first() {
        let mut remaining = ids.len() - usize::from(!displaced);
        if remaining == 0 {
            continue;
        }
        review.extend(ids.into_iter().cloned());
        for n in 2.. {
            let candidate = numbered_stem(&stem, n);
            if let Some((_, shadowed)) = groups.get_mut(&candidate) {
                *shadowed = true;
            } else {
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
    }
    (exports, review)
}

fn book_asset_names<'a>(
    work: &'a Work,
    mut record_stem: impl FnMut(&'a AssetId, &str),
) -> Vec<(AssetId, String)> {
    let mut ordered_ids: Vec<&AssetId> = Vec::with_capacity(work.assets.len());
    let mut seen: BTreeSet<&AssetId> = BTreeSet::new();
    for node in work.reading_order_nodes() {
        collect_referenced_book_asset_ids(&node.blocks, &work.assets, &mut seen, &mut ordered_ids);
    }
    for id in work.assets.items.keys() {
        if seen.insert(id) {
            ordered_ids.push(id);
        }
    }
    let mut used_names_lower: HashSet<String> = HashSet::with_capacity(ordered_ids.len());
    let mut next_suffix = HashMap::new();
    let mut out = Vec::with_capacity(ordered_ids.len());
    for id in ordered_ids {
        let Some(asset) = work.assets.get(id) else {
            continue;
        };
        let (stem, ext) = zip_asset_parts(&id.0, &asset.mime);
        record_stem(id, &stem);
        let fname = unique_zip_name(&stem, &ext, &mut used_names_lower, &mut next_suffix);
        out.push((id.clone(), fname));
    }
    out
}

/// Produces a basename-safe, collision-free ZIP entry filename whose extension matches the
/// asset's actual MIME type (falling back to the asset ID's extension when MIME is unrecognized).
pub fn safe_zip_asset_filename(
    asset_id: &str,
    mime: &str,
    used_lower: &mut HashSet<String>,
) -> String {
    let (stem, ext) = zip_asset_parts(asset_id, mime);
    unique_zip_name(&stem, &ext, used_lower, &mut HashMap::new())
}

fn zip_asset_parts(asset_id: &str, mime: &str) -> (String, String) {
    let base = asset_id.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let (raw_stem, raw_ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 10 => (s, Some(e)),
        _ => (base, None),
    };
    let mime_ext = image_mime_to_ext(mime);
    let ext = if mime_ext != "bin" {
        mime_ext.to_string()
    } else {
        raw_ext
            .map(|e| {
                e.chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .map(|c| c.to_ascii_lowercase())
                    .collect::<String>()
            })
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| "bin".to_string())
    };
    let mut clean = String::with_capacity(raw_stem.len().min(64));
    let mut prev_sep = false;
    for ch in raw_stem.chars() {
        let mapped = if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            ch
        } else {
            '_'
        };
        if mapped == '_' {
            if !prev_sep && !clean.is_empty() {
                clean.push('_');
                prev_sep = true;
            }
        } else {
            clean.push(mapped);
            prev_sep = false;
        }
        if clean.len() >= 64 {
            break;
        }
    }
    let stem = clean.trim_matches(|c| matches!(c, '_' | '-' | '.'));
    let stem = if stem.is_empty() {
        "illustration".to_string()
    } else if is_windows_reserved_stem(stem) {
        format!("{stem}_img")
    } else {
        stem.to_string()
    };

    (stem, ext)
}

fn numbered_stem(stem: &str, n: usize) -> String {
    format!("{stem}_{n}")
}

fn unique_zip_name(
    stem: &str,
    ext: &str,
    used_lower: &mut HashSet<String>,
    next_suffix: &mut HashMap<String, usize>,
) -> String {
    let first = format!("{stem}.{ext}");
    if used_lower.insert(first.to_ascii_lowercase()) {
        return first;
    }
    // No name is removed during an export. Rechecking earlier suffixes would
    // make a book with the same basename in every chapter quadratic.
    let n = next_suffix.entry(first.to_ascii_lowercase()).or_insert(2);
    loop {
        let candidate = format!("{}.{ext}", numbered_stem(stem, *n));
        *n += 1;
        if used_lower.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
    }
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let low = stem.to_ascii_lowercase();
    matches!(
        low.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

#[cfg(test)]
mod tests {
    use super::{sanitize_mime_essence, sanitize_mime_type};

    #[test]
    fn batch_manifest_partitions_exact_bytes_and_preserves_skipped_sizes() {
        use super::{
            AssetBatchFileRange, AssetBatchManifest, AssetBatchPayload, MAX_BATCH_FILES,
            MAX_BATCH_INPUT_BYTES, MAX_IMAGE_ASSET_BYTES,
        };
        let range = |byte_offset, byte_len, declared_size_bytes| AssetBatchFileRange {
            filename: format!("image-{byte_offset}.png"),
            mime: Some("image/png".into()),
            byte_offset,
            byte_len,
            declared_size_bytes,
        };
        let huge = MAX_IMAGE_ASSET_BYTES + 1;
        let sequence = vec![
            range(0, 2, Some(2)),
            range(2, 0, Some(huge)),
            range(2, 0, Some(0)),
            range(2, 1, None),
        ];
        let manifest = || AssetBatchManifest::new(sequence.clone(), 3).unwrap();
        let AssetBatchPayload::Files(files) = manifest().read(&b"abc"[..]).unwrap() else {
            panic!()
        };
        assert_eq!(files.len(), sequence.len());
        for (file, entry) in files.iter().zip(&sequence) {
            assert_eq!(file.filename, entry.filename);
            assert_eq!(file.mime, entry.mime);
            assert_eq!(file.declared_size_bytes, entry.declared_size_bytes);
            assert_eq!(file.bytes, b"abc"[entry.byte_offset..][..entry.byte_len]);
        }
        for size in [0, 1, 2, 4] {
            assert!(manifest().read(&b"abcd"[..size]).is_err());
        }
        for last in [
            range(1, 1, None),
            range(3, 0, None),
            range(2, usize::MAX, None),
            range(2, 0, None),
            range(2, 2, None),
            range(2, 1, Some(0)),
            range(2, 1, Some(huge)),
            range(2, 1, Some(2)),
        ] {
            assert!(AssetBatchManifest::new(vec![sequence[0].clone(), last], 3).is_err());
        }
        assert!(
            AssetBatchManifest::new(vec![range(0, 0, Some(MAX_IMAGE_ASSET_BYTES))], 0).is_err()
        );
        for count in [MAX_BATCH_FILES, MAX_BATCH_FILES + 1] {
            assert_eq!(
                AssetBatchManifest::new(vec![range(0, 0, None); count], 0).is_ok(),
                count == MAX_BATCH_FILES
            );
        }
        for size in [MAX_BATCH_INPUT_BYTES, MAX_BATCH_INPUT_BYTES + 1] {
            assert_eq!(
                AssetBatchManifest::new(vec![range(0, size, None)], size).is_ok(),
                size == MAX_BATCH_INPUT_BYTES
            );
        }
    }

    const PNG_MAGIC: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
    const JPEG_MAGIC: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    const GIF_MAGIC: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    const WEBP_MAGIC: &[u8] = b"RIFF\x1a\x00\x00\x00WEBPVP8 ";

    /// A faded SVG is still a valid SVG of the same size whose whole drawing sits in one
    /// opacity group, whatever the root's prefix and whatever trails the root element.
    #[test]
    fn faded_svg_stays_valid_and_groups_the_whole_drawing() {
        use super::{fade_image_for_print, validate_image_intrinsic_dims};
        let plain = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        let cases = [
            plain.to_string(),
            format!("<?xml version=\"1.0\"?>\n<!-- <svg> -->\n{plain}"),
            format!("{plain}\n<!-- </svg> -->\n"),
            format!("{plain}<!-- a --> <?pi x?>\n<!-- </svg> b -->"),
            r#"<svg:svg xmlns:svg="http://www.w3.org/2000/svg" width="20" height="10"><svg:rect width="20" height="10"/></svg:svg><!-- </svg:svg> -->"#.to_string(),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" data-x="a>b"><rect width="20" height="10"/></svg >"#.to_string(),
        ];
        for svg in cases {
            let before = validate_image_intrinsic_dims("image/svg+xml", svg.as_bytes())
                .unwrap_or_else(|e| panic!("{svg}: {e}"));
            let (mime, faded) = fade_image_for_print("image/svg+xml", svg.as_bytes(), 0.3)
                .unwrap_or_else(|| panic!("not faded: {svg}"));
            assert_eq!(mime, "image/svg+xml");
            let text = String::from_utf8(faded.clone()).unwrap();
            let after = validate_image_intrinsic_dims("image/svg+xml", &faded)
                .unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(before.aspect_dims(), after.aspect_dims(), "{text}");
            let prefix = if svg.starts_with("<svg:") { "svg:" } else { "" };
            let group = format!("<{prefix}g opacity=\"0.300\">");
            let g_at = text.find(&group).unwrap_or_else(|| panic!("{text}"));
            let rect_at = text.find(&format!("<{prefix}rect")).unwrap();
            let g_end = text.find(&format!("</{prefix}g>")).unwrap();
            assert!(g_at < rect_at && rect_at < g_end, "{text}");
            assert_eq!(text.matches(&format!("</{prefix}g>")).count(), 1, "{text}");
        }
    }

    /// An SVG the fade cannot rewrite is left as it is, never turned into broken XML.
    #[test]
    fn unfadeable_svg_is_left_unchanged() {
        use super::fade_image_for_print;
        let utf16: Vec<u8> = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        for bytes in [
            utf16,
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"/>"#.to_vec(),
            br#"<svgx xmlns="http://www.w3.org/2000/svg"></svgx>"#.to_vec(),
            br#"<svg xmlns="http://www.w3.org/2000/svg"><rect/>"#.to_vec(),
            br#"<svg xmlns="http://www.w3.org/2000/svg"><rect/></g>"#.to_vec(),
        ] {
            assert!(fade_image_for_print("image/svg+xml", &bytes, 0.3).is_none());
        }
    }

    #[test]
    fn sanitize_mime_type_rejects_crlf_and_falls_back_safely() {
        let injected = "image/png\r\nX-Injected: yes\r\nSet-Cookie: pwn=1";
        assert_eq!(sanitize_mime_essence(injected), None);
        assert_eq!(sanitize_mime_type(injected, PNG_MAGIC), "image/png");
        assert_eq!(
            sanitize_mime_type(injected, b"not-an-image"),
            "application/octet-stream"
        );

        let injected_after_param = "image/png; charset=utf-8\r\nX-Injected: yes";
        assert_eq!(sanitize_mime_essence(injected_after_param), None);
        assert_eq!(
            sanitize_mime_type(injected_after_param, PNG_MAGIC),
            "image/png"
        );
        assert_eq!(
            sanitize_mime_type(injected_after_param, b"raw"),
            "application/octet-stream"
        );

        // Mislabeled image MIME (PNG bytes declared as image/jpeg) canonicalizes from magic bytes.
        assert_eq!(sanitize_mime_type("image/jpeg", PNG_MAGIC), "image/png");
        assert_eq!(
            sanitize_mime_type("application/octet-stream", PNG_MAGIC),
            "image/png"
        );
    }

    #[test]
    fn sanitize_mime_type_normalizes_valid_tokens_and_sniffs_fallbacks() {
        assert_eq!(sanitize_mime_type("  IMAGE/PNG  ", b""), "image/png");
        assert_eq!(
            sanitize_mime_type("Image/SVG+XML ; charset=utf-8", b""),
            "image/svg+xml"
        );
        assert_eq!(
            sanitize_mime_type("application/x-dtbncx+xml", b""),
            "application/x-dtbncx+xml"
        );

        // Rejects NUL, space, quote, extra slash, control chars, and >64-byte tokens.
        let too_long = format!("image/{}", "a".repeat(65));
        for bad in [
            "",
            "image",
            "/png",
            "image/",
            "image/p ng",
            "image/\"png\"",
            "image/png/extra",
            "image/png\0",
            "image/png\n",
            "\r\nimage/png",
            "image/png\x07",
            "image/png\x7f",
            too_long.as_str(),
        ] {
            assert_eq!(
                sanitize_mime_essence(bad),
                None,
                "must reject invalid MIME {bad:?}"
            );
            assert_eq!(
                sanitize_mime_type(bad, b"opaque"),
                "application/octet-stream",
                "must fall back for invalid MIME {bad:?}"
            );
        }

        // Exact 64-byte boundary is accepted.
        let max_valid = format!("{}/{}", "a".repeat(64), "b".repeat(64));
        assert_eq!(sanitize_mime_essence(&max_valid), Some(max_valid));

        // Magic-byte sniffing for all supported safe image formats.
        assert_eq!(sanitize_mime_type("", PNG_MAGIC), "image/png");
        assert_eq!(sanitize_mime_type("", JPEG_MAGIC), "image/jpeg");
        assert_eq!(sanitize_mime_type("", GIF_MAGIC), "image/gif");
        assert_eq!(sanitize_mime_type("", WEBP_MAGIC), "image/webp");
        assert_eq!(
            sanitize_mime_type("", b"<svg xmlns='http://www.w3.org/2000/svg'></svg>"),
            "image/svg+xml"
        );
        assert_eq!(
            sanitize_mime_type(
                "",
                b"<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
            ),
            "image/svg+xml"
        );
        assert_eq!(
            sanitize_mime_type("", b"<html><body>not svg</body></html>"),
            "application/octet-stream"
        );
    }

    #[test]
    fn raster_budget_is_inclusive_in_both_orientations_without_product_overflow() {
        let max = u32::try_from(super::MAX_IMAGE_PIXELS).unwrap();
        for (width, height, allowed) in [
            (1, max - 1, true),
            (1, max, true),
            (1, max + 1, false),
            (u32::MAX, u32::MAX, false),
        ] {
            for (width_px, height_px) in [(width, height), (height, width)] {
                let dims = super::ImageIntrinsicDims::Raster {
                    width_px,
                    height_px,
                };
                assert_eq!(dims.check_pixels().is_ok(), allowed);
            }
        }
    }

    #[test]
    fn probe_image_intrinsic_dims_reads_headers_without_decoding_pixels() {
        use super::{ImageIntrinsicDims, probe_image_intrinsic_dims};

        fn png_crc32(data: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }

        fn header_only_png(width: u32, height: u32) -> Vec<u8> {
            let mut ihdr = Vec::with_capacity(17);
            ihdr.extend_from_slice(b"IHDR");
            ihdr.extend_from_slice(&width.to_be_bytes());
            ihdr.extend_from_slice(&height.to_be_bytes());
            ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
            let ihdr_crc = png_crc32(&ihdr);
            let idat_crc = png_crc32(b"IDAT");
            let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
            out.extend_from_slice(&13u32.to_be_bytes());
            out.extend_from_slice(&ihdr);
            out.extend_from_slice(&ihdr_crc.to_be_bytes());
            // Empty IDAT marker terminates pre-IDAT metadata scanning without any pixel payload
            // (`image::load_from_memory` fails on this, while header-only probing succeeds).
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(b"IDAT");
            out.extend_from_slice(&idat_crc.to_be_bytes());
            out
        }

        // Valid PNG signature + IHDR declaring 12000x9000 with empty IDAT proves probing reads
        // only headers without allocating or decoding a 400 MiB RGBA frame buffer.
        let big_header_png = header_only_png(12_000, 9_000);
        // Oversized headers must be rejected before the missing pixel stream is read.
        for mime in ["image/png", "image/svg+xml", "application/octet-stream"] {
            let rejection = super::RasterOverflow {
                width_px: 12_000,
                height_px: 9_000,
                max_pixels: super::MAX_IMAGE_PIXELS as u32,
            };
            assert!(matches!(
                super::validate_and_decode_image_asset(mime, &big_header_png),
                Err(super::ImageRejection::PixelLimit(limit)) if limit == rejection
            ));
            assert!(matches!(
                super::check_image_preview(mime, &big_header_png),
                Err(super::ImageRejection::PixelLimit(limit)) if limit == rejection
            ));
            let error = crate::library_rules::validate_craft_upload(
                "ornaments",
                "large",
                mime,
                &big_header_png,
            )
            .unwrap_err();
            let detail = error.rejection().unwrap().to_structured();
            assert_eq!(
                detail.reason,
                Some(crate::error::ErrorReason::ImagePixelLimit)
            );
            assert_eq!(detail.limit, Some(super::MAX_IMAGE_PIXELS));
            assert_eq!(detail.message, error.message);
            let (kind, dims) = super::manuscript_image(mime, &big_header_png).unwrap();
            assert_eq!(kind, "image/png");
            for asset in [
                super::Asset::new(kind, big_header_png.clone()),
                super::Asset::with_intrinsic_dims(kind, big_header_png.clone(), Ok(dims)),
            ] {
                assert!(asset.cached_intrinsic_dims().is_err());
                assert_eq!(asset.bytes, big_header_png);
            }
        }
        assert_eq!(
            probe_image_intrinsic_dims("image/png", &big_header_png),
            Ok(ImageIntrinsicDims::Raster {
                width_px: 12_000,
                height_px: 9_000,
            })
        );

        // A permitted frame must still reach the image data marker, including in SVG.
        let small = header_only_png(32, 32);
        let ihdr_only = &small[..33];
        assert!(probe_image_intrinsic_dims("image/png", ihdr_only).is_err());
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="data:image/png;base64,{}"/></svg>"#,
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, ihdr_only)
        );
        assert!(super::check_image_preview("image/svg+xml", svg.as_bytes()).is_err());

        // Zero dimensions, bad IHDR CRC, empty bytes, corrupt bytes, and malformed SVG must still fail.
        assert!(probe_image_intrinsic_dims("image/png", &header_only_png(0, 9_000)).is_err());
        let mut bad_crc = big_header_png;
        // Corrupt the IHDR CRC byte (offset 8 sig + 4 len + 17 IHDR + 3 = 32).
        bad_crc[32] ^= 0xFF;
        assert!(probe_image_intrinsic_dims("image/png", &bad_crc).is_err());
        assert!(probe_image_intrinsic_dims("image/png", b"").is_err());
        assert!(probe_image_intrinsic_dims("image/png", b"not-a-png").is_err());
        assert!(probe_image_intrinsic_dims("image/svg+xml", b"<svg><broken").is_err());
        assert!(matches!(
            probe_image_intrinsic_dims(
                "image/svg+xml",
                b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='80'></svg>"
            ),
            Ok(ImageIntrinsicDims::Svg { .. })
        ));
    }

    #[test]
    fn jpeg_grayscale_preparation_stays_jpeg_and_compact() {
        let mut rgb = image::RgbImage::new(128, 128);
        for (x, y, px) in rgb.enumerate_pixels_mut() {
            *px = image::Rgb([
                ((x * 17 + y * 31) & 0xFF) as u8,
                ((x * 23 + y * 13) & 0xFF) as u8,
                ((x * 7 + y * 29) & 0xFF) as u8,
            ]);
        }
        let mut src_jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut src_jpeg, 85)
            .encode_image(&image::DynamicImage::ImageRgb8(rgb))
            .unwrap();
        let asset = crate::model::Asset::new("image/jpeg", src_jpeg);
        let (mime, out) = super::prepare_image_for_print(
            &asset,
            &crate::model::ImageSpec {
                grayscale: true,
                ..Default::default()
            },
        );
        assert_eq!(mime, "image/jpeg");
        assert_eq!(
            image::load_from_memory(&out).unwrap().color(),
            image::ColorType::L8
        );
    }
}

//! Portable Style & Imposition Presets (`.quire-preset.json`).
//!
//! Separates reusable bookbinding craft recipes (trim, margins, typography, TOC, ornaments,
//! drop caps, imposition, paper caliper) from book-specific node IDs, intrinsic script/binding
//! direction, and volume partitions. A preset must supply a version and at least one craft
//! setting that applies to the book. Unknown fields are ignored for forward compatibility.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::SessionError;
use crate::model::bounds::{DROP_CAP_GAP_DEFAULT_MM, DROP_CAP_LINES_DEFAULT};
use crate::model::{
    AccentTargets, AssetId, AssetStore, BlankPlacement, ChapterHeadingOrnamentPosition,
    ChapterHeadingStyle, ChapterLabelMode, ChapterStart, CreepMode, DEFAULT_PAPER_CALIPER_MM,
    DropCapStyle, DuplexMode, FlipEdge, ImageRotation, ImpositionFormat, ImpositionSpec,
    LayoutSpec, MarkLineStyle, MarkTone, OpeningLeadIn, OpeningLeadInStyle, PageArtworkFit,
    PageArtworkFraming, PageDirection, PageNumberPosition, PageNumberStart, PageOrnamentSpec,
    PagePositioning, PageSizeMode, PhysicalBook, Project, QUIRE_VERSION, RunningHeadRecto,
    ScalingMode, SewingMarksSpec, SourceRotation, TextCase, TextDirection, TocConfig, TocStyle,
    normalize_hex_color, validate_text_field,
};
use crate::sha256::sha256_hex;

/// Current `.quire-preset.json` schema version written on export.
pub const PRESET_SCHEMA_VERSION: u32 = 1;

/// Maximum input byte size accepted for a `.quire-preset.json` payload (`256 KiB`).
pub use crate::policy::MAX_PRESET_JSON_BYTES;

/// Maximum woodcut drop-cap letter entries accepted in a `.quire-preset.json`.
pub const MAX_PRESET_DROP_CAP_LETTERS: usize = 256;

const MAX_PRESET_WARNINGS: usize = 50;
const MAX_PRESET_NAME_CHARS: usize = 160;
const MAX_PRESET_DESC_CHARS: usize = 500;

thread_local! {
    static UNKNOWN_PRESET_ENUMS: RefCell<Option<Vec<(String, String)>>> = const { RefCell::new(None) };
}

struct UnknownEnumGuard;

impl Drop for UnknownEnumGuard {
    fn drop(&mut self) {
        UNKNOWN_PRESET_ENUMS.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

fn collect_unknown_preset_enums<T>(f: impl FnOnce() -> T) -> (T, Vec<(String, String)>) {
    UNKNOWN_PRESET_ENUMS.with(|cell| {
        *cell.borrow_mut() = Some(Vec::new());
    });
    let _guard = UnknownEnumGuard;
    let out = f();
    let recorded = UNKNOWN_PRESET_ENUMS
        .with(|cell| cell.borrow_mut().take())
        .unwrap_or_default();
    (out, recorded)
}

fn record_unknown_preset_enum(field: &str, value: String) {
    UNKNOWN_PRESET_ENUMS.with(|cell| {
        if let Some(list) = cell.borrow_mut().as_mut() {
            list.push((field.to_string(), value));
        }
    });
}

fn deserialize_lenient_enum_with<'de, T, D>(
    deserializer: D,
    field: &'static str,
    fallback: fn() -> T,
) -> Result<T, D::Error>
where
    T: serde::de::DeserializeOwned,
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match serde_json::from_value::<T>(val.clone()) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            if let serde_json::Value::String(unknown) = val {
                record_unknown_preset_enum(field, unknown);
                Ok(fallback())
            } else {
                Err(serde::de::Error::custom(err))
            }
        }
    }
}

fn deserialize_lenient_enum<'de, T, D>(deserializer: D, field: &'static str) -> Result<T, D::Error>
where
    T: serde::de::DeserializeOwned + Default,
    D: serde::Deserializer<'de>,
{
    deserialize_lenient_enum_with(deserializer, field, T::default)
}

fn default_flip_edge() -> FlipEdge {
    ImpositionSpec::default().flip_edge
}

fn de_flip_edge<'de, D>(deserializer: D) -> Result<FlipEdge, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_lenient_enum_with(deserializer, "imposition.flip_edge", default_flip_edge)
}

fn de_page_size<'de, D>(deserializer: D) -> Result<PageSizeMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_lenient_enum_with(deserializer, "layout.page_size", || PageSizeMode::Fixed)
}

macro_rules! lenient_enum_de {
    ($fn_name:ident, $ty:ty, $field:literal) => {
        fn $fn_name<'de, D>(deserializer: D) -> Result<$ty, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            deserialize_lenient_enum::<$ty, D>(deserializer, $field)
        }
    };
}

lenient_enum_de!(de_text_direction, TextDirection, "direction.text_direction");
lenient_enum_de!(de_page_direction, PageDirection, "direction.page_direction");
lenient_enum_de!(de_toc_style, TocStyle, "toc.style");
lenient_enum_de!(de_page_artwork_fit, PageArtworkFit, "framing.fit");
lenient_enum_de!(de_image_rotation, ImageRotation, "framing.rotation");
lenient_enum_de!(de_chapter_start, ChapterStart, "layout.chapter_start");
lenient_enum_de!(
    de_chapter_heading_style,
    ChapterHeadingStyle,
    "layout.chapter_heading_style"
);
lenient_enum_de!(de_chapter_title_case, TextCase, "layout.chapter_title_case");
lenient_enum_de!(
    de_chapter_label_mode,
    ChapterLabelMode,
    "layout.chapter_label_mode"
);
lenient_enum_de!(de_opening_lead_in, OpeningLeadIn, "layout.opening_lead_in");
lenient_enum_de!(
    de_opening_lead_in_style,
    OpeningLeadInStyle,
    "layout.opening_lead_in_style"
);
lenient_enum_de!(
    de_ornament_position,
    ChapterHeadingOrnamentPosition,
    "layout.chapter_heading_ornament_position"
);
lenient_enum_de!(
    de_page_number_position,
    PageNumberPosition,
    "layout.page_number_position"
);
lenient_enum_de!(de_running_head_case, TextCase, "layout.running_head_case");
lenient_enum_de!(
    de_running_head_recto,
    RunningHeadRecto,
    "layout.running_head_recto"
);
lenient_enum_de!(de_imposition_format, ImpositionFormat, "imposition.format");
lenient_enum_de!(de_duplex_mode, DuplexMode, "imposition.duplex_mode");
lenient_enum_de!(de_creep_mode, CreepMode, "imposition.creep_mode");
lenient_enum_de!(de_scaling_mode, ScalingMode, "imposition.scaling_mode");
lenient_enum_de!(
    de_page_positioning,
    PagePositioning,
    "imposition.page_positioning"
);
lenient_enum_de!(de_mark_tone, MarkTone, "imposition.mark_tone");
lenient_enum_de!(
    de_mark_line_style,
    MarkLineStyle,
    "imposition.mark_line_style"
);
lenient_enum_de!(
    de_blank_placement,
    BlankPlacement,
    "imposition.blank_placement"
);

fn de_drop_cap<'de, D>(deserializer: D) -> Result<PresetDropCapSpec, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match serde_json::from_value::<PresetDropCapSpec>(val.clone()) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            if let Some(mode) = val
                .as_object()
                .and_then(|o| o.get("mode"))
                .and_then(|v| v.as_str())
                && !matches!(mode, "none" | "typographic" | "woodcut_images")
            {
                record_unknown_preset_enum("layout.drop_cap.mode", mode.to_string());
                return Ok(PresetDropCapSpec::None);
            }
            Err(serde::de::Error::custom(err))
        }
    }
}

fn de_page_number_start<'de, D>(deserializer: D) -> Result<PresetPageNumberStart, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match serde_json::from_value::<PresetPageNumberStart>(val.clone()) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            if let Some(mode) = val
                .as_object()
                .and_then(|o| o.get("mode"))
                .and_then(|v| v.as_str())
            {
                if mode == "chapter" {
                    return Ok(PresetPageNumberStart::FirstChapter);
                }
                record_unknown_preset_enum("layout.page_number_start.mode", mode.to_string());
                return Ok(PresetPageNumberStart::FirstPage);
            }
            Err(serde::de::Error::custom(err))
        }
    }
}

/// Portable page-number start rule carried in a `.quire-preset.json`. Book-specific chapter
/// node IDs scrub down to `FirstChapter` so presets never bind foreign node IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PresetPageNumberStart {
    #[default]
    FirstPage,
    FirstChapter,
}

impl From<PageNumberStart> for PresetPageNumberStart {
    fn from(start: PageNumberStart) -> Self {
        match start {
            PageNumberStart::FirstPage => Self::FirstPage,
            PageNumberStart::FirstChapter | PageNumberStart::Chapter { .. } => Self::FirstChapter,
        }
    }
}

impl From<PresetPageNumberStart> for PageNumberStart {
    fn from(start: PresetPageNumberStart) -> Self {
        match start {
            PresetPageNumberStart::FirstPage => Self::FirstPage,
            PresetPageNumberStart::FirstChapter => Self::FirstChapter,
        }
    }
}

fn de_sewing_marks<'de, D>(deserializer: D) -> Result<SewingMarksSpec, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match serde_json::from_value::<SewingMarksSpec>(val.clone()) {
        Ok(parsed) => Ok(parsed),
        Err(err) => {
            let Some(mut map) = val.as_object().cloned() else {
                return Err(serde::de::Error::custom(err));
            };
            let mut patched = false;
            if let Some(serde_json::Value::String(m)) = map.get("mode").cloned()
                && serde_json::from_value::<crate::model::SewingMarksMode>(
                    serde_json::Value::String(m.clone()),
                )
                .is_err()
            {
                record_unknown_preset_enum("imposition.sewing_marks.mode", m);
                map.remove("mode");
                patched = true;
            }
            if let Some(serde_json::Value::String(s)) = map.get("style").cloned()
                && serde_json::from_value::<crate::model::SewingMarkStyle>(
                    serde_json::Value::String(s.clone()),
                )
                .is_err()
            {
                record_unknown_preset_enum("imposition.sewing_marks.style", s);
                map.remove("style");
                patched = true;
            }
            if patched {
                serde_json::from_value::<SewingMarksSpec>(serde_json::Value::Object(map))
                    .map_err(serde::de::Error::custom)
            } else {
                Err(serde::de::Error::custom(err))
            }
        }
    }
}

fn default_drop_cap_lines() -> u8 {
    DROP_CAP_LINES_DEFAULT as u8
}

fn default_drop_cap_gap() -> f64 {
    DROP_CAP_GAP_DEFAULT_MM
}

/// Content-verified reference to a reusable custom craft asset (ornament or woodcut initial).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetAssetRef {
    pub asset_id: AssetId,
    /// Lowercase 64-char hex SHA-256 of the referenced custom asset bytes so a same-named asset
    /// on another machine never binds wrong artwork.
    pub sha256: String,
}

impl Default for PresetAssetRef {
    fn default() -> Self {
        Self {
            asset_id: AssetId(String::new()),
            sha256: String::new(),
        }
    }
}

/// Optional book-intrinsic direction metadata excluded from presets by default and applied only
/// when the caller explicitly passes `apply_direction: true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetDirectionSpec {
    #[serde(deserialize_with = "de_text_direction")]
    pub text_direction: TextDirection,
    #[serde(deserialize_with = "de_page_direction")]
    pub page_direction: PageDirection,
}

/// Forward-compatible lenient TOC configuration DTO (unlike core `TocConfig`, carries no
/// `deny_unknown_fields`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetTocConfig {
    pub enabled: bool,
    pub title: String,
    #[serde(deserialize_with = "de_toc_style")]
    pub style: TocStyle,
    pub depth: u8,
}

impl Default for PresetTocConfig {
    fn default() -> Self {
        let d = TocConfig::default();
        Self {
            enabled: d.enabled,
            title: d.title,
            style: d.style,
            depth: d.depth,
        }
    }
}

impl From<&TocConfig> for PresetTocConfig {
    fn from(toc: &TocConfig) -> Self {
        Self {
            enabled: toc.enabled,
            title: toc.title.clone(),
            style: toc.style,
            depth: toc.depth,
        }
    }
}

impl From<&PresetTocConfig> for TocConfig {
    fn from(toc: &PresetTocConfig) -> Self {
        Self {
            enabled: toc.enabled,
            title: toc.title.clone(),
            style: toc.style,
            depth: toc.depth,
        }
    }
}

/// Forward-compatible lenient accent targets DTO (unlike core `AccentTargets`, carries no
/// `deny_unknown_fields`), so a preset from a newer Quire with another target still loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetAccentTargets {
    pub headings: bool,
    pub drop_cap: bool,
    pub rules: bool,
    pub running_head: bool,
}

impl Default for PresetAccentTargets {
    fn default() -> Self {
        Self::from(AccentTargets::default())
    }
}

impl From<AccentTargets> for PresetAccentTargets {
    fn from(t: AccentTargets) -> Self {
        Self {
            headings: t.headings,
            drop_cap: t.drop_cap,
            rules: t.rules,
            running_head: t.running_head,
        }
    }
}

impl From<PresetAccentTargets> for AccentTargets {
    fn from(t: PresetAccentTargets) -> Self {
        Self {
            headings: t.headings,
            drop_cap: t.drop_cap,
            rules: t.rules,
            running_head: t.running_head,
        }
    }
}

/// Forward-compatible lenient full-page artwork framing DTO (carries no `deny_unknown_fields`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetPageArtworkFraming {
    #[serde(deserialize_with = "de_page_artwork_fit")]
    pub fit: PageArtworkFit,
    #[serde(deserialize_with = "de_image_rotation")]
    pub rotation: ImageRotation,
    pub zoom: f64,
    pub offset_x: f64,
    pub offset_y: f64,
}

impl Default for PresetPageArtworkFraming {
    fn default() -> Self {
        let d = PageArtworkFraming::default();
        Self {
            fit: d.fit,
            rotation: d.rotation,
            zoom: d.zoom,
            offset_x: d.offset_x,
            offset_y: d.offset_y,
        }
    }
}

impl From<&PageArtworkFraming> for PresetPageArtworkFraming {
    fn from(f: &PageArtworkFraming) -> Self {
        Self {
            fit: f.fit,
            rotation: f.rotation,
            zoom: f.zoom,
            offset_x: f.offset_x,
            offset_y: f.offset_y,
        }
    }
}

impl From<&PresetPageArtworkFraming> for PageArtworkFraming {
    fn from(f: &PresetPageArtworkFraming) -> Self {
        Self {
            fit: f.fit,
            rotation: f.rotation,
            zoom: f.zoom,
            offset_x: f.offset_x,
            offset_y: f.offset_y,
        }
    }
}

/// Forward-compatible lenient ornament and rule of a title, divider or end page (carries no
/// `deny_unknown_fields`). A setting the preset leaves out takes the default of its own page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PresetPageOrnament {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub asset: Option<PresetAssetRef>,
    pub position: ChapterHeadingOrnamentPosition,
    pub height_mm: f64,
    pub opacity: f64,
    pub gap_mm: f64,
    pub show_rule: bool,
}

impl PresetPageOrnament {
    fn new(spec: &PageOrnamentSpec, asset: Option<PresetAssetRef>) -> Self {
        Self {
            asset,
            position: spec.position,
            height_mm: spec.height_mm,
            opacity: spec.opacity,
            gap_mm: spec.gap_mm,
            show_rule: spec.show_rule,
        }
    }

    /// Sets everything but the picture, which has to be found in the project first.
    fn apply_to(&self, spec: &mut PageOrnamentSpec) {
        spec.position = self.position;
        spec.height_mm = self.height_mm;
        spec.opacity = self.opacity;
        spec.gap_mm = self.gap_mm;
        spec.show_rule = self.show_rule;
    }
}

fn de_page_ornament<'de, D>(
    deserializer: D,
    default: PageOrnamentSpec,
) -> Result<PresetPageOrnament, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Given {
        asset: Option<PresetAssetRef>,
        #[serde(deserialize_with = "de_page_ornament_position")]
        position: Option<ChapterHeadingOrnamentPosition>,
        height_mm: Option<f64>,
        opacity: Option<f64>,
        gap_mm: Option<f64>,
        show_rule: Option<bool>,
    }
    let given = Given::deserialize(deserializer)?;
    Ok(PresetPageOrnament {
        asset: given.asset,
        position: given.position.unwrap_or(default.position),
        height_mm: given.height_mm.unwrap_or(default.height_mm),
        opacity: given.opacity.unwrap_or(default.opacity),
        gap_mm: given.gap_mm.unwrap_or(default.gap_mm),
        show_rule: given.show_rule.unwrap_or(default.show_rule),
    })
}

fn de_page_ornament_position<'de, D>(
    deserializer: D,
) -> Result<Option<ChapterHeadingOrnamentPosition>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    deserialize_lenient_enum(deserializer, "page_ornament.position")
}

fn de_title_page_ornament<'de, D>(deserializer: D) -> Result<PresetPageOrnament, D::Error>
where
    D: serde::Deserializer<'de>,
{
    de_page_ornament(deserializer, PageOrnamentSpec::title_page_default())
}

fn de_divider_ornament<'de, D>(deserializer: D) -> Result<PresetPageOrnament, D::Error>
where
    D: serde::Deserializer<'de>,
{
    de_page_ornament(deserializer, PageOrnamentSpec::divider_default())
}

fn de_end_page_ornament<'de, D>(deserializer: D) -> Result<PresetPageOrnament, D::Error>
where
    D: serde::Deserializer<'de>,
{
    de_page_ornament(deserializer, PageOrnamentSpec::end_page_default())
}

#[cfg(feature = "schemars")]
fn preset_woodcut_assets_schema(_gen: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "object",
        "patternProperties": {
            "^.$": {
                "type": "object",
                "properties": {
                    "asset_id": { "type": "string" },
                    "sha256": { "type": "string" }
                }
            }
        }
    })
}

/// Forward-compatible lenient drop-cap specification using content-verified `PresetAssetRef`s for
/// woodcut initials (carries no `deny_unknown_fields`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PresetDropCapSpec {
    #[default]
    None,
    Typographic {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
        font_family: Option<String>,
        #[serde(default = "default_drop_cap_lines")]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        gap_mm: f64,
    },
    WoodcutImages {
        #[serde(default)]
        #[cfg_attr(
            feature = "schemars",
            schemars(schema_with = "preset_woodcut_assets_schema")
        )]
        #[cfg_attr(feature = "ts-rs", ts(type = "Record<string, PresetAssetRef>"))]
        assets_by_letter: BTreeMap<char, PresetAssetRef>,
        #[serde(default = "default_drop_cap_lines")]
        lines: u8,
        #[serde(default = "default_drop_cap_gap")]
        gap_mm: f64,
    },
}

/// Reusable book-wide typography & page layout fields scrubbed of book-specific node IDs, titles,
/// chapter overrides, added pages, full-page divider artwork, and text/page direction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetLayoutSpec {
    pub trim_width_mm: f64,
    pub trim_height_mm: f64,
    pub margin_inner_mm: f64,
    pub margin_outer_mm: f64,
    pub margin_top_mm: f64,
    pub margin_bottom_mm: f64,
    /// `fit_sheet` fits the page to the preset's sheet and fold, keeping these margins'
    /// proportions to this trim.
    #[serde(deserialize_with = "de_page_size")]
    pub page_size: PageSizeMode,
    pub font_family: String,
    pub font_size_pt: f64,
    pub leading_pt: f64,
    pub indent_em: f64,
    #[serde(deserialize_with = "de_chapter_start")]
    pub chapter_start: ChapterStart,
    pub chapter_break_space_mm: f64,
    pub chapter_top_space_mm: f64,
    #[serde(deserialize_with = "de_chapter_heading_style")]
    pub chapter_heading_style: ChapterHeadingStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_heading_font: Option<String>,
    #[serde(
        default,
        alias = "code_font_family",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub monospace_font: Option<String>,
    pub chapter_title_size_pt: f64,
    #[serde(deserialize_with = "de_chapter_title_case")]
    pub chapter_title_case: TextCase,
    pub chapter_title_tracking_em: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub accent_color: Option<String>,
    pub accent_targets: PresetAccentTargets,
    #[serde(deserialize_with = "de_chapter_label_mode")]
    pub chapter_label_mode: ChapterLabelMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_label_text: Option<String>,
    #[serde(deserialize_with = "de_opening_lead_in")]
    pub opening_lead_in: OpeningLeadIn,
    pub opening_lead_in_words: u8,
    #[serde(deserialize_with = "de_opening_lead_in_style")]
    pub opening_lead_in_style: OpeningLeadInStyle,
    pub chapter_ornament_gap_mm: f64,
    pub chapter_after_space_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub chapter_heading_ornament_asset: Option<PresetAssetRef>,
    #[serde(deserialize_with = "de_ornament_position")]
    pub chapter_heading_ornament_position: ChapterHeadingOrnamentPosition,
    pub chapter_heading_ornament_height_mm: f64,
    pub chapter_heading_ornament_opacity: f64,
    #[serde(deserialize_with = "de_title_page_ornament")]
    pub title_page_ornament: PresetPageOrnament,
    #[serde(deserialize_with = "de_divider_ornament")]
    pub divider_ornament: PresetPageOrnament,
    #[serde(deserialize_with = "de_end_page_ornament")]
    pub end_page_ornament: PresetPageOrnament,
    pub include_title_page: bool,
    pub include_end_page: bool,
    pub justify: bool,
    pub hyphenate: bool,
    pub widow_orphan_control: bool,
    pub running_headers: bool,
    #[serde(deserialize_with = "de_page_number_position")]
    pub page_number_position: PageNumberPosition,
    pub page_number_size_pt: f64,
    #[serde(deserialize_with = "de_page_number_start")]
    pub page_number_start: PresetPageNumberStart,
    pub running_head_size_pt: f64,
    #[serde(deserialize_with = "de_running_head_case")]
    pub running_head_case: TextCase,
    pub running_head_italic: bool,
    pub running_head_tracking_em: f64,
    #[serde(deserialize_with = "de_running_head_recto")]
    pub running_head_recto: RunningHeadRecto,
    pub scene_break_glyph: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub scene_break_asset: Option<PresetAssetRef>,
    pub scene_break_height_mm: f64,
    #[serde(deserialize_with = "de_drop_cap")]
    pub drop_cap: PresetDropCapSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub title_page_framing: Option<PresetPageArtworkFraming>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub end_page_framing: Option<PresetPageArtworkFraming>,
}

impl Default for PresetLayoutSpec {
    fn default() -> Self {
        let d = LayoutSpec::default();
        Self {
            trim_width_mm: d.trim_width_mm,
            trim_height_mm: d.trim_height_mm,
            margin_inner_mm: d.margin_inner_mm,
            margin_outer_mm: d.margin_outer_mm,
            margin_top_mm: d.margin_top_mm,
            margin_bottom_mm: d.margin_bottom_mm,
            // Presets saved before the mode existed carry a typed trim.
            page_size: PageSizeMode::Fixed,
            font_family: d.font_family,
            font_size_pt: d.font_size_pt,
            leading_pt: d.leading_pt,
            indent_em: d.indent_em,
            chapter_start: d.chapter_start,
            chapter_break_space_mm: d.chapter_break_space_mm,
            chapter_top_space_mm: d.chapter_top_space_mm,
            chapter_heading_style: d.chapter_heading_style,
            chapter_heading_font: None,
            monospace_font: None,
            chapter_title_size_pt: d.chapter_title_size_pt,
            chapter_title_case: d.chapter_title_case,
            chapter_title_tracking_em: d.chapter_title_tracking_em,
            accent_color: None,
            accent_targets: d.accent_targets.into(),
            chapter_label_mode: d.chapter_label_mode,
            chapter_label_text: None,
            opening_lead_in: d.opening_lead_in,
            opening_lead_in_words: d.opening_lead_in_words,
            opening_lead_in_style: d.opening_lead_in_style,
            chapter_ornament_gap_mm: d.chapter_ornament_gap_mm,
            chapter_after_space_mm: d.chapter_after_space_mm,
            chapter_heading_ornament_asset: None,
            chapter_heading_ornament_position: d.chapter_heading_ornament_position,
            chapter_heading_ornament_height_mm: d.chapter_heading_ornament_height_mm,
            chapter_heading_ornament_opacity: d.chapter_heading_ornament_opacity,
            title_page_ornament: PresetPageOrnament::new(&d.title_page_ornament, None),
            divider_ornament: PresetPageOrnament::new(&d.divider_ornament, None),
            end_page_ornament: PresetPageOrnament::new(&d.end_page_ornament, None),
            include_title_page: d.include_title_page,
            include_end_page: d.include_end_page,
            justify: d.justify,
            hyphenate: d.hyphenate,
            widow_orphan_control: d.widow_orphan_control,
            running_headers: d.running_headers,
            page_number_position: d.page_number_position,
            page_number_size_pt: d.page_number_size_pt,
            page_number_start: d.page_number_start.into(),
            running_head_size_pt: d.running_head_size_pt,
            running_head_case: d.running_head_case,
            running_head_italic: d.running_head_italic,
            running_head_tracking_em: d.running_head_tracking_em,
            running_head_recto: d.running_head_recto,
            scene_break_glyph: d.scene_break_glyph,
            scene_break_asset: None,
            scene_break_height_mm: d.scene_break_height_mm,
            drop_cap: PresetDropCapSpec::None,
            title_page_framing: None,
            end_page_framing: None,
        }
    }
}

/// Reusable physical imposition fields scrubbed of `page_direction`, `page_range`,
/// `custom_signatures`, and PDF-source-intrinsic `source_rotation`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct PresetImpositionSpec {
    pub sheet_width_mm: f64,
    pub sheet_height_mm: f64,
    #[serde(deserialize_with = "de_imposition_format")]
    pub format: ImpositionFormat,
    pub sheets_per_signature: usize,
    pub balance_signatures: bool,
    pub uniform_signatures: bool,
    #[serde(deserialize_with = "de_flip_edge")]
    pub flip_edge: FlipEdge,
    #[serde(deserialize_with = "de_duplex_mode")]
    pub duplex_mode: DuplexMode,
    pub reverse_manual_backs: bool,
    pub creep_mm: f64,
    #[serde(deserialize_with = "de_creep_mode")]
    pub creep_mode: CreepMode,
    /// The print offsets stay in the file for older readers. Applying a preset never uses them.
    pub back_offset_x_mm: f64,
    pub back_offset_y_mm: f64,
    pub print_offset_x_mm: f64,
    pub print_offset_y_mm: f64,
    pub sheet_margin_mm: f64,
    #[serde(deserialize_with = "de_scaling_mode")]
    pub scaling_mode: ScalingMode,
    #[serde(deserialize_with = "de_page_positioning")]
    pub page_positioning: PagePositioning,
    pub fold_marks: bool,
    pub trim_marks: bool,
    pub collation_marks: bool,
    pub spine_bounds_marks: bool,
    #[serde(deserialize_with = "de_mark_tone")]
    pub mark_tone: MarkTone,
    #[serde(deserialize_with = "de_mark_line_style")]
    pub mark_line_style: MarkLineStyle,
    #[serde(deserialize_with = "de_sewing_marks")]
    pub sewing_marks: SewingMarksSpec,
    #[serde(deserialize_with = "de_blank_placement")]
    pub blank_placement: BlankPlacement,
    pub front_flyleaves: usize,
    pub back_flyleaves: usize,
}

impl Default for PresetImpositionSpec {
    fn default() -> Self {
        let d = ImpositionSpec::default();
        Self {
            sheet_width_mm: d.sheet_width_mm,
            sheet_height_mm: d.sheet_height_mm,
            format: d.format,
            sheets_per_signature: d.sheets_per_signature,
            balance_signatures: d.balance_signatures,
            uniform_signatures: d.uniform_signatures,
            flip_edge: d.flip_edge,
            duplex_mode: d.duplex_mode,
            reverse_manual_backs: d.reverse_manual_backs,
            creep_mm: d.creep_mm,
            creep_mode: d.creep_mode,
            back_offset_x_mm: d.back_offset_x_mm,
            back_offset_y_mm: d.back_offset_y_mm,
            print_offset_x_mm: d.print_offset_x_mm,
            print_offset_y_mm: d.print_offset_y_mm,
            sheet_margin_mm: d.sheet_margin_mm,
            scaling_mode: d.scaling_mode,
            page_positioning: d.page_positioning,
            fold_marks: d.fold_marks,
            trim_marks: d.trim_marks,
            collation_marks: d.collation_marks,
            spine_bounds_marks: d.spine_bounds_marks,
            mark_tone: d.mark_tone,
            mark_line_style: d.mark_line_style,
            sewing_marks: d.sewing_marks,
            blank_placement: d.blank_placement,
            front_flyleaves: d.front_flyleaves,
            back_flyleaves: d.back_flyleaves,
        }
    }
}

impl From<&ImpositionSpec> for PresetImpositionSpec {
    fn from(imp: &ImpositionSpec) -> Self {
        Self {
            sheet_width_mm: imp.sheet_width_mm,
            sheet_height_mm: imp.sheet_height_mm,
            format: imp.format,
            sheets_per_signature: imp.sheets_per_signature,
            balance_signatures: imp.balance_signatures,
            uniform_signatures: imp.uniform_signatures,
            flip_edge: imp.flip_edge,
            duplex_mode: imp.duplex_mode,
            reverse_manual_backs: imp.reverse_manual_backs,
            creep_mm: imp.creep_mm,
            creep_mode: imp.creep_mode,
            back_offset_x_mm: imp.back_offset_x_mm,
            back_offset_y_mm: imp.back_offset_y_mm,
            print_offset_x_mm: imp.print_offset_x_mm,
            print_offset_y_mm: imp.print_offset_y_mm,
            sheet_margin_mm: imp.sheet_margin_mm,
            scaling_mode: imp.scaling_mode,
            page_positioning: imp.page_positioning,
            fold_marks: imp.fold_marks,
            trim_marks: imp.trim_marks,
            collation_marks: imp.collation_marks,
            spine_bounds_marks: imp.spine_bounds_marks,
            mark_tone: imp.mark_tone,
            mark_line_style: imp.mark_line_style,
            sewing_marks: imp.sewing_marks,
            blank_placement: imp.blank_placement,
            front_flyleaves: imp.front_flyleaves,
            back_flyleaves: imp.back_flyleaves,
        }
    }
}

/// Portable `.quire-preset.json` payload.
///
/// A preset describes a complete recipe. Omitted settings inherit craft defaults, so the
/// importer must distinguish explicit settings from metadata before applying the recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(default)]
pub struct CraftPreset {
    pub schema_version: u32,
    pub quire_version: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub description: Option<String>,
    pub layout: PresetLayoutSpec,
    pub toc: PresetTocConfig,
    pub imposition: PresetImpositionSpec,
    pub paper_caliper_mm: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub direction: Option<PresetDirectionSpec>,
}

impl Default for CraftPreset {
    fn default() -> Self {
        Self {
            schema_version: 0,
            quire_version: String::new(),
            name: String::new(),
            description: None,
            layout: PresetLayoutSpec::default(),
            toc: PresetTocConfig::default(),
            imposition: PresetImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
            direction: None,
        }
    }
}

/// Arguments for [`crate::command::CoreCommand::ExportPreset`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ExportPresetArgs {
    /// Optional 1-based physical volume ID (defaults to the first physical volume).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub volume_id: Option<u32>,
    /// Display name stored inside the preset JSON (defaults to the volume title).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub name: Option<String>,
    /// Optional short description stored inside the preset JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub description: Option<String>,
    /// Opt-in: include `text_direction` and `page_direction` in `preset.direction` (default: `false`).
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub include_direction: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct InspectPresetArgs {
    pub preset_json: String,
}

/// The decoded recipe, with the defaults that would replace omitted settings.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PresetInspection {
    pub preset: CraftPreset,
    /// Settings each book of the open project would keep, for the books that keep any.
    pub kept: Vec<PresetKeptSettings>,
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Print settings that belong to one book, so it still prints with them under a preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PresetKeptSettings {
    pub volume_id: u32,
    /// Sheets in each signature, which print instead of the preset's `sheets_per_signature`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub custom_signatures: Option<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub page_range: Option<String>,
    /// Turn of the source pages, for PDF projects only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub source_rotation: Option<SourceRotation>,
    /// Whether Title, End, divider or added-page artwork keeps a framing the preset does not replace.
    pub artwork_framing: bool,
    /// Whether the book keeps its own printer check and print offsets. A preset never applies them.
    pub printer_calibration: bool,
}

impl PresetKeptSettings {
    fn of(preset: &PresetLayoutSpec, book: &PhysicalBook, is_pdf: bool) -> Option<Self> {
        let (layout, imposition) = (&book.layout, &book.imposition);
        let kept = Self {
            volume_id: book.id,
            custom_signatures: imposition.custom_signatures.clone(),
            page_range: imposition.page_range.clone(),
            source_rotation: Some(imposition.source_rotation)
                .filter(|turn| is_pdf && *turn != SourceRotation::None),
            artwork_framing: !is_pdf
                && ((preset.title_page_framing.is_none()
                    && !layout.title_page_framing.is_default())
                    || (preset.end_page_framing.is_none()
                        && !layout.end_page_framing.is_default())
                    || !layout.divider_page_framings.is_empty()
                    || layout
                        .added_pages
                        .iter()
                        .any(|page| !page.framing.is_default())),
            printer_calibration: imposition.printer_checked || imposition.is_calibrated(),
        };
        (kept.custom_signatures.is_some()
            || kept.page_range.is_some()
            || kept.source_rotation.is_some()
            || kept.artwork_framing
            || kept.printer_calibration)
            .then_some(kept)
    }
}

/// Arguments for [`crate::command::CoreCommand::ApplyPreset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ApplyPresetArgs {
    /// Raw `.quire-preset.json` text (max `256 KiB`).
    pub preset_json: String,
    /// Optional 1-based target physical volume ID (`None` applies to all volumes in one undo step).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schemars", schemars(range(min = 1)))]
    #[cfg_attr(feature = "ts-rs", ts(optional = nullable))]
    pub volume_id: Option<u32>,
    /// Opt-in: apply `preset.direction` when present in the preset (default: `false`).
    #[serde(default)]
    #[cfg_attr(feature = "ts-rs", ts(as = "Option<_>", optional))]
    pub apply_direction: bool,
}

/// Output payload returned by [`crate::command::CoreCommand::ExportPreset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PresetExported {
    pub name: String,
    pub preset_json: String,
    pub bytes: usize,
    pub warnings: Vec<String>,
    pub structured_warnings: Vec<StructuredWarning>,
}

/// Output payload returned by [`crate::command::CoreCommand::ApplyPreset`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct PresetApplied {
    pub preset_name: String,
    /// Volumes whose settings changed. Empty when the preset already matched, in which case the
    /// apply leaves history and `state_version` untouched.
    pub volumes_updated: Vec<u32>,
    /// Settings the target books kept, for the books that keep any.
    pub kept: Vec<PresetKeptSettings>,
    pub direction_applied: bool,
    pub pdf_imposition_only: bool,
    pub state_version: u64,
    pub warnings: Vec<String>,
    pub structured_warnings: Vec<StructuredWarning>,
}

fn build_asset_ref(
    asset_id: &AssetId,
    custom_assets: &AssetStore,
    work_assets: Option<&AssetStore>,
) -> Option<PresetAssetRef> {
    // Match `typeset/markup/assets.rs` precedence (`work.assets` wins over `custom_assets`):
    // only export references that resolve from portable `project.custom_assets`.
    if work_assets.is_some_and(|w| w.get(asset_id).is_some()) {
        return None;
    }
    let asset = custom_assets.get(asset_id)?;
    Some(PresetAssetRef {
        asset_id: asset_id.clone(),
        sha256: sha256_hex(&asset.bytes),
    })
}

fn push_preset_warning(
    warnings: &mut Vec<StructuredWarning>,
    omitted: &mut usize,
    warning: StructuredWarning,
) {
    if warnings.len() < MAX_PRESET_WARNINGS {
        warnings.push(warning);
    } else {
        *omitted = omitted.saturating_add(1);
    }
}

/// Exports a portable [`CraftPreset`] from `project` (scrubbing book-specific fields and excluding
/// direction unless `args.include_direction` is `true`).
pub(crate) fn build_craft_preset(
    project: &Project,
    args: &ExportPresetArgs,
) -> Result<PresetExported, SessionError> {
    let vol = crate::export::resolve_target_volume(project, args.volume_id)?;
    let raw_name = args
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let trimmed = vol.title.trim();
            if trimmed.is_empty() {
                "Craft Preset".to_string()
            } else {
                trimmed.to_string()
            }
        });
    validate_text_field(&raw_name, "name", MAX_PRESET_NAME_CHARS).map_err(SessionError::from)?;
    if raw_name.chars().any(|c| c.is_control()) {
        return Err(SessionError::InvalidInput(
            "name must not contain control characters".into(),
        ));
    }

    let description = args
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref desc) = description {
        validate_text_field(desc, "description", MAX_PRESET_DESC_CHARS)
            .map_err(SessionError::from)?;
    }

    let work_assets = project.work().map(|w| &w.assets);
    let layout = &vol.layout;

    let preset_drop_cap = match &layout.drop_cap {
        DropCapStyle::None => PresetDropCapSpec::None,
        DropCapStyle::Typographic {
            font_family,
            lines,
            gap_mm,
        } => PresetDropCapSpec::Typographic {
            font_family: font_family.clone(),
            lines: *lines,
            gap_mm: *gap_mm,
        },
        DropCapStyle::WoodcutImages {
            assets_by_letter,
            lines,
            gap_mm,
        } => {
            if assets_by_letter.len() > MAX_PRESET_DROP_CAP_LETTERS {
                return Err(SessionError::InvalidInput(format!(
                    "drop_cap.assets_by_letter exceeds maximum {MAX_PRESET_DROP_CAP_LETTERS} entries (got {})",
                    assets_by_letter.len()
                )));
            }
            let mut refs = BTreeMap::new();
            for (&ch, aid) in assets_by_letter {
                if let Some(aref) = build_asset_ref(aid, &project.custom_assets, work_assets) {
                    refs.insert(ch, aref);
                }
            }
            if !assets_by_letter.is_empty() && refs.is_empty() {
                PresetDropCapSpec::None
            } else {
                PresetDropCapSpec::WoodcutImages {
                    assets_by_letter: refs,
                    lines: *lines,
                    gap_mm: *gap_mm,
                }
            }
        }
    };

    let asset_ref = |asset: &Option<AssetId>| {
        build_asset_ref(asset.as_ref()?, &project.custom_assets, work_assets)
    };
    let page_ornament =
        |spec: &PageOrnamentSpec| PresetPageOrnament::new(spec, asset_ref(&spec.asset));

    let preset_layout = PresetLayoutSpec {
        trim_width_mm: layout.trim_width_mm,
        trim_height_mm: layout.trim_height_mm,
        // The margins the reader sees, even when held at the text floor: applying the preset on
        // another fold anchors these values afresh.
        margin_inner_mm: layout.margin_inner_mm,
        margin_outer_mm: layout.margin_outer_mm,
        margin_top_mm: layout.margin_top_mm,
        margin_bottom_mm: layout.margin_bottom_mm,
        page_size: layout.page_size,
        font_family: layout.font_family.clone(),
        font_size_pt: layout.font_size_pt,
        leading_pt: layout.leading_pt,
        indent_em: layout.indent_em,
        chapter_start: layout.chapter_start,
        chapter_break_space_mm: layout.chapter_break_space_mm,
        chapter_top_space_mm: layout.chapter_top_space_mm,
        chapter_heading_style: layout.chapter_heading_style,
        chapter_heading_font: layout.chapter_heading_font.clone(),
        monospace_font: layout.monospace_font.clone(),
        chapter_title_size_pt: layout.chapter_title_size_pt,
        chapter_title_case: layout.chapter_title_case,
        chapter_title_tracking_em: layout.chapter_title_tracking_em,
        accent_color: layout.accent_color.clone(),
        accent_targets: layout.accent_targets.into(),
        chapter_label_mode: layout.chapter_label_mode,
        chapter_label_text: layout.chapter_label_text.clone(),
        opening_lead_in: layout.opening_lead_in,
        opening_lead_in_words: layout.opening_lead_in_words,
        opening_lead_in_style: layout.opening_lead_in_style,
        chapter_ornament_gap_mm: layout.chapter_ornament_gap_mm,
        chapter_after_space_mm: layout.chapter_after_space_mm,
        chapter_heading_ornament_asset: asset_ref(&layout.chapter_heading_ornament_asset),
        chapter_heading_ornament_position: layout.chapter_heading_ornament_position,
        chapter_heading_ornament_height_mm: layout.chapter_heading_ornament_height_mm,
        chapter_heading_ornament_opacity: layout.chapter_heading_ornament_opacity,
        title_page_ornament: page_ornament(&layout.title_page_ornament),
        divider_ornament: page_ornament(&layout.divider_ornament),
        end_page_ornament: page_ornament(&layout.end_page_ornament),
        include_title_page: layout.include_title_page,
        include_end_page: layout.include_end_page,
        justify: layout.justify,
        hyphenate: layout.hyphenate,
        widow_orphan_control: layout.widow_orphan_control,
        running_headers: layout.running_headers,
        page_number_position: layout.page_number_position,
        page_number_size_pt: layout.page_number_size_pt,
        page_number_start: layout.page_number_start.into(),
        running_head_size_pt: layout.running_head_size_pt,
        running_head_case: layout.running_head_case,
        running_head_italic: layout.running_head_italic,
        running_head_tracking_em: layout.running_head_tracking_em,
        running_head_recto: layout.running_head_recto,
        scene_break_glyph: layout.scene_break_glyph.clone(),
        scene_break_asset: asset_ref(&layout.scene_break_asset),
        scene_break_height_mm: layout.scene_break_height_mm,
        drop_cap: preset_drop_cap,
        title_page_framing: (!layout.title_page_framing.is_default())
            .then(|| PresetPageArtworkFraming::from(&layout.title_page_framing)),
        end_page_framing: (!layout.end_page_framing.is_default())
            .then(|| PresetPageArtworkFraming::from(&layout.end_page_framing)),
    };

    let direction = if args.include_direction {
        let page_dir = if project.is_pdf() {
            vol.imposition.page_direction
        } else {
            vol.layout.page_direction
        };
        Some(PresetDirectionSpec {
            text_direction: vol.layout.text_direction,
            page_direction: page_dir,
        })
    } else {
        None
    };

    let preset = CraftPreset {
        schema_version: PRESET_SCHEMA_VERSION,
        quire_version: QUIRE_VERSION.to_string(),
        name: raw_name.clone(),
        description,
        layout: preset_layout,
        toc: PresetTocConfig::from(&vol.toc),
        imposition: PresetImpositionSpec::from(&vol.imposition),
        paper_caliper_mm: vol.paper_caliper_mm,
        direction,
    };

    let preset_json = serde_json::to_string_pretty(&preset)
        .map_err(|e| SessionError::InvalidInput(format!("serialize craft preset: {e}")))?;
    if preset_json.len() > MAX_PRESET_JSON_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "serialized craft preset exceeds maximum {} KiB limit",
            MAX_PRESET_JSON_BYTES / 1024
        )));
    }
    let bytes = preset_json.len();
    Ok(PresetExported {
        name: raw_name,
        preset_json,
        bytes,
        warnings: Vec::new(),
        structured_warnings: Vec::new(),
    })
}

fn preset_references_any_asset(layout: &PresetLayoutSpec) -> bool {
    if layout.scene_break_asset.is_some()
        || layout.chapter_heading_ornament_asset.is_some()
        || layout.title_page_ornament.asset.is_some()
        || layout.divider_ornament.asset.is_some()
        || layout.end_page_ornament.asset.is_some()
    {
        return true;
    }
    matches!(
        &layout.drop_cap,
        PresetDropCapSpec::WoodcutImages {
            assets_by_letter,
            ..
        } if !assets_by_letter.is_empty()
    )
}

fn resolve_preset_asset_ref(
    asset_ref: &PresetAssetRef,
    role: &str,
    custom_hashes: &BTreeMap<AssetId, String>,
    work_assets: Option<&AssetStore>,
    warnings: &mut Vec<StructuredWarning>,
    omitted_warnings: &mut usize,
) -> Option<AssetId> {
    let expected = asset_ref.sha256.trim().to_ascii_lowercase();
    let is_shadowed = |aid: &AssetId| work_assets.is_some_and(|w| w.get(aid).is_some());
    let mut same_id_mismatch = false;
    let mut shadowed_match: Option<AssetId> = None;

    if !asset_ref.asset_id.0.is_empty()
        && let Some(actual) = custom_hashes.get(&asset_ref.asset_id)
    {
        if !expected.is_empty() && actual == &expected {
            if !is_shadowed(&asset_ref.asset_id) {
                return Some(asset_ref.asset_id.clone());
            }
            shadowed_match = Some(asset_ref.asset_id.clone());
        } else {
            same_id_mismatch = true;
        }
    }

    if !expected.is_empty() {
        for (aid, actual) in custom_hashes {
            if actual == &expected {
                if !is_shadowed(aid) {
                    return Some(aid.clone());
                }
                if shadowed_match.is_none() {
                    shadowed_match = Some(aid.clone());
                }
            }
        }
    }

    if let Some(shadowed_id) = shadowed_match {
        push_preset_warning(
            warnings,
            omitted_warnings,
            StructuredWarning::from(WarningDetail::PresetAssetShadowedByBook {
                asset_id: shadowed_id.0,
                role: role.to_string(),
            }),
        );
    } else if same_id_mismatch {
        push_preset_warning(
            warnings,
            omitted_warnings,
            StructuredWarning::from(WarningDetail::PresetAssetHashMismatch {
                asset_id: asset_ref.asset_id.0.clone(),
                role: role.to_string(),
            }),
        );
    } else {
        push_preset_warning(
            warnings,
            omitted_warnings,
            StructuredWarning::from(WarningDetail::PresetAssetNotLoaded {
                asset_id: asset_ref.asset_id.0.clone(),
                role: role.to_string(),
            }),
        );
    }
    None
}

fn apply_imposition_from_preset(target: &mut ImpositionSpec, preset_imp: &PresetImpositionSpec) {
    // Leave the book's page range, custom signatures and source rotation untouched, and its
    // printer calibration: a preset's offsets were measured on someone else's printer.
    let before = target.clone();
    target.sheet_width_mm = preset_imp.sheet_width_mm;
    target.sheet_height_mm = preset_imp.sheet_height_mm;
    target.format = preset_imp.format;
    target.sheets_per_signature = preset_imp.sheets_per_signature;
    target.balance_signatures = preset_imp.balance_signatures;
    target.uniform_signatures = preset_imp.uniform_signatures;
    target.flip_edge = preset_imp.flip_edge;
    target.duplex_mode = preset_imp.duplex_mode;
    target.reverse_manual_backs = preset_imp.reverse_manual_backs;
    target.creep_mm = preset_imp.creep_mm;
    target.creep_mode = preset_imp.creep_mode;
    target.sheet_margin_mm = preset_imp.sheet_margin_mm;
    target.scaling_mode = preset_imp.scaling_mode;
    target.page_positioning = preset_imp.page_positioning;
    target.fold_marks = preset_imp.fold_marks;
    target.trim_marks = preset_imp.trim_marks;
    target.collation_marks = preset_imp.collation_marks;
    target.spine_bounds_marks = preset_imp.spine_bounds_marks;
    target.mark_tone = preset_imp.mark_tone;
    target.mark_line_style = preset_imp.mark_line_style;
    target.sewing_marks = preset_imp.sewing_marks;
    target.blank_placement = preset_imp.blank_placement;
    target.front_flyleaves = preset_imp.front_flyleaves;
    target.back_flyleaves = preset_imp.back_flyleaves;
    target.record_calibration(&before, false);
}

fn trimmed(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_preset_layout(layout: &mut PresetLayoutSpec) {
    let family = layout.font_family.trim();
    layout.font_family = if family.is_empty() {
        LayoutSpec::default().font_family
    } else {
        family.to_string()
    };
    layout.chapter_heading_font = trimmed(&layout.chapter_heading_font);
    layout.monospace_font = trimmed(&layout.monospace_font);
    layout.chapter_label_text = trimmed(&layout.chapter_label_text);
    if let PresetDropCapSpec::Typographic { font_family, .. } = &mut layout.drop_cap {
        *font_family = trimmed(font_family);
    }
    // Preserve an invalid color so the layout validator can report it.
    layout.accent_color =
        trimmed(&layout.accent_color).map(|color| normalize_hex_color(&color).unwrap_or(color));
}

fn preset_drop_cap_style(
    spec: &PresetDropCapSpec,
    mut resolve: impl FnMut(char, &PresetAssetRef) -> Option<AssetId>,
) -> DropCapStyle {
    match spec {
        PresetDropCapSpec::None => DropCapStyle::None,
        PresetDropCapSpec::Typographic {
            font_family,
            lines,
            gap_mm,
        } => DropCapStyle::Typographic {
            font_family: font_family.clone(),
            lines: *lines,
            gap_mm: *gap_mm,
        },
        PresetDropCapSpec::WoodcutImages {
            assets_by_letter,
            lines,
            gap_mm,
        } => {
            let resolved: BTreeMap<_, _> = assets_by_letter
                .iter()
                .filter_map(|(&ch, asset)| resolve(ch, asset).map(|id| (ch, id)))
                .collect();
            if !assets_by_letter.is_empty() && resolved.is_empty() {
                DropCapStyle::None
            } else {
                DropCapStyle::WoodcutImages {
                    assets_by_letter: resolved,
                    lines: *lines,
                    gap_mm: *gap_mm,
                }
            }
        }
    }
}

fn apply_layout_from_preset(l: &mut LayoutSpec, preset: &PresetLayoutSpec) {
    let page_before = (l.page_size, l.current_margins());
    l.trim_width_mm = preset.trim_width_mm;
    l.trim_height_mm = preset.trim_height_mm;
    l.margin_inner_mm = preset.margin_inner_mm;
    l.margin_outer_mm = preset.margin_outer_mm;
    l.margin_top_mm = preset.margin_top_mm;
    l.margin_bottom_mm = preset.margin_bottom_mm;
    l.page_size = preset.page_size;
    // The preset's margins anchor anew on the page they land on; an unchanged page keeps its anchor.
    if (l.page_size, l.current_margins()) != page_before {
        l.margin_anchor = None;
    }
    l.font_family = preset.font_family.clone();
    l.font_size_pt = preset.font_size_pt;
    l.leading_pt = preset.leading_pt;
    l.indent_em = preset.indent_em;
    l.chapter_start = preset.chapter_start;
    l.chapter_break_space_mm = preset.chapter_break_space_mm;
    l.chapter_top_space_mm = preset.chapter_top_space_mm;
    l.chapter_heading_style = preset.chapter_heading_style;
    l.chapter_heading_font = preset.chapter_heading_font.clone();
    l.monospace_font = preset.monospace_font.clone();
    l.chapter_title_size_pt = preset.chapter_title_size_pt;
    l.chapter_title_case = preset.chapter_title_case;
    l.chapter_title_tracking_em = preset.chapter_title_tracking_em;
    l.accent_color = preset.accent_color.clone();
    l.accent_targets = preset.accent_targets.into();
    l.chapter_label_mode = preset.chapter_label_mode;
    l.chapter_label_text = preset.chapter_label_text.clone();
    l.opening_lead_in = preset.opening_lead_in;
    l.opening_lead_in_words = preset.opening_lead_in_words;
    l.opening_lead_in_style = preset.opening_lead_in_style;
    l.chapter_ornament_gap_mm = preset.chapter_ornament_gap_mm;
    l.chapter_after_space_mm = preset.chapter_after_space_mm;
    l.chapter_heading_ornament_position = preset.chapter_heading_ornament_position;
    l.chapter_heading_ornament_height_mm = preset.chapter_heading_ornament_height_mm;
    l.chapter_heading_ornament_opacity = preset.chapter_heading_ornament_opacity;
    preset
        .title_page_ornament
        .apply_to(&mut l.title_page_ornament);
    preset.divider_ornament.apply_to(&mut l.divider_ornament);
    preset.end_page_ornament.apply_to(&mut l.end_page_ornament);
    l.include_title_page = preset.include_title_page;
    l.include_end_page = preset.include_end_page;
    l.justify = preset.justify;
    l.hyphenate = preset.hyphenate;
    l.widow_orphan_control = preset.widow_orphan_control;
    l.running_headers = preset.running_headers;
    l.page_number_position = preset.page_number_position;
    l.page_number_size_pt = preset.page_number_size_pt;
    l.page_number_start = preset.page_number_start.into();
    l.running_head_size_pt = preset.running_head_size_pt;
    l.running_head_case = preset.running_head_case;
    l.running_head_italic = preset.running_head_italic;
    l.running_head_tracking_em = preset.running_head_tracking_em;
    l.running_head_recto = preset.running_head_recto;
    l.scene_break_glyph = preset.scene_break_glyph.clone();
    l.scene_break_height_mm = preset.scene_break_height_mm;
    if let Some(frame) = &preset.title_page_framing {
        l.title_page_framing = frame.into();
    }
    if let Some(frame) = &preset.end_page_framing {
        l.end_page_framing = frame.into();
    }
}

/// Prepared candidate volume updates validated prior to mutating session state.
pub(crate) struct PreparedPresetApplication {
    pub(crate) preset_name: String,
    pub(crate) next_volumes: Vec<PhysicalBook>,
    pub(crate) volumes_updated: Vec<u32>,
    pub(crate) kept: Vec<PresetKeptSettings>,
    pub(crate) direction_applied: bool,
    pub(crate) pdf_imposition_only: bool,
    pub(crate) structured_warnings: Vec<StructuredWarning>,
}

// Match supplied leaves against the decoded recipe so new settings are recognized without
// a second field list. An explicit zero or false counts even when it equals the default.
fn supplies_setting(input: &serde_json::Value, decoded: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (input, decoded) {
        (Value::Object(fields), Value::Object(known)) => fields.iter().any(|(key, value)| {
            let key = match key.as_str() {
                "code_font_family" => "monospace_font",
                key => key,
            };
            known.get(key).is_some_and(|v| supplies_setting(value, v))
        }),
        (Value::String(raw), Value::String(value)) => !raw.trim().is_empty() && raw == value,
        (Value::Number(_), Value::Number(_)) | (Value::Bool(_), Value::Bool(_)) => true,
        _ => false,
    }
}

/// Decode the same recipe for inspection and application. Direction is optional metadata
/// and can never authorize replacement of the rest of the book's settings by itself.
fn parse_craft_preset(json: &str, is_pdf: bool) -> Result<CraftPreset, SessionError> {
    if json.len() > MAX_PRESET_JSON_BYTES {
        return Err(SessionError::InvalidInput(format!(
            "craft preset JSON exceeds maximum {} KiB limit (got {} bytes)",
            MAX_PRESET_JSON_BYTES / 1024,
            json.len()
        )));
    }

    let json = json.strip_prefix('\u{feff}').unwrap_or(json);
    let invalid_json = |e| SessionError::InvalidInput(format!("invalid craft preset JSON: {e}"));
    // Decode directly from the text first. A JSON map would silently collapse duplicate keys.
    let mut preset: CraftPreset = serde_json::from_str(json).map_err(invalid_json)?;

    if preset.schema_version < 1 {
        return Err(SessionError::InvalidInput(
            "invalid craft preset: missing or invalid 'schema_version' (must be >= 1)".into(),
        ));
    }

    validate_text_field(&preset.name, "name", MAX_PRESET_NAME_CHARS).map_err(SessionError::from)?;
    if let Some(ref desc) = preset.description {
        validate_text_field(desc, "description", MAX_PRESET_DESC_CHARS)
            .map_err(SessionError::from)?;
    }

    if let PresetDropCapSpec::WoodcutImages {
        assets_by_letter, ..
    } = &preset.layout.drop_cap
        && assets_by_letter.len() > MAX_PRESET_DROP_CAP_LETTERS
    {
        return Err(SessionError::InvalidInput(format!(
            "preset drop_cap.assets_by_letter exceeds maximum {MAX_PRESET_DROP_CAP_LETTERS} entries (got {})",
            assets_by_letter.len()
        )));
    }

    let input: serde_json::Value = serde_json::from_str(json).map_err(invalid_json)?;
    let decoded = serde_json::to_value(&preset).map_err(invalid_json)?;
    let supplied = |key: &str| supplies_setting(&input[key], &decoded[key]);
    if !(supplied("imposition")
        || supplied("paper_caliper_mm")
        || (!is_pdf && (supplied("layout") || supplied("toc"))))
    {
        return Err(SessionError::InvalidInput(
            "invalid craft preset: no recognized settings for this book".into(),
        ));
    }
    let direction_supplied = if is_pdf {
        supplies_setting(
            &input["direction"]["page_direction"],
            &decoded["direction"]["page_direction"],
        )
    } else {
        supplied("direction")
    };
    if !direction_supplied {
        preset.direction = None;
    }
    preset.name = preset.name.trim().to_string();
    preset.description = trimmed(&preset.description);
    Ok(preset)
}

fn validate_preset_caliper(mm: f64) -> Result<(), SessionError> {
    crate::model::bounds::BOUNDS
        .imposition
        .paper_caliper_mm
        .check("paper_caliper_mm", mm, Some(crate::error::RangeUnit::Mm))?;
    Ok(())
}

/// Apply never uses a preset's print offsets, but a file whose offsets are out of range is still
/// refused, on inspection and on Apply alike.
fn validate_preset_offsets(imp: &PresetImpositionSpec) -> Result<(), SessionError> {
    ImpositionSpec {
        back_offset_x_mm: imp.back_offset_x_mm,
        back_offset_y_mm: imp.back_offset_y_mm,
        print_offset_x_mm: imp.print_offset_x_mm,
        print_offset_y_mm: imp.print_offset_y_mm,
        ..Default::default()
    }
    .validate()?;
    Ok(())
}

// Warn before Apply about settings that decode to a fallback. Asset checks need the target book.
fn decode_recipe(json: &str, is_pdf: bool) -> Result<PresetInspection, SessionError> {
    let (preset, unknown) = collect_unknown_preset_enums(|| parse_craft_preset(json, is_pdf));
    let preset = preset?;
    let mut structured_warnings = Vec::new();
    if preset.schema_version > PRESET_SCHEMA_VERSION {
        structured_warnings.push(StructuredWarning::from(WarningDetail::PresetNewerVersion {
            schema_version: preset.schema_version,
            supported_version: PRESET_SCHEMA_VERSION,
        }));
    }
    // At most one warning per enum field. The potentially long asset list is capped on Apply.
    structured_warnings.extend(unknown.into_iter().map(|(field, value)| {
        StructuredWarning::from(WarningDetail::PresetUnknownEnumValue { field, value })
    }));
    Ok(PresetInspection {
        preset,
        kept: Vec::new(),
        structured_warnings,
    })
}

/// [`inspect_craft_preset`] for the open project, with what each of its books would keep.
pub(crate) fn inspect_craft_preset_for(
    project: &Project,
    json: &str,
) -> Result<PresetInspection, SessionError> {
    let is_pdf = project.is_pdf();
    let mut inspection = inspect_craft_preset(json, is_pdf)?;
    let layout = &inspection.preset.layout;
    inspection.kept = project
        .volumes
        .iter()
        .filter_map(|book| PresetKeptSettings::of(layout, book, is_pdf))
        .collect();
    Ok(inspection)
}

/// Validate the recipe with the same field assignments as a real volume. Asset availability
/// and settings that belong to a particular book are checked only when applying the preset.
pub(crate) fn inspect_craft_preset(
    json: &str,
    is_pdf: bool,
) -> Result<PresetInspection, SessionError> {
    let mut inspection = decode_recipe(json, is_pdf)?;
    let preset = &mut inspection.preset;
    validate_preset_caliper(preset.paper_caliper_mm)?;
    validate_preset_offsets(&preset.imposition)?;
    let layout = if is_pdf {
        None
    } else {
        normalize_preset_layout(&mut preset.layout);
        TocConfig::from(&preset.toc).validate()?;
        let mut layout = LayoutSpec::default();
        apply_layout_from_preset(&mut layout, &preset.layout);
        layout.drop_cap = preset_drop_cap_style(&preset.layout.drop_cap, |_, asset| {
            Some(asset.asset_id.clone())
        });
        layout.validate(None, None)?;
        Some(layout)
    };
    let mut imposition = ImpositionSpec::default();
    apply_imposition_from_preset(&mut imposition, &preset.imposition);
    imposition.validate()?;
    if let Some(mut layout) = layout {
        layout.fit_to_sheet(&imposition)?;
    }
    Ok(inspection)
}

/// Parses, validates, and builds the candidate updated `PhysicalBook` list for `apply_preset`
/// without mutating `project`.
pub(crate) fn prepare_preset_application(
    project: &Project,
    args: &ApplyPresetArgs,
    has_font_family: impl Fn(&str) -> bool,
) -> Result<PreparedPresetApplication, SessionError> {
    if let Some(vid) = args.volume_id {
        if vid == 0 {
            return Err(SessionError::InvalidInput(
                "invalid 'volume_id': must be >= 1".into(),
            ));
        }
        if project.volume(vid).is_none() {
            return Err(SessionError::VolumeNotFound(vid));
        }
    }
    let is_pdf = project.is_pdf();
    let PresetInspection {
        mut preset,
        mut structured_warnings,
        ..
    } = decode_recipe(&args.preset_json, is_pdf)?;
    validate_preset_offsets(&preset.imposition)?;
    let mut omitted_warnings = 0usize;

    let opt_in_direction = if args.apply_direction {
        preset.direction
    } else {
        None
    };
    let direction_applied = opt_in_direction.is_some();

    let work_assets = project.work().map(|w| &w.assets);
    let mut next_volumes = project.volumes.clone();
    let mut volumes_updated = Vec::new();
    let kept = project
        .volumes
        .iter()
        .filter(|book| args.volume_id.is_none_or(|id| id == book.id))
        .filter_map(|book| PresetKeptSettings::of(&preset.layout, book, is_pdf))
        .collect();

    if is_pdf {
        push_preset_warning(
            &mut structured_warnings,
            &mut omitted_warnings,
            StructuredWarning::from(WarningDetail::PresetPdfTypographySkipped),
        );
    } else {
        // An explicitly blank body font inherits the default without a missing-font warning.
        let check_body_font = !preset.layout.font_family.trim().is_empty();
        normalize_preset_layout(&mut preset.layout);
        // Precompute custom asset SHA-256 digests once when preset references any artwork.
        let custom_hashes: BTreeMap<AssetId, String> =
            if preset_references_any_asset(&preset.layout) {
                project
                    .custom_assets
                    .items
                    .iter()
                    .map(|(aid, asset)| (aid.clone(), sha256_hex(&asset.bytes)))
                    .collect()
            } else {
                BTreeMap::new()
            };

        let mut resolve_ornament = |asset: &Option<PresetAssetRef>, role: &str| {
            resolve_preset_asset_ref(
                asset.as_ref()?,
                role,
                &custom_hashes,
                work_assets,
                &mut structured_warnings,
                &mut omitted_warnings,
            )
        };
        let resolved_heading_ornament = resolve_ornament(
            &preset.layout.chapter_heading_ornament_asset,
            "chapter_heading_ornament",
        );
        let resolved_title_page_ornament = resolve_ornament(
            &preset.layout.title_page_ornament.asset,
            "title_page_ornament",
        );
        let resolved_divider_ornament =
            resolve_ornament(&preset.layout.divider_ornament.asset, "divider_ornament");
        let resolved_end_page_ornament =
            resolve_ornament(&preset.layout.end_page_ornament.asset, "end_page_ornament");
        let resolved_scene_break =
            resolve_ornament(&preset.layout.scene_break_asset, "scene_break");

        let mut resolved_drop_cap = preset_drop_cap_style(&preset.layout.drop_cap, |ch, aref| {
            resolve_preset_asset_ref(
                aref,
                &format!("drop_cap:{ch}"),
                &custom_hashes,
                work_assets,
                &mut structured_warnings,
                &mut omitted_warnings,
            )
        });
        resolved_drop_cap.normalize_keys();

        // Check missing fonts (deduplicated case-insensitively).
        let mut warned_fonts: HashSet<String> = HashSet::new();
        let mut check_font = |family: &str| {
            if !has_font_family(family) && warned_fonts.insert(family.to_lowercase()) {
                push_preset_warning(
                    &mut structured_warnings,
                    &mut omitted_warnings,
                    StructuredWarning::from(WarningDetail::PresetFontNotLoaded {
                        font_family: family.to_string(),
                    }),
                );
            }
        };
        if check_body_font {
            check_font(&preset.layout.font_family);
        }
        if let Some(ref hf) = preset.layout.chapter_heading_font {
            check_font(hf);
        }
        if let Some(ref mono) = preset.layout.monospace_font {
            check_font(mono);
        }
        if let DropCapStyle::Typographic {
            font_family: Some(ref dcf),
            ..
        } = resolved_drop_cap
        {
            check_font(dcf);
        }

        let parsed_toc = TocConfig::from(&preset.toc);

        for vol in &mut next_volumes {
            if args.volume_id.is_some_and(|vid| vol.id != vid) {
                continue;
            }
            let l = &mut vol.layout;
            apply_layout_from_preset(l, &preset.layout);
            l.chapter_heading_ornament_asset = resolved_heading_ornament.clone();
            l.title_page_ornament.asset = resolved_title_page_ornament.clone();
            l.divider_ornament.asset = resolved_divider_ornament.clone();
            l.end_page_ornament.asset = resolved_end_page_ornament.clone();
            l.scene_break_asset = resolved_scene_break.clone();
            l.drop_cap = resolved_drop_cap.clone();
            if let Some(dir) = opt_in_direction {
                l.text_direction = dir.text_direction;
            }

            vol.toc = parsed_toc.clone();
        }
    }

    for vol in &mut next_volumes {
        if args.volume_id.is_none_or(|id| id == vol.id) {
            apply_imposition_from_preset(&mut vol.imposition, &preset.imposition);
            if let Some(dir) = opt_in_direction {
                // Facing spreads use the layout binding even for pre-typeset PDFs.
                vol.imposition.page_direction = dir.page_direction;
                vol.layout.page_direction = dir.page_direction;
            }
            vol.paper_caliper_mm = preset.paper_caliper_mm;
            volumes_updated.push(vol.id);
        }
        validate_preset_caliper(vol.paper_caliper_mm)?;
        vol.toc.validate().map_err(SessionError::from)?;
        vol.layout
            .validate(work_assets, Some(&project.custom_assets))
            .map_err(SessionError::from)?;
        vol.imposition.validate().map_err(SessionError::from)?;
        if !is_pdf {
            vol.layout
                .fit_to_sheet(&vol.imposition)
                .map_err(SessionError::from)?;
        }
    }

    if omitted_warnings > 0 {
        structured_warnings.push(StructuredWarning::from(
            WarningDetail::PresetWarningsOmitted {
                count: omitted_warnings,
            },
        ));
    }

    // Report only volumes whose settings differ; an empty list means the apply is a no-op.
    volumes_updated.retain(|id| project.volume(*id) != next_volumes.iter().find(|v| v.id == *id));

    Ok(PreparedPresetApplication {
        preset_name: if preset.name.is_empty() {
            "Craft Preset".into()
        } else {
            preset.name
        },
        next_volumes,
        volumes_updated,
        kept,
        direction_applied,
        pdf_imposition_only: is_pdf,
        structured_warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::export_project_archive;
    use crate::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, Block, ChapterOverride,
        DropCapStyle, ImageSpec, ImpositionFormat, Inline, LiteraryNode, NodeId, NodeKind,
        PageDirection, Project, TextDirection, Work, WorkMetadata,
    };
    use crate::session::QuireSession;
    use crate::warning_classify::WarningDetail;

    fn session_from_project(project: &Project) -> QuireSession {
        let archive = export_project_archive(project).expect("export test project archive");
        let mut session = QuireSession::new();
        session
            .load_project_archive(&archive)
            .expect("load test project archive");
        session
    }

    fn make_pdf_session() -> QuireSession {
        let pdf_bytes = crate::impose::generate_calibration_sheet_pdf(&ImpositionSpec::default())
            .expect("calibration pdf");
        let mut session = QuireSession::new();
        session
            .import_pdf(Some("press.pdf"), pdf_bytes)
            .expect("import pdf");
        session
    }

    const SVG_A: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='black'/></svg>";
    const SVG_B: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><circle cx='32' cy='32' r='28' fill='black'/></svg>";
    const SVG_C: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><polygon points='32,4 60,60 4,60' fill='black'/></svg>";

    fn make_literary_project(title: &str, chapters: usize) -> Project {
        let mut tree = Vec::new();
        for idx in 1..=chapters {
            tree.push(LiteraryNode {
                id: NodeId(idx as u32),
                kind: NodeKind::Chapter,
                title: format!("Chapter {idx}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                    "Body text for chapter {idx}."
                ))])],
                children: Vec::new(),
            });
        }
        let work = Work {
            metadata: WorkMetadata {
                title: title.into(),
                ..Default::default()
            },
            tree,
            next_node_id: Some((chapters + 1) as u32),
            ..Default::default()
        };
        Project::from_work(work)
    }

    fn make_two_volume_project() -> Project {
        let mut project = make_literary_project("Two Vol Novel", 4);
        let base = project.volumes[0].clone();
        let mut vol1 = base.clone();
        vol1.id = 1;
        vol1.title = "Two Vol Novel".into();
        vol1.subtitle = Some("Book I".into());
        vol1.node_ids = vec![NodeId(1), NodeId(2)];
        let mut vol2 = base;
        vol2.id = 2;
        vol2.title = "Two Vol Novel".into();
        vol2.subtitle = Some("Book II".into());
        vol2.node_ids = vec![NodeId(3), NodeId(4)];
        project.volumes = vec![vol1, vol2];
        project
    }

    #[test]
    fn export_preset_scrubs_book_specific_fields_and_excludes_direction_by_default() {
        let mut project = make_literary_project("Source Novel", 2);
        project
            .custom_assets
            .insert("ornaments/fleuron.svg", "image/svg+xml", SVG_A.to_vec());
        project
            .custom_assets
            .insert("ornaments/head.svg", "image/svg+xml", SVG_B.to_vec());
        project
            .custom_assets
            .insert("initials/A.svg", "image/svg+xml", SVG_C.to_vec());
        project
            .custom_assets
            .insert("pages/title.svg", "image/svg+xml", SVG_A.to_vec());
        project
            .custom_assets
            .insert("pages/end.svg", "image/svg+xml", SVG_B.to_vec());

        let vol = &mut project.volumes[0];
        vol.title = "Private Book Title".into();
        vol.subtitle = Some("Private Subtitle".into());
        vol.author_line = Some("Private Author".into());
        vol.paper_caliper_mm = 0.14;
        vol.layout.trim_width_mm = 135.0;
        vol.layout.page_size = PageSizeMode::Fixed;
        vol.layout.trim_height_mm = 205.0;
        vol.layout.font_size_pt = 11.5;
        vol.layout.text_direction = TextDirection::Rtl;
        vol.layout.page_direction = PageDirection::Rtl;
        vol.layout.scene_break_asset = Some(AssetId("ornaments/fleuron.svg".into()));
        vol.layout.chapter_heading_ornament_asset = Some(AssetId("ornaments/head.svg".into()));
        let mut woodcut = BTreeMap::new();
        woodcut.insert('A', AssetId("initials/A.svg".into()));
        vol.layout.drop_cap = DropCapStyle::WoodcutImages {
            assets_by_letter: woodcut,
            lines: 3,
            gap_mm: 2.0,
        };
        vol.layout.title_page_asset = Some(AssetId("pages/title.svg".into()));
        vol.layout.end_page_asset = Some(AssetId("pages/end.svg".into()));
        vol.layout.end_page_title = Some("Finis".into());
        vol.layout.end_page_subtitle = Some("Private colophon".into());
        vol.layout.chapter_overrides.insert(
            NodeId(1),
            ChapterOverride {
                leading_delta_pt: -0.3,
                tracking_em: -0.01,
                drop_cap_asset: Some(AssetId("initials/A.svg".into())),
                ..Default::default()
            },
        );
        vol.layout
            .keep_with_next_blocks
            .insert(NodeId(1), std::collections::BTreeSet::from([0]));
        vol.layout.added_pages.push(AddedPage {
            id: "ded1".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterTitle,
            starts_on: AddedPageStart::Recto,
            name: "For Readers".into(),
            heading: Some("For Readers".into()),
            text: Some("Dedicated to craft.".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
            enabled: true,
        });
        vol.imposition.format = ImpositionFormat::Quarto;
        vol.imposition.sheets_per_signature = 3;
        vol.imposition.page_direction = PageDirection::Rtl;
        vol.imposition.page_range = Some("1-16".into());
        vol.imposition.custom_signatures = Some(vec![2, 2]);
        project.work_mut().unwrap().assets.insert(
            "OEBPS/fig1.png",
            "image/svg+xml",
            SVG_A.to_vec(),
        );
        project
            .image_overrides
            .insert(AssetId("OEBPS/fig1.png".into()), ImageSpec::default());

        let mut session = session_from_project(&project);

        let exported = session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("House Trade Style".into()),
                description: Some("Quarto house style".into()),
                include_direction: false,
            })
            .expect("export preset");

        assert_eq!(exported.name, "House Trade Style");
        assert!(exported.bytes > 50);
        // Book-specific strings/fields must never leak into the serialized preset.
        for forbidden in [
            "Private Book Title",
            "Private Subtitle",
            "Private Author",
            "Finis",
            "Private colophon",
            "pages/title.svg",
            "pages/end.svg",
            "chapter_overrides",
            "keep_with_next_blocks",
            "added_pages",
            "image_overrides",
            "page_range",
            "custom_signatures",
            "source_rotation",
            "node_ids",
            "\"direction\"",
        ] {
            assert!(
                !exported.preset_json.contains(forbidden),
                "exported preset must scrub {forbidden}: {}",
                exported.preset_json
            );
        }

        let parsed: CraftPreset =
            serde_json::from_str(&exported.preset_json).expect("deserialize preset");
        assert_eq!(parsed.schema_version, PRESET_SCHEMA_VERSION);
        assert!(parsed.direction.is_none());
        assert_eq!(parsed.layout.trim_width_mm, 135.0);
        assert_eq!(parsed.imposition.format, ImpositionFormat::Quarto);
        assert_eq!(parsed.paper_caliper_mm, 0.14);
        assert_eq!(
            parsed.layout.scene_break_asset.as_ref().unwrap().sha256,
            sha256_hex(SVG_A)
        );

        let with_dir = session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("RTL House".into()),
                description: None,
                include_direction: true,
            })
            .expect("export preset with direction");
        let parsed_dir: CraftPreset = serde_json::from_str(&with_dir.preset_json).unwrap();
        assert_eq!(
            parsed_dir.direction,
            Some(PresetDirectionSpec {
                text_direction: TextDirection::Rtl,
                page_direction: PageDirection::Rtl,
            })
        );
    }

    #[test]
    fn inspection_and_apply_name_every_setting_a_book_prints_instead_of_the_preset() {
        use crate::command::{CoreCommand, CoreOutput};

        let preset = |layout: &str| {
            format!(
                r#"{{"schema_version":1,"name":"House","layout":{{{layout}}},"imposition":{{"sheets_per_signature":4}}}}"#
            )
        };
        let silent = preset("");
        let reframing =
            preset(r#""title_page_framing":{"zoom":1.0},"end_page_framing":{"zoom":1.0}"#);
        let art = AssetId("pages/plate.svg".into());
        let zoomed = PageArtworkFraming {
            zoom: 1.5,
            ..Default::default()
        };

        // Each bit gives the last book one setting of its own. The first book has none.
        for (pdf, combinations) in [(false, 64u8), (true, 8)] {
            for bits in 0..combinations {
                let on = |bit: u8| bits & (1 << bit) != 0;
                let mut project = if pdf {
                    make_pdf_session().project().unwrap().clone()
                } else {
                    make_two_volume_project()
                };
                project
                    .custom_assets
                    .insert(&art.0, "image/svg+xml", SVG_A.to_vec());
                let book = project.volumes.last_mut().unwrap();
                let target = book.id;
                book.imposition.custom_signatures = on(0).then(|| vec![2, 2]);
                book.imposition.page_range = on(1).then(|| "1-2".to_string());
                if on(2) {
                    book.imposition.source_rotation = SourceRotation::Cw90;
                }
                let layout = &mut book.layout;
                layout.title_page_asset = on(3).then(|| art.clone());
                if on(3) {
                    layout.title_page_framing = zoomed.clone();
                }
                if on(4) {
                    layout.divider_page_assets.insert(NodeId(3), art.clone());
                    layout
                        .divider_page_framings
                        .insert(NodeId(3), zoomed.clone());
                }
                if on(5) {
                    layout.added_pages.push(AddedPage {
                        id: "ded1".into(),
                        kind: AddedPageKind::Dedication,
                        position: AddedPagePosition::AfterTitle,
                        starts_on: AddedPageStart::Recto,
                        name: "For Readers".into(),
                        heading: None,
                        text: None,
                        source: None,
                        asset_id: Some(art.clone()),
                        framing: zoomed.clone(),
                        list_in_contents: false,
                        enabled: true,
                    });
                }
                let mut session = session_from_project(&project);

                for (json, reframes) in [(&silent, false), (&reframing, true)] {
                    let case = format!("pdf={pdf} bits={bits:06b} reframes={reframes}");
                    let kept = PresetKeptSettings {
                        volume_id: target,
                        custom_signatures: on(0).then(|| vec![2, 2]),
                        page_range: on(1).then(|| "1-2".into()),
                        source_rotation: (pdf && on(2)).then_some(SourceRotation::Cw90),
                        artwork_framing: on(4) || on(5) || (on(3) && !reframes),
                        printer_calibration: false,
                    };
                    let any = on(0) || on(1) || (pdf && on(2)) || kept.artwork_framing;
                    let kept: Vec<_> = any.then_some(kept).into_iter().collect();

                    let CoreOutput::PresetInspected(inspected) = session
                        .execute(CoreCommand::InspectPreset(InspectPresetArgs {
                            preset_json: json.clone(),
                        }))
                        .unwrap()
                    else {
                        panic!("inspect_preset returned another output");
                    };
                    assert_eq!(inspected.kept, kept, "inspect {case}");

                    let applied = session
                        .apply_preset(&ApplyPresetArgs {
                            preset_json: json.clone(),
                            volume_id: None,
                            apply_direction: false,
                        })
                        .unwrap();
                    assert_eq!(applied.kept, kept, "apply {case}");
                    let book = session.project().unwrap().volume(target).unwrap();
                    // A range changes how many pages print, so it is left out of the sheet count.
                    let imposition = ImpositionSpec {
                        page_range: None,
                        ..book.imposition.clone()
                    };
                    let plan = crate::impose::plan_signatures_for_document(64, &imposition);
                    assert_eq!(
                        plan.sheets_per_sig[0],
                        if on(0) { 2 } else { 4 },
                        "printed signature, {case}"
                    );
                    if !pdf && on(3) {
                        assert_eq!(
                            book.layout.title_page_framing == zoomed,
                            !reframes,
                            "printed framing, {case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn apply_preset_rejects_empty_zero_version_oversized_and_invalid_values_without_mutating() {
        let mut session = session_from_project(&make_literary_project("Guard Target", 2));
        let ver_before = session.state_version();

        for bad in [
            "{}",
            r#"{"schema_version": 0, "name": "Zero"}"#,
            "not json at all",
            r#"{"schema_version":1,"imposition":{"format":"octavo","format":"folio"}}"#,
            r#"{"schema_version": 1, "name": "Bad Trim", "layout": {"trim_width_mm": 5.0}}"#,
            r#"{"schema_version": 1, "name": "Bad Caliper", "paper_caliper_mm": 9.9}"#,
        ] {
            let err = session
                .apply_preset(&ApplyPresetArgs {
                    preset_json: bad.into(),
                    volume_id: None,
                    apply_direction: false,
                })
                .expect_err("invalid preset must be rejected");
            assert_eq!(
                err.code(),
                crate::error::ErrorCode::InvalidInput,
                "expected InvalidInput for {bad}, got {err:?}"
            );
        }

        // Oversized (> 256 KiB) JSON must be rejected before parsing.
        let huge = format!(
            r#"{{"schema_version":1,"name":"{}"}}"#,
            "A".repeat(MAX_PRESET_JSON_BYTES + 16)
        );
        let huge_err = session
            .apply_preset(&ApplyPresetArgs {
                preset_json: huge,
                volume_id: None,
                apply_direction: false,
            })
            .expect_err("oversized preset must fail");
        assert!(matches!(huge_err, SessionError::InvalidInput(_)));

        assert_eq!(session.state_version(), ver_before);
        assert_eq!(session.undo_depth(), 0);
    }

    /// A preset carries a whole recipe: an imposition field the file leaves out takes the
    /// default, as `flip_edge` does in a file written before it changed, not the book's value.
    #[test]
    fn an_old_preset_without_a_flip_edge_applies_the_default_like_any_absent_field() {
        use crate::session::ImpositionPatch;

        let mut session = session_from_project(&make_literary_project("Old Preset", 2));
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    flip_edge: Some(FlipEdge::ShortEdge),
                    duplex_mode: Some(DuplexMode::ManualDuplex),
                    ..Default::default()
                },
            )
            .unwrap();
        session
            .apply_preset(&ApplyPresetArgs {
                preset_json:
                    r#"{"schema_version":1,"name":"Old","imposition":{"format":"quarto"}}"#.into(),
                volume_id: Some(1),
                apply_direction: false,
            })
            .unwrap();
        let imp = &session.project().unwrap().volumes[0].imposition;
        let defaults = ImpositionSpec::default();
        assert_eq!(imp.format, ImpositionFormat::Quarto);
        assert_eq!(imp.duplex_mode, defaults.duplex_mode);
        assert_eq!(imp.flip_edge, defaults.flip_edge);
        assert_eq!(imp.flip_edge, FlipEdge::LongEdge);
    }

    #[test]
    fn presets_without_applicable_settings_preserve_calibration_and_history() {
        use crate::session::ImpositionPatch;
        use serde_json::json;

        for mut session in [
            make_pdf_session(),
            session_from_project(&make_two_volume_project()),
        ] {
            let is_pdf = session.project().unwrap().is_pdf();
            for offset in [1.25, -0.75] {
                session
                    .set_imposition(
                        1,
                        ImpositionPatch {
                            format: Some(ImpositionFormat::Octavo),
                            back_offset_x_mm: Some(offset),
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            session.undo().unwrap();
            let volumes = session.project().unwrap().volumes.clone();
            let version = session.state_version();
            let mut inputs = vec![
                json!({}),
                json!({"name":"Ink", "swatches":["black"]}),
                json!({"layout":{}, "toc":{}, "imposition":{}}),
                json!({"imposition":{"paper":"A4", "page_range":"1-2"}}),
                json!({"imposition":{"sewing_marks":{"spacing":12}}}),
                json!({"layout":{"accent_targets":{}, "chapter_heading_font":null}}),
                json!({"layout":{"scene_break_asset":{"file":"unused.svg"}}}),
                json!({"layout":{"font_family":"  "}, "toc":{"pages":[]}}),
                json!({"direction":{"page_direction":"rtl"}}),
            ];
            if is_pdf {
                inputs.push(json!({"layout":{"trim_width_mm":130}, "toc":{"enabled":true}}));
            }
            for mut input in inputs {
                input["schema_version"] = json!(1);
                let preset_json = input.to_string();
                let err = inspect_craft_preset(&preset_json, is_pdf).unwrap_err();
                assert_eq!(err.code(), crate::error::ErrorCode::InvalidInput);
                for apply_direction in [false, true] {
                    let err = session
                        .apply_preset(&ApplyPresetArgs {
                            preset_json: preset_json.clone(),
                            volume_id: None,
                            apply_direction,
                        })
                        .unwrap_err();
                    assert_eq!(err.code(), crate::error::ErrorCode::InvalidInput);
                    assert_eq!(session.project().unwrap().volumes, volumes);
                    assert_eq!(session.state_version(), version);
                    assert_eq!((session.undo_depth(), session.redo_depth()), (1, 1));
                }
            }
        }
    }

    #[test]
    fn sparse_presets_recognize_explicit_defaults_and_legacy_fields() {
        use serde_json::json;

        for (section, settings) in [
            (
                "layout",
                serde_json::to_value(PresetLayoutSpec::default()).unwrap(),
            ),
            (
                "toc",
                serde_json::to_value(PresetTocConfig::default()).unwrap(),
            ),
            (
                "imposition",
                serde_json::to_value(PresetImpositionSpec::default()).unwrap(),
            ),
        ] {
            for (field, value) in settings.as_object().unwrap() {
                let raw = json!({"schema_version":1, section:{field:value}}).to_string();
                inspect_craft_preset(&raw, false).unwrap_or_else(|e| panic!("{raw}: {e}"));
                assert_eq!(
                    inspect_craft_preset(&raw, true).is_ok(),
                    section == "imposition",
                    "{raw}"
                );
            }
        }
        let alias = r#"{"schema_version":1,"layout":{"code_font_family":"Courier"}}"#;
        let preset = inspect_craft_preset(alias, false).unwrap().preset;
        assert_eq!(preset.layout.monospace_font.as_deref(), Some("Courier"));
        for direction in [
            json!({}),
            json!({"unknown":1}),
            json!({"text_direction":"rtl"}),
            json!({"text_direction":"rtl", "page_direction":"future"}),
        ] {
            let json = json!({"schema_version":2, "direction":direction, "paper_caliper_mm":0.13});
            let preset = inspect_craft_preset(&json.to_string(), true)
                .unwrap()
                .preset;
            assert_eq!(preset.direction, None);
            assert_eq!(preset.paper_caliper_mm, 0.13);
        }
    }

    #[test]
    fn inspection_and_application_validate_the_same_settings_for_each_source() {
        use serde_json::json;

        for mut session in [
            make_pdf_session(),
            session_from_project(&make_literary_project("Target", 2)),
        ] {
            let pdf = session.project().unwrap().is_pdf();
            for (invalid, ignored_on_pdf) in [
                (json!({"paper_caliper_mm": 3.0}), false),
                (json!({"imposition":{"sheet_width_mm": 1}}), false),
                (json!({"imposition":{"back_offset_x_mm": -26}}), false),
                (json!({"imposition":{"print_offset_y_mm": 5.5}}), false),
                (
                    json!({"imposition":{"sewing_marks":{"stations": 0}}}),
                    false,
                ),
                (json!({"toc":{"depth": 77}}), true),
                (json!({"layout":{"trim_height_mm": 3}}), true),
                (
                    json!({
                        "layout":{"page_size":"fit_sheet"},
                        "imposition":{
                            "format":"sextodecimo",
                            "sheet_width_mm":100,
                            "sheet_height_mm":100
                        }
                    }),
                    true,
                ),
                (json!({"layout":{"font_size_pt":14, "leading_pt":8}}), true),
                (json!({"layout":{"accent_color":"blue"}}), true),
                (json!({"layout":{"title_page_framing":{"zoom":0}}}), true),
                (
                    json!({"layout":{"drop_cap":{"mode":"typographic","lines":0}}}),
                    true,
                ),
            ] {
                let mut raw = json!({"schema_version":1,"imposition":{"format":"octavo"}});
                raw.as_object_mut()
                    .unwrap()
                    .extend(invalid.as_object().unwrap().clone());
                let preset_json = raw.to_string();
                let preview = inspect_craft_preset(&preset_json, pdf);
                let apply = session.apply_preset(&ApplyPresetArgs {
                    preset_json,
                    volume_id: None,
                    apply_direction: false,
                });
                if pdf && ignored_on_pdf {
                    assert!(preview.is_ok(), "{raw}");
                    assert!(apply.unwrap().pdf_imposition_only);
                } else {
                    let expected = preview.unwrap_err();
                    let actual = apply.unwrap_err();
                    assert_eq!(actual.code(), expected.code(), "{raw}");
                    assert_eq!(actual.to_string(), expected.to_string(), "{raw}");
                }
            }
        }
    }

    #[test]
    fn inspected_text_and_color_match_the_applied_recipe() {
        use serde_json::json;

        let mut session = session_from_project(&make_literary_project("Target", 2));
        for family in ["  ", "  Quire Test Face  "] {
            let preset_json = json!({
                "schema_version":1,
                "name":"  Print Job  ",
                "layout":{
                    "font_family":family,
                    "code_font_family":"  Mono Face  ",
                    "chapter_heading_font":"   ",
                    "chapter_label_text":"  Book  ",
                    "accent_color":"  #8b2626  ",
                    "drop_cap":{"mode":"typographic","font_family":"  Letter Face  "}
                }
            })
            .to_string();
            let inspected = inspect_craft_preset(&preset_json, false).unwrap().preset;
            let applied = session
                .apply_preset(&ApplyPresetArgs {
                    preset_json,
                    volume_id: None,
                    apply_direction: false,
                })
                .unwrap();
            let layout = session.get_volume_settings(1).unwrap().layout;
            assert_eq!(inspected.name, applied.preset_name);
            assert_eq!(inspected.name, "Print Job");
            assert_eq!(inspected.layout.font_family, layout.font_family);
            assert_eq!(inspected.layout.chapter_heading_font, None);
            assert_eq!(inspected.layout.monospace_font, layout.monospace_font);
            assert_eq!(
                inspected.layout.chapter_label_text,
                layout.chapter_label_text
            );
            assert_eq!(inspected.layout.accent_color, layout.accent_color);
            assert_eq!(inspected.layout.accent_color.as_deref(), Some("#8B2626"));
            let PresetDropCapSpec::Typographic { font_family, .. } = inspected.layout.drop_cap
            else {
                panic!("expected a typographic drop cap");
            };
            assert_eq!(font_family.as_deref(), Some("Letter Face"));
        }
    }

    #[test]
    fn optional_fonts_round_trip_through_presets_normalized_and_flagged_when_unloaded() {
        type Field = fn(&mut LayoutSpec) -> &mut Option<String>;
        let fields: [(&str, Field); 2] = [
            ("chapter_heading_font", |l| &mut l.chapter_heading_font),
            ("monospace_font", |l| &mut l.monospace_font),
        ];
        for (name, field) in fields {
            for (stored, applied) in [
                (Some("  Unloaded Face  "), Some("Unloaded Face")),
                (Some("   "), None),
                (None, None),
            ] {
                let mut src = make_literary_project("Source", 1);
                *field(&mut src.volumes[0].layout) = stored.map(str::to_string);
                let exported = session_from_project(&src)
                    .export_preset(&ExportPresetArgs::default())
                    .expect("export preset");
                let mut dst = session_from_project(&make_literary_project("Dest", 1));
                let result = dst
                    .apply_preset(&ApplyPresetArgs {
                        preset_json: exported.preset_json,
                        volume_id: None,
                        apply_direction: false,
                    })
                    .expect("apply preset");
                let mut layout = dst.get_volume_settings(1).unwrap().layout;
                assert_eq!(field(&mut layout).as_deref(), applied, "{name} {stored:?}");
                let warned = result.structured_warnings.iter().any(|w| matches!(
                    &w.detail,
                    Some(WarningDetail::PresetFontNotLoaded { font_family }) if font_family == "Unloaded Face"
                ));
                assert_eq!(warned, applied.is_some(), "{name} {stored:?}");
            }
        }
    }

    /// Every craft setting a preset carries survives export and apply unchanged, and a preset
    /// written before `monospace_font` existed still sets it through `code_font_family`.
    #[test]
    fn craft_settings_round_trip_through_presets_and_legacy_monospace_name_applies() {
        use crate::model::{
            AccentTargets, ChapterHeadingOrnamentPosition, ChapterLabelMode, OpeningLeadIn,
            OpeningLeadInStyle, PageNumberPosition, PageNumberStart, RunningHeadRecto, TextCase,
        };
        let craft = |l: &LayoutSpec| {
            serde_json::json!([
                l.monospace_font,
                l.chapter_title_size_pt,
                l.chapter_title_case,
                l.chapter_title_tracking_em,
                l.accent_color,
                l.accent_targets,
                l.chapter_label_mode,
                l.chapter_label_text,
                l.opening_lead_in,
                l.opening_lead_in_words,
                l.opening_lead_in_style,
                l.chapter_ornament_gap_mm,
                l.chapter_after_space_mm,
                l.chapter_heading_ornament_position,
                l.chapter_heading_ornament_opacity,
                l.title_page_ornament,
                l.divider_ornament,
                l.end_page_ornament,
                l.page_number_position,
                l.page_number_size_pt,
                l.page_number_start,
                l.running_head_size_pt,
                l.running_head_case,
                l.running_head_italic,
                l.running_head_tracking_em,
                l.running_head_recto,
            ])
        };
        let mut src = make_literary_project("Source", 1);
        let l = &mut src.volumes[0].layout;
        l.monospace_font = Some("Liberation Mono".into());
        l.chapter_title_size_pt = 22.5;
        l.chapter_title_case = TextCase::SmallCaps;
        l.chapter_title_tracking_em = 0.12;
        l.accent_color = Some("#8B1A1A".into());
        l.accent_targets = AccentTargets {
            headings: false,
            drop_cap: true,
            rules: false,
            running_head: true,
        };
        l.chapter_label_mode = ChapterLabelMode::LabeledRoman;
        l.chapter_label_text = Some("Liber".into());
        l.opening_lead_in = OpeningLeadIn::FirstLine;
        l.opening_lead_in_words = 7;
        l.opening_lead_in_style = OpeningLeadInStyle::BoldUppercase;
        l.chapter_ornament_gap_mm = 6.0;
        l.chapter_after_space_mm = 14.0;
        l.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Behind;
        l.chapter_heading_ornament_opacity = 0.35;
        for (step, ornament) in [
            &mut l.title_page_ornament,
            &mut l.divider_ornament,
            &mut l.end_page_ornament,
        ]
        .into_iter()
        .enumerate()
        {
            let step = step as f64;
            ornament.position = ChapterHeadingOrnamentPosition::Above;
            ornament.height_mm = 22.0 + step;
            ornament.opacity = 0.6 + step / 10.0;
            ornament.gap_mm = 9.0 + step;
            ornament.show_rule = !ornament.show_rule;
        }
        l.page_number_position = PageNumberPosition::None;
        l.page_number_size_pt = 10.5;
        l.page_number_start = PageNumberStart::FirstChapter;
        l.running_head_size_pt = 9.5;
        l.running_head_case = TextCase::Uppercase;
        l.running_head_italic = false;
        l.running_head_tracking_em = 0.2;
        l.running_head_recto = RunningHeadRecto::PartAndChapter;
        let want = craft(&src.volumes[0].layout);
        assert_ne!(want, craft(&LayoutSpec::default()));

        let exported = session_from_project(&src)
            .export_preset(&ExportPresetArgs::default())
            .expect("export preset")
            .preset_json;
        let legacy = exported.replace("\"monospace_font\"", "\"code_font_family\"");
        assert_ne!(legacy, exported);
        for preset_json in [exported, legacy] {
            let mut dst = session_from_project(&make_literary_project("Dest", 1));
            dst.apply_preset(&ApplyPresetArgs {
                preset_json,
                volume_id: None,
                apply_direction: false,
            })
            .expect("apply preset");
            assert_eq!(craft(&dst.get_volume_settings(1).unwrap().layout), want);
        }
    }

    /// A preset saved before title, divider and end pages had an ornament and a rule setting puts
    /// them at their defaults, like every other setting it does not name. One that names a single
    /// setting takes the others from the defaults of that very page.
    #[test]
    fn a_preset_without_page_ornament_settings_applies_the_defaults_of_each_page() {
        const PAGES: [&str; 3] = [
            "title_page_ornament",
            "divider_ornament",
            "end_page_ornament",
        ];
        let preset: serde_json::Value = serde_json::from_str(
            &session_from_project(&make_literary_project("Source", 1))
                .export_preset(&ExportPresetArgs::default())
                .expect("export preset")
                .preset_json,
        )
        .unwrap();
        for page in PAGES {
            let settings = preset["layout"][page].as_object().unwrap();
            assert!(
                !settings.contains_key("asset"),
                "{page}: an unset picture is left out"
            );
        }
        let mut project = make_literary_project("Dest", 1);
        let l = &mut project.volumes[0].layout;
        for ornament in [
            &mut l.title_page_ornament,
            &mut l.divider_ornament,
            &mut l.end_page_ornament,
        ] {
            ornament.position = ChapterHeadingOrnamentPosition::Behind;
            ornament.height_mm = 30.0;
            ornament.opacity = 0.2;
            ornament.gap_mm = 12.0;
            ornament.show_rule = !ornament.show_rule;
        }
        for given in [None, Some(serde_json::json!({ "height_mm": 21.0 }))] {
            let mut preset = preset.clone();
            let layout = preset["layout"].as_object_mut().unwrap();
            for page in PAGES {
                match &given {
                    Some(settings) => layout.insert(page.into(), settings.clone()),
                    None => layout.remove(page),
                };
            }
            let mut session = session_from_project(&project);
            session
                .apply_preset(&ApplyPresetArgs {
                    preset_json: preset.to_string(),
                    volume_id: None,
                    apply_direction: false,
                })
                .expect("apply preset");
            let applied = session.get_volume_settings(1).unwrap().layout;
            let mut want = LayoutSpec::default();
            if given.is_some() {
                want.title_page_ornament.height_mm = 21.0;
                want.divider_ornament.height_mm = 21.0;
                want.end_page_ornament.height_mm = 21.0;
            }
            assert_eq!(applied.title_page_ornament, want.title_page_ornament);
            assert_eq!(applied.divider_ornament, want.divider_ornament);
            assert_eq!(applied.end_page_ornament, want.end_page_ornament);
        }
    }

    /// A preset from a newer Quire loads whichever of its objects gained a field: every object in
    /// an exported preset, nested ones included, accepts a key this version does not know.
    #[test]
    fn every_object_in_a_preset_accepts_an_unknown_field() {
        fn object_paths(
            value: &serde_json::Value,
            path: &mut Vec<String>,
            out: &mut Vec<Vec<String>>,
        ) {
            if let serde_json::Value::Object(map) = value {
                out.push(path.clone());
                for (key, child) in map {
                    path.push(key.clone());
                    object_paths(child, path, out);
                    path.pop();
                }
            }
        }
        let mut src = make_literary_project("Source", 1);
        let l = &mut src.volumes[0].layout;
        l.accent_color = Some("#8B1A1A".into());
        l.accent_targets.running_head = true;
        let exported = session_from_project(&src)
            .export_preset(&ExportPresetArgs {
                include_direction: true,
                ..ExportPresetArgs::default()
            })
            .expect("export preset")
            .preset_json;
        let preset: serde_json::Value = serde_json::from_str(&exported).unwrap();
        let mut paths = Vec::new();
        object_paths(&preset, &mut Vec::new(), &mut paths);
        assert!(
            paths
                .iter()
                .any(|p| p.last().is_some_and(|k| k == "accent_targets"))
        );
        for path in paths {
            let mut future = preset.clone();
            let mut node = &mut future;
            for key in &path {
                node = &mut node[key.as_str()];
            }
            node.as_object_mut()
                .unwrap()
                .insert("future_field".into(), serde_json::Value::Bool(true));
            let mut dst = session_from_project(&make_literary_project("Dest", 1));
            dst.apply_preset(&ApplyPresetArgs {
                preset_json: future.to_string(),
                volume_id: None,
                apply_direction: false,
            })
            .unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let applied = dst.get_volume_settings(1).unwrap().layout;
            assert!(applied.accent_targets.running_head, "{path:?}");
        }
    }

    #[test]
    fn apply_preset_handles_forward_compat_assets_fonts_direction_and_single_undo() {
        // 1. Export a preset with custom assets, missing font, and LTR direction.
        let mut src_project = make_literary_project("Source", 1);
        src_project
            .custom_assets
            .insert("ornaments/exact.svg", "image/svg+xml", SVG_A.to_vec());
        src_project.custom_assets.insert(
            "ornaments/relocated.svg",
            "image/svg+xml",
            SVG_B.to_vec(),
        );
        src_project
            .custom_assets
            .insert("initials/A.svg", "image/svg+xml", SVG_C.to_vec());
        src_project
            .custom_assets
            .insert("initials/B.svg", "image/svg+xml", SVG_A.to_vec());

        let sv = &mut src_project.volumes[0];
        sv.layout.trim_width_mm = 140.0;
        sv.layout.page_size = PageSizeMode::Fixed;
        sv.layout.font_family = "Uninstalled House Serif".into();
        sv.layout.font_size_pt = 11.2;
        sv.layout.scene_break_asset = Some(AssetId("ornaments/exact.svg".into()));
        sv.layout.chapter_heading_ornament_asset = Some(AssetId("ornaments/relocated.svg".into()));
        sv.layout.title_page_ornament.asset = Some(AssetId("ornaments/relocated.svg".into()));
        sv.layout.divider_ornament.asset = Some(AssetId("ornaments/relocated.svg".into()));
        sv.layout.end_page_ornament.asset = Some(AssetId("ornaments/exact.svg".into()));
        let mut woodcut = BTreeMap::new();
        woodcut.insert('A', AssetId("initials/A.svg".into()));
        woodcut.insert('B', AssetId("initials/B.svg".into()));
        sv.layout.drop_cap = DropCapStyle::WoodcutImages {
            assets_by_letter: woodcut,
            lines: 3,
            gap_mm: 2.0,
        };
        sv.layout.text_direction = TextDirection::Ltr;
        sv.layout.page_direction = PageDirection::Ltr;
        sv.imposition.format = ImpositionFormat::Quarto;
        sv.imposition.sheets_per_signature = 5;
        sv.paper_caliper_mm = 0.13;

        let mut src_session = session_from_project(&src_project);
        let exported = src_session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("Future House".into()),
                description: None,
                include_direction: true,
            })
            .expect("export preset");

        // Bump schema_version to 99 and inject unknown future fields to prove forward compatibility.
        let mut future_json =
            exported
                .preset_json
                .replacen("\"schema_version\": 1", "\"schema_version\": 99", 1);
        let insert_pos = future_json.rfind('}').unwrap();
        future_json.insert_str(
            insert_pos,
            ",\n  \"future_top_level_knob\": {\"enabled\": true}\n",
        );

        // 2. Build a 2-volume RTL destination book with:
        //    - `ornaments/exact.svg` matching SHA-256 (exact ID hit)
        //    - `ornaments/moved-copy.svg` carrying SVG_B bytes (SHA-256 relocation hit!)
        //    - `initials/A.svg` carrying WRONG bytes (hash mismatch -> refused!)
        //    - `initials/B.svg` absent (not loaded -> cleared!)
        //    Wait: `ornaments/exact.svg` already holds SVG_A bytes, so to test missing asset cleanly
        //    we give `initials/B.svg` its own unique bytes in the preset JSON instead.
        let future_json = future_json.replace(
            &format!("\"asset_id\": \"initials/B.svg\",\n          \"sha256\": \"{}\"", sha256_hex(SVG_A)),
            "\"asset_id\": \"initials/B.svg\",\n          \"sha256\": \"0000000000000000000000000000000000000000000000000000000000000000\"",
        );

        let mut dst_project = make_two_volume_project();
        for vol in &mut dst_project.volumes {
            vol.layout.text_direction = TextDirection::Rtl;
            vol.layout.page_direction = PageDirection::Rtl;
            vol.imposition.page_direction = PageDirection::Rtl;
        }
        dst_project
            .custom_assets
            .insert("ornaments/exact.svg", "image/svg+xml", SVG_A.to_vec());
        dst_project.custom_assets.insert(
            "ornaments/moved-copy.svg",
            "image/svg+xml",
            SVG_B.to_vec(),
        );
        // Same ID `initials/A.svg`, different bytes -> hash mismatch refusal (and SVG_C is nowhere).
        dst_project.custom_assets.insert(
            "initials/A.svg",
            "image/svg+xml",
            b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>".to_vec(),
        );

        let mut dst_session = session_from_project(&dst_project);

        // Apply to ALL volumes with apply_direction = false -> RTL direction MUST survive!
        let applied = dst_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: future_json.clone(),
                volume_id: None,
                apply_direction: false,
            })
            .expect("apply forward-compatible preset");

        assert_eq!(applied.volumes_updated, vec![1, 2]);
        assert!(!applied.direction_applied);
        assert!(!applied.pdf_imposition_only);
        assert!(applied.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(WarningDetail::PresetNewerVersion {
                schema_version: 99,
                supported_version: PRESET_SCHEMA_VERSION
            })
        )));
        assert!(applied.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::PresetFontNotLoaded { font_family }) if font_family == "Uninstalled House Serif"
        )));
        assert!(applied.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::PresetAssetHashMismatch { asset_id, .. }) if asset_id == "initials/A.svg"
        )));
        assert!(applied.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::PresetAssetNotLoaded { asset_id, .. }) if asset_id == "initials/B.svg"
        )));

        for vol_id in [1, 2] {
            let view = dst_session.get_volume_settings(vol_id).unwrap();
            assert_eq!(view.layout.trim_width_mm, 140.0);
            assert_eq!(view.layout.font_family, "Uninstalled House Serif");
            assert_eq!(
                view.layout.scene_break_asset,
                Some(AssetId("ornaments/exact.svg".into()))
            );
            assert_eq!(
                view.layout.chapter_heading_ornament_asset,
                Some(AssetId("ornaments/moved-copy.svg".into()))
            );
            assert_eq!(
                [
                    &view.layout.title_page_ornament,
                    &view.layout.divider_ornament,
                    &view.layout.end_page_ornament,
                ]
                .map(|ornament| ornament.asset.as_ref().map(|id| id.0.as_str())),
                [
                    Some("ornaments/moved-copy.svg"),
                    Some("ornaments/moved-copy.svg"),
                    Some("ornaments/exact.svg"),
                ]
            );
            // Both woodcut letters failed binding (A hash mismatch, B not loaded) -> None.
            assert!(matches!(view.layout.drop_cap, DropCapStyle::None));
            // RTL direction preserved!
            assert_eq!(view.layout.text_direction, TextDirection::Rtl);
            assert_eq!(view.layout.page_direction, PageDirection::Rtl);
            assert_eq!(view.imposition.page_direction, PageDirection::Rtl);
            assert_eq!(view.imposition.format, ImpositionFormat::Quarto);
            assert_eq!(view.paper_caliper_mm, 0.13);
        }

        // Single undo step reverts BOTH volumes back to defaults!
        assert_eq!(dst_session.undo_depth(), 1);
        let undone = dst_session.undo().expect("undo multi-volume preset apply");
        assert_eq!(undone.reverted_action, "apply_preset");
        for vol_id in [1, 2] {
            let view = dst_session.get_volume_settings(vol_id).unwrap();
            assert_eq!(
                view.layout.trim_width_mm,
                LayoutSpec::default().trim_width_mm
            );
            assert_eq!(view.imposition.format, ImpositionFormat::Folio);
        }

        // Opt-in apply_direction = true updates LTR direction on volume 1 only.
        let applied_dir = dst_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: future_json,
                volume_id: Some(1),
                apply_direction: true,
            })
            .expect("apply preset with opt-in direction");
        assert_eq!(applied_dir.volumes_updated, vec![1]);
        assert!(applied_dir.direction_applied);
        let v1 = dst_session.get_volume_settings(1).unwrap();
        let v2 = dst_session.get_volume_settings(2).unwrap();
        assert_eq!(v1.layout.text_direction, TextDirection::Ltr);
        assert_eq!(v1.layout.page_direction, PageDirection::Ltr);
        assert_eq!(v1.imposition.page_direction, PageDirection::Ltr);
        // Volume 2 remained untouched!
        assert_eq!(v2.layout.page_direction, PageDirection::Rtl);
    }

    #[test]
    fn apply_preset_on_pdf_project_updates_imposition_and_caliper_only() {
        let mut src_project = make_literary_project("Typo Source", 1);
        src_project.volumes[0].layout.trim_width_mm = 120.0;
        src_project.volumes[0].layout.font_family = "Missing Font".into();
        src_project.volumes[0].imposition.format = ImpositionFormat::Octavo;
        src_project.volumes[0].imposition.sheets_per_signature = 6;
        src_project.volumes[0].paper_caliper_mm = 0.15;

        let mut src_session = session_from_project(&src_project);
        let exported = src_session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("Octavo Press".into()),
                description: None,
                include_direction: true,
            })
            .expect("export preset");

        let mut pdf_session = make_pdf_session();
        // Set RTL direction, page_range, & source_rotation on PDF project to verify all survive preset apply.
        pdf_session
            .set_imposition(
                1,
                crate::session::ImpositionPatch {
                    page_direction: Some(PageDirection::Rtl),
                    page_range: Some(Some("1".into())),
                    source_rotation: Some(crate::model::SourceRotation::Cw90),
                    ..Default::default()
                },
            )
            .expect("configure pdf imposition");

        let applied = pdf_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: exported.preset_json,
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect("apply preset to PDF project");

        assert!(applied.pdf_imposition_only);
        assert!(!applied.direction_applied);
        assert!(
            applied
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::PresetPdfTypographySkipped)))
        );
        // Missing font warning should NOT fire on PDF because typography is skipped.
        assert!(
            !applied
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::PresetFontNotLoaded { .. })))
        );

        let view = pdf_session.get_volume_settings(1).unwrap();
        assert_eq!(view.imposition.format, ImpositionFormat::Octavo);
        assert_eq!(view.imposition.sheets_per_signature, 6);
        assert_eq!(view.paper_caliper_mm, 0.15);
        assert_eq!(
            view.imposition.source_rotation,
            crate::model::SourceRotation::Cw90
        );
        assert_eq!(view.imposition.page_direction, PageDirection::Rtl);
        assert_eq!(view.layout.page_direction, PageDirection::Rtl);
        assert_eq!(view.imposition.page_range.as_deref(), Some("1"));
    }

    #[test]
    fn pdf_preset_binding_keeps_spreads_and_sheets_in_sync_through_history() {
        for (from, to) in [
            (PageDirection::Ltr, PageDirection::Rtl),
            (PageDirection::Rtl, PageDirection::Ltr),
        ] {
            let mut session = make_pdf_session();
            session
                .set_imposition(
                    1,
                    crate::session::ImpositionPatch {
                        page_direction: Some(from),
                        ..Default::default()
                    },
                )
                .unwrap();
            let layout = session.get_volume_settings(1).unwrap().layout;
            let preset = CraftPreset {
                schema_version: PRESET_SCHEMA_VERSION,
                direction: Some(PresetDirectionSpec {
                    page_direction: to,
                    text_direction: TextDirection::Rtl,
                }),
                ..Default::default()
            };
            let applied = session
                .apply_preset(&ApplyPresetArgs {
                    preset_json: serde_json::to_string(&preset).unwrap(),
                    volume_id: Some(1),
                    apply_direction: true,
                })
                .unwrap();
            assert!(applied.direction_applied);

            let check = |session: &QuireSession, page_direction| {
                let view = session.get_volume_settings(1).unwrap();
                assert_eq!(view.imposition.page_direction, page_direction);
                assert_eq!(
                    view.layout,
                    LayoutSpec {
                        page_direction,
                        ..layout.clone()
                    }
                );
            };
            check(&session, to);
            session.undo().unwrap();
            check(&session, from);
            session.redo().unwrap();
            check(&session, to);
            check(&session_from_project(session.project().unwrap()), to);
        }
    }

    #[test]
    fn applying_the_current_settings_as_a_preset_keeps_history_and_state_version() {
        let literary_session = || {
            let mut project = make_two_volume_project();
            for vol in &mut project.volumes {
                vol.layout.trim_width_mm = 140.0;
                vol.layout.page_size = PageSizeMode::Fixed;
                vol.layout.text_direction = TextDirection::Rtl;
                vol.layout.page_direction = PageDirection::Rtl;
                vol.imposition.page_direction = PageDirection::Rtl;
                vol.imposition.format = ImpositionFormat::Quarto;
                vol.paper_caliper_mm = 0.12;
            }
            session_from_project(&project)
        };
        let sessions: [(&str, &dyn Fn() -> QuireSession); 2] =
            [("literary", &literary_session), ("pdf", &make_pdf_session)];

        for (label, make_session) in sessions {
            for target in [None, Some(1), Some(2)] {
                for include_direction in [false, true] {
                    for apply_direction in [false, true] {
                        let mut session = make_session();
                        if target.is_some_and(|id| session.get_volume_settings(id).is_err()) {
                            continue;
                        }
                        let case = format!(
                            "{label} target={target:?} include_direction={include_direction} apply_direction={apply_direction}"
                        );
                        // One undone edit leaves a redo entry that a no-op must not clear.
                        session
                            .set_imposition(
                                1,
                                crate::session::ImpositionPatch {
                                    creep_mm: Some(0.3),
                                    ..Default::default()
                                },
                            )
                            .expect("seed edit");
                        session.undo().expect("undo seed edit");

                        let exported = session
                            .export_preset(&ExportPresetArgs {
                                volume_id: target,
                                name: None,
                                description: None,
                                include_direction,
                            })
                            .expect("export current settings");
                        let before_settings: Vec<_> = [1, 2]
                            .into_iter()
                            .filter_map(|id| session.get_volume_settings(id).ok())
                            .map(|v| serde_json::to_string(&v).unwrap())
                            .collect();
                        let undo_before = session.undo_depth();
                        let redo_before = session.redo_depth();
                        let version_before = session.state_version();

                        let applied = session
                            .apply_preset(&ApplyPresetArgs {
                                preset_json: exported.preset_json,
                                volume_id: target,
                                apply_direction,
                            })
                            .unwrap_or_else(|e| panic!("{case}: apply failed: {e}"));

                        assert!(applied.volumes_updated.is_empty(), "{case}");
                        assert_eq!(applied.state_version, version_before, "{case}");
                        assert_eq!(session.state_version(), version_before, "{case}");
                        assert_eq!(session.undo_depth(), undo_before, "{case}");
                        assert_eq!(session.redo_depth(), redo_before, "{case}");
                        assert_eq!(redo_before, 1, "{case}");
                        let after_settings: Vec<_> = [1, 2]
                            .into_iter()
                            .filter_map(|id| session.get_volume_settings(id).ok())
                            .map(|v| serde_json::to_string(&v).unwrap())
                            .collect();
                        assert_eq!(after_settings, before_settings, "{case}");
                    }
                }
            }
        }
    }

    #[test]
    fn preset_asset_precedence_shadowing_and_caps() {
        // 1. Export precedence: book-only and book-shadowed assets are NOT exported as portable refs.
        let mut src_project = make_literary_project("Precedence Source", 1);
        src_project
            .custom_assets
            .insert("ornaments/shared.svg", "image/svg+xml", SVG_A.to_vec());
        src_project.work_mut().unwrap().assets.insert(
            "ornaments/shared.svg",
            "image/svg+xml",
            SVG_B.to_vec(),
        );
        src_project.work_mut().unwrap().assets.insert(
            "OEBPS/book-only.svg",
            "image/svg+xml",
            SVG_C.to_vec(),
        );
        src_project.volumes[0].layout.scene_break_asset =
            Some(AssetId("ornaments/shared.svg".into()));
        src_project.volumes[0].layout.chapter_heading_ornament_asset =
            Some(AssetId("OEBPS/book-only.svg".into()));
        src_project.volumes[0].layout.divider_ornament.asset =
            Some(AssetId("OEBPS/book-only.svg".into()));

        let mut src_session = session_from_project(&src_project);
        let exported = src_session
            .export_preset(&ExportPresetArgs::default())
            .expect("export preset");
        let parsed: CraftPreset = serde_json::from_str(&exported.preset_json).unwrap();
        assert!(
            parsed.layout.scene_break_asset.is_none(),
            "custom asset shadowed by work.assets must not export"
        );
        assert!(
            parsed.layout.chapter_heading_ornament_asset.is_none()
                && parsed.layout.divider_ornament.asset.is_none(),
            "book-only work asset must not export"
        );

        // 2. Apply precedence: warn cleanly & refuse binding when matched custom asset is shadowed by work.assets.
        let mut dst_project = make_literary_project("Shadow Target", 1);
        dst_project
            .custom_assets
            .insert("ornaments/fleur.svg", "image/svg+xml", SVG_A.to_vec());
        dst_project.work_mut().unwrap().assets.insert(
            "ornaments/fleur.svg",
            "image/svg+xml",
            SVG_B.to_vec(),
        );
        let mut dst_session = session_from_project(&dst_project);
        let preset_with_fleur = serde_json::to_string(&CraftPreset {
            schema_version: PRESET_SCHEMA_VERSION,
            quire_version: QUIRE_VERSION.into(),
            name: "Shadow Check".into(),
            layout: PresetLayoutSpec {
                scene_break_asset: Some(PresetAssetRef {
                    asset_id: AssetId("ornaments/fleur.svg".into()),
                    sha256: sha256_hex(SVG_A),
                }),
                divider_ornament: PresetPageOrnament::new(
                    &PageOrnamentSpec::divider_default(),
                    Some(PresetAssetRef {
                        asset_id: AssetId("ornaments/fleur.svg".into()),
                        sha256: sha256_hex(SVG_A),
                    }),
                ),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let applied = dst_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: preset_with_fleur,
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect("apply shadowed preset");
        let layout = dst_session.get_volume_settings(1).unwrap().layout;
        assert!(layout.scene_break_asset.is_none() && layout.divider_ornament.asset.is_none());
        for slot in ["scene_break", "divider_ornament"] {
            assert!(
                applied.structured_warnings.iter().any(|w| matches!(
                    &w.detail,
                    Some(WarningDetail::PresetAssetShadowedByBook { asset_id, role })
                        if asset_id == "ornaments/fleur.svg" && role == slot
                )),
                "{slot}"
            );
        }

        // 3. Reject `drop_cap.assets_by_letter` > 256 with InvalidInput.
        let mut too_many = BTreeMap::new();
        for idx in 0..=(MAX_PRESET_DROP_CAP_LETTERS as u32) {
            let ch = char::from_u32(0x0100 + idx).unwrap();
            too_many.insert(
                ch,
                PresetAssetRef {
                    asset_id: AssetId(format!("initials/{idx}.svg")),
                    sha256: sha256_hex(SVG_A),
                },
            );
        }
        let oversized_dc_json = serde_json::to_string(&CraftPreset {
            schema_version: PRESET_SCHEMA_VERSION,
            quire_version: QUIRE_VERSION.into(),
            name: "Too Many Drop Caps".into(),
            layout: PresetLayoutSpec {
                drop_cap: PresetDropCapSpec::WoodcutImages {
                    assets_by_letter: too_many,
                    lines: 3,
                    gap_mm: 2.0,
                },
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let err = dst_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: oversized_dc_json,
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect_err("> 256 woodcut drop-cap letters must fail");
        assert!(matches!(err, SessionError::InvalidInput(_)));

        // 4. Cap total preset warnings cleanly (60 missing letters -> 50 + 1 omitted summary).
        let mut sixty_missing = BTreeMap::new();
        for idx in 0..60u32 {
            let ch = char::from_u32(0x0100 + idx).unwrap();
            sixty_missing.insert(
                ch,
                PresetAssetRef {
                    asset_id: AssetId(format!("initials/missing-{idx}.svg")),
                    sha256: "0".repeat(64),
                },
            );
        }
        let capped_warn_json = serde_json::to_string(&CraftPreset {
            schema_version: PRESET_SCHEMA_VERSION,
            quire_version: QUIRE_VERSION.into(),
            name: "Many Warnings".into(),
            layout: PresetLayoutSpec {
                drop_cap: PresetDropCapSpec::WoodcutImages {
                    assets_by_letter: sixty_missing,
                    lines: 3,
                    gap_mm: 2.0,
                },
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
        let capped = dst_session
            .apply_preset(&ApplyPresetArgs {
                preset_json: capped_warn_json,
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect("60 missing drop caps apply cleanly with capped warnings");
        // 60 missing drop-cap letters + 1 unloaded default font = 61 total -> 50 kept + 11 omitted.
        assert_eq!(capped.structured_warnings.len(), MAX_PRESET_WARNINGS + 1);
        assert!(matches!(
            capped
                .structured_warnings
                .last()
                .and_then(|w| w.detail.as_ref()),
            Some(WarningDetail::PresetWarningsOmitted { count: 11 })
        ));
    }

    #[test]
    fn apply_preset_strips_leading_utf8_bom() {
        let mut session = session_from_project(&make_literary_project("BOM Book", 1));
        let exported = session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("BOM Recipe".into()),
                description: None,
                include_direction: false,
            })
            .expect("export preset");
        let bom_json = format!("\u{feff}{}", exported.preset_json);
        let applied = session
            .apply_preset(&ApplyPresetArgs {
                preset_json: bom_json,
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect("UTF-8 BOM preset must apply cleanly");
        assert_eq!(applied.preset_name, "BOM Recipe");
    }

    #[test]
    fn apply_preset_accepts_unknown_future_enum_variants_with_warnings() {
        let mut session = session_from_project(&make_literary_project("Forward Enum Book", 1));
        let exported = session
            .export_preset(&ExportPresetArgs {
                volume_id: Some(1),
                name: Some("Future Craft".into()),
                description: None,
                include_direction: true,
            })
            .expect("export preset");
        let mut val: serde_json::Value =
            serde_json::from_str(&exported.preset_json).expect("parse exported preset");
        val["schema_version"] = serde_json::json!(2);
        val["layout"]["trim_width_mm"] = serde_json::json!(140.0);
        val["layout"]["page_size"] = serde_json::json!("fixed");
        val["layout"]["chapter_title_case"] = serde_json::json!("title_case_v2");
        val["layout"]["opening_lead_in"] = serde_json::json!("first_sentence");
        val["layout"]["running_head_recto"] = serde_json::json!("section_only");
        val["layout"]["drop_cap"] = serde_json::json!({
            "mode": "illuminated_frame",
            "lines": 4
        });
        val["toc"]["style"] = serde_json::json!("editorial_two_col");
        val["imposition"]["format"] = serde_json::json!("duodecimo");
        val["imposition"]["sewing_marks"]["style"] = serde_json::json!("french_link");

        let applied = session
            .apply_preset(&ApplyPresetArgs {
                preset_json: serde_json::to_string(&val).unwrap(),
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect("unknown future enum variants must degrade gracefully with warnings");

        let vs = session.get_volume_settings(1).unwrap();
        assert!((vs.layout.trim_width_mm - 140.0).abs() < 1e-6);
        assert_eq!(vs.layout.chapter_title_case, TextCase::default());
        assert_eq!(vs.layout.opening_lead_in, OpeningLeadIn::default());
        assert_eq!(vs.layout.running_head_recto, RunningHeadRecto::default());
        assert_eq!(vs.layout.drop_cap, DropCapStyle::None);
        assert_eq!(vs.toc.style, TocStyle::default());
        assert_eq!(vs.imposition.format, ImpositionFormat::default());

        let unknown_fields: Vec<&str> = applied
            .structured_warnings
            .iter()
            .filter_map(|w| match &w.detail {
                Some(WarningDetail::PresetUnknownEnumValue { field, .. }) => Some(field.as_str()),
                _ => None,
            })
            .collect();
        for expected in [
            "layout.chapter_title_case",
            "layout.opening_lead_in",
            "layout.running_head_recto",
            "layout.drop_cap.mode",
            "toc.style",
            "imposition.format",
            "imposition.sewing_marks.style",
        ] {
            assert!(
                unknown_fields.contains(&expected),
                "expected warning for {expected}, got {unknown_fields:?}"
            );
        }

        // Wrong JSON type (non-string) on an enum field must still be rejected.
        val["layout"]["chapter_start"] = serde_json::json!(42);
        let err = session
            .apply_preset(&ApplyPresetArgs {
                preset_json: serde_json::to_string(&val).unwrap(),
                volume_id: Some(1),
                apply_direction: false,
            })
            .expect_err("non-string enum value must be rejected");
        assert!(matches!(err, SessionError::InvalidInput(_)));
    }

    #[test]
    fn presets_still_write_the_print_correction_and_older_presets_load_without_it() {
        let source = ImpositionSpec {
            print_offset_x_mm: 1.5,
            print_offset_y_mm: -0.5,
            back_offset_x_mm: 0.75,
            ..Default::default()
        };
        let mut json = serde_json::to_value(PresetImpositionSpec::from(&source)).unwrap();
        assert_eq!(json["print_offset_x_mm"], 1.5, "older readers apply it");
        for key in ["print_offset_x_mm", "print_offset_y_mm"] {
            json.as_object_mut().unwrap().remove(key);
        }
        let older: PresetImpositionSpec = serde_json::from_value(json).unwrap();
        assert_eq!(
            (older.print_offset_x_mm, older.print_offset_y_mm),
            (0.0, 0.0)
        );
        assert_eq!(older.back_offset_x_mm, 0.75);
    }

    /// A preset comes from someone else's printer. It never changes the book's calibration, and
    /// every book with a calibration of its own reports it kept.
    #[test]
    fn a_preset_never_changes_the_printer_calibration_and_reports_it_kept() {
        use crate::command::{CoreCommand, CoreOutput};

        let mut source = session_from_project(&make_two_volume_project());
        source
            .set_imposition(
                1,
                crate::session::ImpositionPatch {
                    print_offset_x_mm: Some(1.5),
                    print_offset_y_mm: Some(-0.5),
                    back_offset_x_mm: Some(0.75),
                    back_offset_y_mm: Some(0.25),
                    printer_checked: Some(true),
                    format: Some(ImpositionFormat::Quarto),
                    ..Default::default()
                },
            )
            .unwrap();
        let preset_json = source
            .export_preset(&ExportPresetArgs::default())
            .unwrap()
            .preset_json;
        for checked in [false, true] {
            for offsets in [[0.0; 4], [-0.25, 0.5, -1.0, 2.0]] {
                let mut project = make_two_volume_project();
                for book in &mut project.volumes {
                    let imp = &mut book.imposition;
                    [
                        imp.print_offset_x_mm,
                        imp.print_offset_y_mm,
                        imp.back_offset_x_mm,
                        imp.back_offset_y_mm,
                    ] = offsets;
                    imp.printer_checked = checked;
                }
                let mut session = session_from_project(&project);
                let before = session.project().unwrap().volumes.clone();
                let case = format!("checked={checked} offsets={offsets:?}");
                let keeps = checked || offsets != [0.0; 4];

                let CoreOutput::PresetInspected(inspected) = session
                    .execute(CoreCommand::InspectPreset(InspectPresetArgs {
                        preset_json: preset_json.clone(),
                    }))
                    .unwrap()
                else {
                    panic!("inspect_preset returned another output");
                };
                let applied = session
                    .apply_preset(&ApplyPresetArgs {
                        preset_json: preset_json.clone(),
                        volume_id: None,
                        apply_direction: false,
                    })
                    .unwrap();
                for kept in [&inspected.kept, &applied.kept] {
                    let calibrated: Vec<_> = kept
                        .iter()
                        .filter(|book| book.printer_calibration)
                        .map(|book| book.volume_id)
                        .collect();
                    let expected: Vec<_> = if keeps {
                        before.iter().map(|book| book.id).collect()
                    } else {
                        Vec::new()
                    };
                    assert_eq!(calibrated, expected, "kept {case}");
                }
                for book in &before {
                    let after = &session
                        .project()
                        .unwrap()
                        .volume(book.id)
                        .unwrap()
                        .imposition;
                    assert_eq!(after.format, ImpositionFormat::Quarto, "applied {case}");
                    let calibration = |imp: &ImpositionSpec| {
                        (
                            [
                                imp.print_offset_x_mm,
                                imp.print_offset_y_mm,
                                imp.back_offset_x_mm,
                                imp.back_offset_y_mm,
                            ],
                            imp.printer_checked,
                        )
                    };
                    assert_eq!(
                        calibration(after),
                        calibration(&book.imposition),
                        "calibration {case}"
                    );
                }
            }
        }
    }
}

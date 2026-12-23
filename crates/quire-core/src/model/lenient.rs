//! Lenient `.quire` archive deserialization for `Work` fields whose wire shape may come from a
//! newer or damaged archive. A value of an unexpected JSON type loads as `None` (and nested
//! content is skipped) instead of failing the whole archive load.
//!
//! Every visitor here streams through `deserialize_any`; none buffers through
//! `serde::__private::de::Content` or builds a `serde_json::Value`, which keeps the internally
//! tagged `WarningDetail::deserialize` out of `quire-wasm`.

use std::marker::PhantomData;

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, de::DeserializeOwned};

use crate::importer::{PreambleDecision, StructureDecision, StructurePolicy, TocResolution};
use crate::warning_classify::{
    ImportSplitRule, StructuredWarning, TypstFontSkipReason, WarningCode, WarningDetail,
};

use super::SourceFormat;

/// `Some(T)` when the stored JSON has a shape `T` accepts, `None` for any other JSON type.
struct Lenient<T>(Option<T>);

trait LenientValue: Sized {
    fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Self>, D::Error>;
}

impl<'de, T: LenientValue> Deserialize<'de> for Lenient<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::read(deserializer).map(Lenient)
    }
}

/// The JSON scalars a lenient leaf can hold. Every scalar type shares this one visitor, so each
/// new leaf type costs a conversion function instead of another visitor in `quire-wasm`.
enum Scalar {
    Bool(bool),
    Uint(u64),
    Str(String),
}

impl Scalar {
    fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Self>, D::Error> {
        deserializer.deserialize_any(AnyVisitor::<Scalar>(PhantomData))
    }
    fn into_str(self) -> Option<String> {
        match self {
            Self::Str(v) => Some(v),
            _ => None,
        }
    }
}

/// Objects and arrays read field by field; every hook defaults to skipping the content.
trait Compound: Sized {
    fn from_bool(_: bool) -> Option<Self> {
        None
    }
    fn from_u64(_: u64) -> Option<Self> {
        None
    }
    fn from_str(_: &str) -> Option<Self> {
        None
    }
    fn from_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<Self>, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn from_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
}

impl Compound for Scalar {
    fn from_bool(v: bool) -> Option<Self> {
        Some(Self::Bool(v))
    }
    fn from_u64(v: u64) -> Option<Self> {
        Some(Self::Uint(v))
    }
    fn from_str(v: &str) -> Option<Self> {
        Some(Self::Str(v.to_owned()))
    }
}

struct AnyVisitor<T>(PhantomData<T>);

impl<'de, T: Compound> Visitor<'de> for AnyVisitor<T> {
    type Value = Option<T>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(T::from_bool(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(T::from_u64(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(u64::try_from(v).ok().and_then(T::from_u64))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(T::from_str(v))
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
        T::from_seq(seq)
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
        T::from_map(map)
    }
}

/// Implements `LenientValue` for each `type => conversion from Scalar`.
macro_rules! lenient_scalars {
    ($($t:ty => $convert:expr),* $(,)?) => {$(
        impl LenientValue for $t {
            fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Self>, D::Error> {
                Ok(Scalar::read(d)?.and_then($convert))
            }
        }
    )*};
}

fn uint<T: TryFrom<u64>>(s: Scalar) -> Option<T> {
    match s {
        Scalar::Uint(v) => T::try_from(v).ok(),
        _ => None,
    }
}

/// Unit-variant enums are stored as their `snake_case` name; an unknown name loads as `None`.
fn str_enum<T: DeserializeOwned>(s: Scalar) -> Option<T> {
    let v = s.into_str()?;
    T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&v)).ok()
}

lenient_scalars!(
    String => Scalar::into_str,
    bool => |s| match s {
        Scalar::Bool(v) => Some(v),
        _ => None,
    },
    u8 => uint,
    u32 => uint,
    usize => uint,
    SourceFormat => str_enum,
    ImportSplitRule => str_enum,
    StructurePolicy => str_enum,
    PreambleDecision => str_enum,
    WarningCode => str_enum,
    TypstFontSkipReason => str_enum,
);

macro_rules! lenient_compounds {
    ($($t:ty),*) => {$(
        impl LenientValue for $t {
            fn read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Self>, D::Error> {
                d.deserialize_any(AnyVisitor::<Self>(PhantomData))
            }
        }
    )*};
}
lenient_compounds!(
    Vec<StructuredWarning>,
    Vec<u8>,
    [usize; 6],
    StructuredWarning,
    StructureDecision,
    TocResolution,
    WarningDetail
);

impl Compound for Vec<StructuredWarning> {
    fn from_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<Self>, A::Error> {
        let mut out = Vec::new();
        while let Some(item) = seq.next_element::<Lenient<StructuredWarning>>()? {
            out.extend(item.0);
        }
        Ok(Some(out))
    }
}

impl Compound for Vec<u8> {
    fn from_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<Self>, A::Error> {
        let mut out = Vec::new();
        let mut ok = true;
        while let Some(v) = seq.next_element::<Lenient<u8>>()? {
            match v.0 {
                Some(n) => out.push(n),
                None => ok = false,
            }
        }
        Ok(ok.then_some(out))
    }
}

impl Compound for [usize; 6] {
    fn from_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<Option<Self>, A::Error> {
        let mut out = [0usize; 6];
        let mut len = 0usize;
        let mut ok = true;
        while let Some(v) = seq.next_element::<Lenient<usize>>()? {
            match (out.get_mut(len), v.0) {
                (Some(slot), Some(n)) => *slot = n,
                (Some(_), None) => ok = false,
                (None, _) => {}
            }
            len += 1;
        }
        Ok((ok && len == 6).then_some(out))
    }
}

/// Reads a JSON object into one `Option<T>` local per listed key (unknown keys are skipped);
/// `key: T = init` starts that local at `Some(init)` instead of `None`.
macro_rules! lenient_fields {
    ($map:ident; $($name:ident: $ty:ty $(= $init:expr)?),* $(,)?) => {
        $(let mut $name: Option<$ty> = None $(.or(Some($init)))?;)*
        while let Some(key) = $map.next_key::<String>()? {
            match key.as_str() {
                $(stringify!($name) => $name = $map.next_value::<Lenient<$ty>>()?.0,)*
                _ => {
                    $map.next_value::<IgnoredAny>()?;
                }
            }
        }
    };
}

impl Compound for StructuredWarning {
    fn from_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        lenient_fields!(map;
            code: WarningCode,
            message: String,
            detail: WarningDetail,
            source_file: String,
        );
        Ok(message.map(|message| {
            StructuredWarning::new(code.unwrap_or(WarningCode::General), message, detail)
                .with_source_file(source_file)
        }))
    }
}

impl Compound for StructureDecision {
    fn from_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        lenient_fields!(map;
            policy: StructurePolicy,
            split_rule: ImportSplitRule,
            part_level: u8,
            chapter_level: u8,
            heading_counts: [usize; 6],
            part_count: usize,
            chapter_count: usize,
            untitled_chapters: usize,
            untitled_parts: usize,
            dropped_empty_subheadings: usize,
            dropped_empty_sections: usize,
            preamble: PreambleDecision = PreambleDecision::None,
            toc: TocResolution,
        );
        let (
            Some(policy),
            Some(split_rule),
            Some(heading_counts),
            Some(part_count),
            Some(chapter_count),
            Some(untitled_chapters),
            Some(untitled_parts),
            Some(dropped_empty_subheadings),
            Some(preamble),
        ) = (
            policy,
            split_rule,
            heading_counts,
            part_count,
            chapter_count,
            untitled_chapters,
            untitled_parts,
            dropped_empty_subheadings,
            preamble,
        )
        else {
            return Ok(None);
        };
        Ok(Some(StructureDecision {
            policy,
            split_rule,
            part_level,
            chapter_level,
            heading_counts,
            part_count,
            chapter_count,
            untitled_chapters,
            untitled_parts,
            dropped_empty_subheadings,
            dropped_empty_sections: dropped_empty_sections.unwrap_or(0),
            preamble,
            toc,
        }))
    }
}

impl Compound for TocResolution {
    fn from_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        lenient_fields!(map;
            in_text_entries: usize,
            alias_entries: usize,
            dangling_entries: usize,
            nav_lists_skipped: usize,
            non_linear_items: usize,
            entries_over_limit: usize,
            lone_chapter_unwrapped: bool,
            joined_spine_files: usize,
        );
        Ok(Some(TocResolution {
            in_text_entries: in_text_entries.unwrap_or(0),
            alias_entries: alias_entries.unwrap_or(0),
            dangling_entries: dangling_entries.unwrap_or(0),
            nav_lists_skipped: nav_lists_skipped.unwrap_or(0),
            non_linear_items: non_linear_items.unwrap_or(0),
            entries_over_limit: entries_over_limit.unwrap_or(0),
            lone_chapter_unwrapped: lone_chapter_unwrapped.unwrap_or(false),
            joined_spine_files: joined_spine_files.unwrap_or(0),
        }))
    }
}

/// Only the detail kinds an import, export, or PDF inspection stores on a `Work` are read back;
/// any other kind loads as `None` and the warning keeps its code and message. A test in
/// `warning_classify.rs` fails on a new kind until it is read back here or listed as never stored.
// mirrors crates/quire-core/src/warning_classify.rs (stored WarningDetail variants)
impl Compound for WarningDetail {
    fn from_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<Option<Self>, A::Error> {
        lenient_fields!(map;
            kind: String,
            entry: String,
            path: String,
            idref: String,
            opf_lang: String,
            xhtml_lang: String,
            original_len: usize,
            max_len: usize,
            value: String,
            url: String,
            image_path: String,
            count: usize,
            label: String,
            original_columns: usize,
            max_columns: usize,
            insertions: usize,
            deletions: usize,
            formats: String,
            primary_lang: String,
            other_lang: String,
            format: SourceFormat,
            split_rule: ImportSplitRule,
            part_count: usize,
            chapter_count: usize,
            untitled_chapters: usize,
            untitled_parts: usize,
            title: String,
            right_bound: bool,
            family: String,
            reason: TypstFontSkipReason,
            asset_id: String,
            role: String,
            font_family: String,
            schema_version: u32,
            supported_version: u32,
            page: usize,
            missing_pages: usize,
            element: String,
            words: usize,
            policy: StructurePolicy,
            present_levels: Vec<u8>,
            endnote: bool,
            id: String,
        );
        Ok(match kind.as_deref() {
            Some("epub_drm_detected") => Some(WarningDetail::EpubDrmDetected),
            Some("archive_duplicate_entry" | "epub_duplicate_archive_entry") => {
                entry.map(|entry| WarningDetail::ArchiveDuplicateEntry { entry })
            }
            Some("epub_legacy_encoding") => {
                path.map(|path| WarningDetail::EpubLegacyEncoding { path })
            }
            Some("epub_duplicate_spine_item") => {
                idref.map(|idref| WarningDetail::EpubDuplicateSpineItem { idref })
            }
            Some("epub_missing_spine_file") => {
                path.map(|path| WarningDetail::EpubMissingSpineFile { path })
            }
            Some("epub_unknown_spine_idref") => {
                idref.map(|idref| WarningDetail::EpubUnknownSpineIdref { idref })
            }
            Some("epub_language_mismatch") => {
                opf_lang.zip(xhtml_lang).map(|(opf_lang, xhtml_lang)| {
                    WarningDetail::EpubLanguageMismatch {
                        opf_lang,
                        xhtml_lang,
                    }
                })
            }
            Some("epub_rtl_direction_conflict") => Some(WarningDetail::EpubRtlDirectionConflict),
            Some("epub_structure_policy_ignored") => {
                Some(WarningDetail::EpubStructurePolicyIgnored)
            }
            Some("epub_structure_policy_without_toc") => {
                Some(WarningDetail::EpubStructurePolicyWithoutToc)
            }
            Some("html_structure_policy_ignored") => {
                Some(WarningDetail::HtmlStructurePolicyIgnored)
            }
            Some("epub_navigation_lists_skipped") => {
                Some(WarningDetail::EpubNavigationListsSkipped)
            }
            Some("epub_title_truncated") => {
                original_len.zip(max_len).map(|(original_len, max_len)| {
                    WarningDetail::EpubTitleTruncated {
                        original_len,
                        max_len,
                    }
                })
            }
            Some("epub_unrecognized_direction") => {
                value.map(|value| WarningDetail::EpubUnrecognizedDirection { value })
            }
            Some("epub_unrecognized_writing_mode") => {
                value.map(|value| WarningDetail::EpubUnrecognizedWritingMode { value })
            }
            Some("epub_malformed_data_image") => {
                path.map(|path| WarningDetail::EpubMalformedDataImage { path })
            }
            Some("import_text_hidden_by_unclosed_tag") => match (path, element, words) {
                (Some(path), Some(element), Some(words)) => {
                    Some(WarningDetail::ImportTextHiddenByUnclosedTag {
                        path,
                        element,
                        words,
                    })
                }
                _ => None,
            },
            Some("import_remote_image_omitted" | "epub_remote_image_omitted") => path
                .zip(url)
                .map(|(path, url)| WarningDetail::ImportRemoteImageOmitted { path, url }),
            Some("import_missing_image" | "epub_missing_image") => path
                .zip(image_path)
                .map(|(path, image_path)| WarningDetail::ImportMissingImage { path, image_path }),
            Some("markdown_local_image_omitted") => {
                path.map(|path| WarningDetail::MarkdownLocalImageOmitted { path })
            }
            Some("markdown_links_stripped") => {
                count.map(|count| WarningDetail::MarkdownLinksStripped { count })
            }
            Some("markdown_nested_lists_flattened") => {
                count.map(|count| WarningDetail::MarkdownNestedListsFlattened { count })
            }
            Some("markdown_code_blocks_flattened") => {
                count.map(|count| WarningDetail::MarkdownCodeBlocksFlattened { count })
            }
            Some("import_preformatted_blocks_flattened") => {
                count.map(|count| WarningDetail::ImportPreformattedBlocksFlattened { count })
            }
            Some("import_inline_images_moved") => {
                count.map(|count| WarningDetail::ImportInlineImagesMoved { count })
            }
            Some("import_notes_inferred") => {
                count.map(|count| WarningDetail::ImportNotesInferred { count })
            }
            Some("import_emptied_notes_removed") => {
                count.map(|count| WarningDetail::ImportEmptiedNotesRemoved { count })
            }
            Some("import_notes_with_images_kept") => {
                count.map(|count| WarningDetail::ImportNotesWithImagesKept { count })
            }
            Some("markdown_strikethrough_flattened") => {
                count.map(|count| WarningDetail::MarkdownStrikethroughFlattened { count })
            }
            Some("markdown_unresolved_footnote") => {
                label.map(|label| WarningDetail::MarkdownUnresolvedFootnote { label })
            }
            Some("markdown_malformed_frontmatter") => {
                Some(WarningDetail::MarkdownMalformedFrontmatter)
            }
            Some("markdown_complex_table_truncated") => {
                original_columns
                    .zip(max_columns)
                    .map(|(original_columns, max_columns)| {
                        WarningDetail::MarkdownComplexTableTruncated {
                            original_columns,
                            max_columns,
                        }
                    })
            }
            Some("docx_unresolved_note") => {
                endnote.map(|endnote| WarningDetail::DocxUnresolvedNote { endnote, id })
            }
            Some("docx_track_changes_resolved") => {
                insertions.zip(deletions).map(|(insertions, deletions)| {
                    WarningDetail::DocxTrackChangesResolved {
                        insertions,
                        deletions,
                    }
                })
            }
            Some("docx_comments_omitted") => {
                count.map(|count| WarningDetail::DocxCommentsOmitted { count })
            }
            Some("docx_headers_footers_omitted") => {
                count.map(|count| WarningDetail::DocxHeadersFootersOmitted { count })
            }
            Some("docx_fields_omitted") => {
                count.map(|count| WarningDetail::DocxFieldsOmitted { count })
            }
            Some("docx_fields_flattened") => {
                count.map(|count| WarningDetail::DocxFieldsFlattened { count })
            }
            Some("docx_links_stripped") => {
                count.map(|count| WarningDetail::DocxLinksStripped { count })
            }
            Some("docx_hidden_text_omitted") => {
                count.map(|count| WarningDetail::DocxHiddenTextOmitted { count })
            }
            Some("docx_drop_caps_flattened") => {
                count.map(|count| WarningDetail::DocxDropCapsFlattened { count })
            }
            Some("docx_bidi_overrides_flattened") => {
                count.map(|count| WarningDetail::DocxBidiOverridesFlattened { count })
            }
            Some("docx_text_casing_flattened") => {
                count.map(|count| WarningDetail::DocxTextCasingFlattened { count })
            }
            Some("docx_symbols_omitted") => {
                count.map(|count| WarningDetail::DocxSymbolsOmitted { count })
            }
            Some("docx_text_boxes_dropped") => {
                count.map(|count| WarningDetail::DocxTextBoxesDropped { count })
            }
            Some("docx_shapes_omitted") => {
                count.map(|count| WarningDetail::DocxShapesOmitted { count })
            }
            Some("docx_equations_flattened") => {
                count.map(|count| WarningDetail::DocxEquationsFlattened { count })
            }
            Some("docx_floating_images_inlined") => {
                count.map(|count| WarningDetail::DocxFloatingImagesInlined { count })
            }
            Some("docx_unsupported_media") => formats
                .zip(count)
                .map(|(formats, count)| WarningDetail::DocxUnsupportedMedia { formats, count }),
            Some("docx_complex_tables_simplified") => {
                count.map(|count| WarningDetail::DocxComplexTablesSimplified { count })
            }
            Some("docx_nested_lists_flattened") => {
                count.map(|count| WarningDetail::DocxNestedListsFlattened { count })
            }
            Some("docx_strikethrough_flattened") => {
                count.map(|count| WarningDetail::DocxStrikethroughFlattened { count })
            }
            Some("docx_macros_ignored") => Some(WarningDetail::DocxMacrosIgnored),
            Some("docx_export_svg_compatibility") => {
                count.map(|count| WarningDetail::DocxExportSvgCompatibility { count })
            }
            Some("export_hidden_images_omitted") => {
                count.map(|count| WarningDetail::ExportHiddenImagesOmitted { count })
            }
            Some("export_webp_transcoded_to_png") => {
                count.map(|count| WarningDetail::ExportWebpTranscodedToPng { count })
            }
            Some("export_markdown_containers_flattened") => {
                count.map(|count| WarningDetail::ExportMarkdownContainersFlattened { count })
            }
            Some("export_markdown_images_omitted") => {
                count.map(|count| WarningDetail::ExportMarkdownImagesOmitted { count })
            }
            Some("export_markdown_preformatted_flattened") => {
                count.map(|count| WarningDetail::ExportMarkdownPreformattedFlattened { count })
            }
            Some("export_markdown_alignment_dropped") => {
                count.map(|count| WarningDetail::ExportMarkdownAlignmentDropped { count })
            }
            Some("export_markdown_list_numbering_dropped") => {
                count.map(|count| WarningDetail::ExportMarkdownListNumberingDropped { count })
            }
            Some("export_markdown_table_header_added") => {
                count.map(|count| WarningDetail::ExportMarkdownTableHeaderAdded { count })
            }
            Some("export_image_omitted") => {
                asset_id.map(|asset_id| WarningDetail::ExportImageOmitted { asset_id })
            }
            Some("typst_bundle_font_skipped") => family
                .zip(reason)
                .map(|(family, reason)| WarningDetail::TypstBundleFontSkipped { family, reason }),
            Some("preset_asset_not_loaded") => asset_id
                .zip(role)
                .map(|(asset_id, role)| WarningDetail::PresetAssetNotLoaded { asset_id, role }),
            Some("preset_asset_hash_mismatch") => asset_id
                .zip(role)
                .map(|(asset_id, role)| WarningDetail::PresetAssetHashMismatch { asset_id, role }),
            Some("preset_asset_shadowed_by_book") => asset_id.zip(role).map(|(asset_id, role)| {
                WarningDetail::PresetAssetShadowedByBook { asset_id, role }
            }),
            Some("preset_font_not_loaded") => {
                font_family.map(|font_family| WarningDetail::PresetFontNotLoaded { font_family })
            }
            Some("preset_newer_version") => {
                schema_version
                    .zip(supported_version)
                    .map(
                        |(schema_version, supported_version)| WarningDetail::PresetNewerVersion {
                            schema_version,
                            supported_version,
                        },
                    )
            }
            Some("preset_pdf_typography_skipped") => {
                Some(WarningDetail::PresetPdfTypographySkipped)
            }
            Some("preset_warnings_omitted") => {
                count.map(|count| WarningDetail::PresetWarningsOmitted { count })
            }
            Some("combine_language_mismatch") => {
                primary_lang
                    .zip(other_lang)
                    .map(
                        |(primary_lang, other_lang)| WarningDetail::CombineLanguageMismatch {
                            primary_lang,
                            other_lang,
                        },
                    )
            }
            Some("combine_direction_mismatch") => Some(WarningDetail::CombineDirectionMismatch),
            Some("undo_budget_exceeded") => Some(WarningDetail::UndoBudgetExceeded),
            Some("import_no_headings_single_chapter") => {
                format.map(|format| WarningDetail::ImportNoHeadingsSingleChapter { format })
            }
            Some("import_structure_summary") => {
                match (format, split_rule, part_count, chapter_count) {
                    (Some(format), Some(split_rule), Some(part_count), Some(chapter_count)) => {
                        Some(WarningDetail::ImportStructureSummary {
                            format,
                            split_rule,
                            part_count,
                            chapter_count,
                        })
                    }
                    _ => None,
                }
            }
            Some("import_policy_levels_missing") => match (format, policy, present_levels) {
                (Some(format), Some(policy), Some(present_levels)) => {
                    Some(WarningDetail::ImportPolicyLevelsMissing {
                        format,
                        policy,
                        present_levels,
                    })
                }
                _ => None,
            },
            Some("import_untitled_headings") => match (untitled_chapters, untitled_parts) {
                (Some(untitled_chapters), Some(untitled_parts)) => {
                    Some(WarningDetail::ImportUntitledHeadings {
                        untitled_chapters,
                        untitled_parts,
                    })
                }
                _ => None,
            },
            Some("import_title_paragraph_removed") => {
                title.map(|title| WarningDetail::ImportTitleParagraphRemoved { title })
            }
            Some("epub_remote_spine_item_omitted") => idref
                .zip(url)
                .map(|(idref, url)| WarningDetail::EpubRemoteSpineItemOmitted { idref, url }),
            Some("epub_complex_css_budget_reached") => {
                path.map(|path| WarningDetail::EpubComplexCssBudgetReached { path })
            }
            Some("epub_css_rule_limit_reached") => {
                path.map(|path| WarningDetail::EpubCssRuleLimitReached { path })
            }
            Some("epub_warnings_omitted") => {
                count.map(|count| WarningDetail::EpubWarningsOmitted { count })
            }
            Some("vertical_writing_fallback") => right_bound
                .map(|right_bound| WarningDetail::VerticalWritingFallback { right_bound }),
            Some("source_pdf_damaged") => Some(WarningDetail::SourcePdfDamaged {
                page,
                missing_pages,
            }),
            _ => None,
        })
    }
}

pub(super) fn deserialize_source_format<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<SourceFormat>, D::Error> {
    Ok(Lenient::deserialize(deserializer)?.0)
}

pub(super) fn deserialize_warnings<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<StructuredWarning>, D::Error> {
    Ok(Lenient::deserialize(deserializer)?.0.unwrap_or_default())
}

pub(super) fn deserialize_structure_decision<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<StructureDecision>>, D::Error> {
    Ok(Lenient::deserialize(deserializer)?.0.map(Box::new))
}

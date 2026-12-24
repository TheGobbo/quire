//! What each format cannot hold, and how the user learns it was dropped.
//!
//! This table is the round-trip contract. A trip may change a feature only if the table lists
//! it for that format, and every entry must still happen on the every-feature book, so the table
//! stays true as exporters improve.

use quire_core::model::TextAlign;
use quire_core::testkit::book_diff::{Feature, align_name};

use crate::trip::Format;

/// Why a trip may change a feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Allowance {
    /// The format cannot hold it, and the export shows this warning (a `WarningDetail` kind).
    Warned(&'static str),
    /// A print setting kept in Quire, not in the manuscript: Download a Copy and Replace keep it,
    /// and a manuscript file never carried it.
    QuireSetting,
    /// Lost with no warning. Each entry is a known gap waiting for a fix or a warning.
    SilentGap(&'static str),
}

pub struct Limit {
    pub feature: Feature,
    pub allowance: Allowance,
}

const fn limit(feature: Feature, allowance: Allowance) -> Limit {
    Limit { feature, allowance }
}

const SETTINGS: [Limit; 2] = [
    limit(Feature::ImageFraming, Allowance::QuireSetting),
    limit(Feature::LeftOutOfPrint, Allowance::QuireSetting),
];

pub fn limits(format: Format) -> Vec<Limit> {
    let mut out = Vec::new();
    match format {
        Format::Quire => return out,
        Format::Epub => {}
        Format::Docx | Format::DocxBook => {
            out.push(limit(
                Feature::Preformatted,
                Allowance::SilentGap("adjacent code or verse blocks merge into one"),
            ));
            out.push(limit(
                Feature::LineBreak,
                Allowance::SilentGap("adjacent code or verse blocks merge into one"),
            ));
            out.push(limit(
                Feature::PreformattedLanguage,
                Allowance::SilentGap("Word has no place for a code language"),
            ));
        }
        Format::Markdown => {
            out.push(limit(
                Feature::NestedNode,
                Allowance::Warned("export_markdown_containers_flattened"),
            ));
            // A flattened node carries its parents' titles in its own ("Part One / Pictures").
            out.push(limit(
                Feature::NodeTitleText,
                Allowance::Warned("export_markdown_containers_flattened"),
            ));
            for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
                out.push(limit(
                    Feature::Aligned(align_name(align)),
                    Allowance::Warned("export_markdown_alignment_dropped"),
                ));
            }
            out.push(limit(
                Feature::ListNumbering,
                Allowance::Warned("export_markdown_list_numbering_dropped"),
            ));
            out.push(limit(
                Feature::TableHeader,
                Allowance::Warned("export_markdown_table_header_added"),
            ));
        }
    }
    out.extend(SETTINGS);
    out
}

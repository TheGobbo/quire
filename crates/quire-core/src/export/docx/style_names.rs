//! The names of the paragraph styles that only a book layout writes.
//!
//! The exporter writes these names and `quire-import-docx` reads them, so both take them from here.
//! The text of a generated paragraph never reaches the book, and a divider makes a paragraph a
//! chapter title. The set is therefore closed, and a name is matched as a whole: a style that only
//! resembles one of these stays the writer's.

use crate::model::NodeKind;

/// The style that every other generated style is based on.
pub const GENERATED_BASE: &str = "QuireGenerated";
pub const TITLE: &str = "QuireGeneratedTitle";
pub const SUBTITLE: &str = "QuireGeneratedSubtitle";
pub const AUTHOR: &str = "QuireGeneratedAuthor";
/// The line above the contents list.
pub const CONTENTS_TITLE: &str = "QuireGeneratedToc";
pub const ADDED: &str = "QuireGeneratedAdded";
pub const END: &str = "QuireGeneratedEnd";
pub const END_SUBTITLE: &str = "QuireGeneratedEndSubtitle";
pub const LABEL: &str = "QuireGeneratedLabel";
/// The printed title of a chapter, or of a container, that has none of its own.
pub const UNTITLED_CHAPTER: &str = "QuireGeneratedHeading";
pub const UNTITLED_DIVIDER: &str = "QuireGeneratedDivider";
pub const RULE: &str = "QuireGeneratedRule";
pub const ART: &str = "QuireGeneratedArt";
pub const HEADER: &str = "QuireGeneratedHeader";
pub const FOLIO: &str = "QuireGeneratedFolio";
/// An empty paragraph that ends a section which has no paragraph of its own to end it.
pub const PAGE_BREAK: &str = "QuireGeneratedPageBreak";

/// Every style of the paragraphs that a book layout adds around the manuscript, apart from the
/// lines of the contents list.
pub const GENERATED: [&str; 16] = [
    GENERATED_BASE,
    TITLE,
    SUBTITLE,
    AUTHOR,
    CONTENTS_TITLE,
    ADDED,
    END,
    END_SUBTITLE,
    LABEL,
    UNTITLED_CHAPTER,
    UNTITLED_DIVIDER,
    RULE,
    ART,
    HEADER,
    FOLIO,
    PAGE_BREAK,
];

/// The style of the lines of the contents list at each level, the outermost first, and the name of
/// Word's own style for them. The file defines the one under the name of the other: Word finds the
/// style by that name when it updates the list.
pub const CONTENTS_ENTRIES: [(&str, &str); 9] = [
    ("QuireGeneratedToc1", "toc 1"),
    ("QuireGeneratedToc2", "toc 2"),
    ("QuireGeneratedToc3", "toc 3"),
    ("QuireGeneratedToc4", "toc 4"),
    ("QuireGeneratedToc5", "toc 5"),
    ("QuireGeneratedToc6", "toc 6"),
    ("QuireGeneratedToc7", "toc 7"),
    ("QuireGeneratedToc8", "toc 8"),
    ("QuireGeneratedToc9", "toc 9"),
];

pub const FRONT_MATTER_DIVIDER: &str = "QuireFrontMatterDivider";
pub const CHAPTER_DIVIDER: &str = "QuireChapterDivider";
pub const BACK_MATTER_DIVIDER: &str = "QuireBackMatterDivider";

/// The styles of titles that are chapters in the file and open with a page of their own.
pub const DIVIDERS: [(&str, NodeKind); 3] = [
    (FRONT_MATTER_DIVIDER, NodeKind::FrontMatter),
    (CHAPTER_DIVIDER, NodeKind::Chapter),
    (BACK_MATTER_DIVIDER, NodeKind::BackMatter),
];

/// Whether a book layout adds paragraphs in this style. `name` is what the file calls it, if it
/// defines the style.
pub fn is_generated_style(id: &str, name: Option<&str>) -> bool {
    GENERATED.iter().any(|style| is_style(id, name, style))
        || CONTENTS_ENTRIES.iter().any(|(style, word_name)| {
            is_style(id, name, style)
                || id == *style && name.is_some_and(|name| is_spelled(name, word_name))
        })
}

/// Whether this is the style of the line above the contents list.
pub fn is_contents_title_style(id: &str, name: Option<&str>) -> bool {
    is_style(id, name, CONTENTS_TITLE)
}

/// Whether Word sets the lines of a contents list in this style, the writer's lists too. Word puts
/// its own styles in place of the generated ones when it saves or updates a list.
pub fn is_contents_entry_style(id: &str, name: Option<&str>) -> bool {
    let name = given_name(name).unwrap_or(id);
    CONTENTS_ENTRIES
        .iter()
        .any(|(_, word_name)| is_spelled(name, word_name))
}

/// What a title in this style opens, if the style is a divider.
pub fn divider_style_kind(id: &str, name: Option<&str>) -> Option<NodeKind> {
    DIVIDERS
        .into_iter()
        .find(|(style, _)| is_style(id, name, style))
        .map(|(_, kind)| kind)
}

/// Word keeps the name of a style and can make its ID anew, so the name decides where there is one.
/// A writer who renames a style of the layout has made it their own.
fn is_style(id: &str, name: Option<&str>, style: &str) -> bool {
    given_name(name).map_or(id == style, |name| is_spelled(name, style))
}

fn given_name(name: Option<&str>) -> Option<&str> {
    name.filter(|name| !name.trim().is_empty())
}

/// Whether two names are the same but for the case of their letters and the spaces between them.
fn is_spelled(name: &str, style: &str) -> bool {
    fn letters(name: &str) -> impl Iterator<Item = u8> {
        name.bytes()
            .filter(|b| *b != b' ')
            .map(|b| b.to_ascii_lowercase())
    }
    letters(name).eq(letters(style))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names that hold the whole of `style` and are not `style`.
    fn lookalikes(style: &str) -> [String; 9] {
        [
            format!("\u{539f}\u{7a3f} {style}"),
            format!("{style} \u{539f}\u{7a3f}"),
            format!("{style}\u{e9}"),
            format!("My {style}"),
            format!("{style} Notes"),
            format!("{style}0"),
            format!("({style})"),
            format!("{style}."),
            style.replacen("Quire", "Quire-", 1),
        ]
    }

    #[test]
    fn a_style_of_the_layout_is_known_by_its_whole_name_and_nothing_near_it() {
        let generated = GENERATED
            .into_iter()
            .chain(CONTENTS_ENTRIES.map(|(style, _)| style));
        let kinds = generated
            .map(|style| (style, None))
            .chain(DIVIDERS.map(|(style, kind)| (style, Some(kind))));
        for (style, kind) in kinds {
            let reads = |id: &str, name: Option<&str>| {
                assert!(!(is_generated_style(id, name) && divider_style_kind(id, name).is_some()));
                match kind {
                    None => is_generated_style(id, name),
                    Some(_) => divider_style_kind(id, name) == kind,
                }
            };
            let spaced = style.replacen("Quire", "Quire ", 1);
            assert!(reads(style, None));
            assert!(reads(style, Some(" ")));
            assert!(reads(style, Some(style)));
            for name in [style, &spaced, &spaced.to_lowercase()] {
                assert!(reads("a7", Some(name)), "{name}");
            }
            // The writer gave the style a name of their own.
            assert!(!reads(style, Some("Narrator")), "{style}");
            for near in lookalikes(style) {
                assert!(!reads(&near, None), "{near}");
                assert!(!reads("AuthorNote", Some(&near)), "{near}");
                assert!(!reads(style, Some(&near)), "{near}");
            }
        }
    }

    #[test]
    fn the_name_of_a_contents_style_of_word_is_generated_only_under_the_id_of_its_level() {
        for (level, (style, word_name)) in CONTENTS_ENTRIES.into_iter().enumerate() {
            assert!(is_generated_style(style, Some(word_name)));
            assert!(is_contents_entry_style(style, Some(word_name)));
            // Word's own contents styles hold any contents, the writer's too.
            for own in ["TOC1", "a3", CONTENTS_TITLE, "QuireGeneratedToc10"] {
                assert!(!is_generated_style(own, Some(word_name)), "{own}");
                assert!(is_contents_entry_style(own, Some(word_name)), "{own}");
            }
            let (_, other) = CONTENTS_ENTRIES[(level + 1) % CONTENTS_ENTRIES.len()];
            assert!(!is_generated_style(style, Some(other)), "{style} {other}");
        }
    }

    #[test]
    fn the_styles_of_a_contents_list_are_known_by_their_whole_name() {
        for name in ["toc 1", "TOC 9", "toc3", "Toc  2 "] {
            assert!(is_contents_entry_style("a3", Some(name)), "{name}");
        }
        assert!(is_contents_entry_style("TOC4", None));
        for name in [
            "toc",
            "toc 0",
            "toc 10",
            "toc heading",
            "stoc 1",
            "\u{539f} toc 1",
        ] {
            assert!(!is_contents_entry_style("TOC1", Some(name)), "{name}");
            assert!(!is_contents_entry_style(name, None), "{name}");
        }
        assert!(is_contents_title_style(CONTENTS_TITLE, None));
        assert!(is_contents_title_style("a3", Some("Quire Generated Toc")));
        assert!(!is_contents_title_style("QuireGeneratedToc1", None));
        assert!(!is_contents_title_style("a3", Some(TITLE)));
    }
}

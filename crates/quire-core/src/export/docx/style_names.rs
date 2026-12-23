//! The style names that tell an import what a book layout added around the manuscript.
//!
//! The exporter writes these names and `quire-import-docx` reads them, so both take them from here.
//! Text in a generated paragraph never reaches the book. A name is therefore matched as a whole,
//! and a style that only resembles one of these stays the writer's.

/// How the ID of every paragraph style starts that a book layout adds around the manuscript. The
/// importer leaves such paragraphs out, so the manuscript comes back without them.
pub const GENERATED_STYLE_PREFIX: &str = "QuireGenerated";

/// The style of the line above the contents list.
pub const CONTENTS_TITLE_STYLE: &str = "QuireGeneratedToc";

/// Whether a book layout adds paragraphs in this style. `name` is what the file calls it, if it
/// defines the style.
///
/// Word keeps the name of a style and can make its ID anew, so the name decides where there is one.
/// A writer who renames a generated style has made it their own.
pub fn is_generated_style(id: &str, name: Option<&str>) -> bool {
    match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => {
            strip_spaced_prefix(name, GENERATED_STYLE_PREFIX).is_some_and(is_plain_suffix)
                || (has_generated_id(id) && is_contents_entry_style_name(name))
        }
        None => has_generated_id(id),
    }
}

/// Whether this is the style of the line above the contents list.
pub fn is_contents_title_style(id: &str, name: Option<&str>) -> bool {
    let is_title = |name| {
        strip_spaced_prefix(name, CONTENTS_TITLE_STYLE).is_some_and(|rest| rest.trim().is_empty())
    };
    match name.filter(|name| !name.trim().is_empty()) {
        Some(name) => is_title(name),
        None => id == CONTENTS_TITLE_STYLE,
    }
}

/// Whether this is the name of a style that Word sets the lines of a contents list in, `toc 1` to
/// `toc 9`. Word puts its own in place of the generated ones when it saves or updates the list.
pub fn is_contents_entry_style_name(name: &str) -> bool {
    strip_spaced_prefix(name, "toc")
        .is_some_and(|level| matches!(level.trim().as_bytes(), [b'1'..=b'9']))
}

fn has_generated_id(id: &str) -> bool {
    id.strip_prefix(GENERATED_STYLE_PREFIX)
        .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// What `name` has after `prefix`, whatever the case of its letters and the spaces between them.
fn strip_spaced_prefix<'n>(name: &'n str, prefix: &str) -> Option<&'n str> {
    let mut rest = name;
    for letter in prefix.chars() {
        rest = rest.trim_start_matches(' ');
        let first = rest.chars().next()?;
        if !first.eq_ignore_ascii_case(&letter) {
            return None;
        }
        rest = &rest[first.len_utf8()..];
    }
    Some(rest)
}

fn is_plain_suffix(rest: &str) -> bool {
    rest.bytes().all(|b| b == b' ' || b.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_style_is_known_by_its_whole_name() {
        for (id, name) in [
            ("QuireGeneratedTitle", None),
            ("QuireGenerated", None),
            ("QuireGeneratedNewer", Some("")),
            ("QuireGeneratedTitle", Some("QuireGeneratedTitle")),
            ("QuireGeneratedToc1", Some("toc 1")),
            ("a7", Some("Quire Generated Added")),
            ("a7", Some("quire generated added")),
            ("QuireGeneratedTitle1", Some("QuireGeneratedTitle1")),
        ] {
            assert!(is_generated_style(id, name), "{id} {name:?}");
        }
        for (id, name) in [
            ("AuthorNote", None),
            ("MyQuireGeneratedTitle", None),
            ("quiregeneratedtitle", None),
            ("QuireGenerated_Title", None),
            ("QuireGenerateTitle", None),
            ("AuthorNote", Some("\u{539f}\u{7a3f} Quire Generated Title")),
            ("AuthorNote", Some("Quire Generated Title \u{539f}\u{7a3f}")),
            ("AuthorNote", Some("My Quire Generated Title")),
            ("AuthorNote", Some("Quire-Generated Title")),
            ("AuthorNote", Some("(Quire Generated Title)")),
            // The writer gave a generated style a name of their own.
            ("QuireGeneratedTitle", Some("My Motto")),
            // Word's own contents styles hold any contents, the writer's too.
            ("TOC1", Some("toc 1")),
        ] {
            assert!(!is_generated_style(id, name), "{id} {name:?}");
        }
    }

    #[test]
    fn the_styles_of_a_contents_list_are_known_by_their_whole_name() {
        for name in ["toc 1", "TOC 9", "toc3", "Toc  2 "] {
            assert!(is_contents_entry_style_name(name), "{name}");
        }
        for name in [
            "toc",
            "toc 0",
            "toc 10",
            "toc heading",
            "stoc 1",
            "\u{539f} toc 1",
        ] {
            assert!(!is_contents_entry_style_name(name), "{name}");
        }
        assert!(is_contents_title_style(CONTENTS_TITLE_STYLE, None));
        assert!(is_contents_title_style("a3", Some("Quire Generated Toc")));
        assert!(!is_contents_title_style("QuireGeneratedToc1", None));
        assert!(!is_contents_title_style(
            "a3",
            Some("Quire Generated Title")
        ));
    }
}

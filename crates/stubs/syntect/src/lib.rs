//! Inert stand-in for `syntect` 5.3.0, wired through `[patch.crates-io]` in the root `Cargo.toml`
//! to keep `fancy-regex`, `plist`, `yaml-rust`, and TextMate grammar highlighting out of
//! `quire_wasm_bg.wasm`.
//!
//! - Upstream call sites: `typst-library` 0.15.1 (`src/text/raw.rs`) and `crates/stubs/two-face`.
//!   They are the only dependents in `Cargo.lock`.
//! - Why inert in Quire: the core never emits Typst `#raw` blocks (preformatted and code text is
//!   set as plain text runs), and `RAW_SYNTAXES` is already empty via `crates/stubs/two-face`.
//!   `Scope::new` and `ScopeSelectors::from_str` still return `Ok` so `RAW_THEME` initialization
//!   never panics if touched.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops `syntect`. If Typst moves to another `syntect` version, the `Cargo.lock` ratchet
//!   below fails: set the version in `Cargo.toml` to match and re-check its call sites.
#![forbid(unsafe_code)]

use std::fmt::{self, Display, Formatter};

/// General highlighting error returned by [`easy::HighlightLines::highlight_line`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(&'static str);

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Error {}

/// Error returned when loading a theme or syntax file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadingError {
    ParseSyntax(parsing::ParseSyntaxError, String),
    Unsupported,
}

impl Display for LoadingError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::ParseSyntax(err, _) => Display::fmt(err, f),
            Self::Unsupported => f.write_str("syntax highlighting is not supported"),
        }
    }
}

impl std::error::Error for LoadingError {}

pub mod parsing {
    use std::fmt::{self, Display, Formatter};
    use std::str::FromStr;

    /// Line/column marker reported by [`ScanError::marker`].
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
    pub struct Marker;

    impl Marker {
        pub fn index(&self) -> usize {
            0
        }

        pub fn line(&self) -> usize {
            1
        }

        pub fn col(&self) -> usize {
            0
        }
    }

    /// YAML scan error placeholder matched by `typst-library`.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
    pub struct ScanError {
        marker: Marker,
    }

    impl ScanError {
        pub fn marker(&self) -> &Marker {
            &self.marker
        }
    }

    /// Error returned when parsing a `.sublime-syntax` definition.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum ParseSyntaxError {
        InvalidYaml(ScanError),
        Unsupported,
    }

    impl Display for ParseSyntaxError {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            match self {
                Self::InvalidYaml(_) => f.write_str("invalid YAML syntax definition"),
                Self::Unsupported => f.write_str("syntax highlighting is not supported"),
            }
        }
    }

    impl std::error::Error for ParseSyntaxError {}

    /// Error returned by [`Scope::new`] or [`ScopeSelectors::from_str`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ParseScopeError;

    impl Display for ParseScopeError {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            f.write_str("invalid TextMate scope")
        }
    }

    impl std::error::Error for ParseScopeError {}

    /// Inert TextMate scope token.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub struct Scope;

    impl Scope {
        pub fn new(_s: &str) -> Result<Self, ParseScopeError> {
            Ok(Self)
        }
    }

    /// Inert parsed TextMate scope selector list.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct ScopeSelectors;

    impl FromStr for ScopeSelectors {
        type Err = ParseScopeError;

        fn from_str(_s: &str) -> Result<Self, Self::Err> {
            Ok(Self)
        }
    }

    /// Minimal syntax metadata exposed by [`SyntaxSet::syntaxes`].
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct SyntaxReference {
        pub name: String,
        pub file_extensions: Vec<String>,
    }

    /// Inert syntax definition rejected by [`SyntaxDefinition::load_from_str`].
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct SyntaxDefinition;

    impl SyntaxDefinition {
        pub fn load_from_str(
            _s: &str,
            _lines_include_newline: bool,
            _fallback_name: Option<&str>,
        ) -> Result<Self, ParseSyntaxError> {
            Err(ParseSyntaxError::Unsupported)
        }
    }

    /// Always-empty syntax set.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct SyntaxSet;

    impl SyntaxSet {
        pub fn new() -> Self {
            Self
        }

        pub fn syntaxes(&self) -> &[SyntaxReference] {
            &[]
        }

        pub fn find_syntax_by_token(&self, _token: &str) -> Option<&SyntaxReference> {
            None
        }
    }

    /// Inert builder that always produces an empty [`SyntaxSet`].
    #[derive(Debug, Default)]
    pub struct SyntaxSetBuilder;

    impl SyntaxSetBuilder {
        pub fn new() -> Self {
            Self
        }

        pub fn add(&mut self, _syntax: SyntaxDefinition) {}

        pub fn build(self) -> SyntaxSet {
            SyntaxSet
        }
    }
}

pub mod highlighting {
    use std::io::Read;
    use std::ops::BitOr;

    use crate::LoadingError;
    use crate::parsing::{Scope, ScopeSelectors};

    /// RGBA color matching `syntect::highlighting::Color`.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub struct Color {
        pub r: u8,
        pub g: u8,
        pub b: u8,
        pub a: u8,
    }

    impl Color {
        pub const BLACK: Self = Self {
            r: 0,
            g: 0,
            b: 0,
            a: 0xFF,
        };
    }

    /// Bitmask for bold, italic, and underline text styles.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub struct FontStyle(u8);

    impl FontStyle {
        pub const BOLD: Self = Self(1);
        pub const ITALIC: Self = Self(2);
        pub const UNDERLINE: Self = Self(4);

        pub const fn empty() -> Self {
            Self(0)
        }

        pub const fn contains(self, other: Self) -> bool {
            (self.0 & other.0) == other.0
        }
    }

    impl BitOr for FontStyle {
        type Output = Self;

        fn bitor(self, rhs: Self) -> Self::Output {
            Self(self.0 | rhs.0)
        }
    }

    /// Resolved foreground, background, and font style for a highlighted span.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
    pub struct Style {
        pub foreground: Color,
        pub background: Color,
        pub font_style: FontStyle,
    }

    /// Partial style override stored on a [`ThemeItem`].
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
    pub struct StyleModifier {
        pub foreground: Option<Color>,
        pub background: Option<Color>,
        pub font_style: Option<FontStyle>,
    }

    /// Scope-to-style entry stored on a [`Theme`].
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct ThemeItem {
        pub scope: ScopeSelectors,
        pub style: StyleModifier,
    }

    /// Top-level theme defaults read by `typst-library`.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct ThemeSettings {
        pub foreground: Option<Color>,
    }

    /// Inert syntax-highlighting theme.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct Theme {
        pub name: Option<String>,
        pub author: Option<String>,
        pub settings: ThemeSettings,
        pub scopes: Vec<ThemeItem>,
    }

    /// Inert theme loader.
    #[derive(Debug, Default)]
    pub struct ThemeSet;

    impl ThemeSet {
        pub fn load_from_reader<R: Read>(_r: &mut R) -> Result<Theme, LoadingError> {
            Err(LoadingError::Unsupported)
        }
    }

    /// Inert scope-stack highlighter that always returns the theme's plain foreground style.
    #[derive(Debug, Copy, Clone)]
    pub struct Highlighter<'a> {
        theme: &'a Theme,
    }

    impl<'a> Highlighter<'a> {
        pub fn new(theme: &'a Theme) -> Self {
            Self { theme }
        }

        pub fn style_for_stack(&self, _stack: &[Scope]) -> Style {
            Style {
                foreground: self.theme.settings.foreground.unwrap_or(Color::BLACK),
                background: Color::default(),
                font_style: FontStyle::empty(),
            }
        }
    }
}

pub mod easy {
    use std::marker::PhantomData;

    use crate::Error;
    use crate::highlighting::{Color, FontStyle, Style, Theme};
    use crate::parsing::{SyntaxReference, SyntaxSet};

    /// Inert line highlighter that returns each line unhighlighted.
    #[derive(Debug, Copy, Clone)]
    pub struct HighlightLines<'a> {
        default_style: Style,
        _syntax: PhantomData<&'a SyntaxReference>,
    }

    impl<'a> HighlightLines<'a> {
        pub fn new(_syntax: &'a SyntaxReference, theme: &'a Theme) -> Self {
            Self {
                default_style: Style {
                    foreground: theme.settings.foreground.unwrap_or(Color::BLACK),
                    background: Color::default(),
                    font_style: FontStyle::empty(),
                },
                _syntax: PhantomData,
            }
        }

        pub fn highlight_line<'b>(
            &mut self,
            line: &'b str,
            _syntax_set: &SyntaxSet,
        ) -> Result<Vec<(Style, &'b str)>, Error> {
            Ok(vec![(self.default_style, line)])
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn scope_parsing_succeeds_and_loaders_stay_inert() {
        let scope = parsing::Scope::new("markup.heading.typst").expect("scope parses");
        let selectors: parsing::ScopeSelectors = "keyword, constant.language"
            .parse()
            .expect("selector parses");
        let theme = highlighting::Theme {
            name: Some("Test".to_string()),
            author: None,
            settings: highlighting::ThemeSettings::default(),
            scopes: vec![highlighting::ThemeItem {
                scope: selectors,
                style: highlighting::StyleModifier {
                    foreground: Some(highlighting::Color::BLACK),
                    background: None,
                    font_style: Some(
                        highlighting::FontStyle::BOLD | highlighting::FontStyle::ITALIC,
                    ),
                },
            }],
        };

        let hl = highlighting::Highlighter::new(&theme);
        let style = hl.style_for_stack(&[scope]);
        assert_eq!(style.foreground, highlighting::Color::BLACK);
        assert!(!style.font_style.contains(highlighting::FontStyle::BOLD));

        assert!(parsing::SyntaxDefinition::load_from_str("name: Rust", false, None).is_err());
        let mut cursor = Cursor::new(b"<plist/>".as_slice());
        assert!(highlighting::ThemeSet::load_from_reader(&mut cursor).is_err());

        let set = parsing::SyntaxSetBuilder::new().build();
        assert!(set.syntaxes().is_empty());
        assert!(set.find_syntax_by_token("rust").is_none());
    }

    #[test]
    fn cargo_lock_resolves_syntect_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"syntect\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no syntect entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves syntect from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/syntect no longer applies (Cargo only warns). Set the stub version \
                 to the one typst-library now requires and re-check its call sites, or delete the \
                 stub and its patch entry if Typst can now drop syntect by feature flag:\n{entry}"
            );
        }
    }
}

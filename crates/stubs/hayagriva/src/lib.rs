//! Inert stand-in for `hayagriva` 0.10.1, wired through `[patch.crates-io]` in the root
//! `Cargo.toml` to keep CSL styles, locale XMLs, BibLaTeX parsing, and `icu_collator` out of
//! `quire_wasm_bg.wasm`.
//!
//! - Upstream call site: `typst-library` 0.15.1, `src/model/bibliography.rs`, which loads
//!   bibliographies and formats citations. It is the only dependent in `Cargo.lock`.
//! - Why inert in Quire: the core never emits Typst `#bibliography` or `#cite` elements.
//!   `BibliographyElem::default` still instantiates `CslStyle::from_archived` for IEEE at element
//!   initialization, so `ArchivedStyle::get` returns an empty `Style::Independent`.
//! - Removal condition: delete this crate and its patch entry when Typst exposes a feature flag
//!   that drops bibliography support. If Typst moves to another `hayagriva` version, the
//!   `Cargo.lock` ratchet below fails: set the version in `Cargo.toml` to match and re-check the
//!   call site.
#![forbid(unsafe_code)]

use std::marker::PhantomData;

pub mod citationberg {
    use std::fmt::{self, Display as FmtDisplay, Formatter};

    /// Error returned when parsing a CSL XML style in this stub.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ParseStyleError;

    impl FmtDisplay for ParseStyleError {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            f.write_str("CSL bibliography styles are not supported")
        }
    }

    impl std::error::Error for ParseStyleError {}

    /// Top-level CSL style classification.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum StyleClass {
        #[default]
        InText,
        Note,
    }

    /// Minimal settings subset read by `typst-library`.
    #[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
    pub struct StyleSettings {
        pub class: StyleClass,
    }

    /// Inert CSL independent style.
    #[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
    pub struct IndependentStyle {
        pub settings: StyleSettings,
    }

    impl IndependentStyle {
        pub fn from_xml(_xml: &str) -> Result<Self, ParseStyleError> {
            Err(ParseStyleError)
        }
    }

    /// Either an independent or dependent CSL style.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum Style {
        Independent(IndependentStyle),
        Dependent,
    }

    /// Inert CSL locale data.
    #[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
    pub struct Locale;

    /// BCP-47 style locale tag wrapper.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct LocaleCode(pub String);

    /// CSL display attribute values matched by `typst-library`.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
    pub enum Display {
        Block,
        LeftMargin,
        RightInline,
        Indent,
    }

    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum FontStyle {
        #[default]
        Normal,
        Italic,
    }

    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum FontVariant {
        #[default]
        Normal,
        SmallCaps,
    }

    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum FontWeight {
        #[default]
        Normal,
        Bold,
        Light,
    }

    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum TextDecoration {
        #[default]
        None,
        Underline,
    }

    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
    pub enum VerticalAlign {
        #[default]
        None,
        Baseline,
        Sup,
        Sub,
    }

    pub mod taxonomy {
        /// CSL locator kinds.
        #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
        pub enum Locator {
            Custom,
        }
    }
}

pub mod archive {
    use crate::citationberg;

    /// Minimal built-in CSL style set covering `BibliographyElem`'s default IEEE style.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
    pub enum ArchivedStyle {
        InstituteOfElectricalAndElectronicsEngineers,
    }

    impl ArchivedStyle {
        pub fn all() -> &'static [Self] {
            &[Self::InstituteOfElectricalAndElectronicsEngineers]
        }

        pub fn by_name(_name: &str) -> Option<Self> {
            None
        }

        pub fn names(&self) -> &'static [&'static str] {
            &["ieee"]
        }

        pub fn display_name(&self) -> &'static str {
            "IEEE"
        }

        /// Returns an independent style so `CslStyle::from_archived` never hits its
        /// `unreachable!()` arm when `BibliographyElem::default` initializes.
        pub fn get(self) -> citationberg::Style {
            citationberg::Style::Independent(citationberg::IndependentStyle::default())
        }
    }

    pub fn locales() -> Vec<citationberg::Locale> {
        Vec::new()
    }
}

pub mod io {
    use std::ops::Range;

    use crate::Library;

    /// Location and message carried by a BibLaTeX parse or type error.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BibLaTeXErrorInfo {
        pub span: Range<usize>,
        pub kind: &'static str,
    }

    /// BibLaTeX decoding error enum matched by `typst-library`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum BibLaTeXError {
        Parse(BibLaTeXErrorInfo),
        Type(BibLaTeXErrorInfo),
    }

    pub fn from_yaml_str(_data: &str) -> Result<Library, serde_yaml::Error> {
        // `@` is a reserved indicator at the start of a YAML scalar, so `serde_yaml` always
        // returns an `Error` without needing extra dependencies.
        Err(serde_yaml::from_str::<()>("@").expect_err("reserved YAML token must fail"))
    }

    pub fn from_biblatex_str(_data: &str) -> Result<Library, Vec<BibLaTeXError>> {
        Err(vec![BibLaTeXError::Parse(BibLaTeXErrorInfo {
            span: 0..0,
            kind: "bibliographies are not supported",
        })])
    }
}

/// Chunked string stand-in exposed through [`FormatString::value`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ChunkedString;

impl ChunkedString {
    pub fn to_str(&self) -> &str {
        ""
    }
}

/// Formatted title wrapper returned by [`Entry::title`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct FormatString {
    pub value: ChunkedString,
}

/// Inert bibliography entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Entry;

impl Entry {
    pub fn key(&self) -> &str {
        ""
    }

    pub fn title(&self) -> Option<&FormatString> {
        None
    }
}

/// Empty bibliography library.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Library;

impl Library {
    pub fn is_empty(&self) -> bool {
        true
    }
}

impl IntoIterator for Library {
    type Item = Entry;
    type IntoIter = std::iter::Empty<Entry>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::empty()
    }
}

/// Opaque pass-through citation supplement locator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TransparentLocator;

impl TransparentLocator {
    pub fn new<T>(_payload: T) -> Self {
        Self
    }
}

/// Payload for [`SpecificLocator`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocatorPayload {
    Transparent(TransparentLocator),
}

/// Citation locator pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecificLocator(pub citationberg::taxonomy::Locator, pub LocatorPayload);

/// Special citation rendering forms.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum CitePurpose {
    Prose,
    Full,
    Author,
    Year,
}

/// Reference to an entry within a [`CitationRequest`].
#[derive(Debug, Clone)]
pub struct CitationItem<'a, T>(PhantomData<&'a T>);

impl<'a, T> CitationItem<'a, T> {
    pub fn new(
        _entry: &'a T,
        _locator: Option<SpecificLocator>,
        _locale: Option<citationberg::LocaleCode>,
        _hidden: bool,
        _purpose: Option<CitePurpose>,
    ) -> Self {
        Self(PhantomData)
    }
}

/// Citation rendering request.
#[derive(Debug, Clone)]
pub struct CitationRequest<'a, T>(PhantomData<&'a T>);

impl<'a, T> CitationRequest<'a, T> {
    pub fn new(
        _items: Vec<CitationItem<'a, T>>,
        _style: &'a citationberg::IndependentStyle,
        _locale: Option<citationberg::LocaleCode>,
        _locale_files: &'a [citationberg::Locale],
        _note_number: Option<usize>,
    ) -> Self {
        Self(PhantomData)
    }
}

/// Bibliography rendering request.
#[derive(Debug, Clone)]
pub struct BibliographyRequest<'a> {
    pub style: &'a citationberg::IndependentStyle,
    pub locale: Option<citationberg::LocaleCode>,
    pub locale_files: &'a [citationberg::Locale],
}

/// Text formatting flags carried on rendered bibliography output.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Formatting {
    pub font_style: citationberg::FontStyle,
    pub font_variant: citationberg::FontVariant,
    pub font_weight: citationberg::FontWeight,
    pub text_decoration: citationberg::TextDecoration,
    pub vertical_align: citationberg::VerticalAlign,
}

/// Formatted text segment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Formatted {
    pub text: String,
    pub formatting: Formatting,
}

/// Metadata attached to a rendered CSL element.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum ElemMeta {
    CitationNumber,
    Entry(usize),
}

/// Sequence of rendered CSL child nodes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElemChildren(pub Vec<ElemChild>);

impl ElemChildren {
    pub fn find_meta(&self, _meta: &ElemMeta) -> Option<&Elem> {
        None
    }
}

/// Rendered CSL container element.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Elem {
    pub children: ElemChildren,
    pub display: Option<citationberg::Display>,
    pub meta: Option<ElemMeta>,
}

/// Node in a rendered CSL tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElemChild {
    Text(Formatted),
    Elem(Elem),
    Markup(String),
    Link { text: Formatted, url: String },
    Transparent { cite_idx: usize, format: Formatting },
}

/// Rendered bibliography item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BibliographyItem {
    pub key: String,
    pub first_field: Option<ElemChild>,
    pub content: ElemChildren,
}

/// Rendered bibliography block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderedBibliography {
    pub items: Vec<BibliographyItem>,
    pub hanging_indent: bool,
}

/// Rendered citation group.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RenderedCitation {
    pub citation: ElemChildren,
}

/// Full output of [`BibliographyDriver::finish`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rendered {
    pub bibliography: Option<RenderedBibliography>,
    pub citations: Vec<RenderedCitation>,
}

/// Inert CSL driver that produces empty citations and no bibliography.
#[derive(Debug, Default)]
pub struct BibliographyDriver {
    citation_count: usize,
}

impl BibliographyDriver {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_citation_number_offset(self, _offset: usize) -> Self {
        self
    }

    pub fn citation<T>(&mut self, _req: CitationRequest<'_, T>) {
        self.citation_count += 1;
    }

    pub fn finish(self, _req: BibliographyRequest<'_>) -> Rendered {
        Rendered {
            bibliography: None,
            citations: vec![RenderedCitation::default(); self.citation_count],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_archived_style_is_independent_and_named() {
        let style = archive::ArchivedStyle::InstituteOfElectricalAndElectronicsEngineers;
        assert!(matches!(style.get(), citationberg::Style::Independent(_)));
        assert!(!style.names().is_empty());
        assert!(archive::ArchivedStyle::all().contains(&style));
        assert!(archive::ArchivedStyle::by_name("ieee").is_none());
        assert!(archive::locales().is_empty());
    }

    #[test]
    fn loaders_and_driver_stay_inert_without_panicking() {
        assert!(io::from_yaml_str("key:\n  type: book").is_err());
        assert!(io::from_biblatex_str("@book{key, title={Book}}").is_err());
        assert!(citationberg::IndependentStyle::from_xml("<style/>").is_err());

        let style = citationberg::IndependentStyle::default();
        let entry = Entry;
        let mut driver = BibliographyDriver::new().with_citation_number_offset(1);
        driver.citation(CitationRequest::new(
            vec![CitationItem::new(&entry, None, None, false, None)],
            &style,
            Some(citationberg::LocaleCode("en".to_string())),
            &[],
            None,
        ));
        let rendered = driver.finish(BibliographyRequest {
            style: &style,
            locale: None,
            locale_files: &[],
        });
        assert!(rendered.bibliography.is_none());
        assert_eq!(rendered.citations.len(), 1);
    }

    #[test]
    fn cargo_lock_resolves_hayagriva_to_this_stub() {
        let lock =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../Cargo.lock"))
                .expect("read workspace Cargo.lock");
        let entries: Vec<&str> = lock
            .split("[[package]]")
            .filter(|entry| entry.contains("\nname = \"hayagriva\"\n"))
            .collect();
        assert!(!entries.is_empty(), "Cargo.lock has no hayagriva entry");
        for entry in entries {
            assert!(
                !entry.contains("\nsource = "),
                "Cargo.lock resolves hayagriva from a registry, so the [patch.crates-io] stub in \
                 crates/stubs/hayagriva no longer applies (Cargo only warns). Set the stub \
                 version to the one typst-library now requires and re-check its call site, or \
                 delete the stub and its patch entry if Typst can now drop hayagriva by feature \
                 flag:\n{entry}"
            );
        }
    }
}

//! Code diagnostics follow the groups and paragraph tags in the finished pages.

use std::ops::Range;

use typst::foundations::{Label, Selector, Value};
use typst::introspection::{MetadataElem, Tag};
use typst::layout::{Em, Frame, FrameItem};
use typst::model::ParElem;
use typst::text::TextItem;
use typst_layout::PagedDocument;

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::model::LayoutSpec;

use super::markup::CODE_BLOCK_LABEL;
use super::preflight::FamilyGlyphTracker;
use super::{FontRegistry, is_ignorable_glyph_char};

// Some fixed-pitch fonts omit the flag. Check the advances on the actual
// printed face, so an unused face in the same family cannot mask a problem.
fn fixed_pitch(run: &TextItem) -> bool {
    let face = run.font.ttf();
    if face.is_monospaced() {
        return true;
    }
    let advances =
        ['i', 'M', '0'].map(|ch| face.glyph_index(ch).and_then(|id| run.font.x_advance(id.0)));
    matches!(advances, [Some(i), Some(m), Some(zero)] if i > Em::zero() && i == m && m == zero)
}

pub(super) fn check(
    document: &PagedDocument,
    layout: &LayoutSpec,
    fonts: &FontRegistry,
    window: Range<usize>,
    page_base: usize,
    out: &mut Vec<StructuredWarning>,
) {
    let label =
        Label::new(typst::utils::PicoStr::constant(CODE_BLOCK_LABEL)).expect("valid static label");
    if document
        .introspector()
        .elements()
        .query(&Selector::Label(label))
        .is_empty()
    {
        return;
    }
    let mono = layout.monospace_font();
    let mut code = PrintedCode {
        label,
        mono,
        fonts,
        glyphs: mono
            .filter(|m| fonts.has_family(m))
            .map(FamilyGlyphTracker::new),
        first_page: None,
        first_missing: None,
        first_proportional: None,
        line: None,
        widest: None,
        count: 0,
    };
    // A preview can open halfway through a wrapped line. Keep its measurement
    // from the previous page, but only sample text in the returned window.
    for (i, page) in document.pages().iter().take(window.end).enumerate() {
        let printed = window.contains(&i).then(|| page_base.saturating_add(i + 1));
        code.walk(&page.frame, printed, false);
    }
    code.finish_line();
    if code.first_page.is_none() {
        return;
    }
    match mono {
        None => out.push(
            StructuredWarning::from(WarningDetail::PreformattedWithoutMonospaceFont)
                .on_page(code.first_page),
        ),
        Some(m) if code.glyphs.is_none() => {
            out.push(
                StructuredWarning::from(WarningDetail::MonospaceFontFallback {
                    requested_font: m.into(),
                })
                .on_page(code.first_page),
            );
        }
        Some(m) if code.first_proportional.is_some() => {
            out.push(
                StructuredWarning::from(WarningDetail::MonospaceFontNotFixedPitch {
                    font_family: m.into(),
                })
                .on_page(code.first_proportional),
            );
        }
        _ => {}
    }
    if let Some(line) = code.widest {
        out.push(
            StructuredWarning::preformatted_lines_exceed_measure(
                code.count,
                line.width_mm,
                line.measure_mm,
                line.sample,
            )
            .on_page(line.page),
        );
    }
    if let Some(warning) = code.glyphs.and_then(FamilyGlyphTracker::into_code_warning) {
        out.push(warning.on_page(code.first_missing));
    }
}

const SAMPLE_CHARS: usize = 48;

struct CodeLine {
    measure_mm: f64,
    width_mm: f64,
    page: Option<usize>,
    sample: String,
}

struct PrintedCode<'a> {
    label: Label,
    mono: Option<&'a str>,
    fonts: &'a FontRegistry,
    glyphs: Option<FamilyGlyphTracker<'a>>,
    first_page: Option<usize>,
    first_missing: Option<usize>,
    first_proportional: Option<usize>,
    line: Option<CodeLine>,
    widest: Option<CodeLine>,
    count: usize,
}

impl PrintedCode<'_> {
    fn walk(&mut self, frame: &Frame, page: Option<usize>, in_code: bool) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(group) => {
                    self.walk(
                        &group.frame,
                        page,
                        in_code || group.label == Some(self.label),
                    );
                }
                FrameItem::Tag(Tag::Start(elem, ..)) if in_code => {
                    if elem.is::<ParElem>() {
                        self.finish_line();
                    } else if let Some(meta) = elem.to_packed::<MetadataElem>()
                        && let Value::Dict(dict) = &meta.value
                        && let Ok(Value::Length(width)) = dict.get("width")
                        && let Ok(Value::Length(measure)) = dict.get("measure")
                    {
                        self.line = Some(CodeLine {
                            width_mm: width.abs.to_mm(),
                            measure_mm: measure.abs.to_mm(),
                            page: None,
                            sample: String::new(),
                        });
                    }
                }
                FrameItem::Text(run) if in_code && let Some(page) = page => self.observe(run, page),
                _ => {}
            }
        }
    }

    fn finish_line(&mut self) {
        if let Some(line) = self.line.take()
            && line.page.is_some()
        {
            self.count += 1;
            if self
                .widest
                .as_ref()
                .is_none_or(|w| line.width_mm > w.width_mm)
            {
                self.widest = Some(line);
            }
        }
    }

    fn observe(&mut self, run: &TextItem, page: usize) {
        if run.text.chars().any(|c| !is_ignorable_glyph_char(c)) {
            self.first_page.get_or_insert(page);
            if let Some(line) = &mut self.line {
                line.page.get_or_insert(page);
            }
            if self.first_proportional.is_none()
                && self
                    .mono
                    .is_some_and(|m| run.font.info().family.eq_ignore_ascii_case(m))
                && !fixed_pitch(run)
            {
                self.first_proportional = Some(page);
            }
            if let Some(glyphs) = &mut self.glyphs
                && glyphs.scan_str(self.fonts, &run.text)
            {
                self.first_missing.get_or_insert(page);
            }
        }
        let Some(line) = &mut self.line else { return };
        if line.page != Some(page) {
            return;
        }
        let len = line.sample.chars().count();
        if len <= SAMPLE_CHARS {
            let text = if len == 0 {
                run.text.trim_start()
            } else {
                &run.text
            };
            let mut chars = text.chars().map(|c| if c == '\u{a0}' { ' ' } else { c });
            line.sample.extend(chars.by_ref().take(SAMPLE_CHARS - len));
            if chars.next().is_some() {
                line.sample.push('…');
            }
        }
    }
}

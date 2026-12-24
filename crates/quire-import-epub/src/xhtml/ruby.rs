//! Ruby annotations, from `<ruby>` markup or from `<span class="ruby">` containers whose child
//! spans carry `rb`, `rt`, and `rp` classes.

use std::ops::Range;

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::postprocess::collapse_title_ws;
use quire_core::model::Inline;

use super::dom::{Dom, NodeId};
use super::push_styled_inlines;
use super::tags::Tag;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Rb,
    Rt,
    Rp,
    Other,
}

/// Whether `n` starts a ruby annotation: a `<ruby>` element or a `ruby`-classed `<span>`.
pub(super) fn is_ruby_root(dom: &Dom, n: NodeId) -> bool {
    match dom.tag(n) {
        Tag::Ruby => true,
        Tag::Span => span_class_tokens(dom, n).any(|t| t.eq_ignore_ascii_case("ruby")),
        _ => false,
    }
}

fn span_class_tokens(dom: &Dom, n: NodeId) -> impl Iterator<Item = &str> {
    dom.attr(n, "class").unwrap_or_default().split_whitespace()
}

/// The role of an element inside a ruby annotation.
pub(super) fn role(dom: &Dom, n: NodeId) -> Role {
    match dom.tag(n) {
        Tag::Rb => Role::Rb,
        Tag::Rt => Role::Rt,
        Tag::Rp => Role::Rp,
        Tag::Span => {
            let mut role = Role::Other;
            for tok in span_class_tokens(dom, n) {
                if tok.eq_ignore_ascii_case("xhtml_rb") || tok.eq_ignore_ascii_case("rb") {
                    role = Role::Rb;
                } else if tok.eq_ignore_ascii_case("xhtml_rt") || tok.eq_ignore_ascii_case("rt") {
                    role = Role::Rt;
                } else if tok.eq_ignore_ascii_case("xhtml_rp") || tok.eq_ignore_ascii_case("rp") {
                    role = Role::Rp;
                }
            }
            role
        }
        _ => Role::Other,
    }
}

/// Base and annotation text gathered from one ruby annotation, paired in source order.
#[derive(Default)]
pub(super) struct RubyText {
    base: String,
    /// The labels of the note references in `base`, in order.
    labels: Vec<Label>,
    rt: String,
    pairs: Vec<(String, String)>,
    /// The notes cited so far, each with the place in `pairs` of the pair that cites it. A ruby
    /// holds only text, so each stands right after that pair.
    notes: Vec<(usize, Inline)>,
}

/// The text of a note reference in the base of a ruby annotation.
struct Label {
    /// Its bytes in `RubyText::base`.
    bytes: Range<usize>,
    is_marker: bool,
}

/// Where text inside a ruby annotation goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Base,
    /// The base, as the label of a note reference.
    Label {
        /// It reads as a note marker, not as a word.
        is_marker: bool,
        /// The one pair it is in (`RubyText::pair`), for a reference that its own `</a>` never
        /// closed. The text of that link after the pair is base text.
        only_in: Option<usize>,
    },
    Annotation,
    Parenthesis,
}

impl RubyText {
    /// Gathers the text under ruby root `n`, without the hidden and skipped elements that the body
    /// flow leaves out.
    pub(super) fn collect(
        dom: &Dom,
        n: NodeId,
        content_budget: &mut ImportContentBudget,
    ) -> Result<Self, ImportError> {
        let mut text = Self::default();
        text.walk(dom, n, Mode::Base, content_budget)?;
        Ok(text)
    }

    fn walk(
        &mut self,
        dom: &Dom,
        n: NodeId,
        mode: Mode,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        for child in dom.children(n) {
            if dom.is_text(child) {
                self.push_text(dom.text(child), mode, content_budget)?;
                continue;
            }
            if dom.self_closed(child) || dom.pruned(child) {
                continue;
            }
            match role(dom, child) {
                Role::Rb => {
                    self.begin_base(content_budget)?;
                    self.walk(dom, child, Mode::Base, content_budget)?;
                }
                Role::Rt => {
                    self.walk(dom, child, Mode::Annotation, content_budget)?;
                    self.end_annotation(content_budget)?;
                }
                Role::Rp => self.walk(dom, child, Mode::Parenthesis, content_budget)?,
                Role::Other => self.walk(dom, child, mode, content_budget)?,
            }
        }
        Ok(())
    }

    /// An `rb` starts the next base text, closing a pair that already has its annotation.
    pub(super) fn begin_base(
        &mut self,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if self.rt.is_empty() {
            return Ok(());
        }
        self.push_pair(content_budget)
    }

    /// The end of an `rt` closes the pair it annotates.
    pub(super) fn end_annotation(
        &mut self,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if self.base.is_empty() && self.rt.is_empty() {
            return Ok(());
        }
        self.push_pair(content_budget)
    }

    fn push_pair(&mut self, content_budget: &mut ImportContentBudget) -> Result<(), ImportError> {
        let pair = self.take_pair();
        self.pairs.push(pair);
        content_budget.check_pending_inlines(self.pairs.len())
    }

    /// The base so far and its annotation. A note takes the place of its label, as it does in the
    /// text around a ruby, but not of what the annotation is for: a word in the base, or a marker
    /// that is all of it.
    fn take_pair(&mut self) -> (String, String) {
        let (base, rt) = (std::mem::take(&mut self.base), std::mem::take(&mut self.rt));
        let labels = std::mem::take(&mut self.labels);
        if labels.is_empty() {
            return (base, rt);
        }
        let is_annotated = !rt.trim().is_empty();
        let mut kept = String::with_capacity(base.len());
        let mut end = 0;
        for label in labels
            .into_iter()
            .filter(|label| label.is_marker || !is_annotated)
        {
            kept.push_str(&base[end..label.bytes.start]);
            end = label.bytes.end;
        }
        kept.push_str(&base[end..]);
        if is_annotated && kept.trim().is_empty() {
            return (base, rt);
        }
        (kept, rt)
    }

    /// The place of the current pair.
    pub(super) fn pair(&self) -> usize {
        self.pairs.len()
    }

    /// Puts `note`, cited here, after the pair around it.
    pub(super) fn push_note(&mut self, note: Inline) {
        self.notes.push((self.pair(), note));
    }

    pub(super) fn push_text(
        &mut self,
        txt: &str,
        mode: Mode,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        match mode {
            Mode::Parenthesis => {}
            Mode::Annotation => {
                content_budget.add_text_bytes(txt.len())?;
                self.rt.push_str(txt);
            }
            Mode::Label { is_marker, only_in }
                if only_in.is_none_or(|pair| pair == self.pair()) =>
            {
                content_budget.add_text_words(txt)?;
                let start = self.base.len();
                self.base.push_str(txt);
                self.labels.push(Label {
                    bytes: start..self.base.len(),
                    is_marker,
                });
            }
            Mode::Base | Mode::Label { .. } => {
                content_budget.add_text_words(txt)?;
                self.base.push_str(txt);
            }
        }
        Ok(())
    }

    /// Appends the annotation to `target`: a `Ruby` inline per annotated pair, plain styled
    /// text for base text without an annotation, and each note after the pair that cites it.
    pub(super) fn finish_into(
        mut self,
        target: &mut Vec<Inline>,
        style: super::TextStyle,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.base.is_empty() || !self.rt.is_empty() {
            let pair = self.take_pair();
            self.pairs.push(pair);
        }
        let mut notes = self.notes.into_iter().peekable();
        for (i, (raw_base, raw_rt)) in self.pairs.into_iter().enumerate() {
            let base = collapse_title_ws(&raw_base);
            let annotation = collapse_title_ws(&raw_rt);
            if !base.is_empty() && !annotation.is_empty() {
                let mut count = 1usize;
                let mut node = Inline::Ruby { base, annotation };
                if style.em {
                    node = Inline::Emphasis(vec![node]);
                    count += 1;
                }
                if style.strong {
                    node = Inline::Strong(vec![node]);
                    count += 1;
                }
                content_budget.add_inlines(count)?;
                target.push(node);
            } else if !base.is_empty() {
                push_styled_inlines(target, base, style, content_budget)?;
            }
            while let Some((_, note)) = notes.next_if(|&(pair, _)| pair == i) {
                target.push(note);
            }
        }
        target.extend(notes.map(|(_, note)| note));
        Ok(())
    }
}

//! Ruby annotations, from `<ruby>` markup or from `<span class="ruby">` containers whose child
//! spans carry `rb`, `rt`, and `rp` classes.

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::postprocess::collapse_ws;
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
    rt: String,
    pairs: Vec<(String, String)>,
}

/// Where text inside a ruby annotation goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Base,
    Annotation,
    Parenthesis,
}

impl RubyText {
    /// Gathers the text under ruby root `n`. With `prune`, hidden and skipped elements are left
    /// out the way the body flow leaves them out.
    pub(super) fn collect(
        dom: &Dom,
        n: NodeId,
        prune: bool,
        content_budget: &mut ImportContentBudget,
    ) -> Result<Self, ImportError> {
        let mut text = Self::default();
        text.walk(dom, n, Mode::Base, prune, content_budget)?;
        Ok(text)
    }

    fn walk(
        &mut self,
        dom: &Dom,
        n: NodeId,
        mode: Mode,
        prune: bool,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        for child in dom.children(n) {
            if dom.is_text(child) {
                self.push_text(dom.text(child), mode, content_budget)?;
                continue;
            }
            if dom.self_closed(child) || (prune && dom.pruned(child)) {
                continue;
            }
            match role(dom, child) {
                Role::Rb => {
                    self.begin_base(content_budget)?;
                    self.walk(dom, child, Mode::Base, prune, content_budget)?;
                }
                Role::Rt => {
                    self.walk(dom, child, Mode::Annotation, prune, content_budget)?;
                    self.end_annotation(content_budget)?;
                }
                Role::Rp => self.walk(dom, child, Mode::Parenthesis, prune, content_budget)?,
                Role::Other => self.walk(dom, child, mode, prune, content_budget)?,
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
        self.pairs
            .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        content_budget.check_pending_inlines(self.pairs.len())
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
            Mode::Base => {
                content_budget.add_text_words(txt)?;
                self.base.push_str(txt);
            }
        }
        Ok(())
    }

    /// Appends the annotation to `target`: a `Ruby` inline per annotated pair, plain styled
    /// text for base text without an annotation.
    pub(super) fn finish_into(
        mut self,
        target: &mut Vec<Inline>,
        style: super::TextStyle,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
        for (raw_base, raw_rt) in self.pairs {
            let base = collapse_ws(&raw_base);
            let annotation = collapse_ws(&raw_rt);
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
        }
        Ok(())
    }
}

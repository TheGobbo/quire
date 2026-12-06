use quick_xml::events::BytesStart;

use quire_core::importer::ImportError;
use quire_core::importer::budget::ImportContentBudget;
use quire_core::importer::postprocess::collapse_ws;
use quire_core::model::Inline;

use crate::opf::attr_value;

use super::push_styled_inlines;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RubySpanRole {
    Container,
    Rb,
    Rt,
    Rp,
    Other,
}

pub(super) fn classify_ruby_span(e: &BytesStart<'_>, ruby_active: bool) -> Option<RubySpanRole> {
    let cls = attr_value(e, "class")?;
    let mut role = None;
    for tok in cls.split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "ruby" if !ruby_active => return Some(RubySpanRole::Container),
            "xhtml_rb" | "rb" if ruby_active => role = Some(RubySpanRole::Rb),
            "xhtml_rt" | "rt" if ruby_active => role = Some(RubySpanRole::Rt),
            "xhtml_rp" | "rp" if ruby_active => role = Some(RubySpanRole::Rp),
            _ => {}
        }
    }
    if ruby_active {
        Some(role.unwrap_or(RubySpanRole::Other))
    } else {
        None
    }
}

#[derive(Default)]
pub(super) struct RubyState {
    pub(super) active: bool,
    in_rt: bool,
    pub(super) in_rp: bool,
    base: String,
    rt: String,
    pairs: Vec<(String, String)>,
    pub(super) span_stack: Vec<RubySpanRole>,
}

impl RubyState {
    pub(super) fn reset(&mut self) {
        self.active = false;
        self.in_rt = false;
        self.in_rp = false;
        self.base.clear();
        self.rt.clear();
        self.pairs.clear();
        self.span_stack.clear();
    }

    pub(super) fn start(&mut self) {
        self.reset();
        self.active = true;
    }

    pub(super) fn start_span(&mut self) {
        self.reset();
        self.active = true;
        self.span_stack.push(RubySpanRole::Container);
    }

    pub(super) fn enter_span(
        &mut self,
        role: RubySpanRole,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        match role {
            RubySpanRole::Rb => self.start_rb(content_budget)?,
            RubySpanRole::Rt => self.start_rt(),
            RubySpanRole::Rp => self.in_rp = true,
            RubySpanRole::Container | RubySpanRole::Other => {}
        }
        self.span_stack.push(role);
        Ok(())
    }

    pub(super) fn leave_span(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        let Some(role) = self.span_stack.pop() else {
            return Ok(());
        };
        match role {
            RubySpanRole::Rp => self.in_rp = false,
            RubySpanRole::Rt => self.end_rt(content_budget)?,
            RubySpanRole::Container => {
                self.finish_into(
                    target,
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                    content_budget,
                )?;
            }
            RubySpanRole::Rb | RubySpanRole::Other => {}
        }
        Ok(())
    }

    pub(super) fn start_rb(
        &mut self,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
            content_budget.check_pending_inlines(self.pairs.len())?;
        }
        self.in_rt = false;
        Ok(())
    }

    pub(super) fn start_rt(&mut self) {
        self.in_rt = true;
    }

    pub(super) fn end_rt(
        &mut self,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        self.in_rt = false;
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
            content_budget.check_pending_inlines(self.pairs.len())?;
        }
        Ok(())
    }

    pub(super) fn push_text(
        &mut self,
        txt: &str,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if self.in_rp {
            return Ok(());
        }
        if self.in_rt {
            content_budget.add_text_bytes(txt.len())?;
            self.rt.push_str(txt);
        } else {
            content_budget.add_text_words(txt)?;
            self.base.push_str(txt);
        }
        Ok(())
    }

    pub(super) fn finish_into(
        &mut self,
        target: &mut Vec<Inline>,
        em_depth: usize,
        strong_depth: usize,
        sup_depth: usize,
        sub_depth: usize,
        content_budget: &mut ImportContentBudget,
    ) -> Result<(), ImportError> {
        if !self.base.is_empty() || !self.rt.is_empty() {
            self.pairs
                .push((std::mem::take(&mut self.base), std::mem::take(&mut self.rt)));
        }
        let pairs = std::mem::take(&mut self.pairs);
        self.reset();
        for (raw_base, raw_rt) in pairs {
            let base = collapse_ws(&raw_base);
            let annotation = collapse_ws(&raw_rt);
            if !base.is_empty() && !annotation.is_empty() {
                let mut count = 1usize;
                let mut node = Inline::Ruby { base, annotation };
                if em_depth > 0 {
                    node = Inline::Emphasis(vec![node]);
                    count += 1;
                }
                if strong_depth > 0 {
                    node = Inline::Strong(vec![node]);
                    count += 1;
                }
                content_budget.add_inlines(count)?;
                target.push(node);
            } else if !base.is_empty() {
                push_styled_inlines(
                    target,
                    base,
                    em_depth,
                    strong_depth,
                    sup_depth,
                    sub_depth,
                    content_budget,
                )?;
            }
        }
        Ok(())
    }
}

use std::collections::HashMap;

use crate::error::SpecError;
use crate::model::{
    NodeId, PhysicalBook, Project, ProjectSource, Work, bounds::MAX_PAGE_SUBTITLE_CHARS,
    validate_text_field,
};

pub(crate) fn active_pattern(books: &[PhysicalBook]) -> Option<&str> {
    books
        .iter()
        .find_map(|book| book.subtitle_pattern.as_deref())
}

/// A partition has one pattern and any number of literal overrides. Resolve group
/// names once for the whole partition, only for patterns that use them.
pub(super) struct Pattern<'a> {
    text: &'a str,
    total: String,
    groups: HashMap<NodeId, NodeId>,
    titles: HashMap<NodeId, String>,
}

impl<'a> Pattern<'a> {
    pub(super) fn new(work: &Work, text: &'a str, total: usize) -> Result<Self, SpecError> {
        validate_text_field(text, "split.subtitle_pattern", MAX_PAGE_SUBTITLE_CHARS)?;
        let mut pattern = Self {
            text,
            total: total.to_string(),
            groups: HashMap::new(),
            titles: HashMap::new(),
        };
        if text.contains("{volume}") {
            pattern.titles = work.resolved_titles();
            for (id, trail) in work.resolved_ancestor_containers_map(&pattern.titles) {
                if let Some((outer, _)) = trail.first() {
                    pattern.groups.insert(id, *outer);
                }
            }
            // A container with introductory prose can itself be a printed leaf.
            for root in work.tree.iter().filter(|node| !node.children.is_empty()) {
                pattern.groups.insert(root.id, root.id);
            }
        }
        Ok(pattern)
    }

    pub(super) fn render(&self, index: usize, ids: &[NodeId]) -> Result<Option<String>, SpecError> {
        let group = ids
            .iter()
            .find_map(|id| self.groups.get(id))
            .and_then(|id| self.titles.get(id))
            .map_or("", String::as_str);
        // Bound archived titles before a repeated {volume} can multiply their size.
        validate_text_field(group, "split.subtitle", MAX_PAGE_SUBTITLE_CHARS)?;
        let line = self
            .text
            .replace("{n}", &(index + 1).to_string())
            .replace("{total}", &self.total)
            .replace("{volume}", group);
        let line = line.trim();
        validate_text_field(line, "split.subtitle", MAX_PAGE_SUBTITLE_CHARS)?;
        Ok((!line.is_empty()).then(|| line.to_owned()))
    }
}

/// Validate the entire new set before changing a line. A longer group name or
/// the extra digit of a new book count can make an otherwise valid line too long.
pub(crate) fn revised_lines(
    work: &Work,
    books: &[PhysicalBook],
    edited_titles: HashMap<NodeId, String>,
) -> Result<Vec<(usize, Option<String>)>, SpecError> {
    let Some(text) = active_pattern(books) else {
        return Ok(Vec::new());
    };
    let mut pattern = Pattern::new(work, text, books.len())?;
    pattern.titles.extend(edited_titles);
    let mut lines = Vec::new();
    for (index, book) in books.iter().enumerate() {
        if let Some(source) = &book.subtitle_pattern {
            if source != text {
                return Err(SpecError::Structure(
                    "physical books must share one subtitle pattern".into(),
                ));
            }
            lines.push((index, pattern.render(index, &book.node_ids)?));
        }
    }
    Ok(lines)
}

pub(crate) fn refresh(work: &Work, books: &mut [PhysicalBook]) -> Result<(), SpecError> {
    for (index, line) in revised_lines(work, books, HashMap::new())? {
        books[index].subtitle = line;
    }
    Ok(())
}

impl Project {
    pub(crate) fn refresh_book_subtitles(&mut self) -> Result<(), SpecError> {
        if let ProjectSource::Literary(work) = &self.source {
            refresh(work, &mut self.volumes)?;
        }
        Ok(())
    }
}

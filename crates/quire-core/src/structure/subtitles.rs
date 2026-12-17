use std::collections::HashMap;

use crate::error::SpecError;
use crate::model::{
    ChapterNumbers, LayoutSpec, NodeId, PhysicalBook, Project, ProjectSource, Work,
    bounds::MAX_PAGE_SUBTITLE_CHARS, validate_text_field,
};

pub(crate) fn active_pattern(books: &[PhysicalBook]) -> Option<&str> {
    books
        .iter()
        .find_map(|book| book.subtitle_pattern.as_deref())
}

/// A partition has one pattern and any number of literal overrides. Resolve group
/// names once for each book language, only for patterns that use them.
pub(super) struct Pattern<'a> {
    work: &'a Work,
    text: &'a str,
    total: String,
    groups: HashMap<NodeId, NodeId>,
    edited_titles: HashMap<NodeId, String>,
    titles: HashMap<Option<String>, HashMap<NodeId, String>>,
    numbers: ChapterNumbers,
}

impl<'a> Pattern<'a> {
    /// `numbers` are the chapter numbers of the books this pattern names.
    pub(super) fn new(
        work: &'a Work,
        text: &'a str,
        total: usize,
        numbers: ChapterNumbers,
    ) -> Result<Self, SpecError> {
        validate_text_field(text, "split.subtitle_pattern", MAX_PAGE_SUBTITLE_CHARS)?;
        let mut pattern = Self {
            work,
            text,
            total: total.to_string(),
            groups: HashMap::new(),
            edited_titles: HashMap::new(),
            titles: HashMap::new(),
            numbers,
        };
        if text.contains("{volume}") {
            for (id, trail) in work.ancestor_containers_map() {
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

    pub(super) fn render(
        &mut self,
        index: usize,
        ids: &[NodeId],
        layout: &LayoutSpec,
    ) -> Result<Option<String>, SpecError> {
        let group = match ids.iter().find_map(|id| self.groups.get(id)) {
            Some(id) => match self.edited_titles.get(id) {
                Some(title) => title,
                None => self
                    .titles
                    .entry(layout.language().map(str::to_owned))
                    .or_insert_with(|| self.work.resolved_titles_for(layout, &self.numbers))
                    .get(id)
                    .map_or("", String::as_str),
            },
            None => "",
        };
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
    let mut pattern = Pattern::new(work, text, books.len(), work.chapter_numbers_in(books))?;
    pattern.edited_titles = edited_titles;
    let mut lines = Vec::new();
    for (index, book) in books.iter().enumerate() {
        if let Some(source) = &book.subtitle_pattern {
            if source != text {
                return Err(SpecError::Structure(
                    "physical books must share one subtitle pattern".into(),
                ));
            }
            lines.push((index, pattern.render(index, &book.node_ids, &book.layout)?));
        }
    }
    Ok(lines)
}

/// One book's generated line after its settings change, or `None` when its subtitle is its own.
pub(crate) fn line_after(
    work: &Work,
    books: &[PhysicalBook],
    changed: &PhysicalBook,
) -> Result<Option<Option<String>>, SpecError> {
    let (Some(text), Some(index)) = (
        changed.subtitle_pattern.as_deref(),
        books.iter().position(|book| book.id == changed.id),
    ) else {
        return Ok(None);
    };
    Pattern::new(work, text, books.len(), work.chapter_numbers_in(books))?
        .render(index, &changed.node_ids, &changed.layout)
        .map(Some)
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

use crate::command::MoveDirection;
use crate::error::{ErrorReason, SessionError};
use crate::model::{Block, Inline, NodeId, Work, is_cjk_char, normalize_inlines};
use crate::structure::relocation::BlockRelocation;

use super::plain_text_of_inlines;

pub(crate) enum BlockRepair {
    Split(usize),
    Join,
    Move(MoveDirection),
}

pub(super) fn can_join(blocks: &[Block], index: usize) -> bool {
    index > 0
        && matches!(
            blocks.get(index - 1..=index),
            Some([Block::Paragraph { .. }, Block::Paragraph { .. }])
        )
}

pub(super) fn figure_target(
    blocks: &[Block],
    index: usize,
    direction: MoveDirection,
) -> Option<usize> {
    if !matches!(blocks.get(index), Some(Block::Image { .. })) {
        return None;
    }
    match direction {
        MoveDirection::Up => index.checked_sub(1),
        MoveDirection::Down => (index + 1 < blocks.len()).then_some(index + 1),
    }
}

impl BlockRepair {
    pub(crate) fn action(&self) -> &'static str {
        match self {
            Self::Split(_) => "split_paragraph",
            Self::Join => "join_paragraph",
            Self::Move(_) => "move_figure",
        }
    }

    fn invalid(&self) -> SessionError {
        let (reason, message) = match self {
            Self::Split(_) => (
                ErrorReason::InvalidParagraphSplit,
                "Split a paragraph between two non-empty parts, outside footnotes and ruby annotations.",
            ),
            Self::Join => (
                ErrorReason::InvalidParagraphJoin,
                "Only consecutive paragraphs can be joined.",
            ),
            Self::Move(_) => (
                ErrorReason::InvalidFigureMove,
                "An image can move only to a neighboring block in the same chapter.",
            ),
        };
        SessionError::Rejected {
            reason,
            message: message.into(),
        }
    }

    /// Return the block to focus and the map for all position-keyed settings.
    pub(crate) fn apply(
        &self,
        work: &mut Work,
        id: NodeId,
        index: usize,
    ) -> Result<(usize, BlockRelocation), SessionError> {
        let invalid = || self.invalid();
        let blocks = &mut work.find_node_mut(id).ok_or_else(invalid)?.blocks;
        let mut relocation = BlockRelocation::default();
        relocation.push_run(id, 0, Some((id, 0)));
        let target = match *self {
            Self::Split(offset) => {
                let Some(Block::Paragraph { content, align }) = blocks.get_mut(index) else {
                    return Err(invalid());
                };
                let (left, right) = split_paragraph(content, offset).ok_or_else(invalid)?;
                *content = left;
                let next = Block::Paragraph {
                    content: right,
                    align: *align,
                };
                blocks.insert(index + 1, next);
                relocation.push_run(id, index + 1, Some((id, index + 2)));
                index + 1
            }
            Self::Join => {
                if !can_join(blocks, index) {
                    return Err(invalid());
                }
                let Block::Paragraph { content: right, .. } = blocks.remove(index) else {
                    unreachable!()
                };
                let Block::Paragraph { content: left, .. } = &mut blocks[index - 1] else {
                    unreachable!()
                };
                let needs_space = |ch: char| !ch.is_whitespace() && !is_cjk_char(ch);
                if plain_text_of_inlines(left)
                    .chars()
                    .next_back()
                    .is_some_and(needs_space)
                    && plain_text_of_inlines(&right)
                        .chars()
                        .next()
                        .is_some_and(needs_space)
                {
                    left.push(Inline::Text(" ".into()));
                }
                left.extend(right);
                *left = normalize_inlines(std::mem::take(left));
                relocation = BlockRelocation::delete(id, &[index]);
                index - 1
            }
            Self::Move(direction) => {
                let dest = figure_target(blocks, index, direction).ok_or_else(invalid)?;
                blocks.swap(index, dest);
                let first = index.min(dest);
                relocation.push_run(id, first, Some((id, first + 1)));
                relocation.push_run(id, first + 1, Some((id, first)));
                relocation.push_run(id, first + 2, Some((id, first + 2)));
                dest
            }
        };
        Ok((target, relocation))
    }
}

fn split_paragraph(content: &[Inline], offset: usize) -> Option<(Vec<Inline>, Vec<Inline>)> {
    let plain = plain_text_of_inlines(content);
    let (at, _) = plain.char_indices().nth(offset)?;
    let (left, right) = plain.split_at(at);
    if left.trim().is_empty() || right.trim().is_empty() {
        return None;
    }
    let mut remaining = at;
    let (mut left, mut right) = split_runs(content, &mut remaining)?;
    trim_edge(&mut left, false);
    trim_edge(&mut right, true);
    Some((left, right))
}

/// The caret has already been converted to a byte boundary in the plain projection.
/// A footnote (including its synthetic brackets) or ruby reading belongs to one side.
fn split_runs(content: &[Inline], remaining: &mut usize) -> Option<(Vec<Inline>, Vec<Inline>)> {
    let mut left = vec![];
    let mut right = vec![];
    for run in content {
        if *remaining == 0 {
            right.push(run.clone());
            continue;
        }
        match run {
            Inline::Strong(children) | Inline::Emphasis(children) => {
                let wrap = if matches!(run, Inline::Strong(_)) {
                    Inline::Strong
                } else {
                    Inline::Emphasis
                };
                let (a, b) = split_runs(children, remaining)?;
                if !a.is_empty() {
                    left.push(wrap(a));
                }
                if !b.is_empty() {
                    right.push(wrap(b));
                }
            }
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s)
                if *remaining < s.len() =>
            {
                let wrap = match run {
                    Inline::Superscript(_) => Inline::Superscript,
                    Inline::Subscript(_) => Inline::Subscript,
                    _ => Inline::Text,
                };
                let (a, b) = s.split_at(*remaining);
                left.push(wrap(a.into()));
                right.push(wrap(b.into()));
                *remaining = 0;
            }
            _ => {
                let mut text = String::new();
                run.plain_text(&mut text);
                *remaining = remaining.checked_sub(text.len())?;
                left.push(run.clone());
            }
        }
    }
    Some((left, right))
}

fn trim_edge(runs: &mut Vec<Inline>, start: bool) {
    let mut removed = 0;
    for i in 0..runs.len() {
        let index = if start { i } else { runs.len() - 1 - i };
        let empty = match &mut runs[index] {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                *s = if start { s.trim_start() } else { s.trim_end() }.to_owned();
                s.is_empty()
            }
            Inline::Strong(children) | Inline::Emphasis(children) => {
                trim_edge(children, start);
                children.is_empty()
            }
            Inline::LineBreak => true,
            Inline::Ruby { .. } | Inline::Footnote(_) => false,
        };
        if !empty {
            break;
        }
        removed += 1;
    }
    if start {
        runs.drain(..removed);
    } else {
        runs.truncate(runs.len() - removed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_trims_nested_whitespace_and_requires_two_nonblank_halves() {
        for wrap in [Inline::Superscript, Inline::Subscript, Inline::Text] {
            let input = [Inline::Strong(vec![wrap("  é𐐀  xy ".into())])];
            for offset in [0, 1, 2, 8, 9, 10] {
                assert!(split_paragraph(&input, offset).is_none());
            }
            for offset in [4, 5, 6] {
                let (left, right) = split_paragraph(&input, offset).unwrap();
                assert_eq!(left, [Inline::Strong(vec![wrap("  é𐐀".into())])]);
                assert_eq!(right, [Inline::Strong(vec![wrap("xy ".into())])]);
            }
        }
    }
}

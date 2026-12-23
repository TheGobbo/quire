//! Proofreading hints for the nodes in a physical book. Keep one example of each
//! problem per block, with a separate allowance so neither signal hides the other.
use crate::diagnostics::{SourceBlock, StructuredWarning, WarningCode, WarningDetail};
use crate::model::{Block, LiteraryNode, is_unspaced_char};

const EXAMPLES_PER_KIND: usize = 6;

pub(crate) fn check(nodes: &[&LiteraryNode], warnings: &mut Vec<StructuredWarning>) {
    let mut long = EXAMPLES_PER_KIND;
    let mut missing = EXAMPLES_PER_KIND;
    let mut scratch = String::new();
    for node in nodes {
        for (block_index, block) in node.blocks.iter().enumerate() {
            if long == 0 && missing == 0 {
                return;
            }
            let mut hints = Hints::default();
            hints.scan(block, &mut scratch);
            let node_id = node.id.0;
            let mut emit = |message, detail| {
                warnings.push(
                    StructuredWarning::new(WarningCode::General, message, Some(detail))
                        .with_source_block(Some(SourceBlock {
                            node_id: node.id,
                            block_index,
                        })),
                );
            };
            if long > 0
                && let Some(sample) = hints.long
            {
                long -= 1;
                emit(
                    format!("Unusually long word “{sample}”. Check for missing spaces."),
                    WarningDetail::LongWord {
                        node_id,
                        block_index,
                        sample,
                    },
                );
            }
            if missing > 0
                && let Some(sample) = hints.missing
            {
                missing -= 1;
                emit(
                    format!("Possible missing space after punctuation in “{sample}”."),
                    WarningDetail::MissingSpace {
                        node_id,
                        block_index,
                        sample,
                    },
                );
            }
        }
    }
}

#[derive(Default)]
struct Hints {
    long: Option<String>,
    missing: Option<String>,
}

impl Hints {
    fn scan(&mut self, block: &Block, scratch: &mut String) {
        match block {
            Block::Preformatted { .. } | Block::Image { .. } | Block::SceneBreak => (),
            Block::BlockQuote(children) => {
                for child in children {
                    self.scan(child, scratch);
                }
            }
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                if let [crate::model::Inline::Text(s)] = content.as_slice() {
                    self.scan_text(s);
                } else {
                    scratch.clear();
                    for inline in content {
                        inline.plain_text(scratch);
                    }
                    self.scan_text(scratch);
                }
            }
            Block::List { items, .. } => {
                for item in items {
                    if let [crate::model::Inline::Text(s)] = item.as_slice() {
                        self.scan_text(s);
                    } else {
                        scratch.clear();
                        for inline in item {
                            inline.plain_text(scratch);
                        }
                        self.scan_text(scratch);
                    }
                }
            }
            Block::Table { headers, rows } => {
                for cell in headers.iter().chain(rows.iter().flatten()) {
                    if let [crate::model::Inline::Text(s)] = cell.as_slice() {
                        self.scan_text(s);
                    } else {
                        scratch.clear();
                        for inline in cell {
                            inline.plain_text(scratch);
                        }
                        self.scan_text(scratch);
                    }
                }
            }
        }
    }

    fn scan_text(&mut self, text: &str) {
        for token in text.split_whitespace() {
            if self.long.is_some() && self.missing.is_some() {
                break;
            }
            if token.contains(['/', '\\', '@', '`'])
                || token
                    .as_bytes()
                    .windows(4)
                    .any(|w| w.eq_ignore_ascii_case(b"www."))
            {
                continue;
            }
            let raw = token;
            let token = token.trim_matches(|c: char| !c.is_alphanumeric());
            if token
                .rsplit_once('.')
                .is_some_and(|(_, suffix)| extension(suffix))
            {
                continue;
            }
            if self.long.is_none() && token.len() > 32 && !token.contains(['-', '–', '—']) {
                self.long = long_word(token);
            }
            if self.missing.is_none() {
                self.missing = missing_space(raw);
            }
        }
    }
}

// A glued sentence boundary can hide a second problem in the same token.
fn long_word(token: &str) -> Option<String> {
    let word = token.split(['.', '?', '!', ',', ';', ':']).find(|word| {
        word.len() > 32
            && word.chars().count() > 32
            && word
                .chars()
                .all(|c| c.is_alphabetic() && !is_unspaced_char(c))
    })?;
    let mut sample: String = word.chars().take(48).collect();
    if sample.len() < word.len() {
        sample.push('…');
    }
    Some(sample)
}

// Each letter run is visited at most twice, once from either adjacent separator.
fn missing_space(token: &str) -> Option<String> {
    for (i, punctuation) in token.match_indices(['.', '?', '!', ',']) {
        let before = &token[..i];
        let after = &token[i + 1..];
        let Some(left) = before.chars().next_back() else {
            continue;
        };
        let Some(right) = after.chars().next() else {
            continue;
        };
        if !left.is_lowercase()
            || !left.is_alphabetic()
            || !right.is_alphabetic()
            || (punctuation != "," && !right.is_uppercase())
            || is_unspaced_char(left)
            || is_unspaced_char(right)
        {
            continue;
        }
        let prefix = before.rsplit(|c: char| !c.is_alphabetic()).next()?;
        let suffix = after.split(|c: char| !c.is_alphabetic()).next()?;
        if punctuation == "."
            && (suffix.chars().nth(1).is_none()
                || after[suffix.len()..].starts_with('.')
                || abbreviation(before, prefix)
                || extension(suffix))
        {
            continue;
        }
        let start = prefix.char_indices().rev().nth(15).map_or(0, |(i, _)| i);
        let end = suffix
            .char_indices()
            .nth(16)
            .map_or(suffix.len(), |(i, _)| i);
        return Some(format!(
            "{}{punctuation}{}",
            &prefix[start..],
            &suffix[..end]
        ));
    }
    None
}

fn abbreviation(before: &str, word: &str) -> bool {
    (word.chars().nth(1).is_none() && before[..before.len() - word.len()].ends_with('.'))
        || [
            "mr", "mrs", "ms", "dr", "st", "vs", "etc", "fig", "ch", "no", "p", "pp",
        ]
        .iter()
        .any(|s| word.eq_ignore_ascii_case(s))
}

fn extension(word: &str) -> bool {
    [
        "com", "org", "net", "edu", "gov", "io", "co", "uk", "de", "fr", "br", "es", "info", "dev",
        "app", "me", "txt", "pdf", "doc", "docx", "epub", "html", "htm", "md", "xml", "json",
        "csv", "zip", "jpg", "jpeg", "png", "gif", "svg", "css", "js", "rs", "xls", "xlsx", "ppt",
        "pptx", "webp", "odt", "rtf", "mp3", "mp4", "wav", "mobi", "azw3", "tif", "tiff",
    ]
    .iter()
    .any(|s| word.eq_ignore_ascii_case(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Inline, NodeId, NodeKind};

    #[test]
    fn spacing_signals_are_unicode_aware_and_ignore_non_prose() {
        for sample in [
            "end.Next",
            "a.Next",
            "wait?No",
            "run!She",
            "wait,she",
            "however,the",
            "été,Émile",
        ] {
            assert_eq!(missing_space(sample).as_deref(), Some(sample));
        }
        for word in [
            "é".repeat(32),
            "z.B. z.T. u.U. i.A. v.Chr. n.Chr. e.V. a.D. Ph.D. Ed.D.".into(),
            "Donaudampfschifffahrtskapitän".into(),
            "長あカ한".repeat(16),
            "ภาษาไทย".repeat(16),
            "ລາວ".repeat(16),
            "ក".repeat(40),
            "က".repeat(40),
            "𠀀".repeat(40),
            "theoldmanwalkedalongthelongriverbank-then".into(),
            "https://example.Com/path?No www.somewhere.com/long,link a@b.Com /tmp/notes.PDF".into(),
            "example.Com sub.Example.com notes.PDF file.XLSX 0.123 1,000 U.S.A.Now e.g.Next i.e.No"
                .into(),
            "Mr.Smith Mrs.West Ms.Jones Dr.No St.John vs.It etc.But Fig.A Ch.One No.One p.I pp.X"
                .into(),
        ] {
            let mut hints = Hints::default();
            hints.scan_text(&word);
            assert!(hints.long.is_none() && hints.missing.is_none(), "{word}");
        }
        let mut hints = Hints::default();
        hints.scan_text("theoldmanwalkedalongthelongriverbank.Next");
        assert!(hints.long.is_some() && hints.missing.is_some());
        for word in [
            "é".repeat(33),
            "theoldmanwalkedalongthelongriverbank".into(),
        ] {
            let mut hints = Hints::default();
            hints.scan_text(&format!("“{word}.”"));
            assert_eq!(hints.long, Some(word));
        }
    }

    #[test]
    fn only_compiled_prose_gets_bounded_examples_with_exact_block_links() {
        let bad = vec![
            Inline::Strong(vec![Inline::Text(
                "theoldmanwalkedalongthelongriverbank end.".into(),
            )]),
            Inline::Text("Next".into()),
        ];
        let code = Block::Preformatted {
            content: bad.clone(),
            language: None,
        };
        let mut chapter = LiteraryNode {
            id: NodeId(23),
            kind: NodeKind::Chapter,
            title: "Included".into(),
            children: vec![],
            blocks: vec![code.clone(), Block::BlockQuote(vec![code])],
        };
        chapter.blocks.extend(vec![Block::paragraph(bad); 5000]);
        let mut warnings = vec![];
        check(&[&chapter], &mut warnings);
        assert_eq!(warnings.len(), 2 * EXAMPLES_PER_KIND);
        for (i, w) in warnings.iter().enumerate() {
            let source = w.source_block.as_ref().unwrap();
            assert_eq!((source.node_id.0, source.block_index), (23, i / 2 + 2));
            let detail = serde_json::to_value(w.detail.as_ref().unwrap()).unwrap();
            assert_eq!(detail["node_id"], 23);
            assert_eq!(detail["block_index"], source.block_index);
            assert_eq!(
                detail["kind"],
                if i % 2 == 0 {
                    "long_word"
                } else {
                    "missing_space"
                }
            );
            if i % 2 == 1 {
                assert_eq!(detail["sample"], "end.Next");
            }
        }
    }
}

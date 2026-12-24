//! A single content stream goes straight into the print file. Check its filter
//! metadata and, for plain Flate, the zlib envelope. Never rewrite these bytes.

use std::collections::HashMap;
use std::sync::OnceLock;

use lopdf::{Document, Object, ObjectId, Stream};

use super::{entries, flate, stream_id};
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::policy::preserved_flate_budget;

enum Filter {
    Flate(OnceLock<flate::Check>),
    Malformed,
    Unknown,
    /// No payload check, including recognized pass-through filters and long chains.
    Unverified,
}

fn filter(doc: &Document, stream: &Stream) -> Filter {
    let Ok(value) = stream.dict.get(b"Filter") else {
        return Filter::Unverified;
    };
    let Ok((_, value)) = doc.dereference(value) else {
        return Filter::Malformed;
    };
    // Missing references are already null after preparation. Null at the
    // dictionary level is absent. Inside a filter array it is not a name.
    let names = entries(value);
    let mut result = Filter::Unverified;
    for name in names.iter().take(Stream::MAX_FILTERS) {
        let Ok((_, Object::Name(name))) = doc.dereference(name) else {
            return Filter::Malformed;
        };
        match name.as_slice() {
            b"FlateDecode" if names.len() == 1 => return Filter::Flate(OnceLock::new()),
            // ISO 32000-2 §7.4 and https://pdfa.org/resource/extension-brotli/.
            // Recognition does not imply that Quire decoded the payload.
            b"ASCIIHexDecode" | b"ASCII85Decode" | b"LZWDecode" | b"FlateDecode"
            | b"RunLengthDecode" | b"CCITTFaxDecode" | b"JBIG2Decode" | b"DCTDecode"
            | b"JPXDecode" | b"Crypt" | b"BrotliDecode" => {}
            _ => result = Filter::Unknown,
        }
    }
    result
}

fn single_stream(doc: &Document, page: ObjectId) -> Option<ObjectId> {
    let root = doc.get_dictionary(page).ok()?.get(b"Contents").ok()?;
    match doc.dereference(root).ok()? {
        (id, Object::Stream(_)) => id,
        (_, Object::Array(items)) if items.len() == 1 => stream_id(doc, &items[0]),
        _ => None,
    }
}

#[derive(Default)]
pub(in crate::pdf) struct PreservedStreams {
    filters: HashMap<ObjectId, Filter>,
    limit: usize,
}

impl PreservedStreams {
    pub(in crate::pdf) fn new(doc: &Document, pages: &[ObjectId]) -> Self {
        let mut filters = HashMap::new();
        for id in pages.iter().filter_map(|&page| single_stream(doc, page)) {
            filters.entry(id).or_insert_with(|| {
                doc.get_object(id)
                    .and_then(Object::as_stream)
                    .map_or(Filter::Unverified, |stream| filter(doc, stream))
            });
        }
        let count = filters
            .values()
            .filter(|f| matches!(f, Filter::Flate(_)))
            .count();
        Self {
            filters,
            limit: preserved_flate_budget(count),
        }
    }

    pub(in crate::pdf) fn warning(
        &self,
        doc: &Document,
        page: ObjectId,
        number: usize,
    ) -> Option<StructuredWarning> {
        if self.filters.is_empty() {
            return None;
        }
        let id = single_stream(doc, page)?;
        match self.filters.get(&id)? {
            Filter::Unknown => {
                return Some(StructuredWarning::from(
                    WarningDetail::SourcePdfUnknownFilter { page: number },
                ));
            }
            Filter::Unverified => return None,
            Filter::Malformed => {}
            Filter::Flate(status) => {
                // Only selected pages reach this point. A shared object has one
                // result for the lifetime of its LoadedPdf, including ZIP exports.
                let result = status.get_or_init(|| {
                    let Ok(stream) = doc.get_object(id).and_then(Object::as_stream) else {
                        return flate::Check::Unverified;
                    };
                    flate::check(&stream.content, self.limit)
                });
                if *result != flate::Check::Damaged {
                    return None;
                }
            }
        }
        Some(StructuredWarning::source_pdf_damaged(
            Some(number),
            None,
            format!(
                "source PDF page {number} has invalid content. Export a fresh PDF and import it again before printing"
            ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use lopdf::dictionary;

    use super::*;

    #[test]
    fn only_selected_distinct_flate_streams_are_checked() {
        let mut doc = Document::new();
        let mut pages = Vec::new();
        let mut ids = Vec::new();
        for _ in 0..16 {
            let stream = doc.add_object(Stream::new(
                dictionary! { "Filter" => "FlateDecode" },
                b"truncated".to_vec(),
            ));
            ids.push(stream);
            pages.push(doc.add_object(dictionary! { "Contents" => stream }));
            pages.push(
                doc.add_object(dictionary! { "Contents" => vec![Object::Reference(stream)] }),
            );
            pages.push(doc.add_object(dictionary! { "Contents" => Object::Null }));
        }
        let checks = PreservedStreams::new(&doc, &pages);
        assert_eq!(checks.limit, preserved_flate_budget(ids.len()));
        let checked = || {
            ids.iter()
                .filter(|id| {
                    matches!(
                        checks.filters[id], Filter::Flate(ref cell) if cell.get().is_some()
                    )
                })
                .count()
        };
        assert_eq!(checked(), 0);
        for i in [3, 4, 3, 4] {
            assert_eq!(
                checks.warning(&doc, pages[i], i + 1).unwrap().page,
                Some(i + 1)
            );
            assert_eq!(checked(), 1);
        }
        assert!(checks.warning(&doc, pages[2], 3).is_none());
        assert_eq!(checked(), 1);
        assert_eq!(checks.warning(&doc, pages[0], 1).unwrap().page, Some(1));
        assert_eq!(checked(), 2);
    }
}

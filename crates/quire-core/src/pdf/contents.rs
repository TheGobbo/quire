use std::collections::{BTreeMap, HashMap};

use lopdf::{DecompressError, Dictionary, Document, Object, ObjectId, Stream};

use super::{ImposeError, SourceObjects};
use crate::diagnostics::StructuredWarning;
use crate::policy::MAX_PAGE_CONTENT_DECOMPRESS_BYTES;

/// Inspect raw references before sanitization turns missing objects into nulls.
/// Keep page indices, since sparse object numbers may change before repair.
#[derive(Default)]
pub(super) struct PageContents {
    pub damage: BTreeMap<usize, StructuredWarning>,
    rewrite: Vec<usize>,
}

impl PageContents {
    pub fn inspect(doc: &Document, pages: &[ObjectId]) -> Self {
        let mut result = Self::default();
        let mut shared = HashMap::new();
        for (index, &page) in pages.iter().enumerate() {
            let Ok(root) = doc.get_dictionary(page).and_then(|p| p.get(b"Contents")) else {
                continue;
            };
            // Null at the dictionary level is absent. Inside an array every
            // member must resolve to a stream (ISO 32000-1 §§7.3.9–10, Table 30).
            let empty = match doc.dereference(root) {
                Ok((_, Object::Null)) => continue,
                Ok((id, Object::Stream(_))) => {
                    if id != root.as_reference().ok() {
                        result.rewrite.push(index);
                    }
                    continue;
                }
                Ok((id, Object::Array(items))) => {
                    let check = || inspect_array(doc, items);
                    let (kept, alias) = match id {
                        Some(key) => *shared.entry(key).or_insert_with(check),
                        None => check(),
                    };
                    if kept == items.len() {
                        if alias || id != root.as_reference().ok() {
                            result.rewrite.push(index);
                        }
                        continue;
                    }
                    kept == 0
                }
                _ => true,
            };
            result.rewrite.push(index);
            let page = index + 1;
            let risk = if empty {
                "may render blank"
            } else {
                "may be incomplete"
            };
            let warning = StructuredWarning::source_pdf_damaged(
                Some(page),
                None,
                format!(
                    "source PDF appears damaged or truncated: page {page} has invalid or missing content objects and {risk}. Export a fresh PDF and import it again before printing"
                ),
            );
            result.damage.insert(page, warning);
        }
        result
    }

    /// Keep other users of a shared array untouched. Resolve reference chains
    /// in print copies because some readers only follow one link in an array.
    pub fn apply(&self, doc: &mut Document, pages: &[ObjectId]) -> lopdf::Result<()> {
        let mut shared = HashMap::new();
        for &index in &self.rewrite {
            let page = pages[index];
            let value = doc.get_dictionary(page)?.get(b"Contents")?;
            let replacement = match doc.dereference(value) {
                Ok((id, Object::Stream(_))) => id,
                Ok((Some(id), Object::Array(_))) if shared.contains_key(&id) => shared[&id],
                Ok((id, Object::Array(items))) => {
                    let kept: Vec<_> = items
                        .iter()
                        .filter_map(|item| stream_id(doc, item).map(Object::Reference))
                        .collect();
                    let replacement =
                        (!kept.is_empty()).then(|| doc.add_object(Object::Array(kept)));
                    if let Some(id) = id {
                        shared.insert(id, replacement);
                    }
                    replacement
                }
                _ => None,
            };
            let page = doc.get_dictionary_mut(page)?;
            if let Some(id) = replacement {
                page.set("Contents", id);
            } else {
                page.remove(b"Contents");
            }
        }
        Ok(())
    }
}

fn stream_id(doc: &Document, item: &Object) -> Option<ObjectId> {
    let (id, Object::Stream(_)) = doc.dereference(item).ok()? else {
        return None;
    };
    id
}

fn inspect_array(doc: &Document, items: &[Object]) -> (usize, bool) {
    let mut valid = 0;
    let mut alias = false;
    for item in items {
        if let Some(target) = stream_id(doc, item) {
            valid += 1;
            alias |= Some(target) != item.as_reference().ok();
        }
    }
    (valid, alias)
}

fn entries(value: &Object) -> &[Object] {
    match value {
        Object::Null => &[],
        Object::Array(items) => items,
        item => std::slice::from_ref(item),
    }
}

fn parameter_dict(doc: &Document, value: &Object) -> lopdf::Result<Object> {
    let (_, value) = doc.dereference(value)?;
    if matches!(value, Object::Null) {
        return Ok(Object::Null);
    }

    // Only the scalar parameters consumed by lopdf's Flate and LZW decoders.
    // Do not recursively expand arbitrary objects in a stream dictionary.
    let params = value.as_dict()?;
    let mut direct = Dictionary::new();
    for key in [
        b"Predictor".as_slice(),
        b"Columns",
        b"Colors",
        b"BitsPerComponent",
        b"EarlyChange",
    ] {
        if params.has(key) {
            let value = params.get_deref(key, doc)?;
            if !matches!(value, Object::Null) {
                direct.set(key, value.as_i64()?);
            }
        }
    }
    Ok(Object::Dictionary(direct))
}

fn decode(doc: &Document, stream: &Stream, budget: usize) -> lopdf::Result<Vec<u8>> {
    if !stream.dict.has(b"Filter") {
        return stream.get_plain_content_with_limit(budget);
    }
    // ISO 32000-1 Table 5 and §7.3.10. lopdf expects direct names and treats
    // a failed filter lookup as unencoded data. Validate before handing it bytes.
    let filters = entries(stream.dict.get_deref(b"Filter", doc)?);
    if filters.len() > Stream::MAX_FILTERS {
        return Err(DecompressError::TooManyFilters {
            count: filters.len(),
            limit: Stream::MAX_FILTERS,
        }
        .into());
    }
    if filters.is_empty() || (!stream.dict.has(b"DecodeParms") && stream.filters().is_ok()) {
        return stream.get_plain_content_with_limit(budget);
    }

    let mut direct = Dictionary::new();
    let names = filters
        .iter()
        .map(|name| {
            let (_, name) = doc.dereference(name)?;
            Ok(Object::Name(name.as_name()?.to_vec()))
        })
        .collect::<lopdf::Result<Vec<_>>>()?;
    direct.set("Filter", names);
    if stream.dict.has(b"DecodeParms") {
        let params = match stream.dict.get_deref(b"DecodeParms", doc)? {
            Object::Array(items) => Object::Array(
                items
                    .iter()
                    .take(filters.len())
                    .map(|item| parameter_dict(doc, item))
                    .collect::<lopdf::Result<_>>()?,
            ),
            value => parameter_dict(doc, value)?,
        };
        direct.set("DecodeParms", params);
    }
    Stream::new(direct, stream.content.clone()).decompressed_content_with_limit(budget)
}

pub(crate) fn page_stream<'a>(
    doc: &'a Document,
    page: ObjectId,
    number: usize,
    objects: &SourceObjects,
    warnings: &mut Vec<StructuredWarning>,
) -> Result<Stream, ImposeError> {
    let resolve = |obj: &'a Object| match obj {
        Object::Reference(id) if !objects.ids.contains(id) => None,
        _ => doc.dereference(obj).ok().map(|(_, value)| value),
    };
    let contents = doc
        .get_dictionary(page)?
        .get(b"Contents")
        .ok()
        .and_then(resolve);
    let mut streams = contents
        .into_iter()
        .flat_map(entries)
        .filter_map(resolve)
        .filter_map(|value| value.as_stream().ok())
        .peekable();
    let Some(first) = streams.next() else {
        return Ok(Stream::new(Dictionary::new(), Vec::new()));
    };
    if streams.peek().is_none() {
        // Keep compressed bytes and their original decoding metadata intact.
        let mut dict = Dictionary::new();
        for key in [b"Filter".as_slice(), b"DecodeParms"] {
            if let Ok(value) = first.dict.get(key) {
                dict.set(key, value.clone());
            }
        }
        return Ok(Stream::new(dict, first.content.clone()));
    }

    // Table 30 permits a stream boundary between any two tokens, even between
    // operands and their operator. Keep one graphics state and the source order.
    let mut merged = Vec::new();
    let mut budget = MAX_PAGE_CONTENT_DECOMPRESS_BYTES;
    let mut skipped = 0;
    for stream in std::iter::once(first).chain(streams) {
        match decode(doc, stream, budget) {
            Ok(bytes) => {
                budget -= bytes.len();
                merged.extend_from_slice(&bytes);
                merged.push(b'\n');
            }
            Err(lopdf::Error::Decompress(DecompressError::MemoryLimitExceeded { .. })) => {
                return Err(ImposeError::PageContentLimit { page: number });
            }
            Err(_) => skipped += 1,
        }
    }
    if skipped > 0 {
        warnings.push(StructuredWarning::source_pdf_undecodable_streams(
            number, skipped,
        ));
    }
    let mut stream = Stream::new(Dictionary::new(), merged);
    let _ = stream.compress();
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use lopdf::dictionary;

    use super::*;

    #[test]
    fn repeated_streams_share_one_decoded_page_budget() -> lopdf::Result<()> {
        let mut doc = Document::new();
        let filter = doc.add_object(Object::from("FlateDecode"));
        let mut chunk = Stream::new(
            Dictionary::new(),
            vec![b' '; MAX_PAGE_CONTENT_DECOMPRESS_BYTES / 4],
        );
        chunk.compress()?;
        chunk.dict.set("Filter", filter);
        let id = doc.add_object(chunk);
        let page = doc.add_object(dictionary! { "Contents" => vec![Object::Reference(id); 4] });
        let extra = doc.add_object(Stream::new(
            dictionary! { "Filter" => Object::Array(vec![]) },
            vec![b' '],
        ));
        let source = SourceObjects::capture(&doc);
        let mut warnings = Vec::new();
        let exact = page_stream(&doc, page, 1, &source, &mut warnings).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(
            exact.get_plain_content()?.len(),
            MAX_PAGE_CONTENT_DECOMPRESS_BYTES + 4
        );
        let items = doc
            .get_dictionary_mut(page)?
            .get_mut(b"Contents")?
            .as_array_mut()?;
        items.push(extra.into());
        let err = page_stream(&doc, page, 37, &source, &mut warnings).unwrap_err();
        let detail = crate::error::SessionError::Impose(err).to_structured();
        assert_eq!(
            detail.reason,
            Some(crate::error::ErrorReason::PdfPageContentLimit)
        );
        assert_eq!(detail.page, Some(37));
        assert_eq!(detail.limit, Some(MAX_PAGE_CONTENT_DECOMPRESS_BYTES as u64));
        Ok(())
    }
}

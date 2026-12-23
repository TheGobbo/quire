//! Safe, fail-open pruning of shared/inherited PDF `/Resources` dictionaries for subset,
//! single-signature, and test-print exports.
//!
//! Many scanned-book and PDF-generator outputs attach one shared `/Resources` dictionary
//! containing every image or font in the entire document to the root `/Pages` node (or reference
//! one shared indirect `/Resources` object from every page). Without pruning, exporting a 16-page
//! signature copies all 500+ images from the entire book into every single signature PDF (e.g.
//! 117 MiB -> 1.84 GiB across 15 signatures).
//!
//! Invariant: we scan every `/Name` token appearing in the page's decoded `/Contents` stream(s)
//! and transitively across referenced Form XObjects, Type3 `/CharProcs`, Tiling Patterns, and
//! printable annotation appearance streams, bounded by `MAX_PAGE_CONTENT_DECOMPRESS_BYTES`. If
//! any stream fails to decode or exceeds the decompression budget, we fail open and return the
//! unmodified `/Resources` so no visible ink, font, or color space is ever dropped.

use std::collections::{HashSet, VecDeque};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::pdf::SourceObjects;
use crate::pdf::contents::decode_stream_bounded;
use crate::policy::MAX_PAGE_CONTENT_DECOMPRESS_BYTES;

const RESOURCE_SUBDICT_KEYS: &[&[u8]] = &[
    b"XObject",
    b"Font",
    b"ExtGState",
    b"Pattern",
    b"Shading",
    b"ColorSpace",
    b"Properties",
];

/// Attempts to prune `resources_obj` down to only the entries referenced by `page_id`'s content
/// streams and `extra_streams` (e.g., flattened annotation appearance streams).
///
/// Returns `Some(Object::Dictionary(pruned))` when every inspected content stream decoded cleanly
/// and pruning removed at least one unused entry; returns `None` to signal the caller to keep
/// `resources_obj` untouched (fail-open).
pub(crate) fn prune_shared_page_resources(
    doc: &Document,
    page_id: ObjectId,
    resources_obj: &Object,
    extra_stream_ids: &[ObjectId],
    objects: &SourceObjects,
) -> Option<Object> {
    let (_, res_val) = doc.dereference(resources_obj).ok()?;
    let res_dict = res_val.as_dict().ok()?;

    // Quick check: only prune when at least one resource sub-dictionary holds > 1 entry.
    let mut total_entries = 0usize;
    for &cat in RESOURCE_SUBDICT_KEYS {
        if let Ok(sub) = res_dict.get(cat)
            && let Ok((_, Object::Dictionary(d))) = doc.dereference(sub)
        {
            total_entries += d.len();
        }
    }
    if total_entries <= 1 {
        return None;
    }

    let mut used_names: HashSet<Vec<u8>> = HashSet::with_capacity(32);
    let mut budget = MAX_PAGE_CONTENT_DECOMPRESS_BYTES;
    let mut visited_streams: HashSet<ObjectId> = HashSet::new();
    let mut pending_streams: VecDeque<ObjectId> = VecDeque::new();

    // 1. Scan the page's own /Contents streams.
    fn resolve_content<'a>(
        doc: &'a Document,
        objects: &SourceObjects,
        obj: &'a Object,
    ) -> Option<(Option<ObjectId>, &'a Object)> {
        if let Object::Reference(id) = obj
            && !objects.ids.contains(id)
        {
            return None;
        }
        doc.dereference(obj).ok()
    }
    let page_dict = doc.get_dictionary(page_id).ok()?;
    if let Ok(contents_obj) = page_dict.get(b"Contents") {
        match resolve_content(doc, objects, contents_obj) {
            Some((_, Object::Null)) | None => {}
            Some((opt_id, Object::Stream(st))) => {
                if let Some(id) = opt_id {
                    visited_streams.insert(id);
                }
                scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
            }
            Some((_, Object::Array(items))) => {
                for item in items {
                    let Some((opt_id, Object::Stream(st))) = resolve_content(doc, objects, item)
                    else {
                        // Unexpected/corrupt member -> fail open.
                        return None;
                    };
                    if let Some(id) = opt_id
                        && !visited_streams.insert(id)
                    {
                        continue;
                    }
                    scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
                }
            }
            _ => return None,
        }
    }

    // 2. Seed extra appearance streams (flattened printable annotations) that may inherit the
    //    page's `/Resources`.
    for &id in extra_stream_ids {
        pending_streams.push_back(id);
    }

    // 3. Fixed-point closure: if a referenced XObject (Form), Pattern (Tiling), or Type3 Font
    //    (/CharProcs) lacks its own complete /Resources (or shares the page's), scan its stream(s)
    //    too so transitive resource names stay retained.
    let mut scanned_resource_entries: HashSet<(u8, Vec<u8>)> = HashSet::new();
    loop {
        // Drain any pending indirect streams first.
        while let Some(sid) = pending_streams.pop_front() {
            if !visited_streams.insert(sid) {
                continue;
            }
            let Ok(Object::Stream(st)) = doc.get_object(sid) else {
                return None;
            };
            scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
        }

        let mut added_work = false;
        let snapshot: Vec<Vec<u8>> = used_names.iter().cloned().collect();
        for name in snapshot {
            // Check XObjects (Form XObjects).
            if scanned_resource_entries.insert((0, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"XObject", &name)
                && let Ok((opt_id, Object::Stream(st))) = doc.dereference(obj)
                && st.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form")
                && !st.dict.has(b"Resources")
            {
                if let Some(id) = opt_id {
                    if !visited_streams.contains(&id) {
                        pending_streams.push_back(id);
                        added_work = true;
                    }
                } else {
                    scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
                    added_work = true;
                }
            }
            // Check Tiling Patterns (PatternType 1).
            if scanned_resource_entries.insert((1, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"Pattern", &name)
                && let Ok((opt_id, Object::Stream(st))) = doc.dereference(obj)
                && st.dict.get(b"PatternType").and_then(Object::as_i64).ok() == Some(1)
                && !st.dict.has(b"Resources")
            {
                if let Some(id) = opt_id {
                    if !visited_streams.contains(&id) {
                        pending_streams.push_back(id);
                        added_work = true;
                    }
                } else {
                    scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
                    added_work = true;
                }
            }
            // Check Type3 Fonts (/CharProcs).
            if scanned_resource_entries.insert((2, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"Font", &name)
                && let Ok((_, Object::Dictionary(fdict))) = doc.dereference(obj)
                && fdict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type3")
                && !fdict.has(b"Resources")
                && let Ok(cp_obj) = fdict.get(b"CharProcs")
                && let Ok((_, Object::Dictionary(cp_dict))) = doc.dereference(cp_obj)
            {
                for (_, glyph_ref) in cp_dict.iter() {
                    if let Ok((opt_id, Object::Stream(st))) = doc.dereference(glyph_ref) {
                        if let Some(id) = opt_id {
                            if !visited_streams.contains(&id) {
                                pending_streams.push_back(id);
                                added_work = true;
                            }
                        } else {
                            scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
                            added_work = true;
                        }
                    }
                }
            }
        }
        if !added_work && pending_streams.is_empty() {
            break;
        }
    }

    // 4. Construct pruned /Resources dictionary keeping only used entries.
    //    Only rewrite the shared dictionary when pruning actually sheds meaningful bulk (>= 4 KiB
    //    of unreferenced indirect streams or >= 16 dropped entries), so tiny shared/sentinel
    //    resource dictionaries stay shared by reference and preserve pre-existing names.
    const MIN_PRUNE_DROPPED_ENTRIES: usize = 16;
    const MIN_PRUNE_DROPPED_STREAM_BYTES: usize = 4096;

    let mut pruned = Dictionary::new();
    let mut dropped_entries = 0usize;
    let mut dropped_stream_bytes = 0usize;
    for (k, v) in res_dict.iter() {
        if RESOURCE_SUBDICT_KEYS.contains(&k.as_slice()) {
            let Ok((_, Object::Dictionary(sub_dict))) = doc.dereference(v) else {
                pruned.set(k.clone(), v.clone());
                continue;
            };
            let mut filtered = Dictionary::new();
            for (rk, rv) in sub_dict.iter() {
                if used_names.contains(rk) {
                    filtered.set(rk.clone(), rv.clone());
                } else {
                    dropped_entries += 1;
                    if dropped_stream_bytes < MIN_PRUNE_DROPPED_STREAM_BYTES {
                        dropped_stream_bytes = dropped_stream_bytes
                            .saturating_add(estimate_resource_stream_bytes(doc, rv));
                    }
                }
            }
            if !filtered.is_empty() {
                pruned.set(k.clone(), Object::Dictionary(filtered));
            }
        } else {
            // Preserve /ProcSet and any non-standard keys untouched.
            pruned.set(k.clone(), v.clone());
        }
    }

    (dropped_entries >= MIN_PRUNE_DROPPED_ENTRIES
        || dropped_stream_bytes >= MIN_PRUNE_DROPPED_STREAM_BYTES)
        .then_some(Object::Dictionary(pruned))
}

fn estimate_resource_stream_bytes(doc: &Document, obj: &Object) -> usize {
    match doc.dereference(obj) {
        Ok((_, Object::Stream(st))) => st.content.len(),
        Ok((_, Object::Array(items))) => {
            // E.g. `[/ICCBased <stream ref>]`.
            items
                .iter()
                .filter_map(|it| doc.dereference(it).ok())
                .filter_map(|(_, o)| o.as_stream().ok())
                .map(|st| st.content.len())
                .sum()
        }
        Ok((_, Object::Dictionary(dict))) => {
            // E.g. Font -> /FontDescriptor -> /FontFile, /FontFile2, /FontFile3.
            let Ok(fd_obj) = dict.get(b"FontDescriptor") else {
                return 0;
            };
            let Ok((_, Object::Dictionary(fd))) = doc.dereference(fd_obj) else {
                return 0;
            };
            [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
                .into_iter()
                .filter_map(|key| fd.get(key).ok())
                .filter_map(|r| doc.dereference(r).ok())
                .filter_map(|(_, o)| o.as_stream().ok())
                .map(|st| st.content.len())
                .sum()
        }
        _ => 0,
    }
}

fn lookup_resource_entry<'a>(
    doc: &'a Document,
    res_dict: &'a Dictionary,
    category: &[u8],
    name: &[u8],
) -> Option<&'a Object> {
    let sub = res_dict.get(category).ok()?;
    let (_, Object::Dictionary(d)) = doc.dereference(sub).ok()? else {
        return None;
    };
    d.get(name).ok()
}

fn scan_stream_bytes(
    doc: &Document,
    stream: &Stream,
    budget: &mut usize,
    out: &mut HashSet<Vec<u8>>,
) -> Option<()> {
    let decoded = decode_stream_bounded(doc, stream, *budget)?;
    *budget = budget.saturating_sub(decoded.len());
    scan_pdf_names(&decoded, out);
    Some(())
}

/// Scans a decoded PDF content stream and extracts every `/Name` token (decoding `#XX` hex
/// escapes per ISO 32000-1 §7.3.5), skipping comments and string literals.
fn scan_pdf_names(bytes: &[u8], out: &mut HashSet<Vec<u8>>) {
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        match bytes[i] {
            b'%' => {
                // Skip comment through end-of-line.
                i += 1;
                while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                    i += 1;
                }
            }
            b'(' => {
                // Skip literal string respecting escapes and balanced parentheses.
                i += 1;
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    match bytes[i] {
                        b'\\' => i = (i + 2).min(len),
                        b'(' => {
                            depth += 1;
                            i += 1;
                        }
                        b')' => {
                            depth -= 1;
                            i += 1;
                        }
                        _ => i += 1,
                    }
                }
            }
            b'<' if i + 1 < len && bytes[i + 1] != b'<' => {
                // Hex string literal `<...>` (not dictionary `<<`).
                i += 1;
                while i < len && bytes[i] != b'>' {
                    i += 1;
                }
                if i < len {
                    i += 1;
                }
            }
            b'/' => {
                i += 1;
                let start = i;
                while i < len && !is_pdf_ws_or_delim(bytes[i]) {
                    i += 1;
                }
                if i > start {
                    let raw = &bytes[start..i];
                    if raw.contains(&b'#') {
                        out.insert(unescape_pdf_name(raw));
                    } else if !out.contains(raw) {
                        out.insert(raw.to_vec());
                    }
                }
            }
            _ => i += 1,
        }
    }
}

fn is_pdf_ws_or_delim(b: u8) -> bool {
    matches!(
        b,
        0x00 | b'\t'
            | b'\n'
            | 0x0C
            | b'\r'
            | b' '
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unescape_pdf_name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i] == b'#'
            && i + 2 < raw.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(raw[i + 1]), hex_nibble(raw[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_scanner_skips_strings_and_comments_and_decodes_hex_escapes() {
        let stream = b"q % /IgnoredComment\n(Text with /NotAName \\) still) Tj\n/F#31 12 Tf /Im0 Do /GS1 gs Q\n";
        let mut names = HashSet::new();
        scan_pdf_names(stream, &mut names);
        assert!(names.contains(b"F1".as_slice()));
        assert!(names.contains(b"Im0".as_slice()));
        assert!(names.contains(b"GS1".as_slice()));
        assert!(!names.contains(b"IgnoredComment".as_slice()));
        assert!(!names.contains(b"NotAName".as_slice()));
    }
}

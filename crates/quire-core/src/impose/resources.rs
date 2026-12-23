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
//! and transitively across referenced Form XObjects, Type3 `/CharProcs`, Tiling Patterns,
//! `/ExtGState` `/SMask` groups, and printable annotation appearance streams, bounded by
//! `MAX_PAGE_CONTENT_DECOMPRESS_BYTES`. `/ColorSpace` and `/ProcSet` are preserved untouched so
//! implicit default color spaces (`/DefaultGray`, `/DefaultRGB`, `/DefaultCMYK`) and color-space
//! names referenced from image/shading dictionaries are never dropped. If any stream fails to
//! decode, exceeds the decompression budget, contains unsupported syntax (such as inline images
//! `BI .. ID .. EI` or unterminated strings), or has an unresolved reference, we fail open and
//! return `None` so the unmodified `/Resources` stays intact and no visible ink or color is lost.

use std::collections::{HashSet, VecDeque};

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::pdf::SourceObjects;
use crate::pdf::contents::decode_stream_bounded;
use crate::policy::MAX_PAGE_CONTENT_DECOMPRESS_BYTES;

/// Resource sub-dictionaries whose entries are invoked only via explicit `/Name` tokens in
/// content streams (or transitively from scanned child streams). `/ColorSpace` is intentionally
/// excluded so implicit `/DefaultGray`/`/DefaultRGB`/`/DefaultCMYK` and image-dict `/ColorSpace`
/// name lookups are always preserved.
const PRUNABLE_SUBDICT_KEYS: &[&[u8]] = &[
    b"XObject",
    b"Font",
    b"ExtGState",
    b"Pattern",
    b"Shading",
    b"Properties",
];

/// Attempts to prune `resources_obj` down to only the entries referenced by `page_id`'s content
/// streams and `extra_streams` (e.g., flattened annotation appearance streams).
///
/// Returns `Some(Object::Dictionary(pruned))` when every inspected content stream decoded cleanly
/// and pruning removed enough unreferenced bulk to justify rewriting; returns `None` to signal the
/// caller to keep `resources_obj` untouched (fail-open).
pub(crate) fn prune_shared_page_resources(
    doc: &Document,
    page_id: ObjectId,
    resources_obj: &Object,
    extra_stream_ids: &[ObjectId],
    objects: &SourceObjects,
) -> Option<Object> {
    let (_, res_val) = doc.dereference(resources_obj).ok()?;
    let res_dict = res_val.as_dict().ok()?;

    // Quick check: only prune when at least one prunable sub-dictionary holds > 1 entry.
    let mut total_entries = 0usize;
    for &cat in PRUNABLE_SUBDICT_KEYS {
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

    // 1. Scan the page's own /Contents streams. Any broken reference fails open (`return None`).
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
        match resolve_content(doc, objects, contents_obj)? {
            (_, Object::Null) => {}
            (opt_id, Object::Stream(st)) => {
                if let Some(id) = opt_id {
                    visited_streams.insert(id);
                }
                scan_stream_bytes(doc, st, &mut budget, &mut used_names)?;
            }
            (_, Object::Array(items)) => {
                for item in items {
                    let (opt_id, Object::Stream(st)) = resolve_content(doc, objects, item)? else {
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

    // 3. Fixed-point closure: if a referenced XObject (Form), Pattern (Tiling), Type3 Font
    //    (/CharProcs), or ExtGState (/SMask -> /G) lacks its own `/Resources` (missing or null),
    //    scan its stream(s) too so transitive resource names stay retained. Any unresolved
    //    reference fails open (`return None`).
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
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"XObject", &name)?
            {
                let (opt_id, target) = doc.dereference(obj).ok()?;
                if let Object::Stream(st) = target
                    && deref_optional_name(doc, &st.dict, b"Subtype")?.as_deref() == Some(b"Form")
                    && !has_own_resources(doc, &st.dict)?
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
            }
            // Check Tiling Patterns (PatternType 1).
            if scanned_resource_entries.insert((1, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"Pattern", &name)?
            {
                let (opt_id, target) = doc.dereference(obj).ok()?;
                if let Object::Stream(st) = target
                    && deref_optional_i64(doc, &st.dict, b"PatternType")? == Some(1)
                    && !has_own_resources(doc, &st.dict)?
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
            }
            // Check Type3 Fonts (/CharProcs).
            if scanned_resource_entries.insert((2, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"Font", &name)?
            {
                let (_, target) = doc.dereference(obj).ok()?;
                if let Object::Dictionary(fdict) = target
                    && deref_optional_name(doc, fdict, b"Subtype")?.as_deref() == Some(b"Type3")
                    && !has_own_resources(doc, fdict)?
                {
                    let cp_obj = fdict.get(b"CharProcs").ok()?;
                    let (_, Object::Dictionary(cp_dict)) = doc.dereference(cp_obj).ok()? else {
                        return None;
                    };
                    for (_, glyph_ref) in cp_dict.iter() {
                        let (opt_id, Object::Stream(st)) = doc.dereference(glyph_ref).ok()? else {
                            return None;
                        };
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
            // Check ExtGState soft-mask transparency groups (`/SMask << /G <Form> >>`).
            if scanned_resource_entries.insert((3, name.clone()))
                && let Some(obj) = lookup_resource_entry(doc, res_dict, b"ExtGState", &name)?
            {
                let (_, target) = doc.dereference(obj).ok()?;
                if let Object::Dictionary(gs_dict) = target
                    && let Ok(smask_obj) = gs_dict.get(b"SMask")
                {
                    let (_, smask_val) = doc.dereference(smask_obj).ok()?;
                    if let Object::Dictionary(smask_dict) = smask_val
                        && let Ok(g_obj) = smask_dict.get(b"G")
                    {
                        let (opt_id, Object::Stream(st)) = doc.dereference(g_obj).ok()? else {
                            return None;
                        };
                        if !has_own_resources(doc, &st.dict)? {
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
        }
        if !added_work && pending_streams.is_empty() {
            break;
        }
    }

    // 4. Construct pruned /Resources dictionary keeping only used entries in prunable categories
    //    while preserving `/ColorSpace`, `/ProcSet`, and any non-standard keys untouched.
    //    Only rewrite the shared dictionary when pruning actually sheds meaningful bulk (>= 4 KiB
    //    of unreferenced indirect streams or >= 16 dropped entries), so tiny shared/sentinel
    //    resource dictionaries stay shared by reference and preserve pre-existing names.
    const MIN_PRUNE_DROPPED_ENTRIES: usize = 16;
    const MIN_PRUNE_DROPPED_STREAM_BYTES: usize = 4096;

    let mut pruned = Dictionary::new();
    let mut dropped_entries = 0usize;
    let mut dropped_stream_bytes = 0usize;
    for (k, v) in res_dict.iter() {
        if PRUNABLE_SUBDICT_KEYS.contains(&k.as_slice()) {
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
            // Preserve /ColorSpace, /ProcSet, and any non-standard keys untouched.
            pruned.set(k.clone(), v.clone());
        }
    }

    (dropped_entries >= MIN_PRUNE_DROPPED_ENTRIES
        || dropped_stream_bytes >= MIN_PRUNE_DROPPED_STREAM_BYTES)
        .then_some(Object::Dictionary(pruned))
}

fn deref_optional_name(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<Option<Vec<u8>>> {
    let Ok(val) = dict.get(key) else {
        return Some(None);
    };
    let (_, resolved) = doc.dereference(val).ok()?;
    match resolved {
        Object::Name(n) => Some(Some(n.clone())),
        Object::Null => Some(None),
        _ => None,
    }
}

fn deref_optional_i64(doc: &Document, dict: &Dictionary, key: &[u8]) -> Option<Option<i64>> {
    let Ok(val) = dict.get(key) else {
        return Some(None);
    };
    let (_, resolved) = doc.dereference(val).ok()?;
    match resolved {
        Object::Integer(n) => Some(Some(*n)),
        Object::Null => Some(None),
        _ => None,
    }
}

/// Returns `Some(true)` when `dict` defines a non-null `/Resources` dictionary of its own,
/// `Some(false)` when `/Resources` is absent or null (so it inherits the enclosing page's
/// `/Resources`), and `None` when `/Resources` is malformed or dangling (fail-open).
fn has_own_resources(doc: &Document, dict: &Dictionary) -> Option<bool> {
    let Ok(val) = dict.get(b"Resources") else {
        return Some(false);
    };
    let (_, resolved) = doc.dereference(val).ok()?;
    match resolved {
        Object::Null => Some(false),
        Object::Dictionary(_) => Some(true),
        _ => None,
    }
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

/// Looks up `name` in `res_dict[category]`. Returns `None` (fail open) if the category sub-dict
/// exists as a dangling/non-dictionary object; returns `Some(None)` if absent.
fn lookup_resource_entry<'a>(
    doc: &'a Document,
    res_dict: &'a Dictionary,
    category: &[u8],
    name: &[u8],
) -> Option<Option<&'a Object>> {
    let Ok(sub) = res_dict.get(category) else {
        return Some(None);
    };
    let (_, resolved) = doc.dereference(sub).ok()?;
    match resolved {
        Object::Null => Some(None),
        Object::Dictionary(d) => Some(d.get(name).ok()),
        _ => None,
    }
}

fn scan_stream_bytes(
    doc: &Document,
    stream: &Stream,
    budget: &mut usize,
    out: &mut HashSet<Vec<u8>>,
) -> Option<()> {
    let decoded = decode_stream_bounded(doc, stream, *budget)?;
    *budget = budget.saturating_sub(decoded.len());
    if !scan_pdf_names(&decoded, out) {
        return None;
    }
    Some(())
}

/// Scans a decoded PDF content stream and extracts every `/Name` token (decoding `#XX` hex
/// escapes per ISO 32000-1 §7.3.5), skipping comments and string literals.
///
/// Returns `false` (triggering fail-open in the caller) if the stream contains unsupported
/// inline-image syntax (`BI`), or an unterminated literal/hex string so arbitrary binary bytes
/// can never hide subsequent resource references.
fn scan_pdf_names(bytes: &[u8], out: &mut HashSet<Vec<u8>>) -> bool {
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
                        b'\\' => {
                            if i + 1 >= len {
                                return false;
                            }
                            i += 2;
                        }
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
                if depth != 0 {
                    return false;
                }
            }
            b'<' if i + 1 < len && bytes[i + 1] == b'<' => {
                i += 2;
            }
            b'<' => {
                // Hex string literal `<...>` (not dictionary `<<`).
                i += 1;
                while i < len && bytes[i] != b'>' {
                    i += 1;
                }
                if i >= len {
                    return false;
                }
                i += 1;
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
            b if !is_pdf_ws_or_delim(b) => {
                let start = i;
                i += 1;
                while i < len && !is_pdf_ws_or_delim(bytes[i]) {
                    i += 1;
                }
                // Inline image operator (`BI .. ID <arbitrary binary bytes> EI`): fail open so
                // raw pixel bytes (such as `0x28` '(') are never misread as PDF syntax.
                if &bytes[start..i] == b"BI" {
                    return false;
                }
            }
            _ => i += 1,
        }
    }
    true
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
    use lopdf::{Dictionary, Object, Stream, dictionary};

    #[test]
    fn name_scanner_skips_strings_and_comments_and_decodes_hex_escapes() {
        let stream = b"q % /IgnoredComment\n(Text with /NotAName \\) still) Tj\n/F#31 12 Tf /Im0 Do /GS1 gs Q\n";
        let mut names = HashSet::new();
        assert!(scan_pdf_names(stream, &mut names));
        assert!(names.contains(b"F1".as_slice()));
        assert!(names.contains(b"Im0".as_slice()));
        assert!(names.contains(b"GS1".as_slice()));
        assert!(!names.contains(b"IgnoredComment".as_slice()));
        assert!(!names.contains(b"NotAName".as_slice()));
    }

    #[test]
    fn name_scanner_fails_open_on_inline_image_and_unterminated_strings() {
        let mut names = HashSet::new();
        assert!(!scan_pdf_names(
            b"q BI /W 1 /H 1 /BPC 8 /CS /G ID ( EI Q\nBT /F1 12 Tf (PRINT ME) Tj ET",
            &mut names,
        ));
        assert!(!scan_pdf_names(b"q BI/W 1/H 1 ID ( EI Q", &mut names));
        assert!(!scan_pdf_names(b"BT (unterminated /F1", &mut names));
        assert!(!scan_pdf_names(b"BT <4142 /F1", &mut names));
        // Identifiers containing "BI" as a substring are normal tokens, not the BI operator.
        assert!(scan_pdf_names(b"/BI0 Do BIT /F1 12 Tf", &mut names));
        assert!(names.contains(b"F1".as_slice()));
    }

    fn make_base_doc_with_unused_image() -> (Document, ObjectId, ObjectId, ObjectId) {
        let mut doc = Document::with_version("1.5");
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let unused_img_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 10,
                "Height" => 10,
            },
            vec![0xAA; 6000],
        ));
        let pages_id = doc.new_object_id();
        (doc, font_id, unused_img_id, pages_id)
    }

    #[test]
    fn pruning_fails_open_on_inline_image_preserving_following_font() {
        let (mut doc, font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"q BI /W 1 /H 1 /BPC 8 /CS /G ID ( EI Q\nBT /F1 12 Tf 40 80 Td (PRINT ME) Tj ET"
                .to_vec(),
        ));
        let res_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! { "Unused" => unused_img_id },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => res_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 },
            ),
        );
        let objects = SourceObjects::capture(&doc);
        assert!(
            prune_shared_page_resources(&doc, page_id, &Object::Reference(res_id), &[], &objects)
                .is_none(),
            "inline image content must fail open and keep unmodified /Resources"
        );
    }

    #[test]
    fn pruning_tracks_form_xobjects_with_indirect_subtype_or_null_resources() {
        for use_null_resources in [false, true] {
            let (mut doc, font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
            let subtype_id = doc.add_object(Object::Name(b"Form".to_vec()));
            let mut form_dict = dictionary! {
                "Type" => "XObject",
                "Subtype" => subtype_id,
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            };
            if use_null_resources {
                form_dict.set("Resources", Object::Null);
            }
            let form_id = doc.add_object(Stream::new(
                form_dict,
                b"BT /F1 12 Tf (HELLO) Tj ET".to_vec(),
            ));
            let content_id = doc.add_object(Stream::new(Dictionary::new(), b"/Fm0 Do".to_vec()));
            let res_id = doc.add_object(dictionary! {
                "Font" => dictionary! { "F1" => font_id },
                "XObject" => dictionary! { "Fm0" => form_id, "Unused" => unused_img_id },
            });
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Contents" => content_id,
                "Resources" => res_id,
            });
            doc.objects.insert(
                pages_id,
                Object::Dictionary(
                    dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 },
                ),
            );
            let objects = SourceObjects::capture(&doc);
            let pruned = prune_shared_page_resources(
                &doc,
                page_id,
                &Object::Reference(res_id),
                &[],
                &objects,
            )
            .expect("unused 6 KiB image should trigger pruning");
            let pruned_dict = pruned.as_dict().unwrap();
            let fonts = pruned_dict.get(b"Font").unwrap().as_dict().unwrap();
            assert!(
                fonts.has(b"F1"),
                "Form XObject font /F1 must be retained (null_resources={use_null_resources})"
            );
            let xobjs = pruned_dict.get(b"XObject").unwrap().as_dict().unwrap();
            assert!(xobjs.has(b"Fm0"));
            assert!(!xobjs.has(b"Unused"));
        }
    }

    #[test]
    fn pruning_preserves_colorspace_subdict_including_default_rgb() {
        let (mut doc, font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
        let cal_rgb = Object::Array(vec![
            Object::Name(b"CalRGB".to_vec()),
            Object::Dictionary(dictionary! {
                "WhitePoint" => vec![0.9505.into(), 1.0.into(), 1.089.into()],
            }),
        ]);
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"0.2 0.4 0.6 rg 10 10 80 80 re f BT /F1 12 Tf (OK) Tj ET".to_vec(),
        ));
        let res_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! { "Unused" => unused_img_id },
            "ColorSpace" => dictionary! { "DefaultRGB" => cal_rgb },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => res_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 },
            ),
        );
        let objects = SourceObjects::capture(&doc);
        let pruned =
            prune_shared_page_resources(&doc, page_id, &Object::Reference(res_id), &[], &objects)
                .expect("unused 6 KiB image should trigger pruning");
        let cs = pruned
            .as_dict()
            .unwrap()
            .get(b"ColorSpace")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(
            cs.has(b"DefaultRGB"),
            "/ColorSpace including implicit /DefaultRGB must never be pruned"
        );
    }
}

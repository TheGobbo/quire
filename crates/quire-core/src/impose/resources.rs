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
//! and transitively across every reachable Form XObject, Tiling Pattern, Shading Pattern
//! `/ExtGState`, Type3 `/CharProcs`, `/ExtGState` `/SMask` group and `/Font`, and printable
//! annotation appearance stream — regardless of whether a nested stream defines its own partial
//! `/Resources` dictionary (since PDF renderers such as Poppler and Ghostscript fall back to
//! enclosing page resources when a child dictionary omits a key). Every name encountered anywhere
//! in the reachable stream graph is retained in the page's pruned `/Resources`. `/ColorSpace` and
//! `/ProcSet` are preserved untouched so implicit default color spaces (`/DefaultGray`,
//! `/DefaultRGB`, `/DefaultCMYK`) and color-space names referenced from image/shading dictionaries
//! are never dropped. If any stream fails to decode, exceeds the decompression/traversal budget,
//! contains unsupported syntax (such as inline images `BI .. ID .. EI` or unterminated strings),
//! or has an unresolved/malformed reference, we fail open and return `None` so the unmodified
//! `/Resources` stays intact and no visible ink or color is lost.

use std::collections::{HashMap, HashSet, VecDeque};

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

/// Maximum nested `/Resources` scope chain depth before failing open.
const MAX_SCOPE_DEPTH: usize = 16;

/// Maximum stream evaluations per page before failing open (prevents cyclic/adversarial graphs).
const MAX_STREAM_VISITS: usize = 4096;

/// Stable identity of a `/Resources` dictionary inside `doc` for deduplicating scope chains and
/// per-dictionary lookups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ResDictKey {
    Indirect(ObjectId),
    Inline(usize),
}

impl ResDictKey {
    fn from_ref(opt_id: Option<ObjectId>, dict: &Dictionary) -> Self {
        match opt_id {
            Some(id) => Self::Indirect(id),
            None => Self::Inline(std::ptr::from_ref(dict) as usize),
        }
    }
}

/// Stable identity of a PDF stream inside `doc` for caching decoded `/Name` tokens and avoiding
/// duplicate stream visits within the same scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum StreamKey {
    Indirect(ObjectId),
    Inline(usize),
}

impl StreamKey {
    fn from_ref(opt_id: Option<ObjectId>, stream: &Stream) -> Self {
        match opt_id {
            Some(id) => Self::Indirect(id),
            None => Self::Inline(std::ptr::from_ref(stream) as usize),
        }
    }
}

struct ScopeEntry<'a> {
    key: ResDictKey,
    dict: &'a Dictionary,
}

type ResScope<'a> = Vec<ScopeEntry<'a>>;

struct StreamWork<'a> {
    key: StreamKey,
    stream: &'a Stream,
    scope: ResScope<'a>,
}

struct TraversalState<'a> {
    doc: &'a Document,
    objects: &'a SourceObjects,
    budget: usize,
    used_names: HashSet<Vec<u8>>,
    decoded_stream_names: HashMap<StreamKey, Vec<Vec<u8>>>,
    visited_stream_scopes: HashSet<(StreamKey, Vec<ResDictKey>)>,
    inspected_dict_names: HashSet<(ResDictKey, Vec<u8>)>,
    visited_type3_fonts: HashSet<(usize, Vec<ResDictKey>)>,
    visited_extgstates: HashSet<(usize, Vec<ResDictKey>)>,
    pending: VecDeque<StreamWork<'a>>,
    stream_visits: usize,
}

impl<'a> TraversalState<'a> {
    fn new(doc: &'a Document, objects: &'a SourceObjects) -> Self {
        Self {
            doc,
            objects,
            budget: MAX_PAGE_CONTENT_DECOMPRESS_BYTES,
            used_names: HashSet::with_capacity(32),
            decoded_stream_names: HashMap::new(),
            visited_stream_scopes: HashSet::new(),
            inspected_dict_names: HashSet::new(),
            visited_type3_fonts: HashSet::new(),
            visited_extgstates: HashSet::new(),
            pending: VecDeque::new(),
            stream_visits: 0,
        }
    }

    fn deref_checked(&self, obj: &'a Object) -> Option<(Option<ObjectId>, &'a Object)> {
        if let Object::Reference(id) = obj
            && !self.objects.ids.contains(id)
        {
            return None;
        }
        self.doc.dereference(obj).ok()
    }

    /// Extends `parent_scope` with `dict["Resources"]` when present and non-null.
    /// Returns `None` (fail open) if `/Resources` is dangling/malformed or depth exceeds
    /// `MAX_SCOPE_DEPTH`.
    fn extend_scope(
        &self,
        parent_scope: &[ScopeEntry<'a>],
        dict: &'a Dictionary,
    ) -> Option<ResScope<'a>> {
        let mut next: ResScope<'a> = parent_scope
            .iter()
            .map(|e| ScopeEntry {
                key: e.key,
                dict: e.dict,
            })
            .collect();
        let Ok(res_val) = dict.get(b"Resources") else {
            return Some(next);
        };
        let (opt_id, resolved) = self.deref_checked(res_val)?;
        match resolved {
            Object::Null => Some(next),
            Object::Dictionary(child_dict) => {
                let key = ResDictKey::from_ref(opt_id, child_dict);
                if !next.iter().any(|e| e.key == key) {
                    if next.len() >= MAX_SCOPE_DEPTH {
                        return None;
                    }
                    next.push(ScopeEntry {
                        key,
                        dict: child_dict,
                    });
                }
                Some(next)
            }
            _ => None,
        }
    }

    fn enqueue_stream(
        &mut self,
        opt_id: Option<ObjectId>,
        stream: &'a Stream,
        scope: ResScope<'a>,
    ) -> Option<()> {
        let key = StreamKey::from_ref(opt_id, stream);
        let scope_keys: Vec<ResDictKey> = scope.iter().map(|e| e.key).collect();
        if !self.visited_stream_scopes.insert((key, scope_keys)) {
            return Some(());
        }
        self.stream_visits += 1;
        if self.stream_visits > MAX_STREAM_VISITS {
            return None;
        }
        self.pending.push_back(StreamWork { key, stream, scope });
        Some(())
    }

    fn scan_or_reuse_stream(&mut self, key: StreamKey, stream: &'a Stream) -> Option<Vec<Vec<u8>>> {
        if let Some(cached) = self.decoded_stream_names.get(&key) {
            return Some(cached.clone());
        }
        let decoded = decode_stream_bounded(self.doc, stream, self.budget)?;
        self.budget = self.budget.saturating_sub(decoded.len());
        let mut local_set: HashSet<Vec<u8>> = HashSet::new();
        if !scan_pdf_names(&decoded, &mut local_set) {
            return None;
        }
        let local_vec: Vec<Vec<u8>> = local_set.into_iter().collect();
        for name in &local_vec {
            if !self.used_names.contains(name) {
                self.used_names.insert(name.clone());
            }
        }
        self.decoded_stream_names.insert(key, local_vec.clone());
        Some(local_vec)
    }

    fn inspect_font_obj(&mut self, font_obj: &'a Object, scope: &[ScopeEntry<'a>]) -> Option<()> {
        let (_, target) = self.deref_checked(font_obj)?;
        let Object::Dictionary(fdict) = target else {
            return Some(());
        };
        if deref_optional_name(self.doc, self.objects, fdict, b"Subtype")?.as_deref()
            != Some(b"Type3")
        {
            return Some(());
        }
        let font_ptr = std::ptr::from_ref(fdict) as usize;
        let scope_keys: Vec<ResDictKey> = scope.iter().map(|e| e.key).collect();
        if !self.visited_type3_fonts.insert((font_ptr, scope_keys)) {
            return Some(());
        }
        let child_scope = self.extend_scope(scope, fdict)?;
        let cp_obj = fdict.get(b"CharProcs").ok()?;
        let (_, Object::Dictionary(cp_dict)) = self.deref_checked(cp_obj)? else {
            return None;
        };
        for (_, glyph_ref) in cp_dict.iter() {
            let (opt_id, Object::Stream(st)) = self.deref_checked(glyph_ref)? else {
                return None;
            };
            let glyph_scope: ResScope<'a> = child_scope
                .iter()
                .map(|e| ScopeEntry {
                    key: e.key,
                    dict: e.dict,
                })
                .collect();
            self.enqueue_stream(opt_id, st, glyph_scope)?;
        }
        Some(())
    }

    fn inspect_extgstate_dict(
        &mut self,
        gs_dict: &'a Dictionary,
        scope: &[ScopeEntry<'a>],
    ) -> Option<()> {
        let gs_ptr = std::ptr::from_ref(gs_dict) as usize;
        let scope_keys: Vec<ResDictKey> = scope.iter().map(|e| e.key).collect();
        if !self.visited_extgstates.insert((gs_ptr, scope_keys)) {
            return Some(());
        }
        // Soft-mask transparency groups (`/SMask << /G <Form> >>`).
        if let Ok(smask_obj) = gs_dict.get(b"SMask") {
            let (_, smask_val) = self.deref_checked(smask_obj)?;
            match smask_val {
                Object::Null | Object::Name(_) => {}
                Object::Dictionary(smask_dict) => {
                    if let Ok(g_obj) = smask_dict.get(b"G") {
                        let (opt_id, Object::Stream(st)) = self.deref_checked(g_obj)? else {
                            return None;
                        };
                        let child_scope = self.extend_scope(scope, &st.dict)?;
                        self.enqueue_stream(opt_id, st, child_scope)?;
                    }
                }
                _ => return None,
            }
        }
        // Graphics-state font selection (`/Font [fontRef size]`, ISO 32000-1 Table 58).
        if let Ok(font_entry) = gs_dict.get(b"Font") {
            let (_, font_val) = self.deref_checked(font_entry)?;
            match font_val {
                Object::Null => {}
                Object::Array(arr) if !arr.is_empty() => {
                    self.inspect_font_obj(&arr[0], scope)?;
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn follow_name_in_dict(
        &mut self,
        res_dict: &'a Dictionary,
        scope: &[ScopeEntry<'a>],
        name: &[u8],
    ) -> Option<()> {
        // 1. XObjects (Form XObjects — scanned unconditionally even with own `/Resources`).
        if let Some(obj) =
            lookup_resource_entry(self.doc, self.objects, res_dict, b"XObject", name)?
        {
            let (opt_id, target) = self.deref_checked(obj)?;
            if let Object::Stream(st) = target
                && deref_optional_name(self.doc, self.objects, &st.dict, b"Subtype")?.as_deref()
                    == Some(b"Form")
            {
                let child_scope = self.extend_scope(scope, &st.dict)?;
                self.enqueue_stream(opt_id, st, child_scope)?;
            }
        }

        // 2. Patterns (Tiling PatternType 1 streams + Shading PatternType 2 `/ExtGState`).
        if let Some(obj) =
            lookup_resource_entry(self.doc, self.objects, res_dict, b"Pattern", name)?
        {
            let (opt_id, target) = self.deref_checked(obj)?;
            match target {
                Object::Stream(st) => {
                    if deref_optional_i64(self.doc, self.objects, &st.dict, b"PatternType")?
                        == Some(1)
                    {
                        let child_scope = self.extend_scope(scope, &st.dict)?;
                        self.enqueue_stream(opt_id, st, child_scope)?;
                    }
                }
                Object::Dictionary(pdict) => {
                    if deref_optional_i64(self.doc, self.objects, pdict, b"PatternType")? == Some(2)
                        && let Ok(gs_obj) = pdict.get(b"ExtGState")
                    {
                        let (_, gs_val) = self.deref_checked(gs_obj)?;
                        match gs_val {
                            Object::Null => {}
                            Object::Dictionary(gs_dict) => {
                                self.inspect_extgstate_dict(gs_dict, scope)?;
                            }
                            _ => return None,
                        }
                    }
                }
                _ => {}
            }
        }

        // 3. Type3 Fonts (`/CharProcs` — scanned unconditionally even with own `/Resources`).
        if let Some(obj) = lookup_resource_entry(self.doc, self.objects, res_dict, b"Font", name)? {
            self.inspect_font_obj(obj, scope)?;
        }

        // 4. ExtGState (`/SMask /G` groups and `/Font [fontRef size]` Type3 fonts).
        if let Some(obj) =
            lookup_resource_entry(self.doc, self.objects, res_dict, b"ExtGState", name)?
        {
            let (_, target) = self.deref_checked(obj)?;
            if let Object::Dictionary(gs_dict) = target {
                self.inspect_extgstate_dict(gs_dict, scope)?;
            }
        }

        Some(())
    }

    fn drain(&mut self) -> Option<()> {
        while let Some(work) = self.pending.pop_front() {
            let local_names = self.scan_or_reuse_stream(work.key, work.stream)?;
            for name in &local_names {
                // Inspect every dictionary in the active scope chain so enclosing-resource
                // fallbacks (e.g. a Form with partial/empty `/Resources` referencing page-level
                // XObjects or Fonts) are always followed, while each `(res_dict, name)` pair is
                // resolved linearly.
                for idx in 0..work.scope.len() {
                    let entry = &work.scope[idx];
                    let dict_key = entry.key;
                    let dict_ref = entry.dict;
                    // Only deduplicate `(dict_key, name)` when the scope is simply `[dict]` (the
                    // common single-scope page case); nested scopes are bounded by MAX_SCOPE_DEPTH
                    // and deduplicated via `visited_stream_scopes` / `visited_type3_fonts`.
                    if work.scope.len() == 1
                        && !self.inspected_dict_names.insert((dict_key, name.clone()))
                    {
                        continue;
                    }
                    self.follow_name_in_dict(dict_ref, &work.scope, name)?;
                }
            }
        }
        Some(())
    }
}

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
    extra_streams: &[(Option<ObjectId>, &Stream)],
    objects: &SourceObjects,
) -> Option<Object> {
    let (res_opt_id, res_val) = doc.dereference(resources_obj).ok()?;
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

    let root_entry = ScopeEntry {
        key: ResDictKey::from_ref(res_opt_id, res_dict),
        dict: res_dict,
    };
    let mut state = TraversalState::new(doc, objects);

    // 1. Seed the page's own /Contents streams. Any broken reference fails open (`return None`).
    let page_dict = doc.get_dictionary(page_id).ok()?;
    if let Ok(contents_obj) = page_dict.get(b"Contents") {
        match state.deref_checked(contents_obj)? {
            (_, Object::Null) => {}
            (opt_id, Object::Stream(st)) => {
                state.enqueue_stream(
                    opt_id,
                    st,
                    vec![ScopeEntry {
                        key: root_entry.key,
                        dict: root_entry.dict,
                    }],
                )?;
            }
            (_, Object::Array(items)) => {
                for item in items {
                    let (opt_id, Object::Stream(st)) = state.deref_checked(item)? else {
                        return None;
                    };
                    state.enqueue_stream(
                        opt_id,
                        st,
                        vec![ScopeEntry {
                            key: root_entry.key,
                            dict: root_entry.dict,
                        }],
                    )?;
                }
            }
            _ => return None,
        }
    }

    // 2. Seed extra appearance streams (flattened printable annotations), extending the root scope
    //    with each appearance stream's own `/Resources` dictionary when present.
    let root_scope = [ScopeEntry {
        key: root_entry.key,
        dict: root_entry.dict,
    }];
    for &(opt_id, st) in extra_streams {
        if let Some(sid) = opt_id
            && !objects.ids.contains(&sid)
        {
            return None;
        }
        let ap_scope = state.extend_scope(&root_scope, &st.dict)?;
        state.enqueue_stream(opt_id, st, ap_scope)?;
    }

    // 3. Linear worklist closure across all reachable streams and resource scopes.
    state.drain()?;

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
                if state.used_names.contains(rk) {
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

fn deref_optional_name(
    doc: &Document,
    objects: &SourceObjects,
    dict: &Dictionary,
    key: &[u8],
) -> Option<Option<Vec<u8>>> {
    let Ok(val) = dict.get(key) else {
        return Some(None);
    };
    if let Object::Reference(id) = val
        && !objects.ids.contains(id)
    {
        return None;
    }
    let (_, resolved) = doc.dereference(val).ok()?;
    match resolved {
        Object::Name(n) => Some(Some(n.clone())),
        Object::Null => Some(None),
        _ => None,
    }
}

fn deref_optional_i64(
    doc: &Document,
    objects: &SourceObjects,
    dict: &Dictionary,
    key: &[u8],
) -> Option<Option<i64>> {
    let Ok(val) = dict.get(key) else {
        return Some(None);
    };
    if let Object::Reference(id) = val
        && !objects.ids.contains(id)
    {
        return None;
    }
    let (_, resolved) = doc.dereference(val).ok()?;
    match resolved {
        Object::Integer(n) => Some(Some(*n)),
        Object::Null => Some(None),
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
    objects: &SourceObjects,
    res_dict: &'a Dictionary,
    category: &[u8],
    name: &[u8],
) -> Option<Option<&'a Object>> {
    let Ok(sub) = res_dict.get(category) else {
        return Some(None);
    };
    if let Object::Reference(id) = sub
        && !objects.ids.contains(id)
    {
        return None;
    }
    let (_, resolved) = doc.dereference(sub).ok()?;
    match resolved {
        Object::Null => Some(None),
        Object::Dictionary(d) => Some(d.get(name).ok()),
        _ => None,
    }
}

/// Scans a decoded PDF content stream and extracts every `/Name` token (decoding `#XX` hex
/// escapes per ISO 32000-1 §7.3.5, including the zero-length name `/`), skipping comments and
/// string literals.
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
                // ISO 32000-1 §7.3.5 permits the zero-length name `/` (empty byte slice).
                let raw = &bytes[start..i];
                if raw.contains(&b'#') {
                    out.insert(unescape_pdf_name(raw));
                } else if !out.contains(raw) {
                    out.insert(raw.to_vec());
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
            | b'\x0C'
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
        let stream = b"q % /IgnoredComment\n(Text with /NotAName \\) still) Tj\n/F#31 12 Tf /Im0 Do / Do /GS1 gs Q\n";
        let mut names = HashSet::new();
        assert!(scan_pdf_names(stream, &mut names));
        assert!(names.contains(b"F1".as_slice()));
        assert!(names.contains(b"Im0".as_slice()));
        assert!(
            names.contains(b"".as_slice()),
            "empty PDF name `/` must be retained"
        );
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
    fn pruning_tracks_form_xobjects_with_indirect_subtype_null_or_partial_own_resources() {
        enum FormResMode {
            Absent,
            Null,
            EmptyDict,
            ProcSetOnly,
            DifferentFont,
            NestedFormInheritingPage,
        }

        for mode in [
            FormResMode::Absent,
            FormResMode::Null,
            FormResMode::EmptyDict,
            FormResMode::ProcSetOnly,
            FormResMode::DifferentFont,
            FormResMode::NestedFormInheritingPage,
        ] {
            let (mut doc, font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
            let ink_id = doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => 2,
                    "Height" => 2,
                },
                vec![0xFF; 12],
            ));
            let other_font_id = doc.add_object(dictionary! {
                "Type" => "Font",
                "Subtype" => "Type1",
                "BaseFont" => "Courier",
            });
            let subtype_id = doc.add_object(Object::Name(b"Form".to_vec()));
            let mut form_dict = dictionary! {
                "Type" => "XObject",
                "Subtype" => subtype_id,
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
            };
            let form_stream_bytes: Vec<u8> = match mode {
                FormResMode::Absent => b"q /Ink Do BT /F1 12 Tf (HELLO) Tj ET Q".to_vec(),
                FormResMode::Null => {
                    form_dict.set("Resources", Object::Null);
                    b"q /Ink Do BT /F1 12 Tf (HELLO) Tj ET Q".to_vec()
                }
                FormResMode::EmptyDict => {
                    form_dict.set("Resources", Object::Dictionary(Dictionary::new()));
                    b"q /Ink Do BT /F1 12 Tf (HELLO) Tj ET Q".to_vec()
                }
                FormResMode::ProcSetOnly => {
                    form_dict.set(
                        "Resources",
                        Object::Dictionary(dictionary! {
                            "ProcSet" => vec![Object::Name(b"PDF".to_vec())],
                        }),
                    );
                    b"q /Ink Do BT /F1 12 Tf (HELLO) Tj ET Q".to_vec()
                }
                FormResMode::DifferentFont => {
                    form_dict.set(
                        "Resources",
                        Object::Dictionary(dictionary! {
                            "Font" => dictionary! { "F2" => other_font_id },
                        }),
                    );
                    b"q /Ink Do BT /F1 12 Tf (HELLO) Tj ET Q".to_vec()
                }
                FormResMode::NestedFormInheritingPage => {
                    let inner_id = doc.add_object(Stream::new(
                        dictionary! {
                            "Type" => "XObject",
                            "Subtype" => "Form",
                            "BBox" => vec![0.into(), 0.into(), 50.into(), 50.into()],
                        },
                        b"q /Ink Do BT /F1 12 Tf (NESTED) Tj ET Q".to_vec(),
                    ));
                    form_dict.set(
                        "Resources",
                        Object::Dictionary(dictionary! {
                            "XObject" => dictionary! { "Inner" => inner_id },
                        }),
                    );
                    b"q /Inner Do Q".to_vec()
                }
            };
            let form_id = doc.add_object(Stream::new(form_dict, form_stream_bytes));
            let content_id = doc.add_object(Stream::new(Dictionary::new(), b"/Fm0 Do".to_vec()));
            let res_id = doc.add_object(dictionary! {
                "Font" => dictionary! { "F1" => font_id },
                "XObject" => dictionary! {
                    "Fm0" => form_id,
                    "Ink" => ink_id,
                    "Unused" => unused_img_id,
                },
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
            assert!(fonts.has(b"F1"), "page font /F1 must be retained");
            let xobjs = pruned_dict.get(b"XObject").unwrap().as_dict().unwrap();
            assert!(xobjs.has(b"Fm0"));
            assert!(xobjs.has(b"Ink"), "page image /Ink must be retained");
            assert!(!xobjs.has(b"Unused"));
        }
    }

    #[test]
    fn pruning_tracks_type3_font_selected_via_extgstate_and_empty_pdf_name() {
        let (mut doc, _font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
        let ink_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 2,
                "Height" => 2,
            },
            vec![0xFF; 12],
        ));
        let empty_name_ink_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 2,
                "Height" => 2,
            },
            vec![0xEE; 12],
        ));
        let glyph_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"1000 0 d0 q 100 0 0 100 0 0 cm /Ink Do Q".to_vec(),
        ));
        let type3_font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type3",
            "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            "FontMatrix" => vec![0.001.into(), 0.into(), 0.into(), 0.001.into(), 0.into(), 0.into()],
            "CharProcs" => dictionary! { "a" => glyph_id },
            "Encoding" => dictionary! { "Differences" => vec![97.into(), Object::Name(b"a".to_vec())] },
            "FirstChar" => 97,
            "LastChar" => 97,
            "Widths" => vec![1000.into()],
        });
        let gs_id = doc.add_object(dictionary! {
            "Type" => "ExtGState",
            "Font" => vec![Object::Reference(type3_font_id), 12.into()],
        });
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"q /GS gs BT (a) Tj ET / Do Q".to_vec(),
        ));
        let mut xobjects = Dictionary::new();
        xobjects.set("Ink", ink_id);
        xobjects.set(Vec::<u8>::new(), empty_name_ink_id);
        xobjects.set("Unused", unused_img_id);
        let res_id = doc.add_object(dictionary! {
            "ExtGState" => dictionary! { "GS" => gs_id },
            "XObject" => Object::Dictionary(xobjects),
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
        let xobjs = pruned
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(
            xobjs.has(b"Ink"),
            "Type3 glyph XObject /Ink reached via /ExtGState /Font must be retained"
        );
        assert!(
            xobjs.has(b""),
            "empty-name XObject invoked via `/ Do` must be retained"
        );
        assert!(!xobjs.has(b"Unused"));
    }

    #[test]
    fn pruning_handles_long_form_chain_in_linear_time() {
        let (mut doc, _font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
        let chain_len = 500usize;
        let leaf_ink_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 2,
                "Height" => 2,
            },
            vec![0xCC; 12],
        ));
        let mut xobjects = Dictionary::new();
        xobjects.set("LeafInk", leaf_ink_id);
        xobjects.set("Unused", unused_img_id);
        for i in (0..chain_len).rev() {
            let body = if i + 1 == chain_len {
                b"/LeafInk Do".to_vec()
            } else {
                format!("/Fm{} Do", i + 1).into_bytes()
            };
            let fid = doc.add_object(Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Form",
                    "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                },
                body,
            ));
            xobjects.set(format!("Fm{i}"), fid);
        }
        let content_id = doc.add_object(Stream::new(Dictionary::new(), b"/Fm0 Do".to_vec()));
        let res_id = doc.add_object(dictionary! {
            "XObject" => Object::Dictionary(xobjects),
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
        let start = std::time::Instant::now();
        let pruned =
            prune_shared_page_resources(&doc, page_id, &Object::Reference(res_id), &[], &objects)
                .expect("unused 6 KiB image should trigger pruning");
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "500-Form chain took {elapsed:?}; traversal must stay linear"
        );
        let xobjs = pruned
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(xobjs.has(b"LeafInk"));
        assert!(!xobjs.has(b"Unused"));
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

    #[test]
    fn pruning_preserves_page_resources_referenced_by_printable_annotations_with_partial_resources()
    {
        let (mut doc, font_id, unused_img_id, pages_id) = make_base_doc_with_unused_image();
        let ink_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Image",
                "Width" => 4,
                "Height" => 4,
            },
            vec![0xFF; 48],
        ));
        let ap_id = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => Dictionary::new(),
            },
            b"q /Ink Do Q".to_vec(),
        ));
        let annot_id = doc.add_object(dictionary! {
            "Type" => "Annot",
            "Subtype" => "Stamp",
            "F" => 4,
            "Rect" => vec![10.into(), 10.into(), 110.into(), 110.into()],
            "AP" => dictionary! { "N" => ap_id },
        });
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf (BODY) Tj ET".to_vec(),
        ));
        let res_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
            "XObject" => dictionary! { "Ink" => ink_id, "Unused" => unused_img_id },
        });
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => res_id,
            "Annots" => vec![annot_id.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 },
            ),
        );
        let objects = SourceObjects::capture(&doc);
        let ap_streams = crate::pdf::annotations::collect_annot_ap_streams(&doc, page_id, &objects)
            .expect("indirect appearance stream collected");
        assert_eq!(ap_streams.len(), 1);
        let pruned = prune_shared_page_resources(
            &doc,
            page_id,
            &Object::Reference(res_id),
            &ap_streams,
            &objects,
        )
        .expect("unused 6 KiB image should trigger pruning");
        let xobjs = pruned
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(
            xobjs.has(b"Ink"),
            "page image /Ink referenced by printable Stamp with empty /Resources must be retained"
        );
        assert!(!xobjs.has(b"Unused"));
    }
}

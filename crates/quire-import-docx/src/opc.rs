use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::importer::budget::{
    ImportContentBudget, ImportWarningLog, MAX_IMPORT_PATH_BYTES, format_bounded_display,
};
use quire_core::importer::zip_io::{
    ZipBudget, ZipIndex, parent_dir, percent_decode, read_zip_string,
};
use quire_core::importer::{ImportError, ImportStructureReason};
use quire_core::policy::{MAX_DOCX_RELATIONSHIPS, MAX_NESTING_DEPTH};

use crate::styles::{MAX_STYLE_ID_BYTES, ParagraphKind, StyleSheet};

/// Maximum attribute value byte length decoded by `attr_value` (`L5`/`L8`).
/// Strictly larger than `MAX_IMPORT_PATH_BYTES` (2048) so oversized OPC target paths still
/// trigger `resolve_opc_target`'s explicit path-limit error.
pub(crate) const MAX_ATTR_VALUE_BYTES: usize = 4_096;
/// Longest relationship ID kept, in UTF-8 bytes (`L5`/`L8`).
const MAX_REL_ID_BYTES: usize = 256;
/// Maximum `[Content_Types].xml` entries retained (`L8`).
const MAX_CONTENT_TYPES: usize = 4_096;
/// Maximum `dc:creator` entries parsed from `docProps/core.xml` (`L8`).
const MAX_CREATORS: usize = 64;
/// Maximum UTF-8 bytes retained per `dc:creator` entry (`L8`).
const MAX_CREATOR_BYTES: usize = 256;
/// Maximum raw UTF-8 bytes buffered from one `dc:creator` element before splitting on `"; "`.
const MAX_CREATOR_RAW_BYTES: usize = MAX_CREATORS * (MAX_CREATOR_BYTES + 2);
/// Maximum UTF-8 bytes retained for `docProps/core.xml` `dc:title` (`L8`).
const MAX_CORE_TITLE_BYTES: usize = 512;
/// Maximum UTF-8 bytes retained for `docProps/core.xml` `dc:language` (`L8`).
const MAX_CORE_LANG_BYTES: usize = 32;

/// Truncates `s` to at most `max_bytes` on a valid UTF-8 character boundary.
#[inline]
pub(crate) fn truncate_str_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Skips an entire XML element subtree while enforcing `MAX_NESTING_DEPTH` and `ImportContentBudget`.
pub(crate) fn skip_subtree(
    reader: &mut Reader<&[u8]>,
    depth: &mut usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    let target_depth = *depth;
    loop {
        match reader.read_event() {
            Ok(Event::Start(_)) => {
                *depth += 1;
                if *depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
            }
            Ok(Event::Empty(_)) => {
                if *depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
            }
            Ok(Event::End(_)) => {
                *depth = depth.saturating_sub(1);
                if *depth < target_depth {
                    break;
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(ImportError::Parse(format_bounded_display(part_path, &err))),
            _ => {}
        }
    }
    Ok(())
}

/// Counts an element written as one empty tag inside `depth` others. It nests as deep as one with an
/// end tag, so it has the same limit.
pub(crate) fn count_empty_element(
    depth: usize,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<(), ImportError> {
    if depth + 1 > MAX_NESTING_DEPTH {
        return Err(ImportError::invalid_structure(
            ImportStructureReason::DocxStructure,
            format!("{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"),
        ));
    }
    content_budget.add_xml_element()
}

/// Strips any XML namespace prefix (`w:p` -> `p`).
#[inline]
pub(crate) fn local_name(raw: &str) -> &[u8] {
    let bytes = raw.as_bytes();
    match bytes.iter().rposition(|&b| b == b':') {
        Some(idx) => &bytes[idx + 1..],
        None => bytes,
    }
}

fn decode_bounded_attr(raw: &str, max_bytes: usize, trim: bool) -> String {
    let raw = if trim { raw.trim_start() } else { raw };
    // Bound the slice fed to `unescape` so multi-megabyte attribute values never allocate
    // proportional memory; allow 6x slack for XML entity expansion up to `MAX_ATTR_VALUE_BYTES`.
    let raw_cap = max_bytes
        .saturating_mul(6)
        .min(MAX_ATTR_VALUE_BYTES)
        .max(max_bytes);
    let mut slice = truncate_str_bytes(raw, raw_cap);
    if slice.len() < raw.len()
        && let Some(amp) = slice.rfind('&')
        && !slice[amp..].contains(';')
    {
        slice = &slice[..amp];
    }
    match unescape(slice) {
        Ok(cow) => {
            let s = if trim { cow.trim() } else { cow.as_ref() };
            truncate_str_bytes(s, max_bytes).to_string()
        }
        Err(_) => {
            let s = if trim { slice.trim() } else { slice };
            truncate_str_bytes(s, max_bytes).to_string()
        }
    }
}

/// Decodes an identifier whole. One that is empty or longer than `max_bytes` is no identifier: a
/// part of it could name something else.
fn decode_id(raw: &str, max_bytes: usize, trim: bool) -> Option<String> {
    let raw = if trim { raw.trim() } else { raw };
    if raw.len() > MAX_ATTR_VALUE_BYTES {
        return None;
    }
    let id = decode_bounded_attr(raw, MAX_ATTR_VALUE_BYTES, trim);
    (!id.is_empty() && id.len() <= max_bytes).then_some(id)
}

/// Finds an attribute on a `quick-xml` start/empty tag, as written in the file. A name with a
/// prefix has to match whole (`r:id` is not `w:id`), and one without matches under any prefix.
fn raw_attr<'a>(e: &'a BytesStart<'_>, wanted: &[u8]) -> Result<Option<Cow<'a, str>>, ImportError> {
    let has_prefix = wanted.contains(&b':');
    for attr in e.attributes().with_checks(false) {
        let attr = attr.map_err(|err| ImportError::Parse(format!("XML attribute error: {err}")))?;
        let key: &str = attr.key.as_ref();
        let name = if has_prefix {
            key.as_bytes()
        } else {
            local_name(key)
        };
        if name == wanted {
            return Ok(Some(attr.value));
        }
    }
    Ok(None)
}

/// Reads an attribute value by local name (bounded to `MAX_ATTR_VALUE_BYTES`).
pub(crate) fn attr_value(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
) -> Result<Option<String>, ImportError> {
    attr_value_capped(e, wanted_local, MAX_ATTR_VALUE_BYTES)
}

/// Reads an attribute value by local name, safely truncated to at most `max_bytes` UTF-8 bytes.
pub(crate) fn attr_value_capped(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
    max_bytes: usize,
) -> Result<Option<String>, ImportError> {
    let raw = raw_attr(e, wanted_local)?;
    Ok(raw.map(|raw| decode_bounded_attr(&raw, max_bytes, false)))
}

/// Reads an attribute value of at most `max_bytes` whole, or the start of a longer one, with
/// whether it is whole.
pub(crate) fn attr_start(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
    max_bytes: usize,
) -> Result<Option<(String, bool)>, ImportError> {
    let raw = raw_attr(e, wanted_local)?;
    Ok(raw.map(|raw| match decode_id(&raw, max_bytes, false) {
        Some(value) => (value, true),
        None => (decode_bounded_attr(&raw, max_bytes, false), raw.is_empty()),
    }))
}

/// Reads an attribute value by local name, trimmed and truncated to at most `max_bytes` UTF-8 bytes.
pub(crate) fn attr_value_trimmed_capped(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
    max_bytes: usize,
) -> Result<Option<String>, ImportError> {
    let raw = raw_attr(e, wanted_local)?;
    Ok(raw.map(|raw| decode_bounded_attr(&raw, max_bytes, true)))
}

/// Reads an identifier by local name, or `None` when it is empty or longer than `max_bytes`.
pub(crate) fn attr_id(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
    max_bytes: usize,
) -> Result<Option<String>, ImportError> {
    let raw = raw_attr(e, wanted_local)?;
    Ok(raw.and_then(|raw| decode_id(&raw, max_bytes, false)))
}

/// Reads an identifier that is a number, which may have spaces around it, as [`attr_id`] does.
pub(crate) fn attr_id_trimmed(
    e: &BytesStart<'_>,
    wanted_local: &[u8],
    max_bytes: usize,
) -> Result<Option<String>, ImportError> {
    let raw = raw_attr(e, wanted_local)?;
    Ok(raw.and_then(|raw| decode_id(&raw, max_bytes, true)))
}

/// Reads the ID of a relationship, as [`attr_id`] does, from the first of `names` that the tag has.
/// When that one is no ID, the names after it do not stand in for it.
pub(crate) fn rel_id(e: &BytesStart<'_>, names: &[&[u8]]) -> Result<Option<String>, ImportError> {
    for name in names {
        if let Some(raw) = raw_attr(e, name)? {
            return Ok(decode_id(&raw, MAX_REL_ID_BYTES, false));
        }
    }
    Ok(None)
}

/// Known OPC relationship roles relevant to book-subset DOCX parsing (matching both Transitional
/// `http://schemas.openxmlformats.org/...` and Strict `http://purl.oclc.org/ooxml/...` URIs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelRole {
    OfficeDocument,
    CoreProperties,
    Styles,
    Numbering,
    Footnotes,
    Endnotes,
    Image,
    Hyperlink,
    Comments,
    Header,
    Footer,
    Other,
}

fn classify_rel_type(ty: &str) -> RelRole {
    let trimmed = ty.trim();
    let is_known_scheme = trimmed.starts_with("http://schemas.openxmlformats.org/")
        || trimmed.starts_with("https://schemas.openxmlformats.org/")
        || trimmed.starts_with("http://purl.oclc.org/ooxml/")
        || trimmed.starts_with("https://purl.oclc.org/ooxml/")
        || trimmed.starts_with("http://schemas.microsoft.com/");
    if !is_known_scheme {
        return RelRole::Other;
    }
    let suffix = trimmed.rsplit('/').next().unwrap_or("");
    match suffix {
        "officeDocument" => RelRole::OfficeDocument,
        "core-properties" => RelRole::CoreProperties,
        "styles" => RelRole::Styles,
        "numbering" => RelRole::Numbering,
        "footnotes" => RelRole::Footnotes,
        "endnotes" => RelRole::Endnotes,
        "image" => RelRole::Image,
        "hyperlink" => RelRole::Hyperlink,
        "comments" => RelRole::Comments,
        "header" => RelRole::Header,
        "footer" => RelRole::Footer,
        _ => RelRole::Other,
    }
}

#[derive(Debug, Clone)]
pub(crate) enum RelTarget {
    Internal(String),
    External(String),
}

#[derive(Debug, Clone)]
pub(crate) struct OpcRelationship {
    pub(crate) role: RelRole,
    pub(crate) target: RelTarget,
}

#[derive(Debug, Default)]
pub(crate) struct RelMap {
    pub(crate) source_part_dir: String,
    pub(crate) by_id: HashMap<String, OpcRelationship>,
    pub(crate) ordered_ids: Vec<String>,
}

impl RelMap {
    /// Lazily resolves and validates the first internal relationship matching `role`.
    pub(crate) fn first_internal_by_role(
        &self,
        role: RelRole,
    ) -> Result<Option<String>, ImportError> {
        for id in &self.ordered_ids {
            if let Some(rel) = self.by_id.get(id)
                && rel.role == role
                && let RelTarget::Internal(ref raw) = rel.target
            {
                return resolve_opc_target(&self.source_part_dir, raw).map(Some);
            }
        }
        Ok(None)
    }

    /// Lazily resolves and validates all internal relationships matching `role`.
    pub(crate) fn all_internal_by_role(&self, role: RelRole) -> Result<Vec<String>, ImportError> {
        let mut out = Vec::new();
        for id in &self.ordered_ids {
            if let Some(rel) = self.by_id.get(id)
                && rel.role == role
                && let RelTarget::Internal(ref raw) = rel.target
            {
                out.push(resolve_opc_target(&self.source_part_dir, raw)?);
            }
        }
        Ok(out)
    }

    /// Lazily resolves an internal relationship's raw target against `source_part_dir`.
    pub(crate) fn resolve_internal_target(&self, raw_target: &str) -> Result<String, ImportError> {
        resolve_opc_target(&self.source_part_dir, raw_target)
    }
}

/// Computes the OPC `.rels` part path for a package part (e.g. `word/document.xml` ->
/// `word/_rels/document.xml.rels`).
pub(crate) fn rels_path_for(part_path: &str) -> String {
    let trimmed = part_path.trim_start_matches('/');
    match trimmed.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{trimmed}.rels"),
    }
}

fn has_url_scheme(s: &str) -> bool {
    let before_slash = s.split('/').next().unwrap_or(s);
    if let Some((scheme, _)) = before_slash.split_once(':') {
        let mut chars = scheme.chars();
        if let Some(first) = chars.next()
            && first.is_ascii_alphabetic()
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return true;
        }
    }
    false
}

/// Resolves an internal ECMA-376 Part 2 OPC relationship target against `source_part_dir`.
///
/// Legitimate root-absolute (`/word/media/image1.png`) and relative parent (`../customXml/item1.xml`)
/// targets are normalized cleanly; only escapes above archive root, NUL/control chars, backslashes,
/// Windows drive prefixes, or URL schemes are rejected (`L5`).
pub(crate) fn resolve_opc_target(
    source_part_dir: &str,
    raw_target: &str,
) -> Result<String, ImportError> {
    if raw_target.is_empty() || raw_target.len() > MAX_IMPORT_PATH_BYTES {
        return Err(ImportError::InvalidArchive(
            "OPC relationship target is empty or exceeds path limit".into(),
        ));
    }
    let file_part = raw_target.split(['#', '?']).next().unwrap_or(raw_target);
    let decoded = percent_decode(file_part);
    if decoded.is_empty() || decoded.len() > MAX_IMPORT_PATH_BYTES {
        return Err(ImportError::InvalidArchive(
            "OPC relationship target is empty or exceeds path limit".into(),
        ));
    }
    if decoded.contains('\0') || decoded.contains('\\') || decoded.chars().any(char::is_control) {
        return Err(ImportError::InvalidArchive(
            "OPC relationship target contains disallowed control characters or backslashes".into(),
        ));
    }
    let bytes = decoded.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ImportError::InvalidArchive(
            "OPC relationship target contains a disallowed Windows drive prefix".into(),
        ));
    }
    if has_url_scheme(&decoded) {
        return Err(ImportError::InvalidArchive(
            "internal OPC relationship target contains a URL scheme".into(),
        ));
    }

    let mut stack: Vec<&str> = if decoded.starts_with('/') {
        Vec::new()
    } else {
        source_part_dir
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect()
    };

    for seg in decoded.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(ImportError::InvalidArchive(
                        "OPC relationship target escapes above archive root".into(),
                    ));
                }
            }
            other => stack.push(other),
        }
    }

    if stack.is_empty() {
        return Err(ImportError::InvalidArchive(
            "OPC relationship target resolves to empty archive path".into(),
        ));
    }
    let resolved = stack.join("/");
    if resolved.len() > MAX_IMPORT_PATH_BYTES {
        return Err(ImportError::InvalidArchive(
            "resolved OPC relationship path exceeds path limit".into(),
        ));
    }
    Ok(resolved)
}

/// Parses an OPC `.rels` XML part into a [`RelMap`].
pub(crate) fn parse_rels_xml(
    xml: &str,
    source_part_dir: &str,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<RelMap, ImportError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut map = RelMap {
        source_part_dir: source_part_dir.to_string(),
        ..RelMap::default()
    };
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                if local_name(e.name().into_inner()) == b"Relationship" {
                    record_relationship(&e, &mut map)?;
                }
            }
            Ok(Event::Empty(e)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                if local_name(e.name().into_inner()) == b"Relationship" {
                    record_relationship(&e, &mut map)?;
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(part_path, &err)));
            }
            _ => {}
        }
    }
    Ok(map)
}

fn record_relationship(e: &BytesStart<'_>, map: &mut RelMap) -> Result<(), ImportError> {
    let Some(id) = attr_id(e, b"Id", MAX_REL_ID_BYTES)? else {
        return Ok(());
    };
    if !map.by_id.contains_key(&id) && map.by_id.len() >= MAX_DOCX_RELATIONSHIPS {
        return Ok(());
    }
    let Some(written) = raw_attr(e, b"Target")? else {
        return Ok(());
    };
    // A part of a target could name another file. One too long to decode is kept as it is written,
    // which is more than any path may have, so `resolve_opc_target` refuses it.
    let raw_target = if written.len() > MAX_ATTR_VALUE_BYTES {
        truncate_str_bytes(&written, MAX_ATTR_VALUE_BYTES).to_string()
    } else {
        decode_bounded_attr(&written, MAX_ATTR_VALUE_BYTES, false)
    };
    let rel_type = attr_value_capped(e, b"Type", 256)?.unwrap_or_default();
    let target_mode = attr_value_capped(e, b"TargetMode", 32)?.unwrap_or_default();
    let role = classify_rel_type(&rel_type);

    // Store raw target lazily; resolve and validate internal paths only when actually consumed.
    let target = if target_mode.eq_ignore_ascii_case("External") {
        RelTarget::External(raw_target)
    } else {
        RelTarget::Internal(raw_target)
    };

    if !map.by_id.contains_key(&id) {
        map.ordered_ids.push(id.clone());
    }
    map.by_id.insert(id, OpcRelationship { role, target });
    Ok(())
}

#[derive(Debug, Default)]
pub(crate) struct ContentTypes {
    pub(crate) by_ext: HashMap<String, String>,
    pub(crate) by_part: HashMap<String, String>,
}

impl ContentTypes {
    pub(crate) fn mime_for(&self, part_path: &str) -> Option<&str> {
        let norm = part_path.trim_start_matches('/');
        if let Some(m) = self.by_part.get(norm) {
            return Some(m.as_str());
        }
        if let Some((_, ext)) = norm.rsplit_once('.') {
            return self
                .by_ext
                .get(&ext.to_ascii_lowercase())
                .map(String::as_str);
        }
        None
    }
}

pub(crate) fn parse_content_types_xml(
    xml: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<ContentTypes, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut ct = ContentTypes::default();
    let mut depth = 0usize;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "[Content_Types].xml: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                handle_content_type_elem(&e, &mut ct)?;
            }
            Ok(Event::Empty(e)) => {
                if depth + 1 > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "[Content_Types].xml: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                handle_content_type_elem(&e, &mut ct)?;
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(
                    "[Content_Types].xml",
                    &err,
                )));
            }
            _ => {}
        }
    }
    Ok(ct)
}

fn handle_content_type_elem(e: &BytesStart<'_>, ct: &mut ContentTypes) -> Result<(), ImportError> {
    let total = ct.by_ext.len().saturating_add(ct.by_part.len());
    match local_name(e.name().into_inner()) {
        b"Default" => {
            if let (Some(ext), Some(mime)) = (
                attr_value_capped(e, b"Extension", 32)?,
                attr_value_capped(e, b"ContentType", 256)?,
            ) {
                let key = ext.to_ascii_lowercase();
                if ct.by_ext.contains_key(&key) || total < MAX_CONTENT_TYPES {
                    ct.by_ext.insert(key, mime);
                }
            }
        }
        b"Override" => {
            if let (Some(part), Some(mime)) = (
                attr_value_capped(e, b"PartName", MAX_IMPORT_PATH_BYTES)?,
                attr_value_capped(e, b"ContentType", 256)?,
            ) {
                let key = part.trim_start_matches('/').to_string();
                if ct.by_part.contains_key(&key) || total < MAX_CONTENT_TYPES {
                    ct.by_part.insert(key, mime);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Debug, Default)]
pub(crate) struct CoreProperties {
    pub(crate) title: Option<String>,
    pub(crate) creators: Vec<String>,
    pub(crate) language: Option<String>,
}

pub(crate) fn parse_core_properties_xml(
    xml: &str,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<CoreProperties, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut props = CoreProperties::default();
    let mut depth = 0usize;
    let mut active_tag: Option<&'static str> = None;
    let mut buf = String::new();

    let push_bounded = |buf: &mut String, text: &str, cap: usize| {
        let s = if buf.is_empty() {
            text.trim_start()
        } else {
            text
        };
        if s.is_empty() || buf.len() >= cap {
            return;
        }
        let rem = cap.saturating_sub(buf.len());
        buf.push_str(truncate_str_bytes(s, rem));
    };

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                active_tag = match local_name(e.name().into_inner()) {
                    b"title" if props.title.is_none() => Some("title"),
                    b"creator" if props.creators.len() < MAX_CREATORS => Some("creator"),
                    b"language" if props.language.is_none() => Some("language"),
                    _ => None,
                };
                buf.clear();
            }
            Ok(Event::Empty(_)) => count_empty_element(depth, part_path, content_budget)?,
            Ok(Event::Text(e)) if active_tag.is_some() => {
                let cap = match active_tag {
                    Some("title") => MAX_CORE_TITLE_BYTES,
                    Some("creator") => MAX_CREATOR_RAW_BYTES,
                    Some("language") => MAX_CORE_LANG_BYTES,
                    _ => 0,
                };
                push_bounded(&mut buf, e.as_ref(), cap);
            }
            Ok(Event::GeneralRef(e)) if active_tag.is_some() => {
                if let Some(ch) = decode_xml_ref(&e) {
                    let cap = match active_tag {
                        Some("title") => MAX_CORE_TITLE_BYTES,
                        Some("creator") => MAX_CREATOR_RAW_BYTES,
                        Some("language") => MAX_CORE_LANG_BYTES,
                        _ => 0,
                    };
                    push_bounded(&mut buf, &ch, cap);
                }
            }
            Ok(Event::CData(e)) if active_tag.is_some() => {
                let cap = match active_tag {
                    Some("title") => MAX_CORE_TITLE_BYTES,
                    Some("creator") => MAX_CREATOR_RAW_BYTES,
                    Some("language") => MAX_CORE_LANG_BYTES,
                    _ => 0,
                };
                push_bounded(&mut buf, e.as_ref(), cap);
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if let Some(tag) = active_tag.take() {
                    let trimmed = buf.trim();
                    if !trimmed.is_empty() {
                        match tag {
                            "title" if props.title.is_none() => {
                                props.title = Some(
                                    truncate_str_bytes(trimmed, MAX_CORE_TITLE_BYTES).to_string(),
                                );
                            }
                            "creator" if props.creators.len() < MAX_CREATORS => {
                                for part in trimmed.split("; ") {
                                    if props.creators.len() >= MAX_CREATORS {
                                        break;
                                    }
                                    let clean = part.trim();
                                    if !clean.is_empty() {
                                        props.creators.push(
                                            truncate_str_bytes(clean, MAX_CREATOR_BYTES)
                                                .to_string(),
                                        );
                                    }
                                }
                            }
                            "language" if props.language.is_none() => {
                                props.language = Some(
                                    truncate_str_bytes(trimmed, MAX_CORE_LANG_BYTES).to_string(),
                                );
                            }
                            _ => {}
                        }
                    }
                    buf.clear();
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(ImportError::Parse(format_bounded_display(part_path, &err)));
            }
            _ => {}
        }
    }
    Ok(props)
}

/// The characters that an event adds to the text of the element it is in, or `None` for an event
/// that adds none. Text comes in several events: a character reference is one of its own.
pub(crate) fn event_text<'e>(event: &'e Event<'_>) -> Option<Cow<'e, str>> {
    match event {
        Event::Text(e) => Some(Cow::Borrowed(e.as_ref())),
        Event::CData(e) => Some(Cow::Borrowed(e.as_ref())),
        Event::GeneralRef(e) => decode_xml_ref(e).map(Cow::Owned),
        _ => None,
    }
}

/// Decodes standard XML predefined entities (`amp`, `lt`, `gt`, `quot`, `apos`) and numeric
/// character references (`#NNN`, `#xHHH`) with zero DTD/external entity expansion (`L5`).
fn decode_xml_ref(e: &quick_xml::events::BytesRef<'_>) -> Option<String> {
    let raw = e.as_ref();
    match raw {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        _ => {
            if let Some(hex) = raw.strip_prefix("#x").or_else(|| raw.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .filter(|&c| c != '\0')
                    .map(|c| c.to_string())
            } else if let Some(dec) = raw.strip_prefix('#') {
                dec.parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .filter(|&c| c != '\0')
                    .map(|c| c.to_string())
            } else {
                None
            }
        }
    }
}

/// Scans `word/comments.xml` solely to count `<w:comment>` entries without importing prose.
pub(crate) fn count_comments_xml(
    xml: &str,
    part_path: &str,
    content_budget: &mut ImportContentBudget,
) -> Result<usize, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut count = 0usize;
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                if local_name(e.name().into_inner()) == b"comment" {
                    count = count.saturating_add(1);
                }
            }
            Ok(Event::Empty(e)) => {
                count_empty_element(depth, part_path, content_budget)?;
                if local_name(e.name().into_inner()) == b"comment" {
                    count = count.saturating_add(1);
                }
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    Ok(count)
}

/// Returns `true` when a header or footer XML part contains any non-whitespace text or drawing
/// that Quire did not generate.
pub(crate) fn header_footer_has_content(
    xml: &str,
    part_path: &str,
    styles: &StyleSheet,
    content_budget: &mut ImportContentBudget,
) -> Result<bool, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut in_text = false;
    let mut depth = 0usize;
    let mut para_depth = 0usize;
    // The depth of the generated paragraph that is being read.
    let mut generated: Option<usize> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth > MAX_NESTING_DEPTH {
                    return Err(ImportError::invalid_structure(
                        ImportStructureReason::DocxStructure,
                        format!(
                            "{part_path}: XML nesting exceeds maximum depth of {MAX_NESTING_DEPTH}"
                        ),
                    ));
                }
                content_budget.add_xml_element()?;
                match local_name(e.name().into_inner()) {
                    _ if generated.is_some() => {}
                    // What the paragraph was before a tracked change says nothing of its style now.
                    b"pPrChange" => {
                        skip_subtree(&mut reader, &mut depth, part_path, content_budget)?;
                    }
                    b"p" => para_depth = depth,
                    b"t" => in_text = true,
                    b"pStyle" if names_generated_paragraph(&e, styles)? => {
                        generated = Some(para_depth);
                    }
                    b"drawing" | b"imagedata" | b"blip" => return Ok(true),
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                count_empty_element(depth, part_path, content_budget)?;
                match local_name(e.name().into_inner()) {
                    _ if generated.is_some() => {}
                    b"pStyle" if names_generated_paragraph(&e, styles)? => {
                        generated = Some(para_depth);
                    }
                    b"drawing" | b"imagedata" | b"blip" => return Ok(true),
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if in_text => {
                if !e.as_ref().trim().is_empty() {
                    return Ok(true);
                }
            }
            Ok(Event::End(e)) => {
                depth = depth.saturating_sub(1);
                if local_name(e.name().into_inner()) == b"t" {
                    in_text = false;
                }
                if generated.is_some_and(|start| depth < start) {
                    generated = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    Ok(false)
}

fn names_generated_paragraph(e: &BytesStart<'_>, styles: &StyleSheet) -> Result<bool, ImportError> {
    let id = attr_id(e, b"val", MAX_STYLE_ID_BYTES)?;
    let kind = id.map(|id| styles.paragraph_kind(&id));
    Ok(matches!(kind, Some(ParagraphKind::Generated { .. })))
}

/// Checks whether the DOCX package contains a VBA macro project part (`word/vbaProject.bin`).
pub(crate) fn archive_has_vba_macros<R: Read + std::io::Seek>(archive: &ZipArchive<R>) -> bool {
    archive.file_names().flatten().any(|name| {
        let lower = name.to_ascii_lowercase();
        lower == "word/vbaproject.bin" || lower.ends_with("/vbaproject.bin")
    })
}

/// Loads an optional OPC `.rels` file if present in `zip_index`.
pub(crate) fn load_optional_rels<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    part_path: &str,
    zip_budget: &mut ZipBudget,
    content_budget: &mut ImportContentBudget,
    warnings: &mut ImportWarningLog,
) -> Result<RelMap, ImportError> {
    let rels_path = rels_path_for(part_path);
    if zip_index.resolve(&rels_path).is_none() {
        return Ok(RelMap::default());
    }
    let xml = read_zip_string(archive, zip_index, &rels_path, zip_budget, warnings)?;
    let part_dir = parent_dir(part_path);
    parse_rels_xml(&xml, &part_dir, &rels_path, content_budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two long identifiers can differ only at their end, so a cut one would name either.
    #[test]
    fn an_identifier_is_read_whole_or_not_at_all() {
        for max_bytes in [16, 64, 256] {
            for (written, glyph) in [
                ("a", "a"),
                ("é", "é"),
                ("章", "章"),
                ("𝒜", "𝒜"),
                ("&amp;", "&"),
                ("&#x7AE0;", "章"),
            ] {
                for count in 0..=max_bytes + 1 {
                    let raw = written.repeat(count);
                    let whole = glyph.repeat(count);
                    let expected = (1..=max_bytes).contains(&whole.len()).then_some(whole);

                    let exact = format!("w:style w:type=\"paragraph\" w:styleId=\"{raw}\"");
                    let exact = BytesStart::from_content(exact, "w:style".len());
                    let id = attr_id(&exact, b"styleId", max_bytes).expect("attribute");
                    assert_eq!(id, expected, "{count} of {written} in {max_bytes} bytes");

                    let spaced = format!("w:numId w:val=\" {raw}  \"");
                    let spaced = BytesStart::from_content(spaced, "w:numId".len());
                    let id = attr_id_trimmed(&spaced, b"val", max_bytes).expect("attribute");
                    assert_eq!(id, expected, "{count} of {written} in {max_bytes} bytes");
                    assert_eq!(attr_id(&spaced, b"id", max_bytes).expect("attribute"), None);
                }
            }
        }
    }

    /// The first name that the tag has decides, also when what it holds is no ID.
    #[test]
    fn a_relationship_id_comes_from_one_attribute() {
        // It starts with "r1", and only its end is past the part that a value is cut to.
        let too_long = format!("r1&#{}50;", "0".repeat(MAX_ATTR_VALUE_BYTES));
        let names: [&[u8]; 3] = [b"r:id", b"relid", b"id"];
        for (attributes, expected) in [
            (r#"r:id="r1" o:relid="r2" id="r3""#, Some("r1")),
            (r#"id="r3" o:relid="r2" r:id="r1""#, Some("r1")),
            (r#"w:id="r3" o:relid="r&#50;""#, Some("r2")),
            (r#"o:id="r3""#, Some("r3")),
            (r#"r:id="" o:relid="r2""#, None),
            (&format!(r#"r:id="{too_long}" o:relid="r2""#), None),
            (r#"r:embed="r1""#, None),
            ("", None),
        ] {
            let tag = format!("v:imagedata {attributes}");
            let tag = BytesStart::from_content(tag, "v:imagedata".len());
            let id = rel_id(&tag, &names).expect("attribute");
            assert_eq!(id.as_deref(), expected, "{attributes:.80}");
        }
    }

    /// The same holds for the file that a relationship points at: a part of its path is no path.
    #[test]
    fn a_relationship_target_is_read_whole_or_refused() {
        for (end, expected) in [
            ("", Some("word/media/a.png")),
            ("&#46;bak", Some("word/media/a.png.bak")),
            (&format!("&#{}46;bak", "0".repeat(4_096)), None),
            (&"&#46;bak".repeat(600), None),
            (&".bak".repeat(600), None),
        ] {
            let tag = format!(r#"Relationship Id="r1" Target="media/a.png{end}""#);
            let tag = BytesStart::from_content(tag, "Relationship".len());
            let mut map = RelMap::default();
            record_relationship(&tag, &mut map).expect("relationship");
            let RelTarget::Internal(target) = &map.by_id["r1"].target else {
                panic!("expected a file in the package");
            };
            let path = resolve_opc_target("word", target);
            assert_eq!(path.ok().as_deref(), expected, "{end:.80}");
        }
    }
}

use std::collections::HashMap;
use std::io::Read;

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use quire_core::images::sanitize_mime_essence;
use quire_core::importer::ImportError;
use quire_core::importer::postprocess::collapse_ws;
use quire_core::model::{PageDirection, SourceWritingMode, WorkMetadata};

use crate::xhtml::push_entity_ref;
use crate::zip_io::{
    ZipBudget, ZipIndex, normalize_path, parent_dir, percent_decode, read_zip_into,
    read_zip_string, resolve_path,
};

#[derive(Debug)]
pub(crate) struct ManifestItem {
    pub(crate) path: String,
    pub(crate) media_type: String,
}

pub(crate) struct OpfData {
    pub(crate) metadata: WorkMetadata,
    pub(crate) manifest: HashMap<String, ManifestItem>,
    pub(crate) manifest_by_path: HashMap<String, String>,
    pub(crate) spine: Vec<String>,
    pub(crate) page_progression_direction: Option<PageDirection>,
    pub(crate) primary_writing_mode: Option<SourceWritingMode>,
    pub(crate) warnings: Vec<String>,
    pub(crate) toc_id: Option<String>,
    pub(crate) nav_path: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct TocEntry {
    pub(crate) label: String,
    pub(crate) file_path: String,
    pub(crate) fragment: Option<String>,
}

pub(crate) fn check_drm_encryption<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> bool {
    let mut raw = Vec::new();
    if read_zip_into(
        archive,
        zip_index,
        "META-INF/encryption.xml",
        &mut raw,
        budget,
    )
    .is_err()
    {
        return false;
    }
    let xml = String::from_utf8_lossy(&raw);
    let mut reader = Reader::from_str(&xml);
    let mut has_non_font_encryption = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local_name(e.name().as_ref()).eq_ignore_ascii_case("EncryptionMethod") =>
            {
                let alg = attr_value(&e, "Algorithm")
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_font_obfuscation =
                    alg.contains("idpf.org/2008/embedding") || alg.contains("adobe.com/pdf/enc");
                if !is_font_obfuscation {
                    has_non_font_encryption = true;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if has_non_font_encryption {
        warnings.push(
            "EPUB contains META-INF/encryption.xml declaring encrypted/DRM content; protected chapters may fail to parse or render as unreadable text"
                .into(),
        );
    }
    has_non_font_encryption
}

pub(crate) fn parse_container_opf_path<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> Result<String, ImportError> {
    let xml = read_zip_string(
        archive,
        zip_index,
        "META-INF/container.xml",
        budget,
        warnings,
    )?;
    let mut reader = Reader::from_str(&xml);
    reader.config_mut().trim_text(true);
    let mut fallback_path: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local_name(e.name().as_ref()) == "rootfile" =>
            {
                if let Some(path) = attr_value(&e, "full-path") {
                    let norm = normalize_path(&percent_decode(&path));
                    if zip_index.resolve(&norm).is_some() {
                        return Ok(norm);
                    }
                    if fallback_path.is_none() {
                        fallback_path = Some(norm);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format!("container.xml: {e}"))),
            _ => {}
        }
    }
    if let Some(p) = fallback_path {
        return Ok(p);
    }
    Err(ImportError::InvalidStructure(
        "META-INF/container.xml missing rootfile full-path".into(),
    ))
}

pub(crate) fn parse_opf(xml: &str, opf_dir: &str) -> Result<OpfData, ImportError> {
    let mut reader = Reader::from_str(xml);

    let mut metadata = WorkMetadata::default();
    let mut manifest = HashMap::new();
    let mut manifest_by_path = HashMap::new();
    let mut spine = Vec::new();
    let mut page_progression_direction = None;
    let mut primary_writing_mode = None;
    let mut warnings = Vec::new();
    let mut toc_id = None;
    let mut nav_path = None;

    let mut in_metadata = false;
    let mut current_meta_tag: Option<String> = None;
    let mut meta_text = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                match tag {
                    "metadata" => in_metadata = true,
                    "spine" => {
                        toc_id = attr_value(&e, "toc");
                        if let Some(ppd) = attr_value(&e, "page-progression-direction") {
                            let norm = ppd.trim().to_ascii_lowercase();
                            page_progression_direction = match norm.as_str() {
                                "rtl" => Some(PageDirection::Rtl),
                                "ltr" => Some(PageDirection::Ltr),
                                "" | "default" => None,
                                _ => {
                                    warnings.push(format!(
                                        "OPF spine declares unrecognized page-progression-direction='{ppd}'; ignoring"
                                    ));
                                    None
                                }
                            };
                        }
                    }
                    "item" => register_manifest_item(
                        &e,
                        opf_dir,
                        &mut manifest,
                        &mut manifest_by_path,
                        &mut nav_path,
                    ),
                    "itemref" => {
                        if let Some(idref) = attr_value(&e, "idref") {
                            spine.push(idref);
                        }
                    }
                    "meta" if in_metadata => {
                        inspect_writing_mode_meta(
                            &e,
                            "OPF metadata",
                            &mut primary_writing_mode,
                            &mut warnings,
                        );
                        current_meta_tag = Some(tag.to_string());
                        meta_text.clear();
                    }
                    _ if in_metadata => {
                        current_meta_tag = Some(tag.to_string());
                        meta_text.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                "item" => register_manifest_item(
                    &e,
                    opf_dir,
                    &mut manifest,
                    &mut manifest_by_path,
                    &mut nav_path,
                ),
                "itemref" => {
                    if let Some(idref) = attr_value(&e, "idref") {
                        spine.push(idref);
                    }
                }
                "meta" if in_metadata => {
                    inspect_writing_mode_meta(
                        &e,
                        "OPF metadata",
                        &mut primary_writing_mode,
                        &mut warnings,
                    );
                }
                _ => {}
            },
            Ok(Event::Text(e)) if current_meta_tag.is_some() => {
                meta_text.push_str(e.as_ref());
            }
            // Legacy EPUBs wrap metadata values in CDATA sections.
            Ok(Event::CData(e)) if current_meta_tag.is_some() => {
                meta_text.push_str(e.as_ref());
            }
            Ok(Event::GeneralRef(e)) if current_meta_tag.is_some() => {
                push_entity_ref(e.as_ref(), &mut meta_text);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "metadata" {
                    in_metadata = false;
                } else if current_meta_tag.as_deref() == Some(tag) {
                    let val = collapse_ws(&meta_text);
                    if !val.is_empty() {
                        match tag {
                            "title" if metadata.title.is_empty() => metadata.title = val,
                            "creator" => metadata.authors.push(val),
                            "language" if metadata.language.is_none() => {
                                metadata.language = Some(val);
                            }
                            "identifier" if metadata.identifier.is_none() => {
                                metadata.identifier = Some(val);
                            }
                            _ => {}
                        }
                    }
                    current_meta_tag = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(ImportError::Parse(format!("OPF: {e}"))),
            _ => {}
        }
    }

    Ok(OpfData {
        metadata,
        manifest,
        manifest_by_path,
        spine,
        page_progression_direction,
        primary_writing_mode,
        warnings,
        toc_id,
        nav_path,
    })
}

pub(crate) fn inspect_writing_mode_meta(
    e: &BytesStart<'_>,
    origin: &str,
    out_mode: &mut Option<SourceWritingMode>,
    warnings: &mut Vec<String>,
) {
    let Some(name) = attr_value(e, "name") else {
        return;
    };
    if !name.trim().eq_ignore_ascii_case("primary-writing-mode") {
        return;
    }
    let Some(content) = attr_value(e, "content") else {
        return;
    };
    let norm = content.trim().to_ascii_lowercase();
    match norm.as_str() {
        "vertical-rl" | "tb-rl" => *out_mode = Some(SourceWritingMode::VerticalRl),
        "horizontal-rl" => *out_mode = Some(SourceWritingMode::HorizontalRtl),
        "horizontal-lr" | "horizontal-tb" => *out_mode = Some(SourceWritingMode::HorizontalLtr),
        "" => {}
        _ => {
            warnings.push(format!(
                "{origin} declares unrecognized primary-writing-mode='{content}'; ignoring"
            ));
        }
    }
}

fn register_manifest_item(
    e: &BytesStart<'_>,
    opf_dir: &str,
    manifest: &mut HashMap<String, ManifestItem>,
    manifest_by_path: &mut HashMap<String, String>,
    nav_path: &mut Option<String>,
) {
    let Some(id) = attr_value(e, "id") else {
        return;
    };
    let Some(href) = attr_value(e, "href") else {
        return;
    };
    let raw_media_type = attr_value(e, "media-type").unwrap_or_default();
    let media_type = sanitize_mime_essence(&raw_media_type).unwrap_or_default();
    let properties = attr_value(e, "properties").unwrap_or_default();
    let path = resolve_path(opf_dir, &percent_decode(&href));

    if properties.split_whitespace().any(|p| p == "nav") {
        *nav_path = Some(path.clone());
    }
    manifest_by_path.insert(path.clone(), media_type.clone());
    manifest.insert(id, ManifestItem { path, media_type });
}

pub(crate) fn load_toc<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    opf: &OpfData,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> Vec<TocEntry> {
    let ncx_path = opf
        .toc_id
        .as_deref()
        .and_then(|id| opf.manifest.get(id))
        .map(|m| m.path.clone())
        .or_else(|| {
            opf.manifest
                .values()
                .find(|m| m.media_type == "application/x-dtbncx+xml")
                .map(|m| m.path.clone())
        });

    if let Some(path) = ncx_path
        && let Ok(xml) = read_zip_string(archive, zip_index, &path, budget, warnings)
    {
        let entries = parse_ncx(&xml, &parent_dir(&path));
        if !entries.is_empty() {
            return entries;
        }
    }

    if let Some(path) = &opf.nav_path
        && let Ok(xml) = read_zip_string(archive, zip_index, path, budget, warnings)
    {
        return parse_epub3_nav(&xml, &parent_dir(path));
    }

    Vec::new()
}

pub(crate) fn parse_ncx(xml: &str, ncx_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    let mut entries = Vec::new();

    let mut in_nav_map = false;
    let mut in_text = false;
    let mut cur_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => in_nav_map = true,
                    "navPoint" if in_nav_map => cur_label.clear(),
                    "text" if in_nav_map => in_text = true,
                    "content" if in_nav_map => {
                        if let Some(src) = attr_value(&e, "src") {
                            push_toc_href(&mut entries, ncx_dir, &cur_label, &src);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if in_nav_map => {
                let name = e.name();
                if local_name(name.as_ref()) == "content"
                    && let Some(src) = attr_value(&e, "src")
                {
                    push_toc_href(&mut entries, ncx_dir, &cur_label, &src);
                }
            }
            Ok(Event::Text(e)) if in_nav_map && in_text => cur_label.push_str(e.as_ref()),
            Ok(Event::CData(e)) if in_nav_map && in_text => cur_label.push_str(e.as_ref()),
            Ok(Event::GeneralRef(e)) if in_nav_map && in_text => {
                push_entity_ref(e.as_ref(), &mut cur_label);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                match local_name(name.as_ref()) {
                    "navMap" => break,
                    "text" => in_text = false,
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    entries
}

fn parse_epub3_nav(xml: &str, nav_dir: &str) -> Vec<TocEntry> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut entries = Vec::new();

    let mut in_toc_nav = false;
    let mut cur_href: Option<String> = None;
    let mut cur_label = String::new();

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "nav" {
                    let is_toc = attr_value(&e, "type")
                        .or_else(|| attr_value(&e, "epub:type"))
                        .map(|v| v.contains("toc"))
                        .unwrap_or(false);
                    if is_toc {
                        in_toc_nav = true;
                    }
                } else if in_toc_nav && tag == "a" {
                    cur_href = attr_value(&e, "href");
                    cur_label.clear();
                }
            }
            Ok(Event::Text(e)) if cur_href.is_some() => cur_label.push_str(e.as_ref()),
            Ok(Event::CData(e)) if cur_href.is_some() => cur_label.push_str(e.as_ref()),
            Ok(Event::GeneralRef(e)) if cur_href.is_some() => {
                push_entity_ref(e.as_ref(), &mut cur_label);
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                let tag = local_name(name.as_ref());
                if tag == "nav" && in_toc_nav {
                    break;
                } else if tag == "a"
                    && let Some(href) = cur_href.take()
                {
                    push_toc_href(&mut entries, nav_dir, &cur_label, &href);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    entries
}

fn push_toc_href(entries: &mut Vec<TocEntry>, base_dir: &str, raw_label: &str, raw_href: &str) {
    let (file_part, frag) = match raw_href.split_once('#') {
        Some((f, id)) => (f, Some(id.to_string())),
        None => (raw_href, None),
    };
    let file_path = resolve_path(base_dir, &percent_decode(file_part));
    let label = collapse_ws(raw_label);
    if !file_path.is_empty() {
        entries.push(TocEntry {
            label,
            file_path,
            fragment: frag,
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CssAlignValue {
    Left,
    Center,
    Right,
    End,
    Justify,
    Inherit,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct CssAlignRules {
    next_order: u32,
    /// `.class` -> `(cascade_order, important, CssAlignValue)` (case-sensitive class name).
    pub(crate) classes: HashMap<String, (u32, bool, CssAlignValue)>,
    /// `(tag, class)` -> `(cascade_order, important, CssAlignValue)` (lowercased tag, case-sensitive class).
    pub(crate) tag_classes: HashMap<(String, String), (u32, bool, CssAlignValue)>,
}

impl CssAlignRules {
    pub(crate) fn insert_class(&mut self, cls: String, val: CssAlignValue, important: bool) {
        self.next_order = self.next_order.saturating_add(1);
        let replace = self
            .classes
            .get(&cls)
            .is_none_or(|&(_, prev_imp, _)| important || !prev_imp);
        if replace {
            self.classes.insert(cls, (self.next_order, important, val));
        }
    }

    pub(crate) fn insert_tag_class(
        &mut self,
        tag: String,
        cls: String,
        val: CssAlignValue,
        important: bool,
    ) {
        self.next_order = self.next_order.saturating_add(1);
        let key = (tag, cls);
        let replace = self
            .tag_classes
            .get(&key)
            .is_none_or(|&(_, prev_imp, _)| important || !prev_imp);
        if replace {
            self.tag_classes
                .insert(key, (self.next_order, important, val));
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct CssStyleSummary {
    pub(crate) has_vertical_rl: bool,
    pub(crate) align_rules: CssAlignRules,
}

pub(crate) fn scan_css_styles<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    zip_index: &ZipIndex,
    manifest: &HashMap<String, ManifestItem>,
    budget: &mut ZipBudget,
    warnings: &mut Vec<String>,
) -> CssStyleSummary {
    let mut summary = CssStyleSummary::default();
    let mut css_paths: Vec<&str> = manifest
        .values()
        .filter(|m| {
            m.media_type.eq_ignore_ascii_case("text/css")
                || m.path.to_ascii_lowercase().ends_with(".css")
        })
        .map(|m| m.path.as_str())
        .collect();
    css_paths.sort_unstable();
    css_paths.dedup();
    for path in css_paths {
        if let Ok(css) = read_zip_string(archive, zip_index, path, budget, warnings) {
            if !summary.has_vertical_rl && css_declares_vertical_rl(&css) {
                summary.has_vertical_rl = true;
            }
            parse_css_align_rules(&css, &mut summary.align_rules);
        }
    }
    summary
}

pub(crate) fn parse_css_align_decl(raw: &str) -> Option<(CssAlignValue, bool)> {
    let lowered_full = raw.trim().to_ascii_lowercase();
    let (val_part, important) = match lowered_full.split_once('!') {
        Some((v, rest)) => (
            v.trim(),
            rest.split_whitespace().next() == Some("important"),
        ),
        None => (lowered_full.as_str(), false),
    };
    let first_tok = val_part.split_whitespace().next().unwrap_or("");
    let val = match first_tok {
        "left" | "-webkit-left" | "-moz-left" => CssAlignValue::Left,
        "center" | "-webkit-center" | "-moz-center" => CssAlignValue::Center,
        "right" | "-webkit-right" | "-moz-right" => CssAlignValue::Right,
        "end" => CssAlignValue::End,
        "justify" | "justify-all" | "start" | "initial" | "unset" => CssAlignValue::Justify,
        "inherit" => CssAlignValue::Inherit,
        _ => return None,
    };
    Some((val, important))
}

pub(crate) fn parse_css_align_value(raw: &str) -> Option<CssAlignValue> {
    parse_css_align_decl(raw).map(|(v, _)| v)
}

pub(crate) fn parse_inline_style_text_align_decl(style: &str) -> Option<(CssAlignValue, bool)> {
    let stripped = strip_css_comments(style);
    let mut found: Option<(CssAlignValue, bool)> = None;
    for decl in stripped.split(';') {
        if let Some((prop, val)) = decl.split_once(':')
            && prop.trim().eq_ignore_ascii_case("text-align")
            && let Some((parsed, imp)) = parse_css_align_decl(val)
            && found.is_none_or(|(_, prev_imp)| imp || !prev_imp)
        {
            found = Some((parsed, imp));
        }
    }
    found
}

/// Extracts simple `.class` and `tag.class` `text-align` rules from top-level CSS rules.
/// Skips `@`-rules (`@media`, `@page`, `@font-face`), descendant/pseudo selectors, and global
/// tag-only selectors (`body`, `p`) so book-wide boilerplate never overrides Quire's layout.
pub(crate) fn parse_css_align_rules(css: &str, out: &mut CssAlignRules) {
    let stripped = strip_css_comments(css);
    let bytes = stripped.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let sel_start = i;
        let mut quote: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
                i += 1;
                continue;
            }
            if b == b'{' || b == b';' {
                break;
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b';' {
            // Top-level @import / @charset / @namespace statement.
            i += 1;
            continue;
        }
        let selector_list = stripped[sel_start..i].trim();
        // Advance through the matching `{ ... }` block tracking nested braces and quoted strings.
        i += 1;
        let body_start = i;
        let mut depth = 1usize;
        let mut body_quote: Option<u8> = None;
        while i < bytes.len() && depth > 0 {
            let b = bytes[i];
            if let Some(q) = body_quote {
                if b == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if b == q {
                    body_quote = None;
                }
                i += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => body_quote = Some(b),
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 || selector_list.starts_with('@') {
            continue;
        }
        let body_end = i - 1;
        let body = &stripped[body_start..body_end];
        let Some((align_val, important)) = parse_inline_style_text_align_decl(body) else {
            continue;
        };

        for raw_sel in selector_list.split(',') {
            let sel = raw_sel.trim();
            if sel.is_empty()
                || sel.bytes().any(|b| {
                    b.is_ascii_whitespace()
                        || matches!(b, b'>' | b'+' | b'~' | b':' | b'[' | b'#' | b'*')
                })
            {
                continue;
            }
            if let Some(cls) = sel.strip_prefix('.') {
                if !cls.is_empty() && !cls.contains('.') {
                    out.insert_class(cls.to_string(), align_val, important);
                }
            } else if let Some((tag, cls)) = sel.split_once('.')
                && !tag.is_empty()
                && !cls.is_empty()
                && !cls.contains('.')
                && tag.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                out.insert_tag_class(
                    tag.to_ascii_lowercase(),
                    cls.to_string(),
                    align_val,
                    important,
                );
            }
        }
    }
}

pub(crate) fn css_declares_vertical_rl(css: &str) -> bool {
    let stripped = strip_css_comments(css);
    let low = stripped.to_ascii_lowercase();
    for decl in low.split([';', '{', '}']) {
        if let Some((prop, val)) = decl.split_once(':') {
            let p = prop.trim();
            if matches!(
                p,
                "writing-mode" | "-epub-writing-mode" | "-webkit-writing-mode"
            ) {
                let first_tok = val
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches("!important");
                if matches!(first_tok, "vertical-rl" | "tb-rl") {
                    return true;
                }
            }
        }
    }
    false
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn attr_value(e: &BytesStart<'_>, target: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let k = attr.key.as_ref();
        if k == target || local_name(k) == target {
            let raw = attr.value.as_ref();
            return Some(
                unescape(raw)
                    .map(|c| c.into_owned())
                    .unwrap_or_else(|_| raw.to_string()),
            );
        }
    }
    None
}

pub(crate) fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(idx) => &name[idx + 1..],
        None => name,
    }
}

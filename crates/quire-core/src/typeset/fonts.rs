use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontFlags, FontStyle, FontVariant};
use typst::utils::LazyHash;
use typst::{Library, World};
use zip::ZipArchive;

use crate::diagnostics::{StructuredWarning, classify_warning};
use crate::images::{ImageRole, plate_frame_mm_with_caption};
use crate::model::{
    AddedPageKind, AssetId, Block, Caption, DropCapStyle, ImagePlacement, ImageSpec, Inline,
    LayoutSpec, LiteraryNode, PageDirection, PhysicalBook, SourceWritingMode, TextDirection, Work,
    image_source_caption, is_cjk_traditionally_vertical_language, is_rtl_language,
    primary_lang_subtag,
};

use super::markup::{escape_typst_string, resolve_end_page_lines_for_work};

/// Face identity tracked per `(family_lower, FontVariant, is_variable)` for tier shadowing and
/// portable `.quire` font coverage checks.
pub(crate) type FaceVariantKey = (String, FontVariant, bool);

/// Tracks occupied font variants across priority tiers (`user_fonts > archive_fonts >
/// system_fonts`) so lower-tier static OR variable faces cannot shadow higher-tier faces of the
/// same `(family, style)` (including variable fonts with a different default instance weight),
/// while faces within the same tier/band are staged and committed at the tier boundary so a
/// same-tier static face never hides a same-tier variable face.
#[derive(Default)]
pub(crate) struct FontShadowState {
    variants: HashSet<(String, FontVariant)>,
    family_styles: HashSet<(String, FontStyle)>,
    variable_styles: HashSet<(String, FontStyle)>,
}

impl FontShadowState {
    pub(crate) fn is_shadowed(
        &self,
        fam_lower: &str,
        variant: FontVariant,
        is_variable: bool,
    ) -> bool {
        if self.variants.contains(&(fam_lower.to_string(), variant)) {
            return true;
        }
        let style_key = (fam_lower.to_string(), variant.style);
        if is_variable && self.family_styles.contains(&style_key) {
            return true;
        }
        self.variable_styles.contains(&style_key)
    }

    pub(crate) fn record(&mut self, fam_lower: String, variant: FontVariant, is_variable: bool) {
        let style_key = (fam_lower.clone(), variant.style);
        self.variants.insert((fam_lower, variant));
        self.family_styles.insert(style_key.clone());
        if is_variable {
            self.variable_styles.insert(style_key);
        }
    }

    pub(crate) fn merge(&mut self, other: FontShadowState) {
        self.variants.extend(other.variants);
        self.family_styles.extend(other.family_styles);
        self.variable_styles.extend(other.variable_styles);
    }
}

/// OpenType `OS/2.fsType` embedding permission tier, ordered from most permissive to most
/// restrictive so `.max()` selects the most restrictive face across `.ttc` collections and
/// `policy <= max_allowed` checks eligibility cleanly (`OD-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Os2EmbedPolicy {
    Installable,
    Editable,
    PreviewAndPrint,
    Restricted,
}

/// Metadata and shared `Arc`-backed byte buffer for a discovered non-bundled native system font
/// file, allowing `.quire` archives and Typst source bundles to embed referenced system fonts
/// without duplicating font buffers in RAM while honoring OpenType `OS/2.fsType` permissions.
#[derive(Clone)]
pub struct SystemFontEntry {
    pub name: String,
    pub mime: &'static str,
    pub bytes: Bytes,
    pub families_lower: Vec<String>,
    pub families_display: Vec<String>,
    pub(crate) face_variants: Vec<FaceVariantKey>,
    pub embed_policy: Os2EmbedPolicy,
}

impl SystemFontEntry {
    /// Returns `true` when this system font permits embedding in a portable `.quire` archive
    /// (`Os2EmbedPolicy <= PreviewAndPrint`).
    pub fn embed_permitted(&self) -> bool {
        self.embed_policy <= Os2EmbedPolicy::PreviewAndPrint
    }
}

pub(crate) fn raw_os2_fs_type_policy(raw_os2: &[u8]) -> Os2EmbedPolicy {
    // OpenType OS/2 starts with `version: u16` (offset 0) and `fsType: u16` (offset 8).
    // Fail closed if the table exists but is too short to read both fields.
    if raw_os2.len() < 10 {
        return Os2EmbedPolicy::Restricted;
    }
    let version = u16::from_be_bytes([raw_os2[0], raw_os2[1]]);
    let fs_type = u16::from_be_bytes([raw_os2[8], raw_os2[9]]);
    // Bit 9 (0x0200): bitmap-only embedding (no outline embedding allowed).
    if fs_type & 0x0200 != 0 {
        return Os2EmbedPolicy::Restricted;
    }
    let low = fs_type & 0x000F;
    if version <= 2 {
        // OS/2 v0..v2: most permissive bit wins (Installable=0, Editable=8, Preview&Print=4).
        if low == 0 {
            Os2EmbedPolicy::Installable
        } else if (low & 0x0008) != 0 {
            Os2EmbedPolicy::Editable
        } else if (low & 0x0004) != 0 {
            Os2EmbedPolicy::PreviewAndPrint
        } else {
            Os2EmbedPolicy::Restricted
        }
    } else {
        // OS/2 v3+: bits 0..3 must be mutually exclusive; reject Restricted (2) and invalid combos.
        match low {
            0x0000 => Os2EmbedPolicy::Installable,
            0x0008 => Os2EmbedPolicy::Editable,
            0x0004 => Os2EmbedPolicy::PreviewAndPrint,
            _ => Os2EmbedPolicy::Restricted,
        }
    }
}

fn raw_sfnt_face_embed_policy(data: &[u8], face_index: u32) -> Os2EmbedPolicy {
    let dir_offset: usize = if data.starts_with(b"ttcf") {
        let Some(count_bytes) = data.get(8..12) else {
            return Os2EmbedPolicy::Restricted;
        };
        let num_fonts = u32::from_be_bytes([
            count_bytes[0],
            count_bytes[1],
            count_bytes[2],
            count_bytes[3],
        ]);
        if face_index >= num_fonts {
            return Os2EmbedPolicy::Restricted;
        }
        let Some(entry_pos) = (face_index as usize)
            .checked_mul(4)
            .and_then(|o| o.checked_add(12))
        else {
            return Os2EmbedPolicy::Restricted;
        };
        let Some(off_bytes) = entry_pos
            .checked_add(4)
            .and_then(|end| data.get(entry_pos..end))
        else {
            return Os2EmbedPolicy::Restricted;
        };
        u32::from_be_bytes([off_bytes[0], off_bytes[1], off_bytes[2], off_bytes[3]]) as usize
    } else if face_index == 0 {
        0
    } else {
        return Os2EmbedPolicy::Restricted;
    };

    let Some(header) = dir_offset
        .checked_add(12)
        .and_then(|end| data.get(dir_offset..end))
    else {
        return Os2EmbedPolicy::Restricted;
    };
    let num_tables = u16::from_be_bytes([header[4], header[5]]) as usize;
    let Some(records_start) = dir_offset.checked_add(12) else {
        return Os2EmbedPolicy::Restricted;
    };
    let Some(records_end) = num_tables
        .checked_mul(16)
        .and_then(|n| records_start.checked_add(n))
    else {
        return Os2EmbedPolicy::Restricted;
    };
    let Some(records) = data.get(records_start..records_end) else {
        return Os2EmbedPolicy::Restricted;
    };
    // Linear-scan all records so unsorted directories, out-of-bounds offsets, and overflowing
    // `offset + length` records still fail closed when an `OS/2` tag is listed.
    let mut worst = Os2EmbedPolicy::Installable;
    for rec in records.as_chunks::<16>().0 {
        if &rec[0..4] == b"OS/2" {
            let off = u32::from_be_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
            let len = u32::from_be_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
            let Some(raw_os2) = off.checked_add(len).and_then(|end| data.get(off..end)) else {
                return Os2EmbedPolicy::Restricted;
            };
            worst = worst.max(raw_os2_fs_type_policy(raw_os2));
        }
    }
    worst
}

/// Evaluates the most restrictive OpenType `OS/2.fsType` embedding policy across EVERY face in a
/// font file (`.ttf`, `.otf`, or `.ttc`). Fails closed to [`Os2EmbedPolicy::Restricted`] on
/// truncated headers, unreadable `OS/2` tables, bit `0x0200` (bitmap-only), or unparsable faces.
pub fn font_file_embed_policy(data: &[u8]) -> Os2EmbedPolicy {
    if data.starts_with(b"ttcf") {
        let Some(count_bytes) = data.get(8..12) else {
            return Os2EmbedPolicy::Restricted;
        };
        let num_fonts = u32::from_be_bytes([
            count_bytes[0],
            count_bytes[1],
            count_bytes[2],
            count_bytes[3],
        ]);
        let Some(table_end) = (num_fonts as usize)
            .checked_mul(4)
            .and_then(|n| n.checked_add(12))
        else {
            return Os2EmbedPolicy::Restricted;
        };
        if num_fonts == 0 || table_end > data.len() {
            return Os2EmbedPolicy::Restricted;
        }
        let mut worst = Os2EmbedPolicy::Installable;
        for idx in 0..num_fonts {
            let raw = raw_sfnt_face_embed_policy(data, idx);
            let parsed = match ttf_parser::Face::parse(data, idx) {
                Ok(face) => {
                    if face
                        .tables()
                        .os2
                        .is_some_and(|os2| !os2.is_outline_embedding_allowed())
                    {
                        Os2EmbedPolicy::Restricted
                    } else {
                        Os2EmbedPolicy::Installable
                    }
                }
                Err(_) => Os2EmbedPolicy::Restricted,
            };
            worst = worst.max(raw).max(parsed);
        }
        worst
    } else {
        let raw = raw_sfnt_face_embed_policy(data, 0);
        let parsed = match ttf_parser::Face::parse(data, 0) {
            Ok(face) => {
                if face
                    .tables()
                    .os2
                    .is_some_and(|os2| !os2.is_outline_embedding_allowed())
                {
                    Os2EmbedPolicy::Restricted
                } else {
                    Os2EmbedPolicy::Installable
                }
            }
            Err(_) => Os2EmbedPolicy::Restricted,
        };
        raw.max(parsed)
    }
}

/// Evaluates the OpenType `OS/2.fsType` embedding policy for a single loaded [`Font`] face.
pub fn font_face_embed_policy(font: &Font) -> Os2EmbedPolicy {
    let data = font.data().as_slice();
    let index = font.index();
    let Ok(face) = ttf_parser::Face::parse(data, index) else {
        return Os2EmbedPolicy::Restricted;
    };
    if face
        .tables()
        .os2
        .is_some_and(|os2| !os2.is_outline_embedding_allowed())
    {
        return Os2EmbedPolicy::Restricted;
    }
    raw_sfnt_face_embed_policy(data, index)
}

/// Returns `true` when an OpenType face permits embedding in a portable `.quire` archive per
/// `OS/2.fsType` (`<= PreviewAndPrint`, with outline embedding allowed; fonts without an `OS/2`
/// table declare no restriction, while any listed `OS/2` record that is truncated, out of bounds,
/// unsorted, or unreadable fails closed).
pub fn font_face_embedding_permitted(font: &Font) -> bool {
    font_face_embed_policy(font) <= Os2EmbedPolicy::PreviewAndPrint
}

pub(crate) fn font_mime_for_name(name: &str) -> &'static str {
    let low = name.to_ascii_lowercase();
    if low.ends_with(".otf") {
        "font/otf"
    } else if low.ends_with(".ttc") || low.ends_with(".otc") {
        "font/collection"
    } else {
        "font/ttf"
    }
}

/// Platform-agnostic in-memory font store (works identically on native and `wasm32`).
#[derive(Clone)]
pub struct FontRegistry {
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    system_fonts: Vec<SystemFontEntry>,
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FontRegistry {
    pub fn new() -> Self {
        Self {
            book: LazyHash::new(FontBook::new()),
            fonts: Vec::new(),
            system_fonts: Vec::new(),
        }
    }

    /// Loads all faces from a bundled `.ttf`, `.otf`, or `.ttc` byte buffer (never embedded into
    /// `.quire` archives because bundled faces ship with every Quire runtime).
    /// Returns the number of faces registered.
    pub fn add_font_bytes(&mut self, bytes: Vec<u8>) -> usize {
        self.add_font_bytes_with_families(bytes).0
    }

    /// Loads all faces from a discovered native system `.ttf`, `.otf`, or `.ttc` file, retaining
    /// its filename, `OS/2.fsType` embedding permission, and shared `Arc`-backed `Bytes` buffer so
    /// `.quire` exports can embed referenced system fonts for cross-system reproducibility.
    pub fn add_system_font_bytes(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> usize {
        let name = name.into();
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut families_lower = Vec::new();
        let mut families_display = Vec::new();
        let mut face_variants = Vec::new();
        // Check EVERY face in the file (including collection entries Typst could not parse) so
        // an unparsable or restricted face in a `.ttc` can never be embedded as part of the file.
        let mut embed_policy = font_file_embed_policy(data.as_slice());
        for font in Font::iter(data.clone()) {
            let info = font.info().clone();
            let fam_lower = info.family.to_lowercase();
            let is_variable = info.flags.contains(FontFlags::VARIABLE);
            let variant_key = (fam_lower.clone(), info.variant, is_variable);
            if !face_variants.contains(&variant_key) {
                face_variants.push(variant_key);
            }
            if !families_lower.contains(&fam_lower) {
                families_lower.push(fam_lower);
                families_display.push(info.family.clone());
            }
            embed_policy = embed_policy.max(font_face_embed_policy(&font));
            self.book.push(info);
            self.fonts.push(font);
            added += 1;
        }
        if added > 0 {
            let mime = font_mime_for_name(&name);
            self.system_fonts.push(SystemFontEntry {
                name,
                mime,
                bytes: data,
                families_lower,
                families_display,
                face_variants,
                embed_policy,
            });
        }
        added
    }

    pub fn system_fonts(&self) -> &[SystemFontEntry] {
        &self.system_fonts
    }

    pub(crate) fn fonts(&self) -> &[Font] {
        &self.fonts
    }

    pub(crate) fn face_variants(&self) -> Vec<FaceVariantKey> {
        let mut out = Vec::with_capacity(self.fonts.len());
        for font in &self.fonts {
            let info = font.info();
            let key = (
                info.family.to_lowercase(),
                info.variant,
                info.flags.contains(FontFlags::VARIABLE),
            );
            if !out.contains(&key) {
                out.push(key);
            }
        }
        out
    }

    /// Loads all faces from a `.ttf`, `.otf`, or `.ttc` byte buffer and returns
    /// `(faces_added, distinct_lowercase_family_names)`.
    pub fn add_font_bytes_with_families(&mut self, bytes: Vec<u8>) -> (usize, Vec<String>) {
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut families = Vec::new();
        for font in Font::iter(data) {
            let info = font.info().clone();
            let fam_lower = info.family.to_lowercase();
            if !families.contains(&fam_lower) {
                families.push(fam_lower);
            }
            self.book.push(info);
            self.fonts.push(font);
            added += 1;
        }
        (added, families)
    }

    /// Appends all font faces from another registry via cheap `Arc`-backed `Font` clones
    /// (allows cached system default fonts to share memory across sessions without duplicating buffers).
    pub fn extend_from(&mut self, other: &FontRegistry) -> usize {
        if other.fonts.is_empty() {
            return 0;
        }
        for font in &other.fonts {
            self.book.push(font.info().clone());
            self.fonts.push(font.clone());
        }
        self.system_fonts.extend(other.system_fonts.iter().cloned());
        other.fonts.len()
    }

    /// Appends faces from `other` that are not shadowed by `higher_tiers`, staging each added face
    /// into `stage` so faces within the same tier/band never shadow each other (for example a
    /// static Bold and variable Regular in the same tier both register for Typst to pick exact
    /// weights), while higher tiers strictly shadow lower tiers once merged at tier boundaries.
    pub(crate) fn extend_from_unshadowed(
        &mut self,
        other: &FontRegistry,
        higher_tiers: &FontShadowState,
        stage: &mut FontShadowState,
    ) -> usize {
        let mut added = 0;
        for font in &other.fonts {
            let info = font.info();
            let fam_lower = info.family.to_lowercase();
            let is_variable = info.flags.contains(FontFlags::VARIABLE);
            if !higher_tiers.is_shadowed(&fam_lower, info.variant, is_variable) {
                stage.record(fam_lower, info.variant, is_variable);
                self.book.push(info.clone());
                self.fonts.push(font.clone());
                added += 1;
            }
        }
        self.system_fonts.extend(other.system_fonts.iter().cloned());
        added
    }

    pub fn face_count(&self) -> usize {
        self.fonts.len()
    }

    pub fn families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .book
            .families()
            .map(|(name, _)| name.to_string())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn has_family(&self, family: &str) -> bool {
        let target = family.to_lowercase();
        self.book
            .families()
            .any(|(name, _)| name.to_lowercase() == target)
    }

    pub fn family_has_bold(&self, family: &str) -> bool {
        let target = family.to_lowercase();
        self.fonts.iter().any(|f| {
            f.info().family.to_lowercase() == target && f.info().variant.weight.to_number() >= 600
        })
    }

    pub fn family_has_italic(&self, family: &str) -> bool {
        let target = family.to_lowercase();
        self.fonts.iter().any(|f| {
            f.info().family.to_lowercase() == target
                && matches!(
                    f.info().variant.style,
                    FontStyle::Italic | FontStyle::Oblique
                )
        })
    }

    /// Returns `true` if at least one loaded font face contains a glyph for `ch`.
    pub fn has_glyph(&self, ch: char) -> bool {
        let cp = ch as u32;
        self.fonts.iter().any(|f| f.info().coverage.contains(cp))
    }

    /// Returns `true` if a loaded face belonging to `family` contains a glyph for `ch`.
    pub fn family_has_glyph(&self, family: &str, ch: char) -> bool {
        let target = family.to_lowercase();
        let cp = ch as u32;
        self.fonts
            .iter()
            .any(|f| f.info().family.to_lowercase() == target && f.info().coverage.contains(cp))
    }

    /// Returns `true` if a loaded face belonging to `family` broadly covers CJK Extension B (Plane 2).
    pub fn family_covers_cjk_ext_b(&self, family: &str) -> bool {
        let target = family.to_lowercase();
        self.fonts.iter().any(|f| {
            f.info().family.to_lowercase() == target
                && CJK_EXT_B_SAMPLES
                    .iter()
                    .all(|&ch| f.info().coverage.contains(ch as u32))
        })
    }

    /// Returns the first loaded font family (not already in `exclude`) covering all `samples`
    /// (or any char in `samples` when `require_all` is `false`).
    pub fn find_family_for_chars(
        &self,
        samples: &[char],
        require_all: bool,
        exclude: &[String],
    ) -> Option<String> {
        let exclude_lower: Vec<String> = exclude.iter().map(|e| e.to_lowercase()).collect();
        self.fonts.iter().find_map(|f| {
            let fam = &f.info().family;
            let fam_lower = fam.to_lowercase();
            if exclude_lower.iter().any(|e| e == &fam_lower) {
                return None;
            }
            let matches = if require_all {
                samples
                    .iter()
                    .all(|&ch| f.info().coverage.contains(ch as u32))
            } else {
                samples
                    .iter()
                    .any(|&ch| f.info().coverage.contains(ch as u32))
            };
            matches.then(|| fam.clone())
        })
    }
}

/// Representative code points across Unicode Plane 2 (CJK Unified Ideographs Extension B, U+20000..=U+2A6DF).
/// Both must be present so standard BMP CJK fonts with a handful of Jōyō Ext-B glyphs (e.g. U+20B9F)
/// are not mistaken for full Ext-B coverage fonts.
const CJK_EXT_B_SAMPLES: [char; 2] = ['\u{20000}', '\u{2A000}'];

fn collect_cjk_ext_b_from_str(s: &str, out: &mut Vec<char>) {
    for c in s.chars() {
        if matches!(c as u32, 0x20000..=0x2FA1F) && !out.contains(&c) {
            out.push(c);
            if out.len() >= 16 {
                return;
            }
        }
    }
}

fn collect_cjk_ext_b_from_inlines(inlines: &[Inline], out: &mut Vec<char>) {
    for inline in inlines {
        if out.len() >= 16 {
            return;
        }
        match inline {
            Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                collect_cjk_ext_b_from_str(s, out);
            }
            Inline::Emphasis(inner) | Inline::Strong(inner) | Inline::Footnote(inner) => {
                collect_cjk_ext_b_from_inlines(inner, out);
            }
            Inline::Ruby { base, annotation } => {
                collect_cjk_ext_b_from_str(base, out);
                collect_cjk_ext_b_from_str(annotation, out);
            }
            Inline::LineBreak => {}
        }
    }
}

fn collect_cjk_ext_b_from_blocks(blocks: &[Block], out: &mut Vec<char>) {
    for block in blocks {
        if out.len() >= 16 {
            return;
        }
        match block {
            Block::Paragraph {
                content: inlines, ..
            }
            | Block::Heading {
                content: inlines, ..
            } => {
                collect_cjk_ext_b_from_inlines(inlines, out);
            }
            Block::BlockQuote(inner) => collect_cjk_ext_b_from_blocks(inner, out),
            Block::List { items, .. } => {
                for it in items {
                    collect_cjk_ext_b_from_inlines(it, out);
                }
            }
            Block::Table { headers, rows } => {
                for h in headers {
                    collect_cjk_ext_b_from_inlines(h, out);
                }
                for r in rows {
                    for c in r {
                        collect_cjk_ext_b_from_inlines(c, out);
                    }
                }
            }
            Block::Image { caption, .. } => {
                if let Some(c) = caption {
                    collect_cjk_ext_b_from_str(c, out);
                }
            }
            Block::SceneBreak => {}
        }
    }
}

pub(crate) fn collect_cjk_ext_b_chars(nodes: &[&LiteraryNode]) -> Vec<char> {
    let mut out = Vec::new();
    for n in nodes {
        collect_cjk_ext_b_from_str(&n.title, &mut out);
        collect_cjk_ext_b_from_blocks(&n.blocks, &mut out);
        if out.len() >= 16 {
            break;
        }
    }
    out
}

pub(super) struct QuireWorld<'a> {
    library: &'a LazyHash<Library>,
    book: &'a LazyHash<FontBook>,
    fonts: &'a [Font],
    main: FileId,
    source: Source,
    files: HashMap<FileId, Bytes>,
}

impl<'a> QuireWorld<'a> {
    pub(super) fn new(
        library: &'a LazyHash<Library>,
        markup: String,
        fonts: &'a FontRegistry,
        virtual_files: HashMap<String, Vec<u8>>,
    ) -> Self {
        let main = project_file_id("/main.typ");
        let source = Source::new(main, markup);
        let mut files = HashMap::with_capacity(virtual_files.len());
        for (path, bytes) in virtual_files {
            let normalized = if path.starts_with('/') {
                path
            } else {
                format!("/{path}")
            };
            files.insert(project_file_id(&normalized), Bytes::new(bytes));
        }
        Self {
            library,
            book: &fonts.book,
            fonts: &fonts.fonts,
            main,
            source,
            files,
        }
    }
}

impl World for QuireWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.book
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main {
            Ok(self.source.clone())
        } else {
            Err(FileError::NotFound(id.vpath().get_without_slash().into()))
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == self.main {
            return Ok(Bytes::from_string(self.source.text().to_owned()));
        }
        self.files
            .get(&id)
            .cloned()
            .ok_or_else(|| FileError::NotFound(id.vpath().get_without_slash().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        // Pinned date ensures deterministic, byte-reproducible PDF output across runs.
        Datetime::from_ymd(2026, 11, 25)
    }
}

fn project_file_id(path: &str) -> FileId {
    let vpath = VirtualPath::new(path).expect("valid virtual path");
    RootedPath::new(VirtualRoot::Project, vpath).intern()
}

pub(super) fn is_rtl_script_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0590..=0x05FF // Hebrew
            | 0x0600..=0x06FF // Arabic
            | 0x0700..=0x077F // Syriac & Arabic Supplement
            | 0x0780..=0x07BF // Thaana
            | 0x07C0..=0x07FF // NKo
            | 0x0800..=0x089F // Samaritan, Mandaic, Syriac Supplement & Arabic Extended-B
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB1D..=0xFDFF // Hebrew & Arabic Presentation Forms-A
            | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
            | 0x10800..=0x10FFF // Historical RTL scripts (Imperial Aramaic, Phoenician, etc.)
            | 0x1E800..=0x1EFFF // Mende Kikakui, Adlam, Arabic Mathematical Symbols, etc.
    )
}

pub(super) fn is_cursive_joining_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0600..=0x06FF // Arabic
            | 0x0700..=0x077F // Syriac & Arabic Supplement
            | 0x07C0..=0x07FF // NKo
            | 0x08A0..=0x08FF // Arabic Extended-A
            | 0xFB50..=0xFDFF // Arabic Presentation Forms-A
            | 0xFE70..=0xFEFF // Arabic Presentation Forms-B
    )
}

fn first_alphabetic_char(inlines: &[Inline]) -> Option<char> {
    for inline in inlines {
        match inline {
            Inline::Text(s) => {
                for ch in s.chars() {
                    if !ch.is_whitespace() {
                        return ch.is_alphabetic().then_some(ch);
                    }
                }
            }
            Inline::Emphasis(ch) | Inline::Strong(ch) => {
                if let Some(c) = first_alphabetic_char(ch) {
                    return Some(c);
                }
            }
            _ => return None,
        }
    }
    None
}

fn is_ignorable_glyph_char(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(ch, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

struct MissingGlyphTracker {
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl MissingGlyphTracker {
    fn new(capacity: usize) -> Self {
        Self {
            checked_chars: HashSet::with_capacity(capacity),
            missing_chars: Vec::new(),
            missing_total: 0,
        }
    }

    fn check_char(&mut self, fonts: &FontRegistry, ch: char) {
        if self.checked_chars.insert(ch) && !fonts.has_glyph(ch) {
            self.missing_total += 1;
            if self.missing_chars.len() < 6 {
                self.missing_chars.push(ch);
            }
        }
    }

    fn scan_str(&mut self, fonts: &FontRegistry, s: &str) {
        for ch in s.chars() {
            if !is_ignorable_glyph_char(ch) {
                self.check_char(fonts, ch);
            }
        }
    }

    fn into_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples: String = self
            .missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        Some(StructuredWarning::missing_glyphs(
            self.missing_total,
            samples,
        ))
    }
}

struct HeadingGlyphTracker<'a> {
    font_family: &'a str,
    checked_chars: HashSet<char>,
    missing_chars: Vec<char>,
    missing_total: usize,
}

impl<'a> HeadingGlyphTracker<'a> {
    fn new(font_family: &'a str) -> Self {
        Self {
            font_family,
            checked_chars: HashSet::with_capacity(64),
            missing_chars: Vec::new(),
            missing_total: 0,
        }
    }

    fn scan_str(&mut self, fonts: &FontRegistry, s: &str) {
        for ch in s.chars() {
            if !is_ignorable_glyph_char(ch)
                && self.checked_chars.insert(ch)
                && !fonts.family_has_glyph(self.font_family, ch)
            {
                self.missing_total += 1;
                if self.missing_chars.len() < 6 {
                    self.missing_chars.push(ch);
                }
            }
        }
    }

    fn into_warning(self) -> Option<StructuredWarning> {
        if self.missing_total == 0 {
            return None;
        }
        let samples: String = self
            .missing_chars
            .iter()
            .map(|c| format!("'{c}' (U+{:04X})", *c as u32))
            .collect::<Vec<_>>()
            .join(", ");
        Some(StructuredWarning::chapter_heading_font_missing_glyphs(
            self.font_family.to_string(),
            self.missing_total,
            samples,
        ))
    }
}

fn push_missing_body_font_warning(
    fonts: &FontRegistry,
    layout: &LayoutSpec,
    out: &mut Vec<StructuredWarning>,
) -> bool {
    let body_family = layout.font_family.trim();
    let has_body_family = fonts.has_family(body_family);
    if !has_body_family {
        out.push(StructuredWarning::font_fallback(
            body_family.to_string(),
            fonts.families().join(", "),
        ));
    }
    has_body_family
}

pub(super) fn collect_divider_warnings(
    layout: &LayoutSpec,
    container: &LiteraryNode,
    fonts: &FontRegistry,
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<StructuredWarning> {
    let mut out = Vec::new();
    if let Some(aid) = layout.divider_page_assets.get(&container.id)
        && let Some(reason) = bad_assets.get(aid)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::DividerPage,
            aid.0.clone(),
            None,
            None,
            reason,
        ));
    }
    push_missing_body_font_warning(fonts, layout, &mut out);
    if !layout.divider_page_assets.contains_key(&container.id)
        && let Some(hf) = layout
            .chapter_heading_font
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        if !fonts.has_family(hf) {
            out.push(StructuredWarning::chapter_heading_font_fallback(
                hf.to_string(),
            ));
        } else {
            let mut heading_glyphs = HeadingGlyphTracker::new(hf);
            heading_glyphs.scan_str(fonts, &container.title);
            if let Some(warning) = heading_glyphs.into_warning() {
                out.push(warning);
            }
        }
    }
    let mut missing_glyphs = MissingGlyphTracker::new(container.title.len());
    missing_glyphs.scan_str(fonts, &container.title);
    if let Some(warning) = missing_glyphs.into_warning() {
        out.push(warning);
    }
    out
}

pub(super) fn collect_content_warnings(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    emit_dividers: bool,
    fonts: &FontRegistry,
    image_overrides: &BTreeMap<AssetId, ImageSpec>,
    bad_assets: &HashMap<AssetId, String>,
) -> Vec<StructuredWarning> {
    let layout = &book.layout;
    // Filter out any legacy static CJK LTR-default hint saved inside older `.quire` archives
    // once the user has switched the volume to right-bound or RTL layout.
    let is_rtl =
        layout.page_direction == PageDirection::Rtl || layout.text_direction == TextDirection::Rtl;
    let mut out: Vec<StructuredWarning> = if !work.structured_import_warnings.is_empty() {
        work.structured_import_warnings
            .iter()
            .filter(|w| {
                !(matches!(
                    w.detail,
                    Some(crate::diagnostics::WarningDetail::BookCjkDefaultLtr { .. })
                ) && is_rtl)
            })
            .cloned()
            .collect()
    } else {
        work.import_warnings
            .iter()
            .filter(|w| !(w.contains("has no OPF page-progression-direction") && is_rtl))
            .map(|w| classify_warning(w))
            .collect()
    };

    if let Some(ref orn_id) = layout.chapter_heading_ornament_asset
        && let Some(reason) = bad_assets.get(orn_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::ChapterHeadingOrnament,
            orn_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if let Some(ref sb_id) = layout.scene_break_asset
        && let Some(reason) = bad_assets.get(sb_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::SceneBreak,
            sb_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if layout.include_title_page
        && let Some(ref tp_id) = layout.title_page_asset
        && let Some(reason) = bad_assets.get(tp_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::TitlePage,
            tp_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if layout.include_end_page
        && let Some(ref ep_id) = layout.end_page_asset
        && let Some(reason) = bad_assets.get(ep_id)
    {
        out.push(StructuredWarning::unreadable_layout_asset(
            ImageRole::EndPage,
            ep_id.0.clone(),
            None,
            None,
            reason,
        ));
    }
    if emit_dividers {
        for (nid, aid) in &layout.divider_page_assets {
            if let Some(reason) = bad_assets.get(aid) {
                out.push(StructuredWarning::unreadable_layout_asset(
                    ImageRole::DividerPage,
                    aid.0.clone(),
                    None,
                    Some(nid.0),
                    reason,
                ));
            }
        }
    }
    if let DropCapStyle::WoodcutImages {
        ref assets_by_letter,
        ..
    } = layout.drop_cap
    {
        for (ch, aid) in assets_by_letter {
            if let Some(reason) = bad_assets.get(aid) {
                out.push(StructuredWarning::unreadable_layout_asset(
                    ImageRole::DropCap,
                    aid.0.clone(),
                    Some(ch.to_string()),
                    None,
                    reason,
                ));
            }
        }
    }
    let body_family = layout.font_family.trim();
    let has_body_family = push_missing_body_font_warning(fonts, layout, &mut out);
    let mut heading_glyphs: Option<HeadingGlyphTracker<'_>> = None;
    if let Some(hf) = layout
        .chapter_heading_font
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !fonts.has_family(hf) {
            out.push(StructuredWarning::chapter_heading_font_fallback(
                hf.to_string(),
            ));
        } else {
            heading_glyphs = Some(HeadingGlyphTracker::new(hf));
        }
    }
    if let DropCapStyle::Typographic {
        font_family: Some(ref dc_font),
        ..
    } = layout.drop_cap
    {
        let dc_trimmed = dc_font.trim();
        if !dc_trimmed.is_empty() && !fonts.has_family(dc_trimmed) {
            out.push(StructuredWarning::drop_cap_font_fallback(
                dc_trimmed.to_string(),
            ));
        }
    }

    struct ContentScan<'a> {
        fonts: &'a FontRegistry,
        work: &'a Work,
        layout: &'a LayoutSpec,
        image_overrides: &'a BTreeMap<AssetId, ImageSpec>,
        bad_assets: &'a HashMap<AssetId, String>,
        uses_bold: bool,
        uses_italic: bool,
        uses_scene_break: bool,
        rtl_letters: usize,
        ltr_letters: usize,
        missing_glyphs: MissingGlyphTracker,
        warned_svgs: HashSet<AssetId>,
        warned_bad: HashSet<AssetId>,
        warned_plate_captions: HashSet<AssetId>,
        warnings: Vec<StructuredWarning>,
    }

    impl ContentScan<'_> {
        fn scan_str(&mut self, s: &str, count_script: bool) {
            for ch in s.chars() {
                if is_ignorable_glyph_char(ch) {
                    continue;
                }
                if count_script && ch.is_alphabetic() {
                    if is_rtl_script_char(ch) {
                        self.rtl_letters += 1;
                    } else {
                        self.ltr_letters += 1;
                    }
                }
                self.missing_glyphs.check_char(self.fonts, ch);
            }
        }

        fn scan_inlines(&mut self, inlines: &[Inline]) {
            for inline in inlines {
                match inline {
                    Inline::Text(s) | Inline::Superscript(s) | Inline::Subscript(s) => {
                        self.scan_str(s, true);
                    }
                    Inline::Ruby { base, annotation } => {
                        self.scan_str(base, true);
                        self.scan_str(annotation, false);
                    }
                    Inline::Emphasis(ch) => {
                        self.uses_italic = true;
                        self.scan_inlines(ch);
                    }
                    Inline::Strong(ch) => {
                        self.uses_bold = true;
                        self.scan_inlines(ch);
                    }
                    Inline::Footnote(ch) => self.scan_inlines(ch),
                    Inline::LineBreak => {}
                }
            }
        }

        fn scan_blocks(&mut self, node_title: &str, blocks: &[Block]) {
            let mut idx = 0usize;
            while idx < blocks.len() {
                let block = &blocks[idx];
                match block {
                    Block::Paragraph {
                        content: inlines, ..
                    }
                    | Block::Heading {
                        content: inlines, ..
                    } => self.scan_inlines(inlines),
                    Block::SceneBreak => {
                        self.uses_scene_break = true;
                    }
                    Block::BlockQuote(inner) => self.scan_blocks(node_title, inner),
                    Block::List { items, .. } => {
                        for item in items {
                            self.scan_inlines(item);
                        }
                    }
                    Block::Table { headers, rows } => {
                        if !headers.is_empty() {
                            self.uses_bold = true;
                        }
                        for cell in headers {
                            self.scan_inlines(cell);
                        }
                        for row in rows {
                            for cell in row {
                                self.scan_inlines(cell);
                            }
                        }
                    }
                    Block::Image { asset_id, .. } => {
                        let spec = self.image_overrides.get(asset_id);
                        let hidden = spec.is_some_and(|s| s.placement == ImagePlacement::Hidden);
                        let source = image_source_caption(blocks, idx);
                        let consumed_caption =
                            !hidden && matches!(source, Some(Caption::Paired(_)));
                        let printed = match spec {
                            Some(s) => s.resolve_caption(source),
                            None => source,
                        };
                        if !hidden {
                            match printed {
                                Some(Caption::Text(c)) => self.scan_str(c, false),
                                Some(Caption::Paired(inlines)) => self.scan_inlines(inlines),
                                None => {}
                            }
                        }
                        if let Some(s) = spec
                            && s.placement == ImagePlacement::FullPagePlate
                            && let Some(cap) = printed
                        {
                            let plain = cap.plain_text();
                            let (_, overflows) =
                                plate_frame_mm_with_caption(self.layout, s.plate_fit, Some(&plain));
                            if overflows && self.warned_plate_captions.insert(asset_id.clone()) {
                                self.warnings.push(StructuredWarning::plate_caption_long(
                                    asset_id.0.clone(),
                                ));
                            }
                        }
                        if !hidden
                            && let Some(reason) = self.bad_assets.get(asset_id)
                            && self.warned_bad.insert(asset_id.clone())
                        {
                            self.warnings.push(StructuredWarning::unreadable_image(
                                asset_id.0.clone(),
                                node_title.to_string(),
                                reason,
                            ));
                        }
                        if let Some(asset) = self.work.assets.get(asset_id)
                            && asset.mime.eq_ignore_ascii_case("image/svg+xml")
                            && let Some(spec) = spec
                            && (spec.grayscale
                                || (spec.contrast - 1.0).abs() > 1e-3
                                || spec.brightness.abs() > 1e-3)
                            && self.warned_svgs.insert(asset_id.clone())
                        {
                            self.warnings
                                .push(StructuredWarning::svg_ignores_raster_settings(
                                    asset_id.0.clone(),
                                ));
                        }
                        idx += if consumed_caption { 2 } else { 1 };
                        continue;
                    }
                }
                idx += 1;
            }
        }
    }

    let mut scan = ContentScan {
        fonts,
        work,
        layout,
        image_overrides,
        bad_assets,
        uses_bold: false,
        uses_italic: false,
        uses_scene_break: false,
        rtl_letters: 0,
        ltr_letters: 0,
        missing_glyphs: MissingGlyphTracker::new(256),
        warned_svgs: HashSet::new(),
        warned_bad: HashSet::new(),
        warned_plate_captions: HashSet::new(),
        warnings: out,
    };

    // Scan rendered front-matter / chrome strings: title, subtitle, author, TOC title, container dividers.
    scan.scan_str(&book.title, false);
    if let Some(ref sub) = book.subtitle {
        scan.scan_str(sub, false);
    }
    let author_str = book
        .author_line
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| work.metadata.authors.first().map(String::as_str));
    if let Some(author) = author_str {
        scan.scan_str(author, false);
    }
    if book.toc.enabled {
        scan.scan_str(&book.toc.title, false);
        if let Some(ref mut hg) = heading_glyphs {
            hg.scan_str(fonts, &book.toc.title);
        }
    }
    if emit_dividers {
        let ancestors_map = work.ancestor_containers_map();
        let mut seen_dividers = HashSet::new();
        for node in nodes {
            if let Some(ancestors) = ancestors_map.get(&node.id) {
                for &(anc_id, anc) in ancestors.iter().take(2) {
                    if seen_dividers.insert((anc_id, anc)) {
                        scan.scan_str(anc, false);
                        if !layout.divider_page_assets.contains_key(&anc_id)
                            && let Some(ref mut hg) = heading_glyphs
                        {
                            hg.scan_str(fonts, anc);
                        }
                    }
                }
            }
        }
        if layout.include_end_page && layout.end_page_asset.is_none() {
            let end_lines = resolve_end_page_lines_for_work(work, book);
            scan.scan_str(&end_lines.title, false);
            if let Some(ref sub) = end_lines.subtitle {
                scan.scan_str(sub, false);
            }
        }
    }
    for page in &layout.added_pages {
        if !page.enabled {
            continue;
        }
        if page.kind != AddedPageKind::BlankLeaf {
            scan.scan_str(&page.name, false);
        }
        if let Some(ref h) = page.heading {
            scan.scan_str(h, false);
        }
        if let Some(ref b) = page.text {
            scan.scan_str(b, false);
        }
        if let Some(ref s) = page.source {
            scan.scan_str(s, false);
        }
    }

    let mut skipped_cursive_drop_cap = false;
    for node in nodes {
        scan.scan_str(&node.title, false);
        if let Some(ref mut hg) = heading_glyphs {
            hg.scan_str(fonts, &node.title);
        }
        scan.scan_blocks(&node.title, &node.blocks);
        let has_dc = !matches!(layout.drop_cap, DropCapStyle::None)
            || layout
                .chapter_overrides
                .get(&node.id)
                .and_then(|o| o.drop_cap_asset.as_ref())
                .is_some();
        if has_dc
            && !skipped_cursive_drop_cap
            && let Some(Block::Paragraph {
                content: inlines, ..
            }) = node
                .blocks
                .iter()
                .find(|b| matches!(b, Block::Paragraph { align: None, .. }))
            && first_alphabetic_char(inlines).is_some_and(is_cursive_joining_char)
        {
            skipped_cursive_drop_cap = true;
        }
    }
    if scan.uses_scene_break && layout.scene_break_asset.is_none() {
        scan.scan_str(&layout.scene_break_glyph, false);
    }

    let mut out = scan.warnings;
    if skipped_cursive_drop_cap {
        out.push(StructuredWarning::drop_cap_cursive_skipped());
    }

    let eff_lang = work.effective_language().unwrap_or("");
    if is_rtl_language(eff_lang) && layout.text_direction == TextDirection::Ltr {
        out.push(StructuredWarning::book_rtl_text_direction_mismatch(
            eff_lang.to_string(),
        ));
    } else if layout.text_direction == TextDirection::Ltr
        && scan.rtl_letters >= 50
        && scan.rtl_letters > scan.ltr_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::body_script_direction_mismatch(
            true,
            scan.rtl_letters,
            scan.ltr_letters,
        ));
    } else if layout.text_direction == TextDirection::Rtl
        && scan.ltr_letters >= 50
        && scan.ltr_letters > scan.rtl_letters.saturating_mul(4)
    {
        out.push(StructuredWarning::body_script_direction_mismatch(
            false,
            scan.rtl_letters,
            scan.ltr_letters,
        ));
    }

    if layout.text_direction == TextDirection::Rtl && layout.page_direction == PageDirection::Ltr {
        out.push(StructuredWarning::text_page_direction_mismatch(true));
    } else if layout.text_direction == TextDirection::Ltr
        && layout.page_direction == PageDirection::Rtl
        && !is_cjk_traditionally_vertical_language(eff_lang)
    {
        out.push(StructuredWarning::text_page_direction_mismatch(false));
    }
    if is_cjk_traditionally_vertical_language(eff_lang)
        && work.source_writing_mode != Some(SourceWritingMode::VerticalRl)
        && work.source_page_direction.is_none()
        && layout.page_direction == PageDirection::Ltr
        && layout.text_direction == TextDirection::Ltr
    {
        out.push(StructuredWarning::book_cjk_default_ltr(
            eff_lang.to_string(),
        ));
    }
    if has_body_family && scan.uses_bold && !fonts.family_has_bold(body_family) {
        out.push(StructuredWarning::font_missing_style_face(
            body_family.to_string(),
            false,
        ));
    }
    if has_body_family && scan.uses_italic && !fonts.family_has_italic(body_family) {
        out.push(StructuredWarning::font_missing_style_face(
            body_family.to_string(),
            true,
        ));
    }
    if let Some(warning) = heading_glyphs.and_then(HeadingGlyphTracker::into_warning) {
        out.push(warning);
    }
    if let Some(warning) = scan.missing_glyphs.into_warning() {
        out.push(warning);
    }

    out
}

pub(super) fn build_font_list_expr(
    primary: &str,
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    build_font_list_expr_with_primaries(&[primary], effective_lang, fonts, ext_b_chars)
}

pub(super) fn build_heading_font_list_expr(
    heading_primary: &str,
    body_primary: &str,
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    build_font_list_expr_with_primaries(
        &[heading_primary, body_primary],
        effective_lang,
        fonts,
        ext_b_chars,
    )
}

pub(crate) fn resolve_font_list_families(
    primaries: &[&str],
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> Vec<String> {
    let mut families: Vec<String> = Vec::new();
    for raw in primaries {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !families.iter().any(|f| f.eq_ignore_ascii_case(trimmed)) {
            families.push(trimmed.to_string());
        }
    }

    if let Some(reg) = fonts {
        let push_if_loaded = |families: &mut Vec<String>, cand: &str| -> bool {
            if reg.has_family(cand) && !families.iter().any(|f| f.eq_ignore_ascii_case(cand)) {
                families.push(cand.to_string());
                true
            } else {
                false
            }
        };
        let lang_raw = effective_lang.unwrap_or("").to_ascii_lowercase();
        let primary_lang = primary_lang_subtag(&lang_raw);
        let script_fallback: Option<(char, &[&str])> = match primary_lang.as_str() {
            "ar" | "ara" | "fa" | "fas" | "per" | "ur" | "urd" => Some((
                'ب',
                &[
                    "Noto Naskh Arabic",
                    "Noto Kufi Arabic",
                    "Noto Sans Arabic",
                    "Geeza Pro",
                ],
            )),
            "he" | "heb" | "iw" | "yi" | "yid" => Some((
                'ש',
                &["Noto Serif Hebrew", "Noto Sans Hebrew", "New Peninim MT"],
            )),
            "bn" | "ben" => Some((
                'ক',
                &["Noto Serif Bengali", "Noto Sans Bengali", "Kohinoor Bangla"],
            )),
            "th" | "tha" => Some((
                'ก',
                &[
                    "Noto Serif Thai",
                    "Noto Looped Thai",
                    "Noto Sans Thai",
                    "Thonburi",
                ],
            )),
            "ja" | "jpn" => Some((
                'あ',
                &[
                    "Noto Serif CJK JP",
                    "Noto Sans CJK JP",
                    "Hiragino Mincho ProN",
                ],
            )),
            "zh" | "zho" | "chi" => {
                let hong_kong = lang_raw.contains("-hk") || lang_raw.contains("_hk");
                let traditional = hong_kong
                    || lang_raw.contains("hant")
                    || lang_raw.contains("-tw")
                    || lang_raw.contains("_tw");
                if hong_kong {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK HK",
                            "Noto Serif CJK TC",
                            "Noto Serif CJK SC",
                            "Noto Sans CJK HK",
                            "Noto Sans CJK TC",
                            "Noto Sans CJK SC",
                        ],
                    ))
                } else if traditional {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK TC",
                            "Noto Serif CJK SC",
                            "Noto Sans CJK TC",
                            "Noto Sans CJK SC",
                        ],
                    ))
                } else {
                    Some((
                        '中',
                        &[
                            "Noto Serif CJK SC",
                            "Noto Serif CJK TC",
                            "Noto Sans CJK SC",
                            "Noto Sans CJK TC",
                        ],
                    ))
                }
            }
            "ko" | "kor" => Some((
                '한',
                &[
                    "Noto Serif CJK KR",
                    "Noto Sans CJK KR",
                    "Apple SD Gothic Neo",
                ],
            )),
            "hi" | "mr" | "sa" | "ne" => Some(('क', &["Noto Serif Devanagari"])),
            _ => None,
        };
        // Only append a same-script fallback when the requested primary family does NOT
        // already cover that script, and stop after the first matching fallback family so
        // competing variants (e.g. Looped/Sans Thai) never override an explicit Serif choice.
        if let Some((sample_ch, candidates)) = script_fallback
            && (families.is_empty() || !families.iter().any(|f| reg.family_has_glyph(f, sample_ch)))
        {
            for &cand in candidates {
                if push_if_loaded(&mut families, cand) {
                    break;
                }
            }
        }

        // CJK Extension B (SIP Plane 2, U+20000..=U+2FA1F) fallback:
        // Standard Noto Serif/Sans CJK faces cover BMP + only a handful of Jōyō Ext-B glyphs.
        // Append ONE loaded Ext-B family when either the document is CJK and the current stack
        // lacks broad Ext-B coverage, or the document contains actual Plane-2 characters missing
        // from the current stack (including non-CJK scholarly works quoting rare kanji/hanzi).
        let is_cjk_lang = matches!(
            primary_lang.as_str(),
            "ja" | "jpn" | "zh" | "zho" | "chi" | "ko" | "kor"
        );
        let missing_ext_b: Vec<char> = ext_b_chars
            .iter()
            .copied()
            .filter(|&ch| !families.iter().any(|f| reg.family_has_glyph(f, ch)))
            .collect();
        let need_broad_ext_b =
            is_cjk_lang && !families.iter().any(|f| reg.family_covers_cjk_ext_b(f));
        if !missing_ext_b.is_empty() || need_broad_ext_b {
            const EXT_B_CANDIDATES: &[&str] = &[
                "HanaMinB",
                "Hanazono Mincho B",
                "Plangothic P2",
                "BabelStone Han",
                "TW-Sung-Ext-B",
                "SimSun-ExtB",
                "MingLiU-ExtB",
                "PMingLiU-ExtB",
                "IPAmjMincho",
                "Jigmo2",
                "TH-Tshyn-P2",
                "TW-Kai-Ext-B",
            ];
            let mut added_ext_b = false;
            for &cand in EXT_B_CANDIDATES {
                let covers_need = if !missing_ext_b.is_empty() {
                    missing_ext_b
                        .iter()
                        .any(|&ch| reg.family_has_glyph(cand, ch))
                } else {
                    reg.family_covers_cjk_ext_b(cand)
                };
                if covers_need && push_if_loaded(&mut families, cand) {
                    added_ext_b = true;
                    break;
                }
            }
            if !added_ext_b {
                let dynamic = if !missing_ext_b.is_empty() {
                    reg.find_family_for_chars(&missing_ext_b, false, &families)
                } else {
                    reg.find_family_for_chars(&CJK_EXT_B_SAMPLES, true, &families)
                };
                if let Some(fam) = dynamic {
                    families.push(fam);
                }
            }
        }

        push_if_loaded(&mut families, "DejaVu Serif");
    }

    families
}

fn build_font_list_expr_with_primaries(
    primaries: &[&str],
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    let families = resolve_font_list_families(primaries, effective_lang, fonts, ext_b_chars);

    if families.len() <= 1 {
        let sole = families
            .first()
            .map(String::as_str)
            .or_else(|| primaries.first().map(|s| s.trim()))
            .unwrap_or("");
        format!("\"{}\"", escape_typst_string(sole))
    } else {
        let joined: Vec<String> = families
            .iter()
            .map(|f| format!("\"{}\"", escape_typst_string(f)))
            .collect();
        format!("({})", joined.join(", "))
    }
}

const MAX_FONT_ZIP_ENTRIES: usize = 512;
const MAX_FONT_ZIP_FILES: usize = 64;
const MAX_FONT_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_FONT_ZIP_TOTAL_BYTES: usize = 96 * 1024 * 1024;
const MAX_FONT_BASENAME_LEN: usize = 80;

#[derive(Debug, Clone)]
pub struct ExtractedFontFile {
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct FontZipExtraction {
    pub fonts: Vec<ExtractedFontFile>,
    pub skipped_variable_count: usize,
}

/// Extracts unique display family names (for example `"Times New Roman"`) from raw
/// TTF/OTF/TTC font bytes using Typst's font parser.
pub fn font_family_names(bytes: &[u8]) -> Vec<String> {
    let data = Bytes::new(bytes.to_vec());
    let mut families = Vec::new();
    for font in Font::iter(data) {
        let fam = font.info().family.clone();
        if !families
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&fam))
        {
            families.push(fam);
        }
    }
    families
}

/// Reports whether `bytes` begins with a ZIP local-file-header signature (`PK\x03\x04`).
pub fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04"
}

fn sfnt_at_offset_has_fvar(bytes: &[u8], offset: usize) -> bool {
    let Some(header_end) = offset.checked_add(12) else {
        return false;
    };
    if header_end > bytes.len() {
        return false;
    }
    if !matches!(
        &bytes[offset..offset + 4],
        b"\x00\x01\x00\x00" | b"OTTO" | b"true"
    ) {
        return false;
    }
    let num_tables = u16::from_be_bytes([bytes[offset + 4], bytes[offset + 5]]) as usize;
    for i in 0..num_tables {
        let Some(rec_offset) = i.checked_mul(16) else {
            break;
        };
        let Some(rec_start) = header_end.checked_add(rec_offset) else {
            break;
        };
        let Some(rec_end) = rec_start.checked_add(16) else {
            break;
        };
        if rec_end > bytes.len() {
            break;
        }
        if &bytes[rec_start..rec_start + 4] == b"fvar" {
            return true;
        }
    }
    false
}

/// Reports whether a TTF, OTF, or TTC font buffer declares an OpenType `fvar`
/// variation table, indicating a variable font.
pub fn has_sfnt_fvar_table(bytes: &[u8]) -> bool {
    if bytes.len() < 12 {
        return false;
    }
    if &bytes[..4] == b"ttcf" {
        let num_fonts = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let max_possible = (bytes.len() - 12) / 4;
        let count = num_fonts.min(max_possible).min(1024);
        for i in 0..count {
            let pos = 12 + i * 4;
            let font_off =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                    as usize;
            if sfnt_at_offset_has_fvar(bytes, font_off) {
                return true;
            }
        }
        return false;
    }
    sfnt_at_offset_has_fvar(bytes, 0)
}

fn validate_font_zip_entry_path(raw_name: &str) -> Result<(), String> {
    if raw_name.contains('\0') || raw_name.starts_with('/') || raw_name.starts_with('\\') {
        return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
    }
    let mut segments = raw_name.split(['/', '\\']);
    if let Some(first) = segments.next()
        && (first == ".." || first.contains(':'))
    {
        return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
    }
    for seg in segments {
        if seg == ".." {
            return Err(format!("unsafe path in font ZIP archive: '{raw_name}'"));
        }
    }
    Ok(())
}

fn sanitize_zip_font_basename(raw_base: &str) -> Option<String> {
    let trimmed = raw_base.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') || trimmed == ".." {
        return None;
    }
    let (raw_stem, raw_ext) = trimmed.rsplit_once('.')?;
    let ext = raw_ext.to_ascii_lowercase();
    if !matches!(ext.as_str(), "ttf" | "otf" | "ttc") {
        return None;
    }
    let mut clean: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while clean.contains("..") {
        clean = clean.replace("..", ".");
    }
    let trimmed_stem = clean.trim_matches(['.', '-']);
    if trimmed_stem.is_empty() {
        return None;
    }
    let max_stem = MAX_FONT_BASENAME_LEN.saturating_sub(ext.len() + 1).max(1);
    let capped: String = trimmed_stem.chars().take(max_stem).collect();
    let final_stem = capped.trim_end_matches(['.', '-']);
    if final_stem.is_empty() {
        return None;
    }
    Some(format!("{final_stem}.{ext}"))
}

fn disambiguate_font_filename(basename: &str, used_lower: &mut HashSet<String>) -> String {
    let (stem, ext) = basename.rsplit_once('.').unwrap_or((basename, "ttf"));
    let mut n = 2usize;
    loop {
        let suffix = format!("-{n}");
        let max_stem = MAX_FONT_BASENAME_LEN
            .saturating_sub(ext.len() + 1 + suffix.len())
            .max(1);
        let prefix: String = stem.chars().take(max_stem).collect();
        let trimmed = prefix.trim_end_matches(['.', '-']);
        let stem_part = if trimmed.is_empty() { "font" } else { trimmed };
        let candidate = format!("{stem_part}{suffix}.{ext}");
        if used_lower.insert(candidate.to_ascii_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// Extracts valid `.ttf`, `.otf`, and `.ttc` font files from a ZIP archive with
/// bounded decompression limits, path-traversal rejection, and Google Fonts
/// static-over-variable selection.
pub fn extract_fonts_from_zip(zip_bytes: &[u8]) -> Result<FontZipExtraction, String> {
    let mut archive = ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|e| format!("invalid font ZIP archive: {e}"))?;
    if archive.len() > MAX_FONT_ZIP_ENTRIES {
        return Err(format!(
            "font ZIP archive has {} entries, exceeding the maximum of {MAX_FONT_ZIP_ENTRIES}",
            archive.len()
        ));
    }

    struct SelectedEntry {
        index: usize,
        raw_path: String,
        basename: String,
        in_static_dir: bool,
    }

    let mut selected = Vec::new();
    for (index, name_res) in archive.file_names().enumerate() {
        let raw_name = name_res
            .map_err(|e| format!("invalid entry name in font ZIP archive: {e}"))?
            .into_owned();
        validate_font_zip_entry_path(&raw_name)?;
        if raw_name.ends_with('/') || raw_name.ends_with('\\') {
            continue;
        }
        let segments: Vec<&str> = raw_name
            .split(['/', '\\'])
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        let Some(&raw_base) = segments.last() else {
            continue;
        };
        if segments
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
        {
            continue;
        }
        let Some(basename) = sanitize_zip_font_basename(raw_base) else {
            continue;
        };
        let in_static_dir = segments[..segments.len().saturating_sub(1)]
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case("static"));
        selected.push(SelectedEntry {
            index,
            raw_path: raw_name,
            basename,
            in_static_dir,
        });
    }

    if selected.len() > MAX_FONT_ZIP_FILES {
        return Err(format!(
            "font ZIP archive contains {} font files, exceeding the maximum of {MAX_FONT_ZIP_FILES}",
            selected.len()
        ));
    }

    struct CandidateFont {
        raw_path: String,
        basename: String,
        in_static_dir: bool,
        is_variable: bool,
        bytes: Bytes,
    }

    let mut remaining_total = MAX_FONT_ZIP_TOTAL_BYTES;
    let mut candidates = Vec::with_capacity(selected.len());
    let mut skipped_corrupt = 0usize;

    for sel in selected {
        let entry = archive
            .by_index(sel.index)
            .map_err(|e| format!("read font entry '{}' from ZIP: {e}", sel.basename))?;
        if entry.is_dir() {
            continue;
        }
        let allowed_here = MAX_FONT_FILE_BYTES.min(remaining_total);
        let initial_cap = (entry.size() as usize)
            .min(allowed_here)
            .min(4 * 1024 * 1024);
        let mut raw_bytes = Vec::with_capacity(initial_cap);
        let mut limited = entry.take((allowed_here as u64).saturating_add(1));
        limited
            .read_to_end(&mut raw_bytes)
            .map_err(|e| format!("decompress font entry '{}' from ZIP: {e}", sel.basename))?;
        if raw_bytes.len() > allowed_here {
            if raw_bytes.len() > MAX_FONT_FILE_BYTES {
                return Err(format!(
                    "font entry '{}' exceeds maximum size of {} MiB",
                    sel.basename,
                    MAX_FONT_FILE_BYTES / (1024 * 1024)
                ));
            }
            return Err(format!(
                "font ZIP archive exceeds maximum total uncompressed size of {} MiB",
                MAX_FONT_ZIP_TOTAL_BYTES / (1024 * 1024)
            ));
        }
        remaining_total = remaining_total.saturating_sub(raw_bytes.len());

        let data = Bytes::new(raw_bytes);
        if Font::iter(data.clone()).next().is_none() {
            skipped_corrupt += 1;
            continue;
        }
        let is_variable = has_sfnt_fvar_table(data.as_slice())
            || sel.basename.to_ascii_lowercase().contains("variablefont");
        candidates.push(CandidateFont {
            raw_path: sel.raw_path,
            basename: sel.basename,
            in_static_dir: sel.in_static_dir,
            is_variable,
            bytes: data,
        });
    }

    if candidates.is_empty() {
        return Err(if skipped_corrupt > 0 {
            "no valid TTF/OTF/TTC font files found in ZIP archive (skipped unreadable font entries)"
                .into()
        } else {
            "no valid TTF/OTF/TTC font files found in ZIP archive".into()
        });
    }

    // Prefer static faces when an archive ships both static and variable builds (e.g. Google Fonts).
    let has_static = candidates.iter().any(|c| !c.is_variable);
    let has_variable = candidates.iter().any(|c| c.is_variable);
    let skipped_variable_count = if has_static && has_variable {
        let before = candidates.len();
        candidates.retain(|c| !c.is_variable);
        before - candidates.len()
    } else {
        0
    };

    // Group by lowercase basename so collisions can prefer `static/` entries before disambiguating.
    let mut grouped: BTreeMap<String, Vec<CandidateFont>> = BTreeMap::new();
    for cand in candidates {
        grouped
            .entry(cand.basename.to_ascii_lowercase())
            .or_default()
            .push(cand);
    }

    let mut used_lower: HashSet<String> = HashSet::with_capacity(grouped.len());
    let mut resolved: Vec<ExtractedFontFile> = Vec::new();
    let mut extras: Vec<CandidateFont> = Vec::new();

    for (lower_key, mut group) in grouped {
        group.sort_by(|a, b| a.raw_path.cmp(&b.raw_path));
        if group.len() > 1 && group.iter().any(|c| c.in_static_dir) {
            group.retain(|c| c.in_static_dir);
        }
        let mut iter = group.into_iter();
        if let Some(primary) = iter.next() {
            used_lower.insert(lower_key);
            resolved.push(ExtractedFontFile {
                filename: primary.basename,
                bytes: primary.bytes.to_vec(),
            });
        }
        extras.extend(iter);
    }

    for extra in extras {
        let filename = disambiguate_font_filename(&extra.basename, &mut used_lower);
        resolved.push(ExtractedFontFile {
            filename,
            bytes: extra.bytes.to_vec(),
        });
    }

    resolved.sort_by(|a, b| {
        a.filename
            .to_ascii_lowercase()
            .cmp(&b.filename.to_ascii_lowercase())
            .then_with(|| a.filename.cmp(&b.filename))
    });

    Ok(FontZipExtraction {
        fonts: resolved,
        skipped_variable_count,
    })
}

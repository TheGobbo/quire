use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, OnceLock};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontFlags, FontStyle, FontVariant};
use typst::utils::LazyHash;
use typst::{Library, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

use crate::sha256::sha256_bytes;

#[cfg(test)]
use super::font_validate::validate_sfnt_face_tables;
use super::font_validate::{
    FaceProbeSignature, FontAdmissionError, FontAdmissionErrorCode, FontAdmissionRecord,
    FontColorFormat, FontOutlineKind, SfntContainer, validate_sfnt_face_in_container,
    validate_system_sfnt_face_tables,
};
pub use super::font_zip::{
    ExtractedFontFile, FontZipExtraction, extract_fonts_from_zip, is_zip_bytes,
};
use super::markup::escape_typst_string;
use super::script_fonts::CJK_EXT_B_SAMPLES;

/// Face identity tracked per `(family_lower, FontVariant, is_variable)` for tier shadowing and
/// portable `.quire` font coverage checks.
pub(crate) type FaceVariantKey = (String, FontVariant, bool);

/// Tracks occupied font variants across priority tiers (`user_fonts > archive_fonts >
/// system_fonts`) so lower-tier static OR variable faces cannot shadow higher-tier faces of the
/// same `(family, style)` (including variable fonts with a different default instance weight),
/// while faces within the same tier/band are staged and committed at the tier boundary so a
/// same-tier static face never hides a same-tier variable face.
#[derive(Default)]
struct FamilyShadow {
    variants: HashSet<FontVariant>,
    styles: u8,
    variable_styles: u8,
}

impl FamilyShadow {
    const fn style_bit(style: FontStyle) -> u8 {
        match style {
            FontStyle::Normal => 1,
            FontStyle::Italic => 2,
            FontStyle::Oblique => 4,
        }
    }
}

#[derive(Default)]
pub(crate) struct FontShadowState {
    by_family: HashMap<String, FamilyShadow>,
}

impl FontShadowState {
    pub(crate) fn is_shadowed(
        &self,
        fam_lower: &str,
        variant: FontVariant,
        is_variable: bool,
    ) -> bool {
        let Some(fam) = self.by_family.get(fam_lower) else {
            return false;
        };
        if fam.variants.contains(&variant) {
            return true;
        }
        let bit = FamilyShadow::style_bit(variant.style);
        if is_variable && (fam.styles & bit) != 0 {
            return true;
        }
        (fam.variable_styles & bit) != 0
    }

    pub(crate) fn record(&mut self, fam_lower: String, variant: FontVariant, is_variable: bool) {
        let fam = self.by_family.entry(fam_lower).or_default();
        let bit = FamilyShadow::style_bit(variant.style);
        fam.variants.insert(variant);
        fam.styles |= bit;
        if is_variable {
            fam.variable_styles |= bit;
        }
    }

    pub(crate) fn merge(&mut self, other: FontShadowState) {
        for (fam_lower, other_fam) in other.by_family {
            let fam = self.by_family.entry(fam_lower).or_default();
            fam.variants.extend(other_fam.variants);
            fam.styles |= other_fam.styles;
            fam.variable_styles |= other_fam.variable_styles;
        }
    }
}

/// OpenType `OS/2.fsType` embedding permission tier, ordered from most permissive to most
/// restrictive so `.max()` selects the most restrictive face across `.ttc` collections and
/// `policy <= max_allowed` checks eligibility cleanly.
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
    pub digest: String,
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

pub use crate::policy::MAX_TTC_FACES;

/// Validates the outer SFNT / TrueType Collection (`.ttf`, `.otf`, `.ttc`) container header
/// before passing untrusted bytes to `ttf_parser` or `typst::text::Font::new`.
pub fn validate_font_container_bytes(bytes: &[u8]) -> Result<(), FontAdmissionError> {
    SfntContainer::parse(bytes).map(|_| ())
}

const MAX_VALIDATED_FONT_CACHE_ENTRIES: usize = 256;

/// Exact SHA-256 digests of the 4 static bundled `LiberationSerif-*.ttf` faces shipped in
/// `web/public/fonts/` (and embedded into `quire-cli`). Checked in unit tests against
/// `admit_font_bytes_uncached` so WASM/Native boot never runs redundant Typst/PDF probes or
/// global `comemo::evict(0)` calls on compile-time trusted bundled fonts.
const TRUSTED_BUNDLED_FONT_DIGESTS: &[[u8; 32]] = &[
    // LiberationSerif-Regular.ttf
    [
        0x70, 0x59, 0x03, 0xae, 0x13, 0x82, 0xf0, 0x15, 0x0f, 0x11, 0x5d, 0x6f, 0x10, 0xa3, 0x0f,
        0x5b, 0x2f, 0x3d, 0x6a, 0xde, 0x64, 0x9c, 0x47, 0x4a, 0xfe, 0x63, 0x66, 0xc3, 0x91, 0x74,
        0xfb, 0x65,
    ],
    // LiberationSerif-Italic.ttf
    [
        0xea, 0xea, 0xf7, 0xf2, 0xb1, 0x25, 0x44, 0xec, 0xde, 0x64, 0x29, 0x0c, 0x1f, 0xa7, 0xec,
        0x40, 0x3f, 0xf7, 0x0f, 0xd5, 0x8b, 0x31, 0x36, 0x37, 0xb2, 0x65, 0x40, 0x0b, 0x20, 0x24,
        0x92, 0x42,
    ],
    // LiberationSerif-Bold.ttf
    [
        0x9e, 0x66, 0xc2, 0x5e, 0x20, 0x86, 0x87, 0x56, 0xbf, 0x12, 0xeb, 0x24, 0xa5, 0x20, 0xa4,
        0x55, 0x27, 0x27, 0xc9, 0xcd, 0x10, 0x8f, 0x57, 0x7f, 0x7a, 0xe3, 0x3e, 0x3c, 0x01, 0x10,
        0xe3, 0x9c,
    ],
    // LiberationSerif-BoldItalic.ttf
    [
        0x37, 0x90, 0x10, 0xe8, 0x74, 0x21, 0xa8, 0x83, 0xf7, 0xbb, 0xfa, 0x79, 0x36, 0xd2, 0x3d,
        0xfe, 0x02, 0x57, 0xa5, 0x4c, 0xe8, 0x50, 0x81, 0x9b, 0x74, 0x55, 0x6e, 0x9f, 0x2c, 0x61,
        0x5a, 0x8a,
    ],
];

fn is_trusted_bundled_font_digest(digest: &[u8; 32]) -> bool {
    TRUSTED_BUNDLED_FONT_DIGESTS.contains(digest)
}

fn font_probe_library() -> &'static LazyHash<Library> {
    crate::typeset::shared_library()
}

fn font_probe_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

type ValidatedFontCache = HashMap<[u8; 32], Result<FontAdmissionRecord, FontAdmissionError>>;

fn validated_font_cache() -> &'static Mutex<ValidatedFontCache> {
    static CACHE: OnceLock<Mutex<ValidatedFontCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_font_validation(
    digest: &[u8; 32],
) -> Option<Result<FontAdmissionRecord, FontAdmissionError>> {
    if is_trusted_bundled_font_digest(digest) {
        return Some(Ok(FontAdmissionRecord {
            face_count: 1,
            outline_kind: FontOutlineKind::TrueType,
            color_format: FontColorFormat::None,
            embed_policy: Os2EmbedPolicy::Installable,
        }));
    }
    validated_font_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(digest)
        .cloned()
}

fn record_font_validation(
    digest: [u8; 32],
    result: Result<FontAdmissionRecord, FontAdmissionError>,
) {
    let mut cache = validated_font_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if cache.len() >= MAX_VALIDATED_FONT_CACHE_ENTRIES && !cache.contains_key(&digest) {
        cache.clear();
    }
    cache.insert(digest, result);
}

fn collect_probe_sample_chars(ttf_face: &ttf_parser::Face<'_>) -> Vec<char> {
    let mut samples = Vec::with_capacity(4);
    for ch in ['H', 'a', 'e', 'o', '0', '1'] {
        if samples.len() >= 4 {
            break;
        }
        if let Some(gid) = ttf_face.glyph_index(ch)
            && gid.0 != 0
        {
            samples.push(ch);
        }
    }
    if samples.len() < 4
        && let Some(cmap) = ttf_face.tables().cmap
    {
        for subtable in cmap.subtables {
            if !subtable.is_unicode() {
                continue;
            }
            subtable.codepoints(|cp| {
                if samples.len() >= 4 {
                    return;
                }
                if let Some(ch) = char::from_u32(cp)
                    && !ch.is_control()
                    && !ch.is_whitespace()
                    && !samples.contains(&ch)
                    && let Some(gid) = subtable.glyph_index(cp)
                    && gid.0 != 0
                {
                    samples.push(ch);
                }
            });
            if samples.len() >= 4 {
                break;
            }
        }
    }
    samples
}

fn validate_single_font_face(
    face: &Font,
    file_digest_hex: &str,
    run_typst_probe: bool,
) -> Result<(), FontAdmissionError> {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), FontAdmissionError> {
        let info = face.info();
        if info.family.trim().is_empty() {
            return Err(FontAdmissionError::new(
                FontAdmissionErrorCode::EmptyFamilyName,
                "font face declares an empty family name",
            ));
        }
        let ttf_face =
            ttf_parser::Face::parse(face.data().as_slice(), face.index()).map_err(|e| {
                FontAdmissionError::new(
                    FontAdmissionErrorCode::OpenTypeParseFailed,
                    format!("font face {} failed OpenType parse: {e}", face.index()),
                )
            })?;

        if !run_typst_probe {
            return Ok(());
        }

        let samples = collect_probe_sample_chars(&ttf_face);
        let mut body = String::new();
        if samples.is_empty() {
            body.push('A');
        } else {
            for ch in &samples {
                let _ = write!(&mut body, "#str.from-unicode({})", *ch as u32);
            }
        }
        let family_escaped = escape_typst_string(&info.family);
        let markup = format!(
            "// probe:{file_digest_hex}:{}\n#set page(width: 100mm, height: 100mm)\n#set text(font: \"{family_escaped}\", fallback: false)\n{body}\n",
            face.index()
        );

        let mut single = FontRegistry::new();
        single.push_face(face.clone(), info.family.to_lowercase());
        let world = QuireWorld::new(font_probe_library(), markup, &single, HashMap::new());
        // Serialize and evict comemo around probing so `krilla`'s memoized `subset_font` (which
        // keys on `FontInfo` rather than full file bytes) never returns a cached subset from a
        // sibling font with identical header metrics.
        let _probe_guard = font_probe_lock().lock().unwrap_or_else(|p| p.into_inner());
        comemo::evict(0);
        let compiled = typst::compile::<PagedDocument>(&world);
        let doc = compiled.output.map_err(|diags| {
            let msg = diags
                .first()
                .map(|d| d.message.as_str())
                .unwrap_or("typeset failed");
            FontAdmissionError::new(
                FontAdmissionErrorCode::ShapingOrSubsettingFailed,
                format!(
                    "font face '{}' failed shaping/typesetting: {msg}",
                    info.family
                ),
            )
        })?;
        let pdf_res = typst_pdf::pdf(&doc, &PdfOptions::default()).map_err(|diags| {
            let msg = diags
                .first()
                .map(|d| d.message.as_str())
                .unwrap_or("PDF subsetting failed");
            FontAdmissionError::new(
                FontAdmissionErrorCode::ShapingOrSubsettingFailed,
                format!(
                    "font face '{}' cannot be subset for PDF export: {msg}",
                    info.family
                ),
            )
        });
        comemo::evict(0);
        pdf_res?;
        Ok(())
    }));
    match result {
        Ok(inner) => inner,
        Err(_) => Err(FontAdmissionError::new(
            FontAdmissionErrorCode::InternalParserPanic,
            "font triggered an internal parser, shaper, or subsetter panic",
        )),
    }
}

/// Lightweight panic-safe structural + outline check for OS system font faces loaded during
/// process startup (`add_system_font_bytes`). Avoids running full `typst_pdf` subsetting across
/// dozens of multi-megabyte system CJK `.ttc` faces on every CLI/MCP boot while still skipping
/// truncated `glyf` tables, unparsable OpenType faces, or panicking faces.
fn validate_system_font_face_fast(face: &Font) -> Result<(), FontAdmissionError> {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), FontAdmissionError> {
        let info = face.info();
        if info.family.trim().is_empty() {
            return Err(FontAdmissionError::new(
                FontAdmissionErrorCode::EmptyFamilyName,
                "font face declares an empty family name",
            ));
        }
        let ttf_face =
            ttf_parser::Face::parse(face.data().as_slice(), face.index()).map_err(|e| {
                FontAdmissionError::new(
                    FontAdmissionErrorCode::OpenTypeParseFailed,
                    format!("font face {} failed OpenType parse: {e}", face.index()),
                )
            })?;
        let raw = ttf_face.raw_face();
        let has_loca = raw.table(ttf_parser::Tag::from_bytes(b"loca")).is_some();
        let glyf = raw.table(ttf_parser::Tag::from_bytes(b"glyf"));
        if has_loca && glyf.is_none_or(<[u8]>::is_empty) {
            return Err(FontAdmissionError::new(
                FontAdmissionErrorCode::InvalidLoca,
                "font face has an empty or missing glyf table",
            ));
        }
        if let Some(ch) = collect_probe_sample_chars(&ttf_face).into_iter().next()
            && let Some(gid) = ttf_face.glyph_index(ch)
            && has_loca
            && ttf_face.glyph_bounding_box(gid).is_none()
            && ttf_face.glyph_hor_advance(gid).is_none()
        {
            return Err(FontAdmissionError::new(
                FontAdmissionErrorCode::OpenTypeParseFailed,
                "font face has unreadable glyph metrics",
            ));
        }
        Ok(())
    }));
    match result {
        Ok(inner) => inner,
        Err(_) => Err(FontAdmissionError::new(
            FontAdmissionErrorCode::InternalParserPanic,
            "font triggered an internal parser panic",
        )),
    }
}

fn merge_color_format(a: FontColorFormat, b: FontColorFormat) -> FontColorFormat {
    use FontColorFormat::*;
    match (a, b) {
        (ColrV1, _) | (_, ColrV1) => ColrV1,
        (ColrV0, _) | (_, ColrV0) => ColrV0,
        (BitmapOrSvg, _) | (_, BitmapOrSvg) => BitmapOrSvg,
        (None, None) => None,
    }
}

fn admit_font_bytes_uncached(
    container: &SfntContainer<'_>,
    bytes: &[u8],
    file_digest_hex: &str,
) -> Result<FontAdmissionRecord, FontAdmissionError> {
    let declared_faces = container.face_count();
    let mut face_infos = Vec::with_capacity(declared_faces as usize);
    for face_idx in 0..declared_faces {
        face_infos.push(validate_sfnt_face_in_container(container, face_idx, true)?);
    }

    let data = Bytes::new(bytes.to_vec());
    let mut probed_sigs: HashSet<FaceProbeSignature> = HashSet::new();
    let mut validated_count = 0usize;
    let mut outline_kind = FontOutlineKind::None;
    let mut color_format = FontColorFormat::None;
    let mut embed_policy = Os2EmbedPolicy::Installable;

    for face_idx in 0..declared_faces {
        let face = catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
            .map_err(|_| {
                FontAdmissionError::new(
                    FontAdmissionErrorCode::InternalParserPanic,
                    "font triggered an internal parser panic",
                )
            })?
            .ok_or_else(|| {
                FontAdmissionError::new(
                    FontAdmissionErrorCode::OpenTypeParseFailed,
                    format!("font face {face_idx} failed OpenType parse"),
                )
            })?;
        let info = &face_infos[face_idx as usize];
        let run_probe = !info.signature.has_outlines() || !probed_sigs.contains(&info.signature);
        validate_single_font_face(&face, file_digest_hex, run_probe)?;
        if info.signature.has_outlines() {
            probed_sigs.insert(info.signature);
        }
        if outline_kind == FontOutlineKind::None {
            outline_kind = info.outline_kind;
        }
        color_format = merge_color_format(color_format, info.color_format);
        embed_policy = embed_policy.max(face_embed_policy_in_container(container, bytes, face_idx));
        validated_count += 1;
    }
    if validated_count == 0 {
        return Err(FontAdmissionError::new(
            FontAdmissionErrorCode::InvalidContainer,
            "no valid TTF/OTF/TTC font faces found in file",
        ));
    }
    Ok(FontAdmissionRecord {
        face_count: validated_count,
        outline_kind,
        color_format,
        embed_policy,
    })
}

/// Validates an untrusted font file (`.ttf`, `.otf`, `.ttc`) end-to-end and returns a structured
/// [`FontAdmissionRecord`] describing face count, outline format, color format, and `OS/2`
/// embedding policy.
pub fn admit_font_bytes(bytes: &[u8]) -> Result<FontAdmissionRecord, FontAdmissionError> {
    let container = SfntContainer::parse(bytes)?;
    let digest = sha256_bytes(bytes);
    if let Some(cached) = cached_font_validation(&digest) {
        return cached;
    }
    let digest_hex = crate::sha256::format_sha256_hex(&digest);
    let result = admit_font_bytes_uncached(&container, bytes, &digest_hex);
    record_font_validation(digest, result.clone());
    result
}

/// Validates an untrusted font file (`.ttf`, `.otf`, `.ttc`) end-to-end before accepting it into
/// a user library, `.quire` archive, or session, returning the validated face count.
pub fn validate_font_for_typst(bytes: &[u8]) -> Result<usize, FontAdmissionError> {
    admit_font_bytes(bytes).map(|rec| rec.face_count)
}

fn face_embed_policy_in_container(
    container: &SfntContainer<'_>,
    data: &[u8],
    face_index: u32,
) -> Os2EmbedPolicy {
    let raw = container.raw_face_os2_policy(face_index);
    let parsed = match ttf_parser::Face::parse(data, face_index) {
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

/// Evaluates the most restrictive OpenType `OS/2.fsType` embedding policy across EVERY face in a
/// font file (`.ttf`, `.otf`, or `.ttc`). Fails closed to [`Os2EmbedPolicy::Restricted`] on
/// truncated headers, unreadable `OS/2` tables, bit `0x0200` (bitmap-only), or unparsable faces.
pub fn font_file_embed_policy(data: &[u8]) -> Os2EmbedPolicy {
    let Ok(container) = SfntContainer::parse(data) else {
        return Os2EmbedPolicy::Restricted;
    };
    let mut worst = Os2EmbedPolicy::Installable;
    for idx in 0..container.face_count() {
        worst = worst.max(face_embed_policy_in_container(&container, data, idx));
    }
    worst
}

/// Evaluates the OpenType `OS/2.fsType` embedding policy for a single loaded [`Font`] face.
pub fn font_face_embed_policy(font: &Font) -> Os2EmbedPolicy {
    let data = font.data().as_slice();
    let Ok(container) = SfntContainer::parse(data) else {
        return Os2EmbedPolicy::Restricted;
    };
    face_embed_policy_in_container(&container, data, font.index())
}

/// Returns `true` when an OpenType face permits embedding in a portable `.quire` archive per
/// `OS/2.fsType` (`<= PreviewAndPrint`, with outline embedding allowed; fonts without an `OS/2`
/// table declare no restriction, while any listed `OS/2` record that is truncated, out of bounds,
/// unsorted, or unreadable fails closed).
pub fn font_face_embedding_permitted(font: &Font) -> bool {
    font_face_embed_policy(font) <= Os2EmbedPolicy::PreviewAndPrint
}

/// MIME type stored with an admitted font in the library or project archive.
pub fn font_mime_for_name(name: &str) -> &'static str {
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
    /// Precomputed lowercased family name for each face in `self.fonts` (parallel indexing).
    face_families_lower: Vec<String>,
    /// Lazy cached OpenType `smcp` feature detection per face (parallel indexing with `self.fonts`).
    face_small_caps: Vec<OnceLock<bool>>,
    /// Precomputed lowercase family name -> face indices into `self.fonts` for O(1) lookups.
    family_index: HashMap<String, Vec<usize>>,
    system_fonts: Vec<SystemFontEntry>,
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

fn family_key_lower(family: &str) -> Cow<'_, str> {
    if family
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        Cow::Borrowed(family)
    } else {
        Cow::Owned(family.to_lowercase())
    }
}

impl FontRegistry {
    pub fn new() -> Self {
        Self {
            book: LazyHash::new(FontBook::new()),
            fonts: Vec::new(),
            face_families_lower: Vec::new(),
            face_small_caps: Vec::new(),
            family_index: HashMap::new(),
            system_fonts: Vec::new(),
        }
    }

    fn push_face(&mut self, font: Font, fam_lower: String) {
        self.push_face_with_small_caps(font, fam_lower, OnceLock::new());
    }

    fn push_face_with_small_caps(
        &mut self,
        font: Font,
        fam_lower: String,
        small_caps: OnceLock<bool>,
    ) {
        let idx = self.fonts.len();
        self.book.push(font.info().clone());
        self.fonts.push(font);
        self.family_index
            .entry(fam_lower.clone())
            .or_default()
            .push(idx);
        self.face_families_lower.push(fam_lower);
        self.face_small_caps.push(small_caps);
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
        let Ok(container) = SfntContainer::parse(&bytes) else {
            return 0;
        };
        let declared_faces = container.face_count();
        let name = name.into();
        let mut embed_policy = Os2EmbedPolicy::Installable;
        let mut valid_indices = Vec::new();
        for face_idx in 0..declared_faces {
            embed_policy =
                embed_policy.max(face_embed_policy_in_container(&container, &bytes, face_idx));
            if validate_system_sfnt_face_tables(&container, face_idx).is_ok() {
                valid_indices.push(face_idx);
            }
        }
        drop(container);
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut families_lower = Vec::new();
        let mut families_display = Vec::new();
        let mut face_variants = Vec::new();
        for face_idx in valid_indices {
            let Ok(Some(font)) =
                catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
            else {
                continue;
            };
            if validate_system_font_face_fast(&font).is_err() {
                continue;
            }
            let info = font.info().clone();
            let fam_lower = info.family.to_lowercase();
            let is_variable = info.flags.contains(FontFlags::VARIABLE);
            let variant_key = (fam_lower.clone(), info.variant, is_variable);
            if !face_variants.contains(&variant_key) {
                face_variants.push(variant_key);
            }
            if !families_lower.contains(&fam_lower) {
                families_lower.push(fam_lower.clone());
                families_display.push(info.family.clone());
            }
            self.push_face(font, fam_lower);
            added += 1;
        }
        if added > 0 {
            let mime = font_mime_for_name(&name);
            let digest = crate::sha256::sha256_hex(data.as_slice());
            self.system_fonts.push(SystemFontEntry {
                name,
                mime,
                digest,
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
        for (font, fam_lower) in self.fonts.iter().zip(self.face_families_lower.iter()) {
            let info = font.info();
            let key = (
                fam_lower.clone(),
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
    ///
    /// Any individual face that fails shaping or PDF subsetting validation (or panics inside the
    /// OpenType parser/shaper) is skipped cleanly so one corrupt font can never break compiles for
    /// unrelated books.
    pub fn add_font_bytes_with_families(&mut self, bytes: Vec<u8>) -> (usize, Vec<String>) {
        let Ok(container) = SfntContainer::parse(&bytes) else {
            return (0, Vec::new());
        };
        let declared_faces = container.face_count() as usize;
        let is_collection = container.is_collection();
        let digest = sha256_bytes(&bytes);
        let cached = cached_font_validation(&digest);
        let prevalidated = matches!(cached, Some(Ok(_)));
        if matches!(cached, Some(Err(_))) && !is_collection {
            return (0, Vec::new());
        }
        let digest_hex = if prevalidated {
            String::new()
        } else {
            crate::sha256::format_sha256_hex(&digest)
        };
        let mut pre_infos = Vec::with_capacity(declared_faces);
        let mut embed_policy = Os2EmbedPolicy::Installable;
        for face_idx in 0..declared_faces as u32 {
            if !prevalidated {
                pre_infos.push(validate_sfnt_face_in_container(&container, face_idx, true).ok());
                embed_policy =
                    embed_policy.max(face_embed_policy_in_container(&container, &bytes, face_idx));
            } else {
                pre_infos.push(None);
            }
        }
        drop(container);

        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut all_valid = declared_faces > 0;
        let mut validated_indices: HashSet<u32> = HashSet::with_capacity(declared_faces);
        let mut families = Vec::new();
        let mut probed_sigs: HashSet<FaceProbeSignature> = HashSet::new();
        let mut outline_kind = FontOutlineKind::None;
        let mut color_format = FontColorFormat::None;
        for (idx, info_opt) in pre_infos.into_iter().enumerate() {
            let face_idx = idx as u32;
            let info = if !prevalidated {
                let Some(info) = info_opt else {
                    all_valid = false;
                    continue;
                };
                Some(info)
            } else {
                None
            };
            let Ok(Some(font)) =
                catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
            else {
                all_valid = false;
                continue;
            };
            if let Some(info) = info {
                let run_probe =
                    !info.signature.has_outlines() || !probed_sigs.contains(&info.signature);
                if validate_single_font_face(&font, &digest_hex, run_probe).is_err() {
                    all_valid = false;
                    continue;
                }
                if info.signature.has_outlines() {
                    probed_sigs.insert(info.signature);
                }
                if outline_kind == FontOutlineKind::None {
                    outline_kind = info.outline_kind;
                }
                color_format = merge_color_format(color_format, info.color_format);
                validated_indices.insert(font.index());
            }
            let fam_lower = font.info().family.to_lowercase();
            if !families.contains(&fam_lower) {
                families.push(fam_lower.clone());
            }
            self.push_face(font, fam_lower);
            added += 1;
        }
        if all_valid
            && added == declared_faces
            && validated_indices.len() == declared_faces
            && added > 0
            && !prevalidated
        {
            record_font_validation(
                digest,
                Ok(FontAdmissionRecord {
                    face_count: added,
                    outline_kind,
                    color_format,
                    embed_policy,
                }),
            );
        }
        (added, families)
    }

    /// The font choices available when opening this project on a different host.
    /// Keep uploaded and archive faces even if this machine has another fallback.
    pub(crate) fn without_system_fonts(&self) -> Cow<'_, Self> {
        if self.system_fonts.is_empty() {
            return Cow::Borrowed(self);
        }
        let excluded = self
            .system_fonts
            .iter()
            .map(|entry| entry.digest.clone())
            .collect();
        let mut portable = Self::new();
        portable.extend_from_unshadowed_excluding_digests(
            self,
            &FontShadowState::default(),
            &mut FontShadowState::default(),
            &excluded,
        );
        Cow::Owned(portable)
    }

    /// Appends all font faces from another registry via cheap `Arc`-backed `Font` clones
    /// (allows cached system default fonts to share memory across sessions without duplicating buffers).
    pub fn extend_from(&mut self, other: &FontRegistry) -> usize {
        if other.fonts.is_empty() {
            return 0;
        }
        for ((font, fam_lower), sc) in other
            .fonts
            .iter()
            .zip(other.face_families_lower.iter())
            .zip(other.face_small_caps.iter())
        {
            self.push_face_with_small_caps(font.clone(), fam_lower.clone(), sc.clone());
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
        self.extend_from_unshadowed_excluding_digests(other, higher_tiers, stage, &HashSet::new())
    }

    /// Same as [`Self::extend_from_unshadowed`], additionally skipping any OS system font entry
    /// (and its Typst faces) whose lowercase SHA-256 digest appears in `excluded_digests`.
    /// Bundled fonts (not present in `other.system_fonts`) are never skipped.
    pub(crate) fn extend_from_unshadowed_excluding_digests(
        &mut self,
        other: &FontRegistry,
        higher_tiers: &FontShadowState,
        stage: &mut FontShadowState,
        excluded_digests: &HashSet<String>,
    ) -> usize {
        let excluded_ptrs: HashSet<usize> =
            if excluded_digests.is_empty() || other.system_fonts.is_empty() {
                HashSet::new()
            } else {
                other
                    .system_fonts
                    .iter()
                    .filter(|e| excluded_digests.contains(&e.digest))
                    .map(|e| e.bytes.as_ptr() as usize)
                    .collect()
            };
        let mut added = 0;
        for ((font, fam_lower), sc) in other
            .fonts
            .iter()
            .zip(other.face_families_lower.iter())
            .zip(other.face_small_caps.iter())
        {
            if !excluded_ptrs.is_empty() && excluded_ptrs.contains(&(font.data().as_ptr() as usize))
            {
                continue;
            }
            let info = font.info();
            let is_variable = info.flags.contains(FontFlags::VARIABLE);
            if !higher_tiers.is_shadowed(fam_lower, info.variant, is_variable) {
                stage.record(fam_lower.clone(), info.variant, is_variable);
                self.push_face_with_small_caps(font.clone(), fam_lower.clone(), sc.clone());
                added += 1;
            }
        }
        if excluded_digests.is_empty() {
            self.system_fonts.extend(other.system_fonts.iter().cloned());
        } else {
            self.system_fonts.extend(
                other
                    .system_fonts
                    .iter()
                    .filter(|e| !excluded_digests.contains(&e.digest))
                    .cloned(),
            );
        }
        added
    }

    /// Both our coverage walk and Typst's last-resort fallback break ties in
    /// registration order. Permute the custom prefix by family, taking each
    /// family's variants in their original order so explicit choices stay put.
    pub(crate) fn order_custom_families(&mut self, order: Vec<usize>) {
        if order.is_sorted() {
            return;
        }
        debug_assert!(self.system_fonts.is_empty());
        let mut ordered = Self::new();
        let remaining = order.len()..self.fonts.len();
        for slot in order.into_iter().chain(remaining) {
            let family = &self.face_families_lower[slot];
            let prior = ordered.family_index.get(family).map_or(0, Vec::len);
            let index = self.family_index[family][prior];
            ordered.push_face_with_small_caps(
                self.fonts[index].clone(),
                family.clone(),
                self.face_small_caps[index].clone(),
            );
        }
        *self = ordered;
    }

    pub fn face_count(&self) -> usize {
        self.fonts.len()
    }

    fn family_face_indices(&self, family: &str) -> Option<&[usize]> {
        let key = family_key_lower(family);
        self.family_index.get(key.as_ref()).map(Vec::as_slice)
    }

    pub(super) fn family_face_indices_lower(&self, family_lower: &str) -> Option<&[usize]> {
        self.family_index.get(family_lower).map(Vec::as_slice)
    }

    #[inline]
    pub(super) fn face_has_codepoint(&self, idx: usize, cp: u32) -> bool {
        self.fonts
            .get(idx)
            .is_some_and(|f| f.info().coverage.contains(cp))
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
        self.family_face_indices(family).is_some()
    }

    pub fn family_has_bold(&self, family: &str) -> bool {
        self.family_face_indices(family).is_some_and(|indices| {
            indices
                .iter()
                .any(|&i| self.fonts[i].info().variant.weight.to_number() >= 600)
        })
    }

    pub fn family_has_italic(&self, family: &str) -> bool {
        self.family_face_indices(family).is_some_and(|indices| {
            indices.iter().any(|&i| {
                matches!(
                    self.fonts[i].info().variant.style,
                    FontStyle::Italic | FontStyle::Oblique
                )
            })
        })
    }

    /// Whether a face of `family` carries true small capitals (the OpenType `smcp` feature).
    pub fn family_has_small_caps(&self, family: &str) -> bool {
        let smcp = ttf_parser::Tag::from_bytes(b"smcp");
        self.family_face_indices(family).is_some_and(|indices| {
            indices.iter().any(|&i| {
                *self.face_small_caps[i].get_or_init(|| {
                    let font = &self.fonts[i];
                    ttf_parser::Face::parse(font.data().as_slice(), font.index()).is_ok_and(
                        |face| {
                            face.tables()
                                .gsub
                                .is_some_and(|gsub| gsub.features.find(smcp).is_some())
                        },
                    )
                })
            })
        })
    }

    /// Returns `true` if at least one loaded font face contains a glyph for `ch`.
    pub fn has_glyph(&self, ch: char) -> bool {
        let cp = ch as u32;
        self.fonts.iter().any(|f| f.info().coverage.contains(cp))
    }

    /// Returns `true` if a loaded face belonging to `family` contains a glyph for `ch`.
    pub fn family_has_glyph(&self, family: &str, ch: char) -> bool {
        let cp = ch as u32;
        self.family_face_indices(family).is_some_and(|indices| {
            indices
                .iter()
                .any(|&i| self.fonts[i].info().coverage.contains(cp))
        })
    }

    /// Returns `true` if a loaded face belonging to `family` broadly covers CJK Extension B (Plane 2).
    pub fn family_covers_cjk_ext_b(&self, family: &str) -> bool {
        self.family_face_indices(family).is_some_and(|indices| {
            indices.iter().any(|&i| {
                let cov = &self.fonts[i].info().coverage;
                CJK_EXT_B_SAMPLES.iter().all(|&ch| cov.contains(ch as u32))
            })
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
        let exclude_lower: HashSet<String> = exclude.iter().map(|e| e.to_lowercase()).collect();
        self.fonts
            .iter()
            .zip(self.face_families_lower.iter())
            .find_map(|(f, fam_lower)| {
                if exclude_lower.contains(fam_lower) {
                    return None;
                }
                let cov = &f.info().coverage;
                let matches = if require_all {
                    samples.iter().all(|&ch| cov.contains(ch as u32))
                } else {
                    samples.iter().any(|&ch| cov.contains(ch as u32))
                };
                matches.then(|| f.info().family.clone())
            })
    }

    pub(super) fn find_family_for_codepoint_excluding_lower(
        &self,
        cp: u32,
        exclude_lower: &HashSet<String>,
    ) -> Option<String> {
        self.fonts
            .iter()
            .zip(self.face_families_lower.iter())
            .find_map(|(f, fam_lower)| {
                if exclude_lower.contains(fam_lower) {
                    return None;
                }
                f.info()
                    .coverage
                    .contains(cp)
                    .then(|| f.info().family.clone())
            })
    }
}

pub(super) struct QuireWorld<'a> {
    library: &'a LazyHash<Library>,
    book: &'a LazyHash<FontBook>,
    fonts: &'a [Font],
    main: FileId,
    pub(super) source: Source,
    files: HashMap<FileId, Bytes>,
}

impl<'a> QuireWorld<'a> {
    pub(super) fn new(
        library: &'a LazyHash<Library>,
        markup: String,
        fonts: &'a FontRegistry,
        virtual_files: HashMap<String, Vec<u8>>,
    ) -> Self {
        let files = virtual_files
            .into_iter()
            .map(|(path, bytes)| (path, Bytes::new(bytes)))
            .collect();
        Self::new_with_bytes(library, markup, fonts, files)
    }

    pub(super) fn new_with_bytes(
        library: &'a LazyHash<Library>,
        markup: String,
        fonts: &'a FontRegistry,
        virtual_files: HashMap<String, Bytes>,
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
            files.insert(project_file_id(&normalized), bytes);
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

/// Extracts unique display family names (for example `"Times New Roman"`) from raw
/// TTF/OTF/TTC font bytes using Typst's font parser.
pub fn font_family_names(bytes: &[u8]) -> Vec<String> {
    let Ok(container) = SfntContainer::parse(bytes) else {
        return Vec::new();
    };
    let valid_indices: Vec<u32> = (0..container.face_count())
        .filter(|&face_idx| validate_sfnt_face_in_container(&container, face_idx, true).is_ok())
        .collect();
    if valid_indices.is_empty() {
        return Vec::new();
    }
    let data = Bytes::new(bytes.to_vec());
    let mut families = Vec::new();
    for face_idx in valid_indices {
        let Ok(Some(font)) = catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
        else {
            continue;
        };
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

/// Reports whether a TTF, OTF, or TTC font buffer declares an OpenType `fvar`
/// variation table, indicating a variable font.
pub fn has_sfnt_fvar_table(bytes: &[u8]) -> bool {
    SfntContainer::parse(bytes).is_ok_and(|c| c.any_face_has_tag(b"fvar"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::FontRegistry;

    fn load_bundled_font(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts")
            .join(name);
        std::fs::read(&path).expect("read bundled test font")
    }

    #[test]
    fn font_admission_rejects_unsubsettable_and_corrupt_gsub_without_panic() {
        use super::validate_font_for_typst;

        let base = load_bundled_font("LiberationSerif-Regular.ttf");
        assert_eq!(
            validate_font_for_typst(&base).expect("bundled Liberation Serif must validate"),
            1
        );

        // Set `glyf` table length to 0 in the SFNT table directory.
        let mut zero_glyf = base.clone();
        let num_tables = u16::from_be_bytes([zero_glyf[4], zero_glyf[5]]) as usize;
        let mut patched_glyf = false;
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            if &zero_glyf[o..o + 4] == b"glyf" {
                zero_glyf[o + 12..o + 16].copy_from_slice(&0u32.to_be_bytes());
                patched_glyf = true;
                break;
            }
        }
        assert!(patched_glyf, "expected glyf table in bundled test font");
        assert!(
            validate_font_for_typst(&zero_glyf).is_err(),
            "font with zero-length glyf must fail PDF subset validation"
        );
        let mut reg = FontRegistry::new();
        assert_eq!(
            reg.add_font_bytes(zero_glyf),
            0,
            "FontRegistry must skip unsubsettable face"
        );

        // Corrupt GSUB coverage count byte so rustybuzz encounters a reversed
        // Format-2 glyph range; validation must catch any debug overflow panic instead of
        // crashing the process or session.
        let mut bad_gsub = base;
        assert_eq!(
            bad_gsub[373507], 7,
            "expected LiberationSerif GSUB coverage count byte at 373507"
        );
        bad_gsub[373507] = 76;
        let gsub_res = validate_font_for_typst(&bad_gsub);
        if cfg!(debug_assertions) {
            assert!(
                gsub_res.is_err(),
                "corrupt GSUB triggering rustybuzz debug panic must be rejected cleanly"
            );
            assert_eq!(
                reg.add_font_bytes(bad_gsub),
                0,
                "FontRegistry must skip face that panics during shaping"
            );
        } else {
            let _ = gsub_res;
        }
    }

    #[test]
    fn font_admission_rejects_half_truncated_glyf_caches_errors_and_dedups_ttc_outlines() {
        use super::{
            FontAdmissionErrorCode, cached_font_validation, sha256_bytes, validate_font_for_typst,
        };

        let base = load_bundled_font("LiberationSerif-Regular.ttf");

        // Cut `glyf` length in half so low glyph IDs (used by the 4-glyph probe) still
        // exist while high glyph IDs overflow `glyf`. Structural SFNT `loca` check must reject it.
        let mut half_glyf = base.clone();
        let num_tables = u16::from_be_bytes([half_glyf[4], half_glyf[5]]) as usize;
        let mut patched = false;
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            if &half_glyf[o..o + 4] == b"glyf" {
                let orig_len = u32::from_be_bytes([
                    half_glyf[o + 12],
                    half_glyf[o + 13],
                    half_glyf[o + 14],
                    half_glyf[o + 15],
                ]);
                assert!(orig_len > 1024, "expected non-trivial glyf table");
                half_glyf[o + 12..o + 16].copy_from_slice(&(orig_len / 2).to_be_bytes());
                patched = true;
                break;
            }
        }
        assert!(patched, "expected glyf table in bundled test font");
        let err = validate_font_for_typst(&half_glyf)
            .expect_err("half-truncated glyf must fail structural SFNT loca check");
        assert_eq!(err.code(), FontAdmissionErrorCode::InvalidLoca);
        assert!(
            err.to_string().contains("loca") && err.to_string().contains("glyf"),
            "expected loca/glyf structural error, got: {err}"
        );

        let half_digest = sha256_bytes(&half_glyf);
        assert_eq!(
            cached_font_validation(&half_digest),
            Some(Err(err.clone())),
            "failed validation must be cached by SHA-256 digest"
        );
        assert_eq!(validate_font_for_typst(&half_glyf), Err(err));

        // Out-of-bounds table record must also be rejected cleanly.
        let mut oob_table = base.clone();
        oob_table[12 + 12..12 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(
            validate_font_for_typst(&oob_table).is_err(),
            "table record overflowing file length must be rejected"
        );

        // Build a 4-face `.ttc` whose faces share the exact same SFNT table data (and
        // outline-table signature) at shifted offsets; all 4 faces validate and dedup cleanly.
        let face_count: u32 = 4;
        let ttc_hdr_len = 12 + (face_count as usize) * 4;
        let dir_size = 12 + num_tables * 16;
        let payload_start = ttc_hdr_len + (face_count as usize) * dir_size;
        let shift = (payload_start - dir_size) as u32;

        let mut ttc = Vec::with_capacity(payload_start + base.len() - dir_size);
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc.extend_from_slice(&face_count.to_be_bytes());
        for f in 0..face_count as usize {
            let face_off = (ttc_hdr_len + f * dir_size) as u32;
            ttc.extend_from_slice(&face_off.to_be_bytes());
        }
        let mut shifted_dir = base[..dir_size].to_vec();
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            let orig_off = u32::from_be_bytes([
                shifted_dir[o + 8],
                shifted_dir[o + 9],
                shifted_dir[o + 10],
                shifted_dir[o + 11],
            ]);
            shifted_dir[o + 8..o + 12].copy_from_slice(&(orig_off + shift).to_be_bytes());
        }
        for _ in 0..face_count {
            ttc.extend_from_slice(&shifted_dir);
        }
        ttc.extend_from_slice(&base[dir_size..]);

        assert_eq!(
            validate_font_for_typst(&ttc).expect("shared-outline multi-face .ttc must validate"),
            face_count as usize
        );
    }

    #[test]
    fn ttc_probe_signature_distinguishes_shaping_cmap_and_metrics_tables() {
        use super::{validate_font_for_typst, validate_sfnt_face_tables};

        let base = load_bundled_font("LiberationSerif-Regular.ttf");
        let num_tables = u16::from_be_bytes([base[4], base[5]]) as usize;
        let dir_size = 12 + num_tables * 16;

        // Locate GSUB and cmap in the base font.
        let mut gsub_rec: Option<(usize, usize, usize)> = None;
        let mut cmap_rec: Option<(usize, usize, usize)> = None;
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            let off =
                u32::from_be_bytes([base[o + 8], base[o + 9], base[o + 10], base[o + 11]]) as usize;
            let len = u32::from_be_bytes([base[o + 12], base[o + 13], base[o + 14], base[o + 15]])
                as usize;
            if &base[o..o + 4] == b"GSUB" {
                gsub_rec = Some((i, off, len));
            } else if &base[o..o + 4] == b"cmap" {
                cmap_rec = Some((i, off, len));
            }
        }
        let (gsub_idx, gsub_off, gsub_len) = gsub_rec.expect("expected GSUB table");
        let (cmap_idx, cmap_off, cmap_len) = cmap_rec.expect("expected cmap table");

        // Build a 2-face `.ttc` whose faces share the EXACT same `glyf`/`loca` tables, while
        // face 1 points `GSUB` and `cmap` to distinct table copies appended at the end of the file.
        let face_count: u32 = 2;
        let ttc_hdr_len = 12 + (face_count as usize) * 4;
        let payload_start = ttc_hdr_len + (face_count as usize) * dir_size;
        let shift = (payload_start - dir_size) as u32;

        let mut dir0 = base[..dir_size].to_vec();
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            let orig_off =
                u32::from_be_bytes([dir0[o + 8], dir0[o + 9], dir0[o + 10], dir0[o + 11]]);
            dir0[o + 8..o + 12].copy_from_slice(&(orig_off + shift).to_be_bytes());
        }

        let mut dir1 = dir0.clone();
        let extra_gsub_off = (payload_start + base.len() - dir_size) as u32;
        let extra_cmap_off = extra_gsub_off + gsub_len as u32;
        let gsub_dir_pos = 12 + 16 * gsub_idx;
        dir1[gsub_dir_pos + 8..gsub_dir_pos + 12].copy_from_slice(&extra_gsub_off.to_be_bytes());
        let cmap_dir_pos = 12 + 16 * cmap_idx;
        dir1[cmap_dir_pos + 8..cmap_dir_pos + 12].copy_from_slice(&extra_cmap_off.to_be_bytes());

        let mut gsub_copy = base[gsub_off..gsub_off + gsub_len].to_vec();
        // Reuse the known corrupt GSUB coverage byte inside the GSUB table copy.
        assert!(
            373507 >= gsub_off && 373507 < gsub_off + gsub_len,
            "expected corrupt-GSUB offset 373507 inside GSUB table"
        );
        let rel_gsub_byte = 373507 - gsub_off;
        assert_eq!(gsub_copy[rel_gsub_byte], 7);
        gsub_copy[rel_gsub_byte] = 76;
        let cmap_copy = base[cmap_off..cmap_off + cmap_len].to_vec();

        let mut ttc = Vec::new();
        ttc.extend_from_slice(b"ttcf");
        ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        ttc.extend_from_slice(&face_count.to_be_bytes());
        ttc.extend_from_slice(&(ttc_hdr_len as u32).to_be_bytes());
        ttc.extend_from_slice(&((ttc_hdr_len + dir_size) as u32).to_be_bytes());
        ttc.extend_from_slice(&dir0);
        ttc.extend_from_slice(&dir1);
        ttc.extend_from_slice(&base[dir_size..]);
        ttc.extend_from_slice(&gsub_copy);
        ttc.extend_from_slice(&cmap_copy);

        let sig0 = validate_sfnt_face_tables(&ttc, 0)
            .expect("face 0 structural tables valid")
            .signature;
        let sig1 = validate_sfnt_face_tables(&ttc, 1)
            .expect("face 1 structural tables valid")
            .signature;
        assert_eq!(sig0.glyf, sig1.glyf, "both faces share glyf");
        assert_eq!(sig0.loca, sig1.loca, "both faces share loca");
        assert_ne!(
            sig0, sig1,
            "differing GSUB/cmap tables must yield distinct TTC probe signatures"
        );

        if cfg!(debug_assertions) {
            assert!(
                validate_font_for_typst(&ttc).is_err(),
                "face 1 corrupt GSUB must be probed and rejected despite shared outlines"
            );
        }
    }

    #[test]
    fn lenient_loader_never_poisons_strict_cache_and_bundled_fonts_verify() {
        use super::{
            SfntContainer, admit_font_bytes_uncached, cached_font_validation,
            is_trusted_bundled_font_digest, sha256_bytes, validate_font_for_typst,
        };

        let base = load_bundled_font("LiberationSerif-Regular.ttf");
        let num_tables = u16::from_be_bytes([base[4], base[5]]) as usize;
        let dir_size = 12 + num_tables * 16;

        let build_two_face_ttc = |mutate_dir1: &dyn Fn(&mut [u8])| -> Vec<u8> {
            let ttc_hdr_len = 12 + 2 * 4;
            let payload_start = ttc_hdr_len + 2 * dir_size;
            let shift = (payload_start - dir_size) as u32;
            let mut dir0 = base[..dir_size].to_vec();
            for i in 0..num_tables {
                let o = 12 + 16 * i;
                let orig_off =
                    u32::from_be_bytes([dir0[o + 8], dir0[o + 9], dir0[o + 10], dir0[o + 11]]);
                dir0[o + 8..o + 12].copy_from_slice(&(orig_off + shift).to_be_bytes());
            }
            let mut dir1 = dir0.clone();
            mutate_dir1(&mut dir1);
            let mut ttc = Vec::with_capacity(payload_start + base.len() - dir_size);
            ttc.extend_from_slice(b"ttcf");
            ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            ttc.extend_from_slice(&2u32.to_be_bytes());
            ttc.extend_from_slice(&(ttc_hdr_len as u32).to_be_bytes());
            ttc.extend_from_slice(&((ttc_hdr_len + dir_size) as u32).to_be_bytes());
            ttc.extend_from_slice(&dir0);
            ttc.extend_from_slice(&dir1);
            ttc.extend_from_slice(&base[dir_size..]);
            ttc
        };

        // Case A: face 1 has a corrupt SFNT signature so `Font::iter` silently drops face 1.
        // Calling lenient `add_font_bytes_with_families` first MUST NOT poison the strict cache!
        let ttc_dropped_face = build_two_face_ttc(&|dir1| {
            dir1[0..4].copy_from_slice(b"BAD!");
        });
        let mut reg_a = FontRegistry::new();
        let (added_a, _) = reg_a.add_font_bytes_with_families(ttc_dropped_face.clone());
        assert_eq!(added_a, 1, "lenient loader keeps valid face 0");
        assert!(
            cached_font_validation(&sha256_bytes(&ttc_dropped_face)).is_none(),
            "lenient loader must not cache Ok when Font::iter dropped a declared face"
        );
        assert!(
            validate_font_for_typst(&ttc_dropped_face).is_err(),
            "strict validator must still reject TTC with corrupt face 1"
        );

        // Case B: face 1 parses in `Font::iter` but has half-truncated `glyf`.
        let ttc_bad_glyf_face = build_two_face_ttc(&|dir1| {
            for i in 0..num_tables {
                let o = 12 + 16 * i;
                if &dir1[o..o + 4] == b"glyf" {
                    let orig_len = u32::from_be_bytes([
                        dir1[o + 12],
                        dir1[o + 13],
                        dir1[o + 14],
                        dir1[o + 15],
                    ]);
                    dir1[o + 12..o + 16].copy_from_slice(&(orig_len / 2).to_be_bytes());
                    break;
                }
            }
        });
        let mut reg_b = FontRegistry::new();
        let (added_b, _) = reg_b.add_font_bytes_with_families(ttc_bad_glyf_face.clone());
        assert_eq!(added_b, 1, "lenient loader skips only bad face 1");
        assert!(
            cached_font_validation(&sha256_bytes(&ttc_bad_glyf_face)).is_none(),
            "lenient loader must not cache Ok when any face failed validation"
        );
        assert!(
            validate_font_for_typst(&ttc_bad_glyf_face).is_err(),
            "strict validator must reject TTC with truncated glyf on face 1"
        );

        // All 4 bundled Liberation Serif fonts must match the compile-time trusted digest
        // table and pass full uncached Typst shaping + PDF subsetting validation.
        for filename in [
            "LiberationSerif-Regular.ttf",
            "LiberationSerif-Italic.ttf",
            "LiberationSerif-Bold.ttf",
            "LiberationSerif-BoldItalic.ttf",
        ] {
            let bytes = load_bundled_font(filename);
            let digest = sha256_bytes(&bytes);
            assert!(
                is_trusted_bundled_font_digest(&digest),
                "bundled font {filename} digest must match TRUSTED_BUNDLED_FONT_DIGESTS"
            );
            let hex = crate::sha256::format_sha256_hex(&digest);
            let container = SfntContainer::parse(&bytes).expect("bundled font container");
            assert_eq!(
                admit_font_bytes_uncached(&container, &bytes, &hex)
                    .expect("bundled font must pass full uncached Typst/PDF probe")
                    .face_count,
                1
            );
        }
        // Any mutation must immediately break bundled trust.
        let mut mutated = base.clone();
        mutated[0] ^= 0xFF;
        assert!(!is_trusted_bundled_font_digest(&sha256_bytes(&mutated)));

        // In the lenient loader, when face 0 passes structural SFNT checks but fails
        // `validate_single_font_face` (corrupt GSUB coverage byte at 373507), face 0's signature
        // must NOT be recorded in `probed_sigs`, so sibling face 1 sharing the exact same tables
        // is also probed and rejected rather than accepted unprobed.
        if cfg!(debug_assertions) {
            let mut broken_ttf = base;
            assert_eq!(
                broken_ttf[373507], 7,
                "expected LiberationSerif GSUB coverage count byte at 373507"
            );
            broken_ttf[373507] = 76;

            let mut single_reg = FontRegistry::new();
            let (single_added, _) = single_reg.add_font_bytes_with_families(broken_ttf.clone());
            assert_eq!(
                single_added, 0,
                "single-TTF baseline with corrupt GSUB must fail validation"
            );

            let ttc_hdr_len = 12 + 2 * 4;
            let payload_start = ttc_hdr_len + 2 * dir_size;
            let shift = (payload_start - dir_size) as u32;
            let mut dir0 = broken_ttf[..dir_size].to_vec();
            for i in 0..num_tables {
                let o = 12 + 16 * i;
                let orig_off =
                    u32::from_be_bytes([dir0[o + 8], dir0[o + 9], dir0[o + 10], dir0[o + 11]]);
                dir0[o + 8..o + 12].copy_from_slice(&(orig_off + shift).to_be_bytes());
            }
            let dir1 = dir0.clone();
            let mut ttc_shared_bad =
                Vec::with_capacity(payload_start + broken_ttf.len() - dir_size);
            ttc_shared_bad.extend_from_slice(b"ttcf");
            ttc_shared_bad.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            ttc_shared_bad.extend_from_slice(&2u32.to_be_bytes());
            ttc_shared_bad.extend_from_slice(&(ttc_hdr_len as u32).to_be_bytes());
            ttc_shared_bad.extend_from_slice(&((ttc_hdr_len + dir_size) as u32).to_be_bytes());
            ttc_shared_bad.extend_from_slice(&dir0);
            ttc_shared_bad.extend_from_slice(&dir1);
            ttc_shared_bad.extend_from_slice(&broken_ttf[dir_size..]);

            let mut ttc_reg = FontRegistry::new();
            let (ttc_added, _) = ttc_reg.add_font_bytes_with_families(ttc_shared_bad);
            assert_eq!(
                ttc_added, 0,
                "failed face 0 must never whitelist sibling face 1 with shared bad tables"
            );
        }
    }

    #[test]
    fn font_admission_enforces_colr_cmap_duplicate_tags_and_ttc_invariants() {
        use super::{
            FontAdmissionErrorCode, FontColorFormat, FontOutlineKind, admit_font_bytes,
            font_family_names, validate_font_for_typst, validate_sfnt_face_tables,
        };
        let base = load_bundled_font("LiberationSerif-Regular.ttf");

        type SfntTableList = Vec<([u8; 4], Vec<u8>)>;
        // Helper: unpack an SFNT into `(sfnt_version, SfntTableList)` and repack.
        let unpack_sfnt = |ttf: &[u8]| -> ([u8; 4], SfntTableList) {
            let ver = [ttf[0], ttf[1], ttf[2], ttf[3]];
            let n = u16::from_be_bytes([ttf[4], ttf[5]]) as usize;
            let mut tables = Vec::with_capacity(n);
            for i in 0..n {
                let rec = 12 + i * 16;
                let tag = [ttf[rec], ttf[rec + 1], ttf[rec + 2], ttf[rec + 3]];
                let off =
                    u32::from_be_bytes([ttf[rec + 8], ttf[rec + 9], ttf[rec + 10], ttf[rec + 11]])
                        as usize;
                let len = u32::from_be_bytes([
                    ttf[rec + 12],
                    ttf[rec + 13],
                    ttf[rec + 14],
                    ttf[rec + 15],
                ]) as usize;
                tables.push((tag, ttf[off..off + len].to_vec()));
            }
            (ver, tables)
        };
        let pack_sfnt = |ver: [u8; 4], mut tables: Vec<([u8; 4], Vec<u8>)>| -> Vec<u8> {
            tables.sort_by_key(|(tag, _)| *tag);
            let n = tables.len() as u16;
            let mut out = Vec::new();
            out.extend_from_slice(&ver);
            out.extend_from_slice(&n.to_be_bytes());
            out.extend_from_slice(&[0u8; 6]);
            let dir_end = 12 + tables.len() * 16;
            let mut off = dir_end;
            let mut data = Vec::new();
            for (tag, body) in &tables {
                out.extend_from_slice(tag);
                out.extend_from_slice(&0u32.to_be_bytes());
                out.extend_from_slice(&(off as u32).to_be_bytes());
                out.extend_from_slice(&(body.len() as u32).to_be_bytes());
                data.extend_from_slice(body);
                let pad = (4 - (body.len() % 4)) % 4;
                data.resize(data.len() + pad, 0);
                off = dir_end + data.len();
            }
            out.extend_from_slice(&data);
            out
        };
        let replace_or_add =
            |tables: &mut Vec<([u8; 4], Vec<u8>)>, tag: [u8; 4], payload: Vec<u8>| {
                if let Some(entry) = tables.iter_mut().find(|(t, _)| *t == tag) {
                    entry.1 = payload;
                } else {
                    tables.push((tag, payload));
                }
            };

        let (ver, base_tables) = unpack_sfnt(&base);

        // COLR v0 with paletteIndex 500 > CPAL numPaletteEntries (1) is rejected before krilla.
        let mut cpal_1 = Vec::new();
        cpal_1.extend_from_slice(&0u16.to_be_bytes()); // version 0
        cpal_1.extend_from_slice(&1u16.to_be_bytes()); // numPaletteEntries = 1
        cpal_1.extend_from_slice(&1u16.to_be_bytes()); // numPalettes = 1
        cpal_1.extend_from_slice(&1u16.to_be_bytes()); // numColorRecords = 1
        cpal_1.extend_from_slice(&14u32.to_be_bytes()); // colorRecordsArrayOffset = 14
        cpal_1.extend_from_slice(&0u16.to_be_bytes()); // colorRecordIndices[0] = 0
        cpal_1.extend_from_slice(&[0x11, 0x22, 0x33, 0xFF]); // BGRA color 0

        let build_colr_v0 = |palette_idx: u16| -> Vec<u8> {
            let mut colr = Vec::new();
            colr.extend_from_slice(&0u16.to_be_bytes()); // version 0
            colr.extend_from_slice(&1u16.to_be_bytes()); // numBaseGlyphRecords = 1
            colr.extend_from_slice(&14u32.to_be_bytes()); // baseGlyphRecordsOffset = 14
            colr.extend_from_slice(&20u32.to_be_bytes()); // layerRecordsOffset = 20
            colr.extend_from_slice(&1u16.to_be_bytes()); // numLayerRecords = 1
            // BaseGlyphRecord: gid=1, firstLayerIndex=0, numLayers=1
            colr.extend_from_slice(&1u16.to_be_bytes());
            colr.extend_from_slice(&0u16.to_be_bytes());
            colr.extend_from_slice(&1u16.to_be_bytes());
            // LayerRecord: gid=1, paletteIndex
            colr.extend_from_slice(&1u16.to_be_bytes());
            colr.extend_from_slice(&palette_idx.to_be_bytes());
            colr
        };

        let mut bad_colr_tables = base_tables.clone();
        replace_or_add(&mut bad_colr_tables, *b"CPAL", cpal_1.clone());
        replace_or_add(&mut bad_colr_tables, *b"COLR", build_colr_v0(500));
        let bad_colr_ttf = pack_sfnt(ver, bad_colr_tables);
        assert!(
            validate_font_for_typst(&bad_colr_ttf).is_err(),
            "COLR v0 with out-of-bounds paletteIndex must be rejected"
        );
        let mut reg_colr = FontRegistry::new();
        assert_eq!(reg_colr.add_font_bytes(bad_colr_ttf), 0);

        // COLR without CPAL must be rejected; valid COLR v0 + CPAL passes structural check.
        let mut no_cpal_tables = base_tables.clone();
        replace_or_add(&mut no_cpal_tables, *b"COLR", build_colr_v0(0));
        assert!(validate_sfnt_face_tables(&pack_sfnt(ver, no_cpal_tables), 0).is_err());

        let mut good_colr_tables = base_tables.clone();
        replace_or_add(&mut good_colr_tables, *b"CPAL", cpal_1.clone());
        replace_or_add(&mut good_colr_tables, *b"COLR", build_colr_v0(0xFFFF));
        assert!(
            validate_sfnt_face_tables(&pack_sfnt(ver, good_colr_tables), 0).is_ok(),
            "valid COLR v0 using foreground sentinel 0xFFFF must pass structural validation"
        );

        // COLR v1 with cyclic PaintTransform -> PaintTransform must be rejected.
        let mut colr_v1 = Vec::new();
        colr_v1.extend_from_slice(&1u16.to_be_bytes()); // version 1
        colr_v1.extend_from_slice(&0u16.to_be_bytes()); // numBaseGlyphRecords
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // baseGlyphRecordsOffset
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // layerRecordsOffset
        colr_v1.extend_from_slice(&0u16.to_be_bytes()); // numLayerRecords
        colr_v1.extend_from_slice(&34u32.to_be_bytes()); // baseGlyphListOffset = 34
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // layerListOffset
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // clipListOffset
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // varIndexMapOffset
        colr_v1.extend_from_slice(&0u32.to_be_bytes()); // itemVariationStoreOffset
        assert_eq!(colr_v1.len(), 34);
        // BaseGlyphList at offset 34: 1 record (gid 1 -> paintOffset 10 => abs 44)
        colr_v1.extend_from_slice(&1u32.to_be_bytes());
        colr_v1.extend_from_slice(&1u16.to_be_bytes());
        colr_v1.extend_from_slice(&10u32.to_be_bytes());
        // PaintTransform (format 12) at offset 44: paintOffset = 0 (self-cycle!), transformOffset = 7
        colr_v1.push(12);
        colr_v1.extend_from_slice(&[0, 0, 0]); // offset 0 -> cycles directly back to self
        colr_v1.extend_from_slice(&[0, 0, 7]); // Affine2x3 at 44 + 7 = 51
        colr_v1.extend_from_slice(&[0u8; 24]); // 6 Fixed values
        let mut cyclic_colr_tables = base_tables.clone();
        replace_or_add(&mut cyclic_colr_tables, *b"CPAL", cpal_1);
        replace_or_add(&mut cyclic_colr_tables, *b"COLR", colr_v1);
        assert!(
            validate_font_for_typst(&pack_sfnt(ver, cyclic_colr_tables)).is_err(),
            "cyclic COLR v1 paint graph must be rejected"
        );

        // cmap format 12 group with endCharCode = 0xFFFFFFFF must reject instantly across
        // every entrypoint (`validate_font_for_typst`, `add_font_bytes`, `add_system_font_bytes`,
        // `font_family_names`) without allocating gigabytes.
        let mut cmap_bomb = Vec::new();
        cmap_bomb.extend_from_slice(&0u16.to_be_bytes()); // version
        cmap_bomb.extend_from_slice(&1u16.to_be_bytes()); // numTables = 1
        cmap_bomb.extend_from_slice(&3u16.to_be_bytes()); // platformID = 3
        cmap_bomb.extend_from_slice(&10u16.to_be_bytes()); // encodingID = 10
        cmap_bomb.extend_from_slice(&12u32.to_be_bytes()); // subtable offset = 12
        // Format 12 subtable (28 bytes)
        cmap_bomb.extend_from_slice(&12u16.to_be_bytes()); // format 12
        cmap_bomb.extend_from_slice(&0u16.to_be_bytes()); // reserved
        cmap_bomb.extend_from_slice(&28u32.to_be_bytes()); // length
        cmap_bomb.extend_from_slice(&0u32.to_be_bytes()); // language
        cmap_bomb.extend_from_slice(&1u32.to_be_bytes()); // numGroups = 1
        cmap_bomb.extend_from_slice(&0u32.to_be_bytes()); // startCharCode = 0
        cmap_bomb.extend_from_slice(&u32::MAX.to_be_bytes()); // endCharCode = 0xFFFFFFFF
        cmap_bomb.extend_from_slice(&0u32.to_be_bytes()); // startGlyphID = 0
        let mut cmap_tables = base_tables.clone();
        replace_or_add(&mut cmap_tables, *b"cmap", cmap_bomb);
        let cmap_bomb_ttf = pack_sfnt(ver, cmap_tables);
        assert!(validate_font_for_typst(&cmap_bomb_ttf).is_err());
        assert!(font_family_names(&cmap_bomb_ttf).is_empty());
        let mut reg_cmap = FontRegistry::new();
        assert_eq!(reg_cmap.add_font_bytes(cmap_bomb_ttf.clone()), 0);
        assert_eq!(reg_cmap.add_system_font_bytes("Bomb.ttf", cmap_bomb_ttf), 0);

        // Structured admission record reports outline, color, and embed policy cleanly.
        let rec = admit_font_bytes(&base).expect("bundled Liberation Serif admits cleanly");
        assert_eq!(rec.face_count, 1);
        assert_eq!(rec.outline_kind, FontOutlineKind::TrueType);
        assert_eq!(rec.color_format, FontColorFormat::None);

        // 2-face .ttc sharing glyf/loca/cmap/GSUB where face 1 has truncated post (32 B)
        // or hhea.numberOfHMetrics == 0 must get distinct signatures and be rejected.
        let build_ttc_with_face1_table = |tag: [u8; 4], mut_table: Vec<u8>| -> Vec<u8> {
            let num_tables = u16::from_be_bytes([base[4], base[5]]) as usize;
            let dir_size = 12 + num_tables * 16;
            let ttc_hdr_len = 12 + 2 * 4;
            let payload_start = ttc_hdr_len + 2 * dir_size;
            let shift = (payload_start - dir_size) as u32;
            let mut dir0 = base[..dir_size].to_vec();
            for i in 0..num_tables {
                let o = 12 + 16 * i;
                let orig_off =
                    u32::from_be_bytes([dir0[o + 8], dir0[o + 9], dir0[o + 10], dir0[o + 11]]);
                dir0[o + 8..o + 12].copy_from_slice(&(orig_off + shift).to_be_bytes());
            }
            let mut dir1 = dir0.clone();
            let mut ttc =
                Vec::with_capacity(payload_start + base.len() - dir_size + mut_table.len() + 4);
            ttc.extend_from_slice(b"ttcf");
            ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
            ttc.extend_from_slice(&2u32.to_be_bytes());
            ttc.extend_from_slice(&(ttc_hdr_len as u32).to_be_bytes());
            ttc.extend_from_slice(&((ttc_hdr_len + dir_size) as u32).to_be_bytes());
            let extra_off = (payload_start + base.len() - dir_size) as u32;
            for i in 0..num_tables {
                let o = 12 + 16 * i;
                if dir1[o..o + 4] == tag {
                    dir1[o + 8..o + 12].copy_from_slice(&extra_off.to_be_bytes());
                    dir1[o + 12..o + 16].copy_from_slice(&(mut_table.len() as u32).to_be_bytes());
                    break;
                }
            }
            ttc.extend_from_slice(&dir0);
            ttc.extend_from_slice(&dir1);
            ttc.extend_from_slice(&base[dir_size..]);
            ttc.extend_from_slice(&mut_table);
            ttc
        };
        let orig_post = base_tables
            .iter()
            .find(|(t, _)| t == b"post")
            .map(|(_, b)| b.clone())
            .unwrap();
        let ttc_trunc_post = build_ttc_with_face1_table(*b"post", orig_post[..32].to_vec());
        assert!(
            validate_font_for_typst(&ttc_trunc_post).is_err(),
            "2-face .ttc with truncated post v2.0 on face 1 must be rejected"
        );
        let mut zero_hhea = base_tables
            .iter()
            .find(|(t, _)| t == b"hhea")
            .map(|(_, b)| b.clone())
            .unwrap();
        zero_hhea[34..36].copy_from_slice(&0u16.to_be_bytes());
        let ttc_zero_hhea = build_ttc_with_face1_table(*b"hhea", zero_hhea);
        assert!(
            validate_font_for_typst(&ttc_zero_hhea).is_err(),
            "2-face .ttc with hhea.numberOfHMetrics = 0 on face 1 must be rejected"
        );

        // Duplicate SFNT table tags (1-color CPAL first, 600-color CPAL last + COLR v0
        // referencing paletteIndex 500) must be rejected before read-fonts/krilla can pick the
        // first CPAL and double-panic (SIGABRT).
        let pack_sfnt_preserve_order =
            |ver: [u8; 4], tables: &Vec<([u8; 4], Vec<u8>)>| -> Vec<u8> {
                let n = tables.len() as u16;
                let mut out = Vec::new();
                out.extend_from_slice(&ver);
                out.extend_from_slice(&n.to_be_bytes());
                out.extend_from_slice(&[0u8; 6]);
                let dir_end = 12 + tables.len() * 16;
                let mut off = dir_end;
                let mut data = Vec::new();
                for (tag, body) in tables {
                    out.extend_from_slice(tag);
                    out.extend_from_slice(&0u32.to_be_bytes());
                    out.extend_from_slice(&(off as u32).to_be_bytes());
                    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
                    data.extend_from_slice(body);
                    let pad = (4 - (body.len() % 4)) % 4;
                    data.resize(data.len() + pad, 0);
                    off = dir_end + data.len();
                }
                out.extend_from_slice(&data);
                out
            };
        let build_cpal = |entries: u16| -> Vec<u8> {
            let mut cpal = Vec::with_capacity(14 + usize::from(entries) * 4);
            cpal.extend_from_slice(&0u16.to_be_bytes()); // version 0
            cpal.extend_from_slice(&entries.to_be_bytes()); // numPaletteEntries
            cpal.extend_from_slice(&1u16.to_be_bytes()); // numPalettes = 1
            cpal.extend_from_slice(&entries.to_be_bytes()); // numColorRecords
            cpal.extend_from_slice(&14u32.to_be_bytes()); // colorRecordsArrayOffset = 14
            cpal.extend_from_slice(&0u16.to_be_bytes()); // colorRecordIndices[0] = 0
            for _ in 0..entries {
                cpal.extend_from_slice(&[0x11, 0x22, 0x33, 0xFF]);
            }
            cpal
        };
        let cpal_small = build_cpal(1);
        let cpal_large = build_cpal(600);
        let mut dup_cpal_tables: Vec<([u8; 4], Vec<u8>)> =
            Vec::with_capacity(base_tables.len() + 3);
        dup_cpal_tables.push((*b"CPAL", cpal_small.clone()));
        dup_cpal_tables.extend(base_tables.iter().cloned());
        dup_cpal_tables.push((*b"COLR", build_colr_v0(500)));
        dup_cpal_tables.push((*b"CPAL", cpal_large));
        let dup_cpal_ttf = pack_sfnt_preserve_order(ver, &dup_cpal_tables);
        let dup_err = validate_font_for_typst(&dup_cpal_ttf)
            .expect_err("duplicate CPAL table tags must be rejected");
        assert_eq!(dup_err.code(), FontAdmissionErrorCode::DuplicateTableTag);
        assert!(
            dup_err.to_string().contains("duplicate SFNT table tag"),
            "unexpected duplicate-tag error: {dup_err}"
        );
        let mut reg_dup = FontRegistry::new();
        assert_eq!(
            reg_dup.add_font_bytes(dup_cpal_ttf),
            0,
            "add_font_bytes must reject duplicate SFNT table tags"
        );

        // cmap with excessive encoding records fails fast against operation budget.
        let mut cmap_many = Vec::new();
        cmap_many.extend_from_slice(&0u16.to_be_bytes());
        cmap_many.extend_from_slice(&300u16.to_be_bytes());
        let sub_off = (4 + 300 * 8) as u32;
        for _ in 0..300 {
            cmap_many.extend_from_slice(&3u16.to_be_bytes());
            cmap_many.extend_from_slice(&1u16.to_be_bytes());
            cmap_many.extend_from_slice(&sub_off.to_be_bytes());
        }
        cmap_many.extend_from_slice(&0u16.to_be_bytes()); // format 0
        cmap_many.extend_from_slice(&6u16.to_be_bytes()); // length 6
        cmap_many.extend_from_slice(&0u16.to_be_bytes()); // language
        let mut cmap_many_tables = base_tables.clone();
        replace_or_add(&mut cmap_many_tables, *b"cmap", cmap_many);
        assert_eq!(
            validate_font_for_typst(&pack_sfnt(ver, cmap_many_tables))
                .expect_err("cmap with >256 encoding records must be rejected")
                .code(),
            FontAdmissionErrorCode::InvalidCmap
        );

        // Exponential COLR v1 DAG (depth 20 binary PaintComposite = 2^20 > MAX_COLR_GLYPH_PAINTS)
        // must fail fast in linear time with ColrBudgetExceeded.
        let mut colr_dag = Vec::new();
        let base_list_off = 34u32;
        let paint_start = base_list_off + 10; // 4 (count) + 6 (1 BaseGlyphPaint record)
        colr_dag.extend_from_slice(&1u16.to_be_bytes()); // version 1
        colr_dag.extend_from_slice(&0u16.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&0u16.to_be_bytes());
        colr_dag.extend_from_slice(&base_list_off.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&0u32.to_be_bytes());
        colr_dag.extend_from_slice(&1u32.to_be_bytes());
        colr_dag.extend_from_slice(&1u16.to_be_bytes());
        colr_dag.extend_from_slice(&(paint_start - base_list_off).to_be_bytes());
        // 20 chained PaintComposite (format 32, 8 bytes each) where both source & backdrop point +8.
        for _ in 0..20 {
            colr_dag.push(32); // PaintComposite
            colr_dag.extend_from_slice(&[0, 0, 8]); // source = +8
            colr_dag.push(3); // SrcOver
            colr_dag.extend_from_slice(&[0, 0, 8]); // backdrop = +8
        }
        // Leaf PaintGlyph -> PaintSolid
        colr_dag.push(10);
        colr_dag.extend_from_slice(&[0, 0, 6]);
        colr_dag.extend_from_slice(&1u16.to_be_bytes());
        colr_dag.push(2);
        colr_dag.extend_from_slice(&0u16.to_be_bytes());
        colr_dag.extend_from_slice(&0x4000u16.to_be_bytes());
        let mut fanout_tables = base_tables.clone();
        replace_or_add(&mut fanout_tables, *b"CPAL", cpal_small.clone());
        replace_or_add(&mut fanout_tables, *b"COLR", colr_dag);
        let fanout_err = validate_font_for_typst(&pack_sfnt(ver, fanout_tables))
            .expect_err("exponential COLR v1 DAG must hit per-glyph paint budget");
        assert_eq!(
            fanout_err.code(),
            FontAdmissionErrorCode::ColrBudgetExceeded
        );

        // COLR v1 unclipped fill (PaintSolid without PaintGlyph or ClipBox) must be rejected
        // before krilla's `clips.len() - 1` subtraction underflows and aborts on `Surface::drop`.
        let mut colr_unclipped = Vec::new();
        colr_unclipped.extend_from_slice(&1u16.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u16.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u16.to_be_bytes());
        colr_unclipped.extend_from_slice(&34u32.to_be_bytes()); // baseGlyphListOffset
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&0u32.to_be_bytes());
        colr_unclipped.extend_from_slice(&1u32.to_be_bytes()); // 1 record
        colr_unclipped.extend_from_slice(&1u16.to_be_bytes()); // gid 1
        colr_unclipped.extend_from_slice(&10u32.to_be_bytes()); // rel offset 10
        colr_unclipped.push(2); // PaintSolid with no PaintGlyph / ClipBox
        colr_unclipped.extend_from_slice(&0u16.to_be_bytes());
        colr_unclipped.extend_from_slice(&0x4000u16.to_be_bytes());
        let mut unclipped_tables = base_tables;
        replace_or_add(&mut unclipped_tables, *b"CPAL", cpal_small);
        replace_or_add(&mut unclipped_tables, *b"COLR", colr_unclipped);
        let unclipped_err = validate_font_for_typst(&pack_sfnt(ver, unclipped_tables))
            .expect_err("COLR v1 unclipped fill must be rejected before krilla");
        assert_eq!(
            unclipped_err.code(),
            FontAdmissionErrorCode::UnclippedColrFill
        );
    }
}

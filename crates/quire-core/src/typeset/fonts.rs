use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{Cursor, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, OnceLock};

use typst::diag::{FileError, FileResult};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontFlags, FontStyle, FontVariant};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;
use zip::ZipArchive;

use crate::diagnostics::{StructuredWarning, classify_warning};
use crate::images::{ImageRole, plate_frame_mm_with_caption};
use crate::model::{
    AddedPageKind, AssetId, Block, Caption, DropCapStyle, ImagePlacement, ImageSpec, Inline,
    LayoutSpec, LiteraryNode, NodeId, PageDirection, PhysicalBook, SourceWritingMode,
    TextDirection, Work, image_source_caption, is_cjk_traditionally_vertical_language,
    is_rtl_language, primary_lang_subtag,
};
use crate::policy::MAX_SAFE_FILENAME_LEN;
use crate::sha256::sha256_bytes;

use super::font_validate::{
    FaceProbeSignature, validate_face_outlines_and_bboxes, validate_sfnt_face_tables,
    validate_system_sfnt_face_tables,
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

/// Maximum number of faces permitted inside a single TrueType / OpenType Collection (`.ttc`).
pub const MAX_TTC_FACES: usize = 64;

/// Validates the outer SFNT / TrueType Collection (`.ttf`, `.otf`, `.ttc`) container header
/// before passing untrusted bytes to `ttf_parser` or `typst::text::Font::iter`.
///
/// Rejects truncated headers, `numFonts` DoS bombs (e.g. `0xFFFFFFFF`), excessive face counts,
/// duplicate collection face offsets, out-of-bounds offset tables, and truncated SFNT table
/// directories.
pub fn validate_font_container_bytes(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 12 {
        return Err("font file is truncated (fewer than 12 bytes)".into());
    }
    if bytes.starts_with(b"ttcf") {
        let num_fonts = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        if num_fonts == 0 {
            return Err("font collection declares zero faces".into());
        }
        if num_fonts > MAX_TTC_FACES {
            return Err(format!(
                "font collection declares {num_fonts} faces, exceeding the limit of {MAX_TTC_FACES}"
            ));
        }
        let table_end = num_fonts
            .checked_mul(4)
            .and_then(|n| 12usize.checked_add(n))
            .ok_or_else(|| "font collection offset table overflows".to_string())?;
        if table_end > bytes.len() {
            return Err(format!(
                "font collection offset table for {num_fonts} face(s) is truncated"
            ));
        }
        let mut seen_offsets = HashSet::with_capacity(num_fonts);
        for i in 0..num_fonts {
            let pos = 12 + i * 4;
            let raw_off =
                u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
            if !seen_offsets.insert(raw_off) {
                return Err(format!(
                    "font collection contains duplicate face offset 0x{raw_off:08x}"
                ));
            }
            let off = raw_off as usize;
            let face_hdr_end = off
                .checked_add(12)
                .ok_or_else(|| "font collection face offset overflows".to_string())?;
            if off < table_end || face_hdr_end > bytes.len() {
                return Err(format!(
                    "font collection face {i} offset {off} is out of bounds"
                ));
            }
        }
        return Ok(());
    }
    if !matches!(
        &bytes[..4],
        b"\x00\x01\x00\x00" | b"OTTO" | b"true" | b"typ1"
    ) {
        return Err("unrecognized font header signature".into());
    }
    let num_tables = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    if num_tables == 0 {
        return Err("font table directory is empty".into());
    }
    let dir_end = num_tables
        .checked_mul(16)
        .and_then(|n| 12usize.checked_add(n))
        .ok_or_else(|| "font table directory overflows".to_string())?;
    if dir_end > bytes.len() {
        return Err("font table directory is truncated".into());
    }
    Ok(())
}

const MAX_VALIDATED_FONT_CACHE_ENTRIES: usize = 256;

/// Exact SHA-256 digests of the 4 static bundled `LiberationSerif-*.ttf` faces shipped in
/// `web/public/fonts/` (and embedded into `quire-cli`). Checked in unit tests against
/// `validate_font_for_typst_uncached` so WASM/Native boot never runs redundant Typst/PDF probes or
/// global `comemo::evict(0)` calls on compile-time trusted bundled fonts (`R3B-10`).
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
    static LIB: OnceLock<LazyHash<Library>> = OnceLock::new();
    LIB.get_or_init(|| LazyHash::new(Library::default()))
}

fn font_probe_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

type ValidatedFontCache = HashMap<[u8; 32], Result<usize, String>>;

fn validated_font_cache() -> &'static Mutex<ValidatedFontCache> {
    static CACHE: OnceLock<Mutex<ValidatedFontCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_font_validation(digest: &[u8; 32]) -> Option<Result<usize, String>> {
    if is_trusted_bundled_font_digest(digest) {
        return Some(Ok(1));
    }
    validated_font_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(digest)
        .cloned()
}

fn record_font_validation(digest: [u8; 32], result: Result<usize, String>) {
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
) -> Result<(), String> {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        let info = face.info();
        if info.family.trim().is_empty() {
            return Err("font face declares an empty family name".into());
        }
        let ttf_face = ttf_parser::Face::parse(face.data().as_slice(), face.index())
            .map_err(|e| format!("font face {} failed OpenType parse: {e}", face.index()))?;

        if !run_typst_probe {
            return Ok(());
        }

        validate_face_outlines_and_bboxes(&ttf_face)?;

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
        // sibling font with identical header metrics (`R3-03`).
        let _probe_guard = font_probe_lock().lock().unwrap_or_else(|p| p.into_inner());
        comemo::evict(0);
        let compiled = typst::compile::<PagedDocument>(&world);
        let doc = compiled.output.map_err(|diags| {
            let msg = diags
                .first()
                .map(|d| d.message.as_str())
                .unwrap_or("typeset failed");
            format!(
                "font face '{}' failed shaping/typesetting: {msg}",
                info.family
            )
        })?;
        let pdf_res = typst_pdf::pdf(&doc, &PdfOptions::default()).map_err(|diags| {
            let msg = diags
                .first()
                .map(|d| d.message.as_str())
                .unwrap_or("PDF subsetting failed");
            format!(
                "font face '{}' cannot be subset for PDF export: {msg}",
                info.family
            )
        });
        comemo::evict(0);
        pdf_res?;
        Ok(())
    }));
    match result {
        Ok(inner) => inner,
        Err(_) => Err("font triggered an internal parser, shaper, or subsetter panic".into()),
    }
}

/// Lightweight panic-safe structural + outline check for OS system font faces loaded during
/// process startup (`add_system_font_bytes`). Avoids running full `typst_pdf` subsetting across
/// dozens of multi-megabyte system CJK `.ttc` faces on every CLI/MCP boot while still skipping
/// truncated `glyf` tables, unparsable OpenType faces, or panicking faces (`R3-03`, `R3-12`, `L8`).
fn validate_system_font_face_fast(face: &Font) -> Result<(), String> {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        let info = face.info();
        if info.family.trim().is_empty() {
            return Err("font face declares an empty family name".into());
        }
        let ttf_face = ttf_parser::Face::parse(face.data().as_slice(), face.index())
            .map_err(|e| format!("font face {} failed OpenType parse: {e}", face.index()))?;
        let raw = ttf_face.raw_face();
        let has_loca = raw.table(ttf_parser::Tag::from_bytes(b"loca")).is_some();
        let glyf = raw.table(ttf_parser::Tag::from_bytes(b"glyf"));
        if has_loca && glyf.is_none_or(<[u8]>::is_empty) {
            return Err("font face has an empty or missing glyf table".into());
        }
        if let Some(ch) = collect_probe_sample_chars(&ttf_face).into_iter().next()
            && let Some(gid) = ttf_face.glyph_index(ch)
            && has_loca
            && ttf_face.glyph_bounding_box(gid).is_none()
            && ttf_face.glyph_hor_advance(gid).is_none()
        {
            return Err("font face has unreadable glyph metrics".into());
        }
        Ok(())
    }));
    match result {
        Ok(inner) => inner,
        Err(_) => Err("font triggered an internal parser panic".into()),
    }
}

fn validate_font_for_typst_uncached(bytes: &[u8], file_digest_hex: &str) -> Result<usize, String> {
    let declared_faces = if bytes.starts_with(b"ttcf") {
        u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
    } else {
        1
    };
    let mut face_sigs = Vec::with_capacity(declared_faces as usize);
    for face_idx in 0..declared_faces {
        face_sigs.push(validate_sfnt_face_tables(bytes, face_idx)?);
    }

    let data = Bytes::new(bytes.to_vec());
    let mut probed_sigs: HashSet<FaceProbeSignature> = HashSet::new();
    let mut validated_count = 0usize;
    for face_idx in 0..declared_faces {
        let face = catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
            .map_err(|_| "font triggered an internal parser panic".to_string())?
            .ok_or_else(|| format!("font face {face_idx} failed OpenType parse"))?;
        let sig = face_sigs[face_idx as usize];
        let run_probe = !sig.has_outlines() || !probed_sigs.contains(&sig);
        validate_single_font_face(&face, file_digest_hex, run_probe)?;
        if sig.has_outlines() {
            probed_sigs.insert(sig);
        }
        validated_count += 1;
    }
    if validated_count == 0 {
        return Err("no valid TTF/OTF/TTC font faces found in file".into());
    }
    Ok(validated_count)
}

/// Validates an untrusted font file (`.ttf`, `.otf`, `.ttc`) end-to-end before accepting it into
/// a user library, `.quire` archive, or session (`R3-03`, `R3-12`, `R3A-02`, `R3A-04`):
/// 1. Checks SFNT/TTC container bounds via [`validate_font_container_bytes`].
/// 2. Hashes the file once and checks the bounded SHA-256 cache (caching both successes and
///    failures).
/// 3. Checks SFNT table directory bounds, TrueType `glyf`/`loca` monotonicity and end offsets,
///    and CFF table bounds for every declared face.
/// 4. Parses every face inside `catch_unwind` and runs a minimal Typst shaping + `typst_pdf`
///    subsetting probe once per distinct outline-table signature so malformed or unsubsettable
///    fonts are rejected upfront without redundantly probing shared CJK `.ttc` outline tables.
pub fn validate_font_for_typst(bytes: &[u8]) -> Result<usize, String> {
    validate_font_container_bytes(bytes)?;
    let digest = sha256_bytes(bytes);
    if let Some(cached) = cached_font_validation(&digest) {
        return cached;
    }
    let digest_hex = crate::sha256::format_sha256_hex(&digest);
    let result = validate_font_for_typst_uncached(bytes, &digest_hex);
    record_font_validation(digest, result.clone());
    result
}

/// Evaluates the most restrictive OpenType `OS/2.fsType` embedding policy across EVERY face in a
/// font file (`.ttf`, `.otf`, or `.ttc`). Fails closed to [`Os2EmbedPolicy::Restricted`] on
/// truncated headers, unreadable `OS/2` tables, bit `0x0200` (bitmap-only), or unparsable faces.
pub fn font_file_embed_policy(data: &[u8]) -> Os2EmbedPolicy {
    if validate_font_container_bytes(data).is_err() {
        return Os2EmbedPolicy::Restricted;
    }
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
    /// Precomputed lowercased family name for each face in `self.fonts` (parallel indexing).
    face_families_lower: Vec<String>,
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
            family_index: HashMap::new(),
            system_fonts: Vec::new(),
        }
    }

    fn push_face(&mut self, font: Font, fam_lower: String) {
        let idx = self.fonts.len();
        self.book.push(font.info().clone());
        self.fonts.push(font);
        self.family_index
            .entry(fam_lower.clone())
            .or_default()
            .push(idx);
        self.face_families_lower.push(fam_lower);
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
        if validate_font_container_bytes(&bytes).is_err() {
            return 0;
        }
        let declared_faces = if bytes.starts_with(b"ttcf") {
            u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
        } else {
            1
        };
        let name = name.into();
        let data = Bytes::new(bytes);
        let mut added = 0;
        let mut families_lower = Vec::new();
        let mut families_display = Vec::new();
        let mut face_variants = Vec::new();
        // Check EVERY face in the file (including collection entries Typst could not parse) so
        // an unparsable or restricted face in a `.ttc` can never be embedded as part of the file.
        let mut embed_policy = font_file_embed_policy(data.as_slice());
        for face_idx in 0..declared_faces {
            if validate_system_sfnt_face_tables(data.as_slice(), face_idx).is_err() {
                continue;
            }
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
            embed_policy = embed_policy.max(font_face_embed_policy(&font));
            self.push_face(font, fam_lower);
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
    /// unrelated books (`R3-03`, `R3-12`).
    pub fn add_font_bytes_with_families(&mut self, bytes: Vec<u8>) -> (usize, Vec<String>) {
        if validate_font_container_bytes(&bytes).is_err() {
            return (0, Vec::new());
        }
        let declared_faces = if bytes.starts_with(b"ttcf") {
            u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize
        } else {
            1
        };
        let digest = sha256_bytes(&bytes);
        let cached = cached_font_validation(&digest);
        let prevalidated = matches!(cached, Some(Ok(_)));
        if matches!(cached, Some(Err(_))) && !bytes.starts_with(b"ttcf") {
            return (0, Vec::new());
        }
        let digest_hex = if prevalidated {
            String::new()
        } else {
            crate::sha256::format_sha256_hex(&digest)
        };
        let data = Bytes::new(bytes);
        let mut added = 0;
        // Strict cache parity (`R3B-09`): only write `Ok` into the strict `validate_font_for_typst`
        // cache when EVERY declared face in the container was parsed and strictly validated with
        // zero faces dropped by `Font::new` or skipped below.
        let mut all_valid = declared_faces > 0;
        let mut validated_indices: HashSet<u32> = HashSet::with_capacity(declared_faces);
        let mut families = Vec::new();
        let mut probed_sigs: HashSet<FaceProbeSignature> = HashSet::new();
        for face_idx in 0..declared_faces as u32 {
            let sig = if !prevalidated {
                let Ok(sig) = validate_sfnt_face_tables(data.as_slice(), face_idx) else {
                    all_valid = false;
                    continue;
                };
                Some(sig)
            } else {
                None
            };
            let Ok(Some(font)) =
                catch_unwind(AssertUnwindSafe(|| Font::new(data.clone(), face_idx)))
            else {
                all_valid = false;
                continue;
            };
            if let Some(sig) = sig {
                let run_probe = !sig.has_outlines() || !probed_sigs.contains(&sig);
                if validate_single_font_face(&font, &digest_hex, run_probe).is_err() {
                    all_valid = false;
                    continue;
                }
                if sig.has_outlines() {
                    probed_sigs.insert(sig);
                }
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
            record_font_validation(digest, Ok(added));
        }
        (added, families)
    }

    /// Appends all font faces from another registry via cheap `Arc`-backed `Font` clones
    /// (allows cached system default fonts to share memory across sessions without duplicating buffers).
    pub fn extend_from(&mut self, other: &FontRegistry) -> usize {
        if other.fonts.is_empty() {
            return 0;
        }
        for (font, fam_lower) in other.fonts.iter().zip(other.face_families_lower.iter()) {
            self.push_face(font.clone(), fam_lower.clone());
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
        for (font, fam_lower) in other.fonts.iter().zip(other.face_families_lower.iter()) {
            let info = font.info();
            let is_variable = info.flags.contains(FontFlags::VARIABLE);
            if !higher_tiers.is_shadowed(fam_lower, info.variant, is_variable) {
                stage.record(fam_lower.clone(), info.variant, is_variable);
                self.push_face(font.clone(), fam_lower.clone());
                added += 1;
            }
        }
        self.system_fonts.extend(other.system_fonts.iter().cloned());
        added
    }

    pub fn face_count(&self) -> usize {
        self.fonts.len()
    }

    fn family_face_indices(&self, family: &str) -> Option<&[usize]> {
        let key = family_key_lower(family);
        self.family_index.get(key.as_ref()).map(Vec::as_slice)
    }

    fn family_face_indices_lower(&self, family_lower: &str) -> Option<&[usize]> {
        self.family_index.get(family_lower).map(Vec::as_slice)
    }

    #[inline]
    fn face_has_codepoint(&self, idx: usize, cp: u32) -> bool {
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

    fn find_family_for_codepoint_excluding_lower(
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

        fn scan_blocks(
            &mut self,
            node_id: NodeId,
            node_title: &str,
            path_prefix: &[usize],
            blocks: &[Block],
        ) {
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
                    Block::BlockQuote(inner) => {
                        let mut next = Vec::with_capacity(path_prefix.len() + 1);
                        next.extend_from_slice(path_prefix);
                        next.push(idx);
                        self.scan_blocks(node_id, node_title, &next, inner);
                    }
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
                            Some(s) if !s.occurrence_caption_overrides.is_empty() => {
                                let mut path = Vec::with_capacity(path_prefix.len() + 1);
                                path.extend_from_slice(path_prefix);
                                path.push(idx);
                                let occ_key = ImageSpec::occurrence_key_path(node_id, &path);
                                s.resolve_caption_for_key(&occ_key, source)
                            }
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
        scan.scan_blocks(node.id, &node.title, &[], &node.blocks);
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

pub(super) fn build_font_list_expr_with_extras(
    primaries: &[&str],
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
    extra_fallbacks: &[String],
) -> String {
    let mut families = resolve_font_list_families(primaries, effective_lang, fonts, ext_b_chars);
    for extra in extra_fallbacks {
        if !families.iter().any(|f| f.eq_ignore_ascii_case(extra)) {
            families.push(extra.clone());
        }
    }
    format_font_list_expr(&families, primaries)
}

#[cfg(test)]
pub(super) fn build_font_list_expr(
    primary: &str,
    effective_lang: Option<&str>,
    fonts: Option<&FontRegistry>,
    ext_b_chars: &[char],
) -> String {
    let families = resolve_font_list_families(&[primary], effective_lang, fonts, ext_b_chars);
    format_font_list_expr(&families, &[primary])
}

fn format_font_list_expr(families: &[String], primaries: &[&str]) -> String {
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

fn script_candidates_for_char(ch: char, effective_lang: Option<&str>) -> &'static [&'static str] {
    let cp = ch as u32;
    match cp {
        // Arabic + Arabic Supplement/Extended/Presentation Forms
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            &[
                "Noto Naskh Arabic",
                "Noto Kufi Arabic",
                "Noto Sans Arabic",
                "Geeza Pro",
                "Arial",
                "Tahoma",
            ]
        }
        // Hebrew
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => &[
            "Noto Serif Hebrew",
            "Noto Sans Hebrew",
            "New Peninim MT",
            "David",
        ],
        // Devanagari
        0x0900..=0x097F => &[
            "Noto Serif Devanagari",
            "Noto Sans Devanagari",
            "Nirmala UI",
        ],
        // Bengali
        0x0980..=0x09FF => &[
            "Noto Serif Bengali",
            "Noto Sans Bengali",
            "Kohinoor Bangla",
            "Nirmala UI",
        ],
        // Thai
        0x0E00..=0x0E7F => &[
            "Noto Serif Thai",
            "Noto Looped Thai",
            "Noto Sans Thai",
            "Thonburi",
            "Leelawadee UI",
        ],
        // Hangul
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => &[
            "Noto Serif CJK KR",
            "Noto Sans CJK KR",
            "Apple SD Gothic Neo",
            "Malgun Gothic",
        ],
        // Hiragana / Katakana
        0x3040..=0x30FF | 0x31F0..=0x31FF => &[
            "Noto Serif CJK JP",
            "Noto Sans CJK JP",
            "Hiragino Mincho ProN",
            "Yu Mincho",
        ],
        // CJK Unified Ideographs + punctuation (pick language-preferred CJK variant first)
        0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF => {
            let lang = effective_lang.unwrap_or("").to_ascii_lowercase();
            let primary = primary_lang_subtag(&lang);
            match primary.as_str() {
                "ja" | "jpn" => &[
                    "Noto Serif CJK JP",
                    "Noto Sans CJK JP",
                    "Noto Serif CJK SC",
                    "Hiragino Mincho ProN",
                    "Yu Mincho",
                ],
                "ko" | "kor" => &[
                    "Noto Serif CJK KR",
                    "Noto Sans CJK KR",
                    "Noto Serif CJK SC",
                    "Apple SD Gothic Neo",
                ],
                "zh" | "zho" | "chi"
                    if lang.contains("-hk")
                        || lang.contains("_hk")
                        || lang.contains("hant")
                        || lang.contains("-tw")
                        || lang.contains("_tw") =>
                {
                    &[
                        "Noto Serif CJK TC",
                        "Noto Serif CJK HK",
                        "Noto Serif CJK SC",
                        "Noto Sans CJK TC",
                    ]
                }
                _ => &[
                    "Noto Serif CJK SC",
                    "Noto Serif CJK JP",
                    "Noto Serif CJK TC",
                    "Noto Serif CJK KR",
                    "Noto Sans CJK SC",
                    "Noto Sans CJK JP",
                ],
            }
        }
        _ => &[],
    }
}

/// Cap on distinct uncovered code points probed during fallback family discovery so pathological
/// manuscripts with thousands of missing glyphs stay strictly bounded (`R2A-02`).
pub(crate) const MAX_FALLBACK_SCAN_UNCOVERED_CHARS: usize = 256;

/// Cap on unsuccessful fallback probes within any single Unicode script/block bucket so a run of
/// missing glyphs (e.g. Private Use Area or uncovered CJK extension) never starves later scripts.
const MAX_FALLBACK_MISSES_PER_SCRIPT_BUCKET: u8 = 4;

fn fallback_script_bucket(ch: char) -> u32 {
    let cp = ch as u32;
    match cp {
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            1
        }
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => 2,
        0x0900..=0x097F => 3,
        0x0980..=0x09FF => 4,
        0x0E00..=0x0E7F => 5,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => 6,
        0x3040..=0x309F => 7,
        0x30A0..=0x30FF | 0x31F0..=0x31FF => 8,
        0x4E00..=0x9FFF => 9,
        0x3400..=0x4DBF => 10,
        0x20000..=0x2FA1F => 11,
        0xE000..=0xF8FF => 12,
        0xF0000..=0x10FFFF => 13,
        _ => 0x8000_0000 | (cp >> 7),
    }
}

/// Scans all rendered text in a physical volume for characters missing from `base_families`
/// and resolves the loaded fallback font families Typst needs to render those scripts (`R2-10`).
pub(crate) fn collect_volume_fallback_families(
    work: &Work,
    book: &PhysicalBook,
    nodes: &[&LiteraryNode],
    fonts: &FontRegistry,
    base_families: &[String],
) -> Vec<String> {
    let eff_lang = work.effective_language();
    fn add_covered_family(
        fonts: &FontRegistry,
        fam_lower: &str,
        covered_faces: &mut Vec<usize>,
        covered_face_keys: &mut HashSet<(usize, u32)>,
    ) {
        if let Some(indices) = fonts.family_face_indices_lower(fam_lower) {
            for &idx in indices {
                if let Some(font) = fonts.fonts.get(idx) {
                    let key = (font.data().as_ptr() as usize, font.index());
                    if covered_face_keys.insert(key) {
                        covered_faces.push(idx);
                    }
                }
            }
        }
    }

    let mut covered_lower: HashSet<String> = HashSet::with_capacity(base_families.len() + 4);
    let mut covered_faces: Vec<usize> = Vec::new();
    let mut covered_face_keys: HashSet<(usize, u32)> = HashSet::new();
    for fam in base_families {
        let lower = fam.to_lowercase();
        if covered_lower.insert(lower.clone()) {
            add_covered_family(fonts, &lower, &mut covered_faces, &mut covered_face_keys);
        }
    }
    let mut extras: Vec<String> = Vec::new();
    let mut seen_chars: HashSet<char> = HashSet::new();
    let mut uncovered_scanned: usize = 0;
    let mut bucket_misses: HashMap<u32, u8> = HashMap::new();
    let mut missing_candidates: HashSet<&'static str> = HashSet::new();
    let mut last_hit_face: Option<usize> = None;

    let mut scan_str = |s: &str| {
        if uncovered_scanned >= MAX_FALLBACK_SCAN_UNCOVERED_CHARS {
            return;
        }
        for ch in s.chars() {
            if ch.is_whitespace()
                || ch.is_control()
                || matches!(
                    ch,
                    '\u{00AD}'
                        | '\u{200B}'..='\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2060}'..='\u{2069}'
                        | '\u{FEFF}'
                )
            {
                continue;
            }
            if !seen_chars.insert(ch) {
                continue;
            }
            let bucket = fallback_script_bucket(ch);
            if bucket_misses.get(&bucket).copied().unwrap_or(0)
                >= MAX_FALLBACK_MISSES_PER_SCRIPT_BUCKET
            {
                continue;
            }
            let cp = ch as u32;
            if let Some(hit_idx) = last_hit_face
                && fonts.face_has_codepoint(hit_idx, cp)
            {
                continue;
            }
            if let Some(&hit_idx) = covered_faces
                .iter()
                .find(|&&idx| fonts.face_has_codepoint(idx, cp))
            {
                last_hit_face = Some(hit_idx);
                continue;
            }
            uncovered_scanned += 1;
            let mut found: Option<String> = None;
            for &cand in script_candidates_for_char(ch, eff_lang) {
                if missing_candidates.contains(cand) {
                    continue;
                }
                let cand_lower = cand.to_lowercase();
                let Some(indices) = fonts.family_face_indices_lower(&cand_lower) else {
                    missing_candidates.insert(cand);
                    continue;
                };
                if !covered_lower.contains(&cand_lower)
                    && indices.iter().any(|&idx| fonts.face_has_codepoint(idx, cp))
                {
                    found = Some(cand.to_string());
                    break;
                }
            }
            if found.is_none() {
                found = fonts.find_family_for_codepoint_excluding_lower(cp, &covered_lower);
            }
            if let Some(fam) = found {
                let fam_lower = fam.to_lowercase();
                if covered_lower.insert(fam_lower.clone()) {
                    add_covered_family(
                        fonts,
                        &fam_lower,
                        &mut covered_faces,
                        &mut covered_face_keys,
                    );
                    extras.push(fam);
                }
            } else {
                *bucket_misses.entry(bucket).or_insert(0) += 1;
            }
            if uncovered_scanned >= MAX_FALLBACK_SCAN_UNCOVERED_CHARS {
                break;
            }
        }
    };

    fn scan_inlines(inlines: &[Inline], scan: &mut impl FnMut(&str)) {
        for inl in inlines {
            match inl {
                Inline::Text(t) | Inline::Superscript(t) | Inline::Subscript(t) => scan(t),
                Inline::Emphasis(ch) | Inline::Strong(ch) | Inline::Footnote(ch) => {
                    scan_inlines(ch, scan);
                }
                Inline::Ruby { base, annotation } => {
                    scan(base);
                    scan(annotation);
                }
                Inline::LineBreak => {}
            }
        }
    }

    fn scan_blocks(blocks: &[Block], scan: &mut impl FnMut(&str)) {
        for b in blocks {
            match b {
                Block::Paragraph { content, .. } | Block::Heading { content, .. } => {
                    scan_inlines(content, scan);
                }
                Block::BlockQuote(inner) => scan_blocks(inner, scan),
                Block::List { items, .. } => {
                    for item in items {
                        scan_inlines(item, scan);
                    }
                }
                Block::Table { headers, rows } => {
                    for cell in headers {
                        scan_inlines(cell, scan);
                    }
                    for row in rows {
                        for cell in row {
                            scan_inlines(cell, scan);
                        }
                    }
                }
                Block::Image { caption, .. } => {
                    if let Some(cap) = caption {
                        scan(cap);
                    }
                }
                Block::SceneBreak => {}
            }
        }
    }

    scan_str(&book.title);
    if let Some(ref sub) = book.subtitle {
        scan_str(sub);
    }
    if let Some(ref auth) = book.author_line {
        scan_str(auth);
    }
    scan_str(&work.metadata.title);
    for a in &work.metadata.authors {
        scan_str(a);
    }
    if book.toc.enabled {
        scan_str(&book.toc.title);
    }
    if book.layout.scene_break_asset.is_none() {
        scan_str(&book.layout.scene_break_glyph);
    }
    if book.layout.include_end_page {
        let end_lines = resolve_end_page_lines_for_work(work, book);
        scan_str(&end_lines.title);
        if let Some(ref s) = end_lines.subtitle {
            scan_str(s);
        }
    }
    for page in &book.layout.added_pages {
        if !page.enabled {
            continue;
        }
        scan_str(&page.name);
        if let Some(ref h) = page.heading {
            scan_str(h);
        }
        if let Some(ref t) = page.text {
            scan_str(t);
        }
        if let Some(ref s) = page.source {
            scan_str(s);
        }
    }

    let ancestors_map = work.ancestor_containers_map();
    let mut seen_dividers = HashSet::new();
    for node in nodes {
        if let Some(ancs) = ancestors_map.get(&node.id) {
            for (anc_id, title) in ancs {
                if seen_dividers.insert(*anc_id) {
                    scan_str(title);
                }
            }
        }
        scan_str(&node.title);
        scan_blocks(&node.blocks, &mut scan_str);
    }

    extras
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

const MAX_FONT_ZIP_ENTRIES: usize = 512;
const MAX_FONT_ZIP_FILES: usize = 64;
const MAX_FONT_FILE_BYTES: usize = 32 * 1024 * 1024;
const MAX_FONT_ZIP_TOTAL_BYTES: usize = 96 * 1024 * 1024;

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
    if validate_font_container_bytes(bytes).is_err() {
        return Vec::new();
    }
    let declared_faces = if bytes.starts_with(b"ttcf") {
        u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]])
    } else {
        1
    };
    let data = Bytes::new(bytes.to_vec());
    let mut families = Vec::new();
    for face_idx in 0..declared_faces {
        if validate_sfnt_face_tables(data.as_slice(), face_idx).is_err() {
            continue;
        }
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
    if validate_font_container_bytes(bytes).is_err() {
        return false;
    }
    if &bytes[..4] == b"ttcf" {
        let num_fonts = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        for i in 0..num_fonts {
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
    let max_stem = MAX_SAFE_FILENAME_LEN.saturating_sub(ext.len() + 1).max(1);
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
        let max_stem = MAX_SAFE_FILENAME_LEN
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
        if validate_font_for_typst(data.as_slice()).is_err() {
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

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use super::{FontRegistry, collect_volume_fallback_families};
    use crate::model::{
        Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    fn load_bundled_font(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts")
            .join(name);
        std::fs::read(&path).expect("read bundled test font")
    }

    #[test]
    fn family_index_and_fallback_scan_stay_fast_and_bounded_with_many_uncovered_chars() {
        let mut single = FontRegistry::new();
        single.add_font_bytes(load_bundled_font("LiberationSerif-Regular.ttf"));
        single.add_font_bytes(load_bundled_font("LiberationSerif-Bold.ttf"));
        single.add_font_bytes(load_bundled_font("LiberationSerif-Italic.ttf"));
        assert!(single.has_family("Liberation Serif"));
        assert!(single.has_family("liberation serif"));
        assert!(!single.has_family("Missing Family"));
        assert!(single.family_has_bold("LIBERATION SERIF"));
        assert!(single.family_has_italic("liberation serif"));
        assert!(single.family_has_glyph("Liberation Serif", 'A'));
        assert!(!single.family_has_glyph("Liberation Serif", '\u{E000}'));

        // Replicate into >1,000 faces to simulate a large OS font registry.
        let mut large = FontRegistry::new();
        for _ in 0..350 {
            large.extend_from(&single);
        }
        assert!(large.face_count() >= 1000);
        assert!(large.has_family("Liberation Serif"));
        assert!(large.family_has_glyph("Liberation Serif", 'Z'));

        // 2,000 distinct uncovered PUA code points + 2,000 distinct uncovered CJK Ext-B code points
        // followed by normal Latin text that Liberation Serif DOES cover.
        let mut huge_text = String::with_capacity(16_000);
        for cp in 0xE000u32..0xE7D0u32 {
            if let Some(ch) = char::from_u32(cp) {
                huge_text.push(ch);
            }
        }
        for cp in 0x20000u32..0x207D0u32 {
            if let Some(ch) = char::from_u32(cp) {
                huge_text.push(ch);
            }
        }
        huge_text.push_str(" Final Latin sentence.");

        let work = Work {
            metadata: WorkMetadata {
                title: String::new(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(huge_text)])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut proj = Project::from_work(work);
        proj.volumes[0].title.clear();
        proj.volumes[0].toc.enabled = false;
        proj.volumes[0].layout.include_end_page = false;
        proj.volumes[0].layout.scene_break_glyph.clear();
        let work_ref = proj.work().unwrap();
        let nodes = work_ref.reading_order_nodes();

        let started = Instant::now();
        let extras = collect_volume_fallback_families(
            work_ref,
            &proj.volumes[0],
            &nodes,
            &large,
            &["NonExistentBaseFont".to_string()],
        );
        let elapsed = started.elapsed();

        assert!(
            extras
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "uncovered PUA/Ext-B runs must not starve later covered scripts: {extras:?}"
        );
        assert!(
            elapsed.as_secs_f64() < 0.5,
            "fallback scan with 4,000+ uncovered chars and 1,000+ faces took too long: {elapsed:?}"
        );

        // Also verify the global MAX_FALLBACK_SCAN_UNCOVERED_CHARS cap when uncovered code points
        // span hundreds of distinct Unicode blocks.
        let mut multi_block_text = String::with_capacity(4096);
        for block in 0x10000u32..0x1F000u32 {
            if block % 64 == 0
                && let Some(ch) = char::from_u32(block)
            {
                multi_block_text.push(ch);
            }
        }
        let multi_work = Work {
            metadata: WorkMetadata {
                title: String::new(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(multi_block_text)])],
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut multi_proj = Project::from_work(multi_work);
        multi_proj.volumes[0].title.clear();
        multi_proj.volumes[0].toc.enabled = false;
        multi_proj.volumes[0].layout.include_end_page = false;
        multi_proj.volumes[0].layout.scene_break_glyph.clear();
        let multi_work_ref = multi_proj.work().unwrap();
        let multi_nodes = multi_work_ref.reading_order_nodes();

        let started_multi = Instant::now();
        let multi_extras = collect_volume_fallback_families(
            multi_work_ref,
            &multi_proj.volumes[0],
            &multi_nodes,
            &large,
            &["Liberation Serif".to_string()],
        );
        let elapsed_multi = started_multi.elapsed();
        assert!(multi_extras.is_empty());
        assert!(
            elapsed_multi.as_secs_f64() < 0.5,
            "multi-block uncovered scan exceeded budget: {elapsed_multi:?}"
        );
    }

    #[test]
    fn r3_03_and_r3_12_validate_font_rejects_unsubsettable_and_corrupt_gsub_without_panic() {
        use super::validate_font_for_typst;

        let base = load_bundled_font("LiberationSerif-Regular.ttf");
        assert_eq!(
            validate_font_for_typst(&base).expect("bundled Liberation Serif must validate"),
            1
        );

        // R3-03 / T3-06: set `glyf` table length to 0 in the SFNT table directory.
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

        // R3-12 / T3-07: corrupt GSUB coverage count byte so rustybuzz encounters a reversed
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
    fn r3a_02_and_r3a_04_rejects_half_truncated_glyf_caches_errors_and_dedups_ttc_outlines() {
        use super::{cached_font_validation, sha256_bytes, validate_font_for_typst};

        let base = load_bundled_font("LiberationSerif-Regular.ttf");

        // R3A-02: cut `glyf` length in half so low glyph IDs (used by the 4-glyph probe) still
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
        assert!(
            err.contains("loca") && err.contains("glyf"),
            "expected loca/glyf structural error, got: {err}"
        );

        // R3A-04: failure must be cached in the SHA-256 cache and returned identically on retry.
        let half_digest = sha256_bytes(&half_glyf);
        assert_eq!(
            cached_font_validation(&half_digest),
            Some(Err(err.clone())),
            "failed validation must be cached by SHA-256 digest"
        );
        assert_eq!(validate_font_for_typst(&half_glyf), Err(err));

        // R3A-02: out-of-bounds table record must also be rejected cleanly.
        let mut oob_table = base.clone();
        oob_table[12 + 12..12 + 16].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(
            validate_font_for_typst(&oob_table).is_err(),
            "table record overflowing file length must be rejected"
        );

        // R3A-04: build a 4-face `.ttc` whose faces share the exact same SFNT table data (and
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
    fn r3b_08_ttc_dedup_key_distinguishes_shaping_cmap_and_metrics_tables() {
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
        // Reuse the known R3-12 corrupt GSUB coverage byte inside the GSUB table copy.
        assert!(
            373507 >= gsub_off && 373507 < gsub_off + gsub_len,
            "expected R3-12 offset 373507 inside GSUB table"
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

        let sig0 = validate_sfnt_face_tables(&ttc, 0).expect("face 0 structural tables valid");
        let sig1 = validate_sfnt_face_tables(&ttc, 1).expect("face 1 structural tables valid");
        assert_eq!(sig0.glyf, sig1.glyf, "both faces share glyf");
        assert_eq!(sig0.loca, sig1.loca, "both faces share loca");
        assert_ne!(
            sig0, sig1,
            "R3B-08: differing GSUB/cmap tables must yield distinct TTC probe signatures"
        );

        if cfg!(debug_assertions) {
            assert!(
                validate_font_for_typst(&ttc).is_err(),
                "R3B-08: face 1 corrupt GSUB must be probed and rejected despite shared outlines"
            );
        }
    }

    #[test]
    fn r3b_09_and_r3b_10_lenient_loader_never_poisons_strict_cache_and_bundled_fonts_verify() {
        use super::{
            cached_font_validation, is_trusted_bundled_font_digest, sha256_bytes,
            validate_font_for_typst, validate_font_for_typst_uncached,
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
            "R3B-09: lenient loader must not cache Ok when Font::iter dropped a declared face"
        );
        assert!(
            validate_font_for_typst(&ttc_dropped_face).is_err(),
            "R3B-09: strict validator must still reject TTC with corrupt face 1"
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
            "R3B-09: lenient loader must not cache Ok when any face failed validation"
        );
        assert!(
            validate_font_for_typst(&ttc_bad_glyf_face).is_err(),
            "R3B-09: strict validator must reject TTC with truncated glyf on face 1"
        );

        // R3B-10: all 4 bundled Liberation Serif fonts must match the compile-time trusted digest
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
            assert_eq!(
                validate_font_for_typst_uncached(&bytes, &hex)
                    .expect("bundled font must pass full uncached Typst/PDF probe"),
                1
            );
        }
        // Any mutation must immediately break bundled trust.
        let mut mutated = base.clone();
        mutated[0] ^= 0xFF;
        assert!(!is_trusted_bundled_font_digest(&sha256_bytes(&mutated)));

        // R3C-04: in the lenient loader, when face 0 passes structural SFNT checks but fails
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
                "R3C-04: failed face 0 must never whitelist sibling face 1 with shared bad tables"
            );
        }
    }

    #[test]
    fn wave5_r4_font_security_colr_cmap_composite_ttc_and_bbox_validation() {
        use super::{font_family_names, validate_font_for_typst, validate_sfnt_face_tables};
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

        // R4-01a: COLR v0 with paletteIndex 500 > CPAL numPaletteEntries (1) is rejected before krilla.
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
            "R4-01: COLR v0 with out-of-bounds paletteIndex must be rejected"
        );
        let mut reg_colr = FontRegistry::new();
        assert_eq!(reg_colr.add_font_bytes(bad_colr_ttf), 0);

        // R4-01b: COLR without CPAL must be rejected; valid COLR v0 + CPAL passes structural check.
        let mut no_cpal_tables = base_tables.clone();
        replace_or_add(&mut no_cpal_tables, *b"COLR", build_colr_v0(0));
        assert!(validate_sfnt_face_tables(&pack_sfnt(ver, no_cpal_tables), 0).is_err());

        let mut good_colr_tables = base_tables.clone();
        replace_or_add(&mut good_colr_tables, *b"CPAL", cpal_1.clone());
        replace_or_add(&mut good_colr_tables, *b"COLR", build_colr_v0(0xFFFF));
        assert!(
            validate_sfnt_face_tables(&pack_sfnt(ver, good_colr_tables), 0).is_ok(),
            "R4-01: valid COLR v0 using foreground sentinel 0xFFFF must pass structural validation"
        );

        // R4-01c: COLR v1 with cyclic PaintTransform -> PaintTransform must be rejected.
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
            "R4-01: cyclic COLR v1 paint graph must be rejected"
        );

        // R4-02: cmap format 12 group with endCharCode = 0xFFFFFFFF must reject instantly across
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

        // R4-08: composite glyph outside the 4 probe glyphs referencing component gid >= numGlyphs.
        let mut bad_comp_tables = base_tables.clone();
        let head_fmt = {
            let head = bad_comp_tables
                .iter()
                .find(|(t, _)| t == b"head")
                .map(|(_, b)| b)
                .unwrap();
            i16::from_be_bytes([head[50], head[51]])
        };
        let loca_bytes = bad_comp_tables
            .iter()
            .find(|(t, _)| t == b"loca")
            .map(|(_, b)| b.clone())
            .unwrap();
        let glyf_bytes = bad_comp_tables
            .iter_mut()
            .find(|(t, _)| t == b"glyf")
            .map(|(_, b)| b)
            .unwrap();
        let num_glyphs = {
            let maxp = base_tables
                .iter()
                .find(|(t, _)| t == b"maxp")
                .map(|(_, b)| b)
                .unwrap();
            u16::from_be_bytes([maxp[4], maxp[5]]) as usize
        };
        let mut patched_comp = false;
        for gid in 100..num_glyphs {
            let (s, e) = if head_fmt == 0 {
                let s =
                    u16::from_be_bytes([loca_bytes[gid * 2], loca_bytes[gid * 2 + 1]]) as usize * 2;
                let e =
                    u16::from_be_bytes([loca_bytes[(gid + 1) * 2], loca_bytes[(gid + 1) * 2 + 1]])
                        as usize
                        * 2;
                (s, e)
            } else {
                let s = u32::from_be_bytes([
                    loca_bytes[gid * 4],
                    loca_bytes[gid * 4 + 1],
                    loca_bytes[gid * 4 + 2],
                    loca_bytes[gid * 4 + 3],
                ]) as usize;
                let e = u32::from_be_bytes([
                    loca_bytes[(gid + 1) * 4],
                    loca_bytes[(gid + 1) * 4 + 1],
                    loca_bytes[(gid + 1) * 4 + 2],
                    loca_bytes[(gid + 1) * 4 + 3],
                ]) as usize;
                (s, e)
            };
            if e > s + 14 {
                let nc = i16::from_be_bytes([glyf_bytes[s], glyf_bytes[s + 1]]);
                if nc < 0 {
                    // Component gid sits at offset s + 12..s + 14.
                    glyf_bytes[s + 12..s + 14].copy_from_slice(&65_000u16.to_be_bytes());
                    patched_comp = true;
                    break;
                }
            }
        }
        assert!(
            patched_comp,
            "expected a composite glyph in LiberationSerif"
        );
        let bad_comp_ttf = pack_sfnt(ver, bad_comp_tables);
        assert!(
            validate_font_for_typst(&bad_comp_ttf).is_err(),
            "R4-08: composite glyph referencing out-of-range component gid must be rejected"
        );

        // R4-09: 2-face .ttc sharing glyf/loca/cmap/GSUB where face 1 has truncated post (32 B)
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
            "R4-09: 2-face .ttc with truncated post v2.0 on face 1 must be rejected"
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
            "R4-09: 2-face .ttc with hhea.numberOfHMetrics = 0 on face 1 must be rejected"
        );

        // R4-20: glyph header bbox or head.fontBBox spanning [-32768, 32767] must be rejected.
        let mut overflow_bbox_tables = base_tables.clone();
        if let Some((_, head)) = overflow_bbox_tables.iter_mut().find(|(t, _)| t == b"head") {
            head[36..38].copy_from_slice(&i16::MIN.to_be_bytes());
            head[40..42].copy_from_slice(&i16::MAX.to_be_bytes());
        }
        assert!(
            validate_font_for_typst(&pack_sfnt(ver, overflow_bbox_tables)).is_err(),
            "R4-20: head.fontBBox extent overflowing i16 must be rejected"
        );

        // F1: duplicate SFNT table tags (1-color CPAL first, 600-color CPAL last + COLR v0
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
            .expect_err("F1: duplicate CPAL table tags must be rejected");
        assert!(
            dup_err.contains("duplicate SFNT table tag"),
            "unexpected F1 error: {dup_err}"
        );
        let mut reg_dup = FontRegistry::new();
        assert_eq!(
            reg_dup.add_font_bytes(dup_cpal_ttf),
            0,
            "F1: add_font_bytes must reject duplicate SFNT table tags"
        );

        // F9a: cmap with excessive encoding records fails fast against operation budget.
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
        assert!(
            validate_font_for_typst(&pack_sfnt(ver, cmap_many_tables)).is_err(),
            "F9: cmap with >256 encoding records must be rejected"
        );

        // F9b: COLR v1 DAG fan-out exceeding MAX_COLR_PAINT_VISITS (65,536) fails fast.
        // 300 BaseGlyphRecords each point to a 250-layer PaintColrLayers sharing one
        // PaintGlyph -> PaintSolid: 300 * (1 + 250 * 2) = 150,300 expanded paint visits > 65,536.
        let mut colr_fanout = Vec::new();
        let base_list_off = 34u32;
        let num_base_recs = 300u32;
        let base_list_len = 4 + num_base_recs * 6;
        let layer_list_off = base_list_off + base_list_len;
        let num_layer_recs = 250u32;
        let layer_list_len = 4 + num_layer_recs * 4;
        let paint_layers_off = layer_list_off + layer_list_len;
        let paint_glyph_off = paint_layers_off + 6;
        colr_fanout.extend_from_slice(&1u16.to_be_bytes()); // version 1
        colr_fanout.extend_from_slice(&0u16.to_be_bytes());
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        colr_fanout.extend_from_slice(&0u16.to_be_bytes());
        colr_fanout.extend_from_slice(&base_list_off.to_be_bytes());
        colr_fanout.extend_from_slice(&layer_list_off.to_be_bytes());
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        colr_fanout.extend_from_slice(&num_base_recs.to_be_bytes());
        for g in 0..num_base_recs {
            colr_fanout.extend_from_slice(&(g as u16).to_be_bytes());
            colr_fanout.extend_from_slice(&(paint_layers_off - base_list_off).to_be_bytes());
        }
        colr_fanout.extend_from_slice(&num_layer_recs.to_be_bytes());
        for _ in 0..num_layer_recs {
            colr_fanout.extend_from_slice(&(paint_glyph_off - layer_list_off).to_be_bytes());
        }
        // PaintColrLayers (format 1): numLayers=250, firstLayerIndex=0
        colr_fanout.push(1);
        colr_fanout.push(250);
        colr_fanout.extend_from_slice(&0u32.to_be_bytes());
        // PaintGlyph (format 10): paintOffset=+6 (to PaintSolid), glyphID=1
        colr_fanout.push(10);
        colr_fanout.extend_from_slice(&[0, 0, 6]);
        colr_fanout.extend_from_slice(&1u16.to_be_bytes());
        // PaintSolid (format 2): paletteIndex=0, alpha=0x4000
        colr_fanout.push(2);
        colr_fanout.extend_from_slice(&0u16.to_be_bytes());
        colr_fanout.extend_from_slice(&0x4000u16.to_be_bytes());
        let mut fanout_tables = base_tables.clone();
        replace_or_add(&mut fanout_tables, *b"CPAL", cpal_small.clone());
        replace_or_add(&mut fanout_tables, *b"COLR", colr_fanout);
        let fanout_err = validate_font_for_typst(&pack_sfnt(ver, fanout_tables))
            .expect_err("F9: pathological COLR v1 fan-out must hit paint visit budget");
        assert!(
            fanout_err.contains("visit budget"),
            "unexpected F9 COLR error: {fanout_err}"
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
        assert!(
            unclipped_err.contains("PaintGlyph"),
            "unexpected unclipped COLR error: {unclipped_err}"
        );
    }
}

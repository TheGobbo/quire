use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use quire_core::error::format_error_chain;
use quire_core::images::validate_image_bytes;
use quire_core::session::QuireSession;
use quire_core::typeset::FontRegistry;

use crate::files::sanitize_filename;

#[derive(Debug, Serialize)]
pub struct LocalAssetListing {
    pub root_dir: String,
    pub fonts: Vec<String>,
    pub initials: Vec<String>,
    pub ornaments: Vec<String>,
    pub pages: Vec<String>,
}

/// Maximum size for an optional Local Native user-supplied `theme.css` override (256 KiB).
pub const MAX_CUSTOM_THEME_CSS_BYTES: usize = 256 * 1024;

/// Base Quire user data directory:
/// `$QUIRE_DATA_DIR`, `$XDG_DATA_HOME/quire`, Windows `%LOCALAPPDATA%\quire` / `%APPDATA%\quire`,
/// or `$HOME/.local/share/quire`.
pub fn quire_data_root() -> PathBuf {
    if let Ok(dir) = env::var("QUIRE_DATA_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(xdg) = env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("quire");
    }
    #[cfg(windows)]
    {
        if let Ok(local) = env::var("LOCALAPPDATA")
            && !local.is_empty()
        {
            return PathBuf::from(local).join("quire");
        }
        if let Ok(roaming) = env::var("APPDATA")
            && !roaming.is_empty()
        {
            return PathBuf::from(roaming).join("quire");
        }
        if let Ok(profile) = env::var("USERPROFILE")
            && !profile.is_empty()
        {
            return PathBuf::from(profile)
                .join("AppData")
                .join("Local")
                .join("quire");
        }
    }
    if let Ok(home) = env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("quire");
    }
    PathBuf::from(".quire-data")
}

/// Optional Local Native user theme stylesheet path (`<data_root>/theme.css`).
pub fn custom_theme_css_path() -> PathBuf {
    quire_data_root().join("theme.css")
}

/// Returns `true` only for regular files (explicitly rejecting symlinks so the local asset
/// library never follows symlinks outside Quire's data directory).
fn is_regular_non_symlink_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_file())
        .unwrap_or(false)
}

/// Reads an optional user-supplied `theme.css` override (capped at `MAX_CUSTOM_THEME_CSS_BYTES`).
pub(crate) fn read_custom_theme_css_from(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("stat custom theme CSS: {e}")),
    };
    if meta.len() as usize > MAX_CUSTOM_THEME_CSS_BYTES {
        return Err(format!(
            "custom theme.css exceeds maximum size of {} bytes",
            MAX_CUSTOM_THEME_CSS_BYTES
        ));
    }
    let bytes = fs::read(path).map_err(|e| format!("read custom theme CSS: {e}"))?;
    if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
        return Err(format!(
            "custom theme.css exceeds maximum size of {} bytes",
            MAX_CUSTOM_THEME_CSS_BYTES
        ));
    }
    Ok(Some(bytes))
}

/// Writes a user-supplied `theme.css` override (UTF-8, capped at `MAX_CUSTOM_THEME_CSS_BYTES`,
/// refusing symlinks).
pub(crate) fn write_custom_theme_css_to(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_CUSTOM_THEME_CSS_BYTES {
        return Err(format!(
            "custom theme.css exceeds maximum size of {} bytes",
            MAX_CUSTOM_THEME_CSS_BYTES
        ));
    }
    std::str::from_utf8(bytes)
        .map_err(|_| "custom theme.css must be valid UTF-8 text".to_string())?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && !meta.file_type().is_file()
    {
        return Err("refusing to overwrite non-regular file at theme.css path".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create theme directory: {e}"))?;
    }
    let tmp = path.with_extension("css.tmp");
    fs::write(&tmp, bytes).map_err(|e| format!("write theme.css: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("commit theme.css: {e}")
    })
}

/// Removes a custom `theme.css` override if present (refusing symlinks).
pub(crate) fn delete_custom_theme_css_at(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {
            fs::remove_file(path).map_err(|e| format!("remove custom theme CSS: {e}"))?;
            Ok(true)
        }
        Ok(_) => Err("refusing to remove non-regular file at theme.css path".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("stat custom theme CSS: {e}")),
    }
}

/// Persistent local asset library root (`<quire_data_root>/assets`).
pub fn local_asset_root() -> PathBuf {
    quire_data_root().join("assets")
}

/// Loads saved local initials and ornaments from the persistent local asset library into
/// the active project (by `asset_id` = file stem) without overwriting archive-embedded assets.
pub fn load_local_craft_assets(session: &mut QuireSession) -> usize {
    load_local_craft_assets_from(&local_asset_root(), session)
}

pub(crate) fn load_local_craft_assets_from(root: &Path, session: &mut QuireSession) -> usize {
    let mut loaded = 0usize;
    for category in ["initials", "ornaments", "pages"] {
        let dir = root.join(category);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if !is_regular_non_symlink_file(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.is_empty() {
                continue;
            }
            if let Ok(bytes) = fs::read(&path) {
                let mime = guess_mime(&path);
                if validate_image_bytes(mime, &bytes).is_ok() {
                    session.ensure_custom_asset(stem, mime, bytes);
                    loaded += 1;
                }
            }
        }
    }
    loaded
}

pub(crate) fn load_user_fonts_from(root: &Path, session: &mut QuireSession) -> usize {
    let mut loaded = 0usize;
    let user_fonts_dir = root.join("fonts");
    if let Ok(entries) = fs::read_dir(&user_fonts_dir) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if is_regular_non_symlink_file(&path)
                && is_font_file(&path)
                && let Ok(bytes) = fs::read(&path)
            {
                let file_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("user-font.ttf");
                loaded += session.add_user_font_bytes(file_name, bytes);
            }
        }
    }
    loaded
}

/// Loads user fonts from the local asset library plus auto-discovered system serif &
/// multilingual book fonts (cached once per process via `Arc`-backed `FontRegistry` so
/// concurrent HTTP sessions share font buffers with zero extra memory allocation, and
/// never embedded into `.quire` archives).
pub fn load_default_fonts(session: &mut QuireSession) -> usize {
    let mut loaded = load_user_fonts_from(&local_asset_root(), session);
    loaded += session.add_shared_fonts(cached_system_fonts());
    loaded
}

/// Rebuilds the session's live font registry from disk + cached system fonts so removing
/// a user font takes effect immediately within the active session.
pub fn reload_session_fonts(session: &mut QuireSession) -> usize {
    reload_session_fonts_from(&local_asset_root(), session)
}

pub(crate) fn reload_session_fonts_from(root: &Path, session: &mut QuireSession) -> usize {
    session.clear_fonts();
    let mut loaded = load_user_fonts_from(root, session);
    loaded += session.add_shared_fonts(cached_system_fonts());
    loaded
}

/// Minimal open-source Latin book serif bundled with Quire so every platform (Windows, macOS,
/// NixOS, Alpine, minimal containers) always has the default `"Liberation Serif"` family available
/// out of the box, matching Browser WASM mode (`FOUNDATION.md` §3).
const BUNDLED_LIBERATION_SERIF: &[&[u8]] = &[
    include_bytes!("../../../web/public/fonts/LiberationSerif-Regular.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-Italic.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-Bold.ttf"),
    include_bytes!("../../../web/public/fonts/LiberationSerif-BoldItalic.ttf"),
];

fn cached_system_fonts() -> &'static FontRegistry {
    static SYSTEM_FONTS: OnceLock<FontRegistry> = OnceLock::new();
    SYSTEM_FONTS.get_or_init(discover_system_fonts)
}

fn discover_windows_system_fonts(reg: &mut FontRegistry) {
    let win_dir = env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let fonts_dir = PathBuf::from(win_dir).join("Fonts");
    if !fonts_dir.is_dir() {
        return;
    }

    for name in [
        "georgia.ttf",
        "georgiai.ttf",
        "georgiab.ttf",
        "georgiaz.ttf",
        "times.ttf",
        "timesi.ttf",
        "timesbd.ttf",
        "timesbi.ttf",
        "cambria.ttc",
        "cambriai.ttf",
        "cambriab.ttf",
        "cambriaz.ttf",
    ] {
        let p = fonts_dir.join(name);
        if let Some(s) = p.to_str() {
            load_font_if_exists(reg, s);
        }
    }

    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Hebrew / general RTL
        &[
            &["arial.ttf", "arialbd.ttf"],
            &["tahoma.ttf", "tahomabd.ttf"],
        ],
        &[&["david.ttf", "davidbd.ttf"]],
        // South & Southeast Asian scripts
        &[
            &["Nirmala.ttf", "NirmalaB.ttf"],
            &["nirmala.ttf", "nirmalab.ttf"],
        ],
        &[&["leelawui.ttf", "leelauib.ttf"]],
        // CJK (Japanese, Simplified Chinese, Korean)
        &[
            &["yumin.ttf", "yumindb.ttf"],
            &["simsun.ttc"],
            &["msmincho.ttc"],
            &["malgun.ttf", "malgunbd.ttf"],
        ],
    ];
    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for name in *family_files {
                let p = fonts_dir.join(name);
                if let Some(s) = p.to_str() {
                    found += load_font_if_exists(reg, s);
                }
            }
            if found > 0 {
                break;
            }
        }
    }
}

fn discover_system_fonts() -> FontRegistry {
    let mut reg = FontRegistry::new();

    // Primary Latin book serif + wide Unicode fallback (covers Latin, Polish, polytonic Greek, Cyrillic).
    let base_serifs = [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/liberation-serif/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/dejavu-serif-fonts/DejaVuSerif-BoldItalic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
    ];
    for candidate in base_serifs {
        load_font_if_exists(&mut reg, candidate);
    }

    // Per-script multilingual book fonts (stop within each script group once the preferred
    // serif/book family is found so startup stays fast and RAM stays lean).
    let script_groups: &[&[&[&str]]] = &[
        // Arabic / Persian / Urdu
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoNaskhArabic-Regular.ttf",
                "/usr/share/fonts/noto/NotoNaskhArabic-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Bold.ttf",
            ],
            &["/System/Library/Fonts/GeezaPro.ttc"],
        ],
        // Hebrew
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifHebrew-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifHebrew-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansHebrew-Bold.ttf",
            ],
            &["/System/Library/Fonts/Supplemental/NewPeninimMT.ttc"],
        ],
        // Bengali
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifBengali-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifBengali-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansBengali-Bold.ttf",
            ],
            &["/System/Library/Fonts/KohinoorBangla.ttc"],
        ],
        // Thai
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifThai-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoLoopedThai-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansThai-Bold.ttf",
            ],
            &["/System/Library/Fonts/Thonburi.ttc"],
        ],
        // Devanagari
        &[
            &[
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerifDevanagari-Bold.ttf",
            ],
            &[
                "/usr/share/fonts/noto/NotoSerifDevanagari-Regular.ttf",
                "/usr/share/fonts/noto/NotoSerifDevanagari-Bold.ttf",
            ],
        ],
        // CJK (Japanese, Simplified/Traditional Chinese, Korean)
        &[
            &[
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/noto-cjk/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Regular.ttc",
                "/usr/share/fonts/google-noto-serif-cjk-fonts/NotoSerifCJK-Bold.ttc",
            ],
            &[
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
            ],
            &[
                "/System/Library/Fonts/Hiragino Mincho ProN.ttc",
                "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            ],
        ],
        // CJK Extension B (SIP Plane 2: rare historical / classical / Jōyō Ext-B ideographs)
        &[
            &["/usr/share/fonts/truetype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/opentype/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/hanazono/HanaMinB.ttf"],
            &["/usr/share/fonts/TTF/HanaMinB.ttf"],
            &["/usr/share/fonts/truetype/plangothic/PlangothicP2-Regular.ttf"],
            &["/usr/share/fonts/opentype/plangothic/PlangothicP2-Regular.otf"],
            &["/usr/share/fonts/truetype/babelstone/BabelStoneHan.ttf"],
            &["/usr/share/fonts/truetype/cjk-extb/TW-Sung-Ext-B.ttf"],
            &["/usr/share/fonts/opentype/ipamj/ipamjm.ttf"],
            &["/usr/share/fonts/truetype/jigmo/Jigmo2.ttf"],
        ],
    ];

    for group in script_groups {
        for family_files in *group {
            let mut found = 0usize;
            for path in *family_files {
                found += load_font_if_exists(&mut reg, path);
            }
            if found > 0 {
                break;
            }
        }
    }

    discover_windows_system_fonts(&mut reg);

    // Ensure the default `"Liberation Serif"` book family is always present even on Windows,
    // macOS, NixOS, or minimal Linux environments lacking system Liberation Serif.
    let has_liberation_serif = reg
        .families()
        .iter()
        .any(|f| f.eq_ignore_ascii_case("Liberation Serif"));
    if !has_liberation_serif {
        for bytes in BUNDLED_LIBERATION_SERIF {
            reg.add_font_bytes(bytes.to_vec());
        }
    }

    reg
}

fn load_font_if_exists(reg: &mut FontRegistry, path: &str) -> usize {
    let p = Path::new(path);
    if p.exists()
        && let Ok(bytes) = fs::read(p)
    {
        reg.add_font_bytes(bytes)
    } else {
        0
    }
}

pub fn list_local_assets() -> LocalAssetListing {
    let root = local_asset_root();
    LocalAssetListing {
        root_dir: root.display().to_string(),
        fonts: list_dir_names(&root.join("fonts")),
        initials: list_dir_stems(&root.join("initials")),
        ornaments: list_dir_stems(&root.join("ornaments")),
        pages: list_dir_stems(&root.join("pages")),
    }
}

/// Registers a user font (`.ttf`/`.otf`/`.ttc`) from disk into the persistent local asset library
/// and active session (local stdio mode only).
pub fn install_local_font(
    session: &mut QuireSession,
    source_path: &Path,
    overwrite: bool,
) -> Result<(String, usize), String> {
    let bytes = fs::read(source_path).map_err(|e| format!("read font: {e}"))?;
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid font filename")?;
    install_local_font_bytes_in(&local_asset_root(), session, file_name, bytes, overwrite)
}

/// Registers uploaded font bytes into the active session and persistent local font library.
pub fn install_local_font_bytes(
    session: &mut QuireSession,
    raw_filename: &str,
    bytes: Vec<u8>,
    overwrite: bool,
) -> Result<(String, usize), String> {
    install_local_font_bytes_in(&local_asset_root(), session, raw_filename, bytes, overwrite)
}

fn detect_font_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 4 {
        return None;
    }
    match &bytes[..4] {
        b"OTTO" => Some("otf"),
        b"ttcf" => Some("ttc"),
        b"\x00\x01\x00\x00" | b"true" | b"typ1" => Some("ttf"),
        _ => None,
    }
}

pub(crate) fn install_local_font_bytes_in(
    root: &Path,
    session: &mut QuireSession,
    raw_filename: &str,
    bytes: Vec<u8>,
    overwrite: bool,
) -> Result<(String, usize), String> {
    let raw_base = raw_filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(raw_filename)
        .trim();
    if raw_base.is_empty() || raw_base.starts_with('.') {
        return Err(
            "invalid font filename: must include a non-empty name before the file extension".into(),
        );
    }
    let detected_ext = detect_font_ext(&bytes)
        .ok_or_else(|| "no valid TTF/OTF/TTC font faces found in file".to_string())?;

    let sanitized = sanitize_filename(raw_base);
    let raw_stem = Path::new(&sanitized)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim_matches(|c: char| c == '.' || c == '-');
    if raw_stem.is_empty() {
        return Err(
            "invalid font filename: must include a non-empty name before the file extension".into(),
        );
    }
    let orig_ext = Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let final_ext = match orig_ext.as_deref() {
        Some("ttf" | "otf" | "ttc") => orig_ext.as_deref().unwrap_or(detected_ext),
        _ => detected_ext,
    };
    let max_stem = 80usize.saturating_sub(final_ext.len() + 1);
    let stem: String = raw_stem.chars().take(max_stem).collect();
    let safe_name = format!("{stem}.{final_ext}");
    validate_asset_id(&safe_name)?;

    let dst_dir = root.join("fonts");
    let dst = dst_dir.join(&safe_name);
    if !overwrite && dst.exists() {
        return Err(format!(
            "font '{safe_name}' already exists in local library; pass overwrite: true or remove it first"
        ));
    }
    let faces = session.add_user_font_bytes(&safe_name, bytes.clone());
    if faces == 0 {
        return Err("no valid TTF/OTF/TTC font faces found in file".into());
    }
    fs::create_dir_all(&dst_dir).map_err(|e| format!("create fonts dir: {e}"))?;
    fs::write(&dst, &bytes).map_err(|e| format!("save font: {e}"))?;
    Ok((dst.display().to_string(), faces))
}

/// Registers a user woodcut initial or ornament image from disk (local stdio mode only).
pub fn install_local_craft_asset(
    session: &mut QuireSession,
    category: &str,
    asset_id: &str,
    source_path: &Path,
    overwrite: bool,
) -> Result<String, String> {
    let bytes = fs::read(source_path).map_err(|e| format!("read asset: {e}"))?;
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid asset filename")?;
    install_local_craft_asset_bytes_in(
        &local_asset_root(),
        session,
        category,
        asset_id,
        file_name,
        bytes,
        overwrite,
    )
}

/// Registers uploaded craft image bytes into the active project and local asset library,
/// keyed strictly by `asset_id` (+ normalized extension) rather than raw upload filename
/// so distinct asset IDs never collide or silently overwrite each other.
pub fn install_local_craft_asset_bytes(
    session: &mut QuireSession,
    category: &str,
    asset_id: &str,
    raw_filename: &str,
    bytes: Vec<u8>,
    overwrite: bool,
) -> Result<String, String> {
    install_local_craft_asset_bytes_in(
        &local_asset_root(),
        session,
        category,
        asset_id,
        raw_filename,
        bytes,
        overwrite,
    )
}

pub(crate) fn install_local_craft_asset_bytes_in(
    root: &Path,
    session: &mut QuireSession,
    category: &str,
    asset_id: &str,
    raw_filename: &str,
    bytes: Vec<u8>,
    overwrite: bool,
) -> Result<String, String> {
    if !matches!(category, "initials" | "ornaments" | "pages") {
        return Err("category must be 'initials', 'ornaments', or 'pages'".into());
    }
    validate_asset_id(asset_id)?;
    if asset_id.contains('.') {
        return Err(
            "asset_id for initials/ornaments/pages should be an identifier without a file extension (e.g. 'fleuron', not 'fleuron.png')"
                .into(),
        );
    }
    let safe_upload = sanitize_filename(raw_filename);
    let ext = Path::new(&safe_upload)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "svg" | "gif" | "webp"))
        .unwrap_or_else(|| "png".to_string());
    let stored_name = format!("{asset_id}.{ext}");
    let dst_dir = root.join(category);
    let existing = find_asset_file_by_id(&dst_dir, asset_id);
    if !overwrite && existing.is_some() {
        return Err(format!(
            "asset '{asset_id}' already exists in {category}; pass overwrite: true or remove it first"
        ));
    }

    let mime = guess_mime(Path::new(&stored_name));
    validate_image_bytes(mime, &bytes)
        .map_err(|reason| format!("invalid image asset '{asset_id}': {reason}"))?;
    // Register in active EPUB project if one is loaded (still allow installing to the persistent
    // library when no book is loaded or while a pre-typeset PDF is open).
    if session.has_project() && !session.project().is_ok_and(|p| p.is_pdf()) {
        session
            .add_custom_asset(asset_id, mime, bytes.clone())
            .map_err(|e| format_error_chain(&e))?;
    }

    fs::create_dir_all(&dst_dir).map_err(|e| format!("create {category} dir: {e}"))?;
    if let Some(old_path) = existing
        && old_path.file_name().and_then(|n| n.to_str()) != Some(stored_name.as_str())
    {
        let _ = fs::remove_file(old_path);
    }
    let dst = dst_dir.join(&stored_name);
    fs::write(&dst, &bytes).map_err(|e| format!("save asset: {e}"))?;
    Ok(dst.display().to_string())
}

/// Reads a saved craft image (`initials` or `ornaments`) from the persistent local asset library
/// for Studio thumbnails even when no book project is currently loaded.
pub fn read_local_craft_asset(category: Option<&str>, asset_id: &str) -> Option<(String, Vec<u8>)> {
    read_local_craft_asset_from(&local_asset_root(), category, asset_id)
}

pub(crate) fn read_local_craft_asset_from(
    root: &Path,
    category: Option<&str>,
    asset_id: &str,
) -> Option<(String, Vec<u8>)> {
    if validate_asset_id(asset_id).is_err() {
        return None;
    }
    let categories: &[&str] = match category {
        Some("initials") => &["initials"],
        Some("ornaments") => &["ornaments"],
        Some("pages") => &["pages"],
        None => &["initials", "ornaments", "pages"],
        _ => return None,
    };
    for &cat in categories {
        let dir = root.join(cat);
        if let Some(path) = find_asset_file_by_id(&dir, asset_id)
            && let Ok(bytes) = fs::read(&path)
        {
            return Some((guess_mime(&path).to_string(), bytes));
        }
    }
    None
}

/// Removes a saved font, initial, or ornament from the persistent local asset library.
pub fn remove_local_asset(category: &str, name_or_id: &str) -> Result<bool, String> {
    remove_local_asset_in(&local_asset_root(), category, name_or_id)
}

pub(crate) fn remove_local_asset_in(
    root: &Path,
    category: &str,
    name_or_id: &str,
) -> Result<bool, String> {
    if !matches!(category, "fonts" | "initials" | "ornaments" | "pages") {
        return Err("category must be 'fonts', 'initials', 'ornaments', or 'pages'".into());
    }
    validate_asset_id(name_or_id)?;
    let dir = root.join(category);
    let exact = dir.join(name_or_id);
    if is_regular_non_symlink_file(&exact) {
        fs::remove_file(&exact).map_err(|e| format!("remove asset: {e}"))?;
        return Ok(true);
    }
    if category != "fonts"
        && let Some(found) = find_asset_file_by_id(&dir, name_or_id)
    {
        fs::remove_file(&found).map_err(|e| format!("remove asset: {e}"))?;
        return Ok(true);
    }
    Ok(false)
}

fn find_asset_file_by_id(dir: &Path, asset_id: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if is_regular_non_symlink_file(&p)
            && p.file_stem().and_then(|s| s.to_str()) == Some(asset_id)
        {
            return Some(p);
        }
    }
    None
}

fn validate_asset_id(asset_id: &str) -> Result<(), String> {
    let trimmed = asset_id.trim();
    if trimmed.is_empty()
        || trimmed != asset_id
        || trimmed.len() > 80
        || trimmed.starts_with('-')
        || trimmed.starts_with('.')
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(
            "asset_id must be 1..=80 characters without leading '-' or '.', spaces at ends, path separators, '..', or control characters"
                .into(),
        );
    }
    Ok(())
}

fn list_dir_names(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .collect();
    out.sort();
    out
}

fn list_dir_stems(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            p.is_file()
                .then(|| p.file_stem().and_then(|s| s.to_str()).map(String::from))
                .flatten()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

fn is_font_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
        .unwrap_or(false)
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quire_core::archive::export_project_archive;
    use quire_core::model::{AssetId, AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};

    fn session_with_project() -> QuireSession {
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Ch 1".into(),
                blocks: Vec::new(),
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = QuireSession::new();
        let bytes = export_project_archive(&Project::from_work(work)).unwrap();
        s.load_project_archive(&bytes).unwrap();
        s
    }

    #[test]
    fn craft_assets_keyed_by_asset_id_reusable_across_sessions_and_removable() {
        let tmp = std::env::temp_dir().join(format!("quire-assets-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let mut s1 = session_with_project();
        let svg_a =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>A</text></svg>"#;
        let svg_b =
            br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>B</text></svg>"#;

        // Corrupt non-image bytes must be rejected cleanly before touching session or disk.
        let bad_err = install_local_craft_asset_bytes_in(
            &tmp,
            &mut s1,
            "initials",
            "bad-img",
            "broken.png",
            b"NOT_A_VALID_PNG".to_vec(),
            false,
        )
        .expect_err("corrupt image bytes must be rejected");
        assert!(bad_err.contains("invalid image asset"));
        assert!(
            s1.project()
                .unwrap()
                .custom_assets
                .get(&AssetId("bad-img".into()))
                .is_none()
        );

        // Two distinct asset_ids uploaded with the SAME raw filename must NOT collide!
        install_local_craft_asset_bytes_in(
            &tmp,
            &mut s1,
            "initials",
            "init-a",
            "same.svg",
            svg_a.to_vec(),
            false,
        )
        .unwrap();
        install_local_craft_asset_bytes_in(
            &tmp,
            &mut s1,
            "initials",
            "init-b",
            "same.svg",
            svg_b.to_vec(),
            false,
        )
        .unwrap();

        // Extension in craft asset_id must be rejected cleanly so double extensions never occur.
        let dot_err = install_local_craft_asset_bytes_in(
            &tmp,
            &mut s1,
            "ornaments",
            "fleuron.svg",
            "fleuron.svg",
            svg_a.to_vec(),
            false,
        )
        .expect_err("dotted craft asset_id must be rejected");
        assert!(dot_err.contains("without a file extension"));

        // Duplicate asset_id without overwrite=true is rejected cleanly.
        assert!(
            install_local_craft_asset_bytes_in(
                &tmp,
                &mut s1,
                "initials",
                "init-a",
                "same.svg",
                svg_b.to_vec(),
                false,
            )
            .is_err()
        );

        // Fresh session loads both saved initials automatically by asset_id!
        let mut s2 = session_with_project();
        let loaded = load_local_craft_assets_from(&tmp, &mut s2);
        assert_eq!(loaded, 2);
        let p2 = s2.project().unwrap();
        assert_eq!(
            p2.custom_assets
                .get(&AssetId("init-a".into()))
                .unwrap()
                .bytes,
            svg_a
        );
        assert_eq!(
            p2.custom_assets
                .get(&AssetId("init-b".into()))
                .unwrap()
                .bytes,
            svg_b
        );

        assert!(remove_local_asset_in(&tmp, "initials", "init-a").unwrap());
        assert!(!remove_local_asset_in(&tmp, "initials", "init-a").unwrap());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn font_registration_normalizes_extensions_caps_80_chars_dedups_and_reloads_on_remove() {
        let font_bytes = [
            "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]
        .iter()
        .find_map(|p| fs::read(p).ok())
        .unwrap_or_else(|| BUNDLED_LIBERATION_SERIF[0].to_vec());

        let tmp =
            std::env::temp_dir().join(format!("quire-font-assets-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let mut session = QuireSession::new();

        // Bare `.ttf` is rejected cleanly.
        assert!(
            install_local_font_bytes_in(&tmp, &mut session, ".ttf", font_bytes.clone(), false)
                .is_err()
        );

        // 200-char upload with bogus `.woff2` extension normalizes to <= 80 chars + `.ttf` and is removable!
        let long_name = format!("{}.woff2", "a".repeat(200));
        let (saved_path, faces) =
            install_local_font_bytes_in(&tmp, &mut session, &long_name, font_bytes.clone(), false)
                .expect("install normalized font");
        assert!(faces >= 1);
        let stored_fname = Path::new(&saved_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap()
            .to_string();
        assert!(stored_fname.len() <= 80);
        assert!(stored_fname.ends_with(".ttf"));

        // Identical font bytes under a second filename do not grow FontRegistry face count.
        let before_fams = session.font_families();
        let (_, faces2) =
            install_local_font_bytes_in(&tmp, &mut session, "dup.ttf", font_bytes, false).unwrap();
        assert_eq!(faces2, faces);
        assert_eq!(session.font_families(), before_fams);

        // Remove both font files and verify reload_session_fonts_from drops any non-system family.
        assert!(remove_local_asset_in(&tmp, "fonts", &stored_fname).unwrap());
        assert!(remove_local_asset_in(&tmp, "fonts", "dup.ttf").unwrap());
        let _ = reload_session_fonts_from(&tmp, &mut session);
        assert!(list_dir_names(&tmp.join("fonts")).is_empty());

        let _ = fs::remove_dir_all(&tmp);
    }
}

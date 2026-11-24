use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use quire_core::error::format_error_chain;
use quire_core::session::QuireSession;

use crate::files::sanitize_filename;

#[derive(Debug, Serialize)]
pub struct LocalAssetListing {
    pub root_dir: String,
    pub fonts: Vec<String>,
    pub initials: Vec<String>,
    pub ornaments: Vec<String>,
}

/// Persistent local asset library root (`$XDG_DATA_HOME/quire/assets` or `~/.local/share/quire/assets`).
pub fn local_asset_root() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("quire").join("assets");
    }
    if let Ok(home) = env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("quire")
            .join("assets");
    }
    PathBuf::from(".quire-assets")
}

/// Loads user fonts from the local asset library plus default system serif fonts
/// so `quire` works out of the box without bundling bloated font packs.
pub fn load_default_fonts(session: &mut QuireSession) -> usize {
    let mut loaded = 0usize;

    let user_fonts_dir = local_asset_root().join("fonts");
    if let Ok(entries) = fs::read_dir(&user_fonts_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if is_font_file(&path)
                && let Ok(bytes) = fs::read(&path)
            {
                loaded += session.add_font_bytes(bytes);
            }
        }
    }

    let fallbacks = [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Italic.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold.ttf",
        "/System/Library/Fonts/Supplemental/Georgia Bold Italic.ttf",
    ];
    for candidate in fallbacks {
        let p = Path::new(candidate);
        if p.exists()
            && let Ok(bytes) = fs::read(p)
        {
            loaded += session.add_font_bytes(bytes);
        }
    }

    loaded
}

pub fn list_local_assets() -> LocalAssetListing {
    let root = local_asset_root();
    LocalAssetListing {
        root_dir: root.display().to_string(),
        fonts: list_dir_names(&root.join("fonts")),
        initials: list_dir_names(&root.join("initials")),
        ornaments: list_dir_names(&root.join("ornaments")),
    }
}

/// Registers a user font (`.ttf`/`.otf`/`.ttc`) from disk into the persistent local asset library
/// and active session (local stdio mode only).
pub fn install_local_font(
    session: &mut QuireSession,
    source_path: &Path,
) -> Result<(String, usize), String> {
    let bytes = fs::read(source_path).map_err(|e| format!("read font: {e}"))?;
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid font filename")?;
    install_local_font_bytes(session, file_name, bytes)
}

/// Registers uploaded font bytes into the active session and persistent local font library.
pub fn install_local_font_bytes(
    session: &mut QuireSession,
    raw_filename: &str,
    bytes: Vec<u8>,
) -> Result<(String, usize), String> {
    let faces = session.add_font_bytes(bytes.clone());
    if faces == 0 {
        return Err("no valid TTF/OTF/TTC font faces found in file".into());
    }
    let safe_name = sanitize_filename(raw_filename);
    let dst_dir = local_asset_root().join("fonts");
    fs::create_dir_all(&dst_dir).map_err(|e| format!("create fonts dir: {e}"))?;
    let dst = dst_dir.join(&safe_name);
    fs::write(&dst, &bytes).map_err(|e| format!("save font: {e}"))?;
    Ok((dst.display().to_string(), faces))
}

/// Registers a user woodcut initial or ornament image from disk (local stdio mode only).
pub fn install_local_craft_asset(
    session: &mut QuireSession,
    category: &str,
    asset_id: &str,
    source_path: &Path,
) -> Result<String, String> {
    let bytes = fs::read(source_path).map_err(|e| format!("read asset: {e}"))?;
    let file_name = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid asset filename")?;
    install_local_craft_asset_bytes(session, category, asset_id, file_name, bytes)
}

/// Registers uploaded craft image bytes into the active project and local asset library.
pub fn install_local_craft_asset_bytes(
    session: &mut QuireSession,
    category: &str,
    asset_id: &str,
    raw_filename: &str,
    bytes: Vec<u8>,
) -> Result<String, String> {
    if !matches!(category, "initials" | "ornaments") {
        return Err("category must be 'initials' or 'ornaments'".into());
    }
    validate_asset_id(asset_id)?;
    let safe_name = sanitize_filename(raw_filename);
    let mime = guess_mime(Path::new(&safe_name));
    session
        .add_custom_asset(asset_id, mime, bytes.clone())
        .map_err(|e| format_error_chain(&e))?;

    let dst_dir = local_asset_root().join(category);
    fs::create_dir_all(&dst_dir).map_err(|e| format!("create {category} dir: {e}"))?;
    let dst = dst_dir.join(&safe_name);
    fs::write(&dst, &bytes).map_err(|e| format!("save asset: {e}"))?;
    Ok(dst.display().to_string())
}

fn validate_asset_id(asset_id: &str) -> Result<(), String> {
    let trimmed = asset_id.trim();
    if trimmed.is_empty()
        || trimmed != asset_id
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(
            "asset_id must be a non-empty identifier without leading/trailing spaces, path separators, '..', or control characters"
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

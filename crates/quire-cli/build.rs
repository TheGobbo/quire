use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dist_dir = manifest_dir.join("../../web/dist");
    println!("cargo:rerun-if-changed={}", dist_dir.display());

    let mut files: Vec<(String, PathBuf, NativeAsset)> = Vec::new();
    if dist_dir.is_dir() {
        collect_files(&dist_dir, &dist_dir, &mut files);
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let gen_path = out_dir.join("embedded_ui_gen.rs");
    let mut out = fs::File::create(&gen_path).expect("create embedded_ui_gen.rs");

    writeln!(
        out,
        "pub struct EmbeddedAsset {{\n\
         \x20   pub path: &'static str,\n\
         \x20   pub content_type: &'static str,\n\
         \x20   pub bytes: &'static [u8],\n\
         }}\n\n\
         pub static ASSETS: &[EmbeddedAsset] = &["
    )
    .expect("write header");

    for (url_path, abs_path, source) in &files {
        let mime = guess_mime(abs_path);
        let bytes = match source {
            NativeAsset::Engine(name) => format!("crate::assets::system_fonts::{name}"),
            _ => {
                let path_str = abs_path
                    .canonicalize()
                    .unwrap_or_else(|_| abs_path.clone())
                    .to_string_lossy()
                    .into_owned();
                format!("include_bytes!({path_str:?})")
            }
        };
        writeln!(
            out,
            "    EmbeddedAsset {{ path: {url_path:?}, content_type: {mime:?}, bytes: {bytes} }},"
        )
        .expect("write asset entry");
    }

    writeln!(out, "];").expect("write footer");
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf, NativeAsset)>) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            if let Ok(rel) = path.strip_prefix(root) {
                let rel_slash = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                let source = native_asset(&rel_slash);
                if source == NativeAsset::Skip {
                    continue;
                }
                out.push((format!("/{rel_slash}"), path, source));
            }
        }
    }
}

/// Where the native binary takes the bytes of one `web/dist` file it serves.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NativeAsset {
    /// Embedded from `web/dist`.
    Dist,
    /// The engine's copy, the named static in `src/assets/system_fonts.rs`, so the bytes are
    /// embedded once.
    Engine(&'static str),
    /// Not served by the native binary.
    Skip,
}

/// Faces of `web/public/fonts` the engine already embeds (`src/assets/system_fonts.rs`).
const ENGINE_FONTS: &[(&str, &str)] = &[
    (
        "fonts/LiberationSerif-Regular.ttf",
        "LIBERATION_SERIF_REGULAR",
    ),
    (
        "fonts/LiberationSerif-Italic.ttf",
        "LIBERATION_SERIF_ITALIC",
    ),
    ("fonts/LiberationSerif-Bold.ttf", "LIBERATION_SERIF_BOLD"),
    (
        "fonts/LiberationSerif-BoldItalic.ttf",
        "LIBERATION_SERIF_BOLD_ITALIC",
    ),
];

/// How the native binary serves `rel_slash`, a path under `web/dist`. The Studio's own fonts
/// (`web/src/styles/fonts.css` loads every face under `fonts/`) and their licences are served, the
/// Liberation Serif faces from the engine's copy (`tests/native_ui_fonts.rs` checks every face
/// `fonts.css` names).
pub(crate) fn native_asset(rel_slash: &str) -> NativeAsset {
    if let Some((_, name)) = ENGINE_FONTS.iter().find(|(path, _)| *path == rel_slash) {
        return NativeAsset::Engine(name);
    }
    if should_skip_native_embed(rel_slash) {
        return NativeAsset::Skip;
    }
    NativeAsset::Dist
}

/// Browser-only files the native binary leaves out. Local Native Mode calls the in-process Rust
/// engine directly. It still needs the PDF preview's WASM image decoders. The marketing
/// landing page is web-only too: `index.html`, its localized copies (`pt-br/index.html`,
/// `es/index.html`, `fr/index.html`, `de/index.html`), the locale script they load, and its
/// screenshots. `sw.js` is never registered natively, and a baked-in `release.json` would go stale:
/// the native `/download` view fetches the live one.
fn should_skip_native_embed(rel_slash: &str) -> bool {
    (rel_slash.starts_with("assets/quire_wasm_bg") && rel_slash.ends_with(".wasm"))
        || rel_slash.starts_with("screenshots/")
        || rel_slash.starts_with("dictionaries/")
        || rel_slash.contains("quire.worker")
        || rel_slash.ends_with("/index.html")
        || WEB_ONLY_FILES.contains(&rel_slash)
}

/// The web-only files `should_skip_native_embed` names exactly, as paths under `web/dist`.
pub(crate) const WEB_ONLY_FILES: &[&str] = &[
    "index.html",
    "landing-locale.js",
    "404.html",
    "404-locale.js",
    "og-image.jpg",
    "robots.txt",
    "sitemap.xml",
    "_headers",
    "_redirects",
    "release.json",
    "sw.js",
];

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "webmanifest") => "application/json; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        Some("mp3") => "audio/mpeg",
        // Tutorial sample book (`web/public/samples/*.epub`), fetched by the Studio's Tutorial Mode.
        Some("epub") => "application/epub+zip",
        _ => "application/octet-stream",
    }
}

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dist_dir = manifest_dir.join("../../web/dist");
    println!("cargo:rerun-if-changed={}", dist_dir.display());

    let mut files: Vec<(String, PathBuf)> = Vec::new();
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

    for (url_path, abs_path) in &files {
        let mime = guess_mime(abs_path);
        let path_str = abs_path
            .canonicalize()
            .unwrap_or_else(|_| abs_path.clone())
            .to_string_lossy()
            .into_owned();
        writeln!(
            out,
            "    EmbeddedAsset {{ path: {url_path:?}, content_type: {mime:?}, bytes: include_bytes!({path_str:?}) }},"
        )
        .expect("write asset entry");
    }

    writeln!(out, "];").expect("write footer");
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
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
                if should_skip_native_embed(&rel_slash) {
                    continue;
                }
                out.push((format!("/{rel_slash}"), path));
            }
        }
    }
}

/// Skip Browser-WASM-only artifacts when embedding the Studio UI inside the native Rust binary.
/// Local Native Mode calls the in-process Rust engine directly and uses system/local fonts, so
/// shipping the Browser WASM module + static browser fonts inside `quire` would be pure dead weight.
/// The marketing landing page is web-only too: `index.html`, its localized copies
/// (`pt-br/index.html`, `es/index.html`, `fr/index.html`, `de/index.html`), and the locale script
/// they load. `sw.js` is never registered natively, and a baked-in `release.json` would go stale:
/// the native `/download` view fetches the live one.
fn should_skip_native_embed(rel_slash: &str) -> bool {
    rel_slash.ends_with(".wasm")
        || rel_slash.starts_with("fonts/")
        || rel_slash.starts_with("screenshots/")
        || rel_slash.contains("quire.worker")
        || rel_slash == "index.html"
        || rel_slash.ends_with("/index.html")
        || rel_slash == "landing-locale.js"
        || rel_slash == "404.html"
        || rel_slash == "404-locale.js"
        || rel_slash == "og-image.png"
        || rel_slash == "robots.txt"
        || rel_slash == "sitemap.xml"
        || rel_slash == "_headers"
        || rel_slash == "_redirects"
        || rel_slash == "release.json"
        || rel_slash == "sw.js"
}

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

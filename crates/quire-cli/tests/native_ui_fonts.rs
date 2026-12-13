//! Every face the Studio's stylesheet loads is served by the native binary. `web/src/styles/fonts.css`
//! names each face by URL (`/fonts/...`); the native binary serves only what `build.rs` lets into its
//! embedded UI, so a face the rules leave out is a 404 and a console error in Local Native Studio.

#[path = "../build.rs"]
#[allow(dead_code)]
mod build_script;

use std::fs;
use std::path::{Path, PathBuf};

use build_script::{NativeAsset, native_asset};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `/fonts/...` URLs `fonts.css` loads, in order, without the leading slash.
fn stylesheet_fonts() -> Vec<String> {
    let css =
        fs::read_to_string(repo_root().join("web/src/styles/fonts.css")).expect("read fonts.css");
    let mut fonts = Vec::new();
    let mut rest = css.as_str();
    while let Some(start) = rest.find("url(") {
        rest = &rest[start + 4..];
        let end = rest.find(')').expect("url( is closed");
        let url = rest[..end].trim().trim_matches(|c| c == '\'' || c == '"');
        if let Some(path) = url.strip_prefix("/fonts/") {
            fonts.push(format!("fonts/{path}"));
        }
        rest = &rest[end..];
    }
    fonts
}

#[test]
fn the_native_binary_serves_every_face_the_studio_stylesheet_loads() {
    let fonts = stylesheet_fonts();
    assert!(!fonts.is_empty(), "fonts.css names no /fonts/ face");
    for font in &fonts {
        // web/dist/fonts is a copy of web/public/fonts, which is what build.rs embeds.
        assert!(
            repo_root().join("web/public").join(font).is_file(),
            "fonts.css loads /{font}, which is not in web/public"
        );
        assert_ne!(
            native_asset(font),
            NativeAsset::Skip,
            "fonts.css loads /{font}, but build.rs leaves it out of the native binary"
        );
    }
}

#[test]
fn a_face_served_from_the_engine_is_the_file_the_engine_embeds() {
    let engine = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assets/system_fonts.rs"),
    )
    .expect("read system_fonts.rs");
    let mut shared = 0;
    for font in stylesheet_fonts() {
        let NativeAsset::Engine(name) = native_asset(&font) else {
            continue;
        };
        shared += 1;
        let start = engine
            .find(&format!("static {name}:"))
            .unwrap_or_else(|| panic!("system_fonts.rs has no static {name} for /{font}"));
        let item = &engine[start..start + engine[start..].find(';').expect("static ends")];
        assert!(
            item.contains(&format!("web/public/{font}\"")),
            "/{font} is served from {name}, which embeds another file: {item}"
        );
    }
    assert!(shared > 0, "no face is served from the engine's copy");
}

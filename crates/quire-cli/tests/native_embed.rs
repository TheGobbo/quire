//! The native binary leaves the web-only files out of its embedded Studio by exact path, so each
//! path must name a file the web build ships. A renamed file would otherwise be embedded again
//! without notice, and the stale name would skip nothing.

#[path = "../build.rs"]
#[allow(dead_code)]
mod build_script;

use std::path::Path;

use build_script::{NativeAsset, WEB_ONLY_FILES, native_asset};

#[test]
fn every_file_the_native_binary_skips_by_name_is_a_file_the_web_build_ships() {
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web");
    for file in WEB_ONLY_FILES {
        // web/dist holds web/public as is, plus the pages Vite builds from web/*.html.
        assert!(
            web.join("public").join(file).is_file() || web.join(file).is_file(),
            "build.rs skips {file}, which neither web/public nor web/ holds"
        );
        assert_eq!(
            native_asset(file),
            NativeAsset::Skip,
            "build.rs embeds {file}"
        );
    }
    assert_eq!(
        native_asset("dictionaries/manifest.json"),
        NativeAsset::Skip,
        "build.rs must leave on-demand dictionaries out of the native binary"
    );
    assert_eq!(
        native_asset("dictionaries/en-US.zip"),
        NativeAsset::Skip,
        "build.rs must leave on-demand dictionary archives out of the native binary"
    );
}

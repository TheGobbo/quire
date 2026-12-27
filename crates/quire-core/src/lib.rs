pub mod archive;
pub mod batch_zip;
pub mod command;
pub mod diagnostics;
pub mod edit;
pub mod error;
pub mod export;
pub mod images;
pub mod importer;
pub mod impose;
pub mod json_strict;
pub mod library_rules;
pub mod model;
mod pattern;
pub mod pdf;
pub mod policy;
pub mod replace_plan;
pub mod session;
pub mod sha256;
pub mod spell;
pub mod structure;
mod svg_images;
#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
mod text_health;
pub mod trace;
pub mod typeset;
mod warning_classify;

pub use images::sanitize_mime_type;
pub use typeset::{
    ExtractedFontFile, FontZipExtraction, extract_fonts_from_zip, font_family_names,
    has_sfnt_fvar_table, is_zip_bytes,
};

/// Lowercase ASCII slug collapsed to single `-` separators and capped at `max_len` bytes.
pub fn slugify_ascii(raw: &str, max_len: usize) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= max_len {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

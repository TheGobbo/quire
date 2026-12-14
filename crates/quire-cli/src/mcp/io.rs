use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use quire_core::model::LayoutSpec;

use crate::files::MAX_FILE_BYTES;

use super::args::FileInputArg;
use super::{HttpContext, McpServer, McpToolError};

impl FileInputArg {
    pub(super) fn resolve_bytes(
        &self,
        http_ctx: Option<&HttpContext>,
        default_filename: &str,
    ) -> Result<(String, Vec<u8>), McpToolError> {
        resolve_input_bytes(
            self.path.as_deref(),
            self.upload_id.as_deref(),
            self.base64_data.as_deref(),
            self.filename.as_deref(),
            http_ctx,
            default_filename,
        )
    }

    pub(super) fn resolve_bytes_opt(
        &self,
        http_ctx: Option<&HttpContext>,
        default_filename: Option<&str>,
    ) -> Result<(Option<String>, Vec<u8>), McpToolError> {
        resolve_input_bytes_opt(
            self.path.as_deref(),
            self.upload_id.as_deref(),
            self.base64_data.as_deref(),
            self.filename.as_deref(),
            http_ctx,
            default_filename,
        )
    }
}

/// Validates a local `output_path` against the active transport: always forbidden over HTTP,
/// never empty or whitespace-only, and required over stdio when `required_in_stdio` is true.
pub(super) fn resolve_output_path<'a>(
    output_path: Option<&'a str>,
    http_ctx: Option<&HttpContext>,
    required_in_stdio: bool,
    http_hint: &str,
) -> Result<Option<&'a str>, McpToolError> {
    if output_path.is_some() && http_ctx.is_some() {
        return Err(McpToolError::invalid_input(format!(
            "server filesystem 'output_path' is disabled over HTTP; {http_hint}"
        )));
    }
    if let Some(path) = output_path {
        if path.trim().is_empty() {
            return Err(McpToolError::invalid_input("output_path must not be empty"));
        }
        return Ok(Some(path));
    }
    if required_in_stdio && http_ctx.is_none() {
        return Err(McpToolError::invalid_input(
            "output_path is required in stdio mode",
        ));
    }
    Ok(None)
}

/// Creates parent directories as needed and writes `bytes` to `path`.
pub(super) fn write_output_file(path: &str, bytes: &[u8]) -> Result<(), McpToolError> {
    ensure_parent_dir(path)?;
    fs::write(path, bytes).map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))
}

impl McpServer {
    pub(super) fn volume_download_slug(&self, volume_id: u32, suffix: &str) -> String {
        let title = self
            .session
            .project()
            .ok()
            .and_then(|p| {
                p.volumes
                    .iter()
                    .find(|v| v.id == volume_id)
                    .map(|v| {
                        if let Some(sub) = &v.subtitle
                            && !sub.trim().is_empty()
                        {
                            format!("{}-{}", v.title, sub)
                        } else {
                            v.title.clone()
                        }
                    })
                    .or_else(|| Some(p.title().to_string()))
            })
            .unwrap_or_else(|| format!("book-{volume_id}"));
        slug_download_name(&title, suffix)
    }

    pub(super) fn project_download_slug(&self, suffix: &str) -> String {
        let title = self
            .session
            .project()
            .ok()
            .map(|p| p.title())
            .unwrap_or("project");
        slug_download_name(title, suffix)
    }
}

/// Resolves binary input from exactly one of `upload_id` (HTTP `POST /api/upload`),
/// `base64_data`, or a server `path` (stdio only).
pub(super) fn resolve_input_bytes(
    path: Option<&str>,
    upload_id: Option<&str>,
    base64_data: Option<&str>,
    filename: Option<&str>,
    http_ctx: Option<&HttpContext>,
    default_filename: &str,
) -> Result<(String, Vec<u8>), McpToolError> {
    let (fname_opt, bytes) = resolve_input_bytes_opt(
        path,
        upload_id,
        base64_data,
        filename,
        http_ctx,
        Some(default_filename),
    )?;
    Ok((
        fname_opt.unwrap_or_else(|| default_filename.to_string()),
        bytes,
    ))
}

pub(super) fn resolve_input_bytes_opt(
    path: Option<&str>,
    upload_id: Option<&str>,
    base64_data: Option<&str>,
    filename: Option<&str>,
    http_ctx: Option<&HttpContext>,
    default_filename: Option<&str>,
) -> Result<(Option<String>, Vec<u8>), McpToolError> {
    let filename_override = filename.map(str::trim).filter(|s| !s.is_empty());

    // An HTTP client never names a server filesystem path, whatever else it sent with it.
    if path.is_some()
        && let Some(ctx) = http_ctx
    {
        let hint = default_filename.unwrap_or("<filename>");
        return Err(McpToolError::invalid_input(format!(
            "server filesystem 'path' is disabled over HTTP for security. Upload your file via `POST {}/api/upload?filename={hint}` and pass the returned `upload_id`, or pass `base64_data`.",
            ctx.base_url
        )));
    }

    let supplied: Vec<&str> = [
        ("path", path.is_some()),
        ("upload_id", upload_id.is_some()),
        ("base64_data", base64_data.is_some()),
    ]
    .iter()
    .filter_map(|(name, given)| given.then_some(*name))
    .collect();
    if supplied.len() > 1 {
        return Err(McpToolError::invalid_input(format!(
            "conflicting input sources ({}); pass exactly one",
            supplied.join(", ")
        )));
    }

    if let Some(upload_id) = upload_id {
        let ctx = http_ctx.ok_or_else(|| {
            McpToolError::invalid_input(
                "upload_id is only available when connected via HTTP (`quire serve`)",
            )
        })?;
        let (entry, bytes) = ctx
            .files
            .read_bytes_for_session(upload_id, &ctx.session_id)?;
        let fname = filename_override
            .map(ToString::to_string)
            .unwrap_or(entry.filename);
        return Ok((Some(fname), bytes));
    }

    if let Some(b64) = base64_data {
        let trimmed = b64.trim();
        if trimmed.is_empty() {
            return Err(McpToolError::invalid_input("base64_data must not be empty"));
        }
        if trimmed
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"data:"))
        {
            return Err(McpToolError::invalid_input(
                "base64_data must be raw base64 bytes (strip any 'data:...;base64,' URI prefix)",
            ));
        }
        let bytes = decode_base64(trimmed).map_err(McpToolError::invalid_input)?;
        if bytes.is_empty() {
            return Err(McpToolError::invalid_input(
                "base64_data decoded to 0 bytes",
            ));
        }
        let fname = filename_override
            .or(default_filename)
            .map(ToString::to_string);
        return Ok((fname, bytes));
    }

    if let Some(path) = path {
        let bytes = read_path_capped(path, MAX_FILE_BYTES)?;
        let fname = filename_override.unwrap_or(path).to_string();
        return Ok((Some(fname), bytes));
    }

    if http_ctx.is_some() {
        Err(McpToolError::invalid_input(
            "provide 'upload_id' (from POST /api/upload) or 'base64_data' (+ optional 'filename')",
        ))
    } else {
        Err(McpToolError::invalid_input(
            "provide one of: 'path' (local file path) or 'base64_data' (+ optional 'filename')",
        ))
    }
}

/// Reads a stdio `path` input. A file over `max_bytes` (the HTTP upload cap) is refused from
/// its metadata before any read, and the read itself is bounded in case the file grows.
fn read_path_capped(path: &str, max_bytes: usize) -> Result<Vec<u8>, McpToolError> {
    let too_large = || {
        McpToolError::invalid_input(format!(
            "'{path}' exceeds the {} MiB input limit",
            max_bytes / (1024 * 1024)
        ))
    };
    let file = File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            McpToolError::invalid_input(format!("read '{path}': {e}"))
        } else {
            McpToolError::io_error(format!("read '{path}': {e}"))
        }
    })?;
    let len = file
        .metadata()
        .map_err(|e| McpToolError::io_error(format!("read '{path}': {e}")))?
        .len();
    if len > max_bytes as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| McpToolError::io_error(format!("read '{path}': {e}")))?;
    if bytes.len() > max_bytes {
        return Err(too_large());
    }
    Ok(bytes)
}

pub(super) fn guess_image_mime_from_filename(filename: &str) -> Option<&'static str> {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

pub(super) fn slug_download_name(title: &str, suffix: &str) -> String {
    use unicode_normalization::UnicodeNormalization;

    // Mirrors `web/src/state/store/helpers.ts` (`slugFile`): preserve Unicode letters/digits
    // after NFKC + lowercase folding while stripping bidi/line-separator format characters,
    // separators, quotes, control chars, and Windows-forbidden characters so Native and
    // Browser WASM produce identical download names for non-Latin book titles (`R2-21`, `R2A-12`).
    let mut slug = String::new();
    let mut last_dash = false;
    let mut chars_written = 0usize;
    for ch in title.nfkc().flat_map(char::to_lowercase) {
        if crate::files::is_unsafe_filename_format_char(ch) {
            continue;
        }
        if ch.is_alphabetic() || ch.is_numeric() {
            if chars_written >= 48 {
                break;
            }
            slug.push(ch);
            chars_written += 1;
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            if chars_written >= 48 {
                break;
            }
            slug.push('-');
            chars_written += 1;
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    let clean_suffix: Cow<'_, str> = if suffix
        .chars()
        .any(crate::files::is_unsafe_filename_format_char)
    {
        Cow::Owned(
            suffix
                .chars()
                .filter(|&c| !crate::files::is_unsafe_filename_format_char(c))
                .collect(),
        )
    } else {
        Cow::Borrowed(suffix)
    };
    if slug.is_empty() {
        format!("quire-{clean_suffix}")
    } else if quire_core::library_rules::is_windows_reserved_name(&slug) {
        format!("file-{slug}-{clean_suffix}")
    } else {
        format!("{slug}-{clean_suffix}")
    }
}

/// Decodes standard RFC 4648 base64 with canonical padding. ASCII whitespace is dropped first
/// so wrapped input decodes; a misplaced `=`, a stray byte, or a truncated tail is an error.
fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let compact: Cow<'_, [u8]> = if input.bytes().any(|b| b.is_ascii_whitespace()) {
        Cow::Owned(input.bytes().filter(|b| !b.is_ascii_whitespace()).collect())
    } else {
        Cow::Borrowed(input.as_bytes())
    };
    STANDARD
        .decode(compact.as_ref())
        .map_err(|e| format!("invalid base64_data: {e}"))
}

/// Returns a short lowercase trim-size tag for reading-PDF download filenames: the ISO name
/// when the trim is A4, A5, or A6 portrait, else `{width}x{height}mm`.
pub(super) fn trim_size_slug(layout: &LayoutSpec) -> String {
    let w = layout.trim_width_mm;
    let h = layout.trim_height_mm;
    let near = |a: f64, b: f64| (a - b).abs() < 0.6;
    if near(w, 210.0) && near(h, 297.0) {
        "a4".into()
    } else if near(w, 148.0) && near(h, 210.0) {
        "a5".into()
    } else if near(w, 105.0) && near(h, 148.0) {
        "a6".into()
    } else {
        format!("{}x{}mm", w.round() as u32, h.round() as u32)
    }
}

pub(super) fn ensure_parent_dir(path: &str) -> Result<(), McpToolError> {
    if let Some(parent) = Path::new(path).parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| {
            McpToolError::io_error(format!("create dir '{}': {e}", parent.display()))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decoding_is_strict_rfc_4648_after_whitespace_removal() {
        assert_eq!(decode_base64("QUFB").unwrap(), b"AAA");
        assert_eq!(decode_base64("QUE=").unwrap(), b"AA");
        assert_eq!(decode_base64("QQ==").unwrap(), b"A");
        // Wrapped input decodes: whitespace is not part of the alphabet but is tolerated.
        assert_eq!(decode_base64("QU\r\nFB\n").unwrap(), b"AAA");
        assert_eq!(decode_base64(" Q U\tE = ").unwrap(), b"AA");

        for bad in [
            // Padding in the middle of a quantum.
            "AA=A",  // One dangling sextet cannot encode a byte.
            "AAAAA", // Missing padding.
            "QUE", "QQ",    // Padding after a complete quantum.
            "QUFB=", // Non-canonical trailing bits.
            "QUF=",  // URL-safe alphabet and non-alphabet bytes.
            "QU-_", "QU*B",
        ] {
            let err = decode_base64(bad).expect_err(bad);
            assert!(
                err.starts_with("invalid base64_data: "),
                "expected a clean error for {bad:?}, got: {err}"
            );
        }
    }

    #[test]
    fn input_sources_are_exclusive_and_stdio_paths_are_size_capped() {
        let tmp = std::env::temp_dir().join(format!("quire-mcp-io-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join("input.bin");
        fs::write(&file, b"0123456789").unwrap();
        let path = file.to_str().unwrap();

        // A lone stdio path is read and names the input.
        let (name, bytes) =
            resolve_input_bytes_opt(Some(path), None, None, None, None, None).unwrap();
        assert_eq!(name.as_deref(), Some(path));
        assert_eq!(bytes, b"0123456789");

        // Two sources at once are refused instead of one silently winning.
        let conflict = resolve_input_bytes_opt(Some(path), None, Some("QUFB"), None, None, None)
            .expect_err("path + base64_data");
        assert!(
            conflict.contains("conflicting input sources (path, base64_data)"),
            "{conflict:?}"
        );
        let conflict = resolve_input_bytes_opt(None, Some("tok"), Some("QUFB"), None, None, None)
            .expect_err("upload_id + base64_data");
        assert!(
            conflict.contains("conflicting input sources (upload_id, base64_data)"),
            "{conflict:?}"
        );

        // The cap is checked against metadata, at the boundary and one byte past it.
        assert_eq!(read_path_capped(path, 10).unwrap(), b"0123456789");
        let over = read_path_capped(path, 9).expect_err("file over the cap");
        assert!(over.contains("input limit"), "{over:?}");
        assert_eq!(
            over.structured.code,
            quire_core::error::ErrorCode::InvalidInput.as_str()
        );

        let missing = read_path_capped(tmp.join("absent.bin").to_str().unwrap(), 10)
            .expect_err("missing file");
        assert!(missing.contains("read '"), "{missing:?}");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn trim_size_slug_names_iso_trims_and_falls_back_to_millimetres() {
        let slug = |w: f64, h: f64| {
            trim_size_slug(&LayoutSpec {
                trim_width_mm: w,
                trim_height_mm: h,
                ..LayoutSpec::default()
            })
        };
        assert_eq!(trim_size_slug(&LayoutSpec::default()), "a5");
        assert_eq!(slug(210.0, 297.0), "a4");
        assert_eq!(slug(105.0, 148.0), "a6");
        assert_eq!(slug(152.4, 228.6), "152x229mm");
        // Landscape A5 is not the A5 trim.
        assert_eq!(slug(210.0, 148.0), "210x148mm");
    }
}

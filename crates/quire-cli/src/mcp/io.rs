use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read as _, Write as _};
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use quire_core::model::LayoutSpec;

use crate::files::MAX_FILE_BYTES;

use super::args::FileInputArg;
use super::{HttpContext, McpServer, McpToolError};

pub(super) enum ResolvedInput {
    Reader { reader: BufReader<File>, len: u64 },
    Bytes(Vec<u8>),
}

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

    /// Streams a disk-backed input (`path` over stdio or `upload_id` over HTTP) directly via a
    /// `BufReader<File>` without buffering the entire file in RAM; falls back to `Bytes` only
    /// for inline `base64_data`.
    pub(super) fn with_input<T>(
        &self,
        http_ctx: Option<&HttpContext>,
        default_filename: Option<&str>,
        consume: impl FnOnce(Option<String>, ResolvedInput) -> Result<T, McpToolError>,
    ) -> Result<T, McpToolError> {
        let filename_override = self
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if self.path.is_some()
            && let Some(ctx) = http_ctx
        {
            let hint = default_filename.unwrap_or("<filename>");
            return Err(McpToolError::invalid_input(format!(
                "server filesystem 'path' is disabled over HTTP for security. Upload your file via `POST {}/api/upload?filename={hint}` and pass the returned `upload_id`, or pass `base64_data`.",
                ctx.base_url
            )));
        }

        let supplied: Vec<&str> = [
            ("path", self.path.is_some()),
            ("upload_id", self.upload_id.is_some()),
            ("base64_data", self.base64_data.is_some()),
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

        if let Some(upload_id) = self.upload_id.as_deref() {
            let ctx = http_ctx.ok_or_else(|| {
                McpToolError::invalid_input(
                    "upload_id is only available when connected via HTTP (`quire serve`)",
                )
            })?;
            return ctx.files.read_file_with_meta_for_session(
                upload_id,
                &ctx.session_id,
                McpToolError::from,
                |entry, file| {
                    let fname = filename_override
                        .map(ToString::to_string)
                        .unwrap_or_else(|| entry.filename.clone());
                    let len = entry.size as u64;
                    consume(
                        Some(fname),
                        ResolvedInput::Reader {
                            reader: BufReader::with_capacity(64 * 1024, file),
                            len,
                        },
                    )
                },
            );
        }

        if let Some(path) = self.path.as_deref() {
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
            if len > MAX_FILE_BYTES as u64 {
                return Err(McpToolError::invalid_input(format!(
                    "'{path}' exceeds the {} MiB input limit",
                    MAX_FILE_BYTES / (1024 * 1024)
                )));
            }
            let fname = filename_override.unwrap_or(path).to_string();
            return consume(
                Some(fname),
                ResolvedInput::Reader {
                    reader: BufReader::with_capacity(64 * 1024, file),
                    len,
                },
            );
        }

        let (fname_opt, bytes) = self.resolve_bytes_opt(http_ctx, default_filename)?;
        consume(fname_opt, ResolvedInput::Bytes(bytes))
    }
}

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn create_temp_file(path: &Path, private_mode: bool) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).read(true).create_new(true);
    #[cfg(unix)]
    if private_mode {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private_mode;
    opts.open(path)
}

/// Streams output directly to a temporary file and atomically renames it into `path` on success,
/// removing the temporary file if writing or post-write validation fails.
///
/// Follows existing symlinks (writing to their target rather than unlinking the symlink),
/// creates overwrite staging files with `0o600` permissions before writing any bytes and
/// preserves existing file permissions on overwrite, keeps temporary filenames well under OS
/// `NAME_MAX`, and stages non-regular targets (FIFOs, `/dev/stdout`, `/dev/null`) through a
/// private temporary file first so seek-dependent writers (ZIP/archive) and post-write validation
/// complete cleanly with an exact reported byte count before publishing to the target.
pub(super) fn write_output_file_streamed<T>(
    path: &str,
    write_fn: impl FnOnce(&mut BufWriter<File>) -> Result<T, McpToolError>,
) -> Result<(u64, T), McpToolError> {
    struct TempCleanup {
        path: Option<std::path::PathBuf>,
    }
    impl Drop for TempCleanup {
        fn drop(&mut self) {
            if let Some(p) = self.path.take() {
                let _ = fs::remove_file(p);
            }
        }
    }

    let raw_target = Path::new(path);
    let resolved_buf;
    let target: &Path = match fs::symlink_metadata(raw_target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            if let Ok(canon) = fs::canonicalize(raw_target) {
                resolved_buf = canon;
                resolved_buf.as_path()
            } else if let Ok(link_target) = fs::read_link(raw_target) {
                resolved_buf = if link_target.is_absolute() {
                    link_target
                } else {
                    raw_target
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(link_target)
                };
                resolved_buf.as_path()
            } else {
                raw_target
            }
        }
        _ => raw_target,
    };

    let existing_meta = fs::metadata(target).ok();
    if let Some(ref meta) = existing_meta
        && meta.is_dir()
    {
        return Err(McpToolError::io_error(format!(
            "write '{path}': target is a directory"
        )));
    }

    let is_non_regular = existing_meta.as_ref().is_some_and(|meta| !meta.is_file());
    let (staging_dir, short_stem, private_mode) = if is_non_regular {
        (std::env::temp_dir(), "quire-stream".to_string(), true)
    } else {
        ensure_parent_dir(&target.to_string_lossy())?;
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let raw_stem = target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("output");
        // Bound stem length so `.{stem}.qtmp-{pid}-{attempt}` never overflows NAME_MAX (255B).
        let clipped = truncate_utf8_prefix(raw_stem, 32);
        let stem = if clipped.is_empty() {
            "output"
        } else {
            clipped
        };
        // When overwriting an existing file (which may be `0o600`), create the staging file
        // strictly private (`0o600`) BEFORE streaming any bytes so sensitive content is never
        // exposed under a looser process umask.
        (
            parent.to_path_buf(),
            stem.to_string(),
            existing_meta.is_some(),
        )
    };

    let pid = std::process::id();
    let mut attempt = 0u32;
    let (tmp_path, file) = loop {
        let candidate = staging_dir.join(format!(".{short_stem}.qtmp-{pid}-{attempt}"));
        match create_temp_file(&candidate, private_mode) {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => {
                attempt += 1;
            }
            Err(e) => return Err(McpToolError::io_error(format!("write '{path}': {e}"))),
        }
    };
    let mut guard = TempCleanup {
        path: Some(tmp_path.clone()),
    };
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    let val = write_fn(&mut writer)?;
    writer
        .flush()
        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
    let mut file = writer
        .into_inner()
        .map_err(|e| McpToolError::io_error(format!("write '{path}': {}", e.error())))?;
    let written = file
        .metadata()
        .map_err(|e| McpToolError::io_error(format!("stat '{path}': {e}")))?
        .len();

    if is_non_regular {
        // Non-regular targets (e.g. `/dev/stdout`, `/dev/null`, FIFOs) cannot be atomically
        // renamed over; stream the already-validated temp file directly into the target and let
        // `guard` delete the private staging file on exit.
        use std::io::{Seek, SeekFrom};
        file.seek(SeekFrom::Start(0))
            .map_err(|e| McpToolError::io_error(format!("rewind staged '{path}': {e}")))?;
        let mut dst = OpenOptions::new()
            .write(true)
            .open(target)
            .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
        let copied = std::io::copy(&mut file, &mut dst)
            .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
        dst.flush()
            .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
        drop(file);
        return Ok((copied.max(written), val));
    }

    drop(file);
    if let Some(meta) = existing_meta {
        fs::set_permissions(&tmp_path, meta.permissions())
            .map_err(|e| McpToolError::io_error(format!("restore permissions '{path}': {e}")))?;
    }
    fs::rename(&tmp_path, target)
        .map_err(|e| McpToolError::io_error(format!("write '{path}': {e}")))?;
    guard.path = None;
    Ok((written, val))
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

    // Like Studio's slugFile, reserve a separator within the title budget to keep edition
    // numbers and other distinguishing endings without cutting a Unicode scalar.
    const LIMIT: usize = 48;
    let mut slug = String::new();
    let mut separator = false;
    for ch in title.nfkc().flat_map(char::to_lowercase) {
        if crate::files::is_unsafe_filename_format_char(ch) {
            continue;
        }
        if ch.is_alphanumeric() {
            if separator {
                slug.push('-');
                separator = false;
            }
            slug.push(ch);
        } else {
            separator = !slug.is_empty();
        }
    }
    let count = slug.chars().count();
    if count > LIMIT {
        let head: String = slug.chars().take(LIMIT / 2).collect();
        let tail: String = slug.chars().skip(count - (LIMIT - 1) / 2).collect();
        slug = format!(
            "{}-{}",
            head.trim_end_matches('-'),
            tail.trim_start_matches('-')
        );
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
    // Reject oversized inline base64 payloads upfront before allocating a compacted buffer or
    // decoding (large binaries belong on `path` over stdio or `POST /api/upload` over HTTP).
    const MAX_BASE64_RAW_BYTES: usize = 64 * 1024 * 1024;
    const MAX_BASE64_ENCODED_BYTES: usize = (MAX_BASE64_RAW_BYTES / 3 + 2) * 4;
    if input.len() > MAX_BASE64_ENCODED_BYTES {
        let non_ws = input
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .take(MAX_BASE64_ENCODED_BYTES + 1)
            .count();
        if non_ws > MAX_BASE64_ENCODED_BYTES {
            return Err(format!(
                "base64_data exceeds the {} MiB inline limit; pass large files via path or upload_id",
                MAX_BASE64_RAW_BYTES / (1024 * 1024)
            ));
        }
    }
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

    #[test]
    fn streamed_output_handles_long_filenames_private_overwrites_and_fifos() {
        use std::io::{Seek, Write};

        let tmp = std::env::temp_dir().join(format!("quire-mcp-stream-io-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1. Filename near OS 255-byte NAME_MAX succeeds without ENAMETOOLONG.
        let long_name = format!("{}.pdf", "a".repeat(240));
        let long_path = tmp.join(&long_name);
        let (written, ()) = write_output_file_streamed(long_path.to_str().unwrap(), |w| {
            w.write_all(b"%PDF-1.5\n").unwrap();
            Ok(())
        })
        .expect("244-byte output filename must succeed");
        assert_eq!(written, 9);
        assert_eq!(fs::read(&long_path).unwrap(), b"%PDF-1.5\n");

        // 2. Overwriting a private `0o600` file keeps the sibling temp file `0o600` WHILE writing.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let private_path = tmp.join("secret.pdf");
            fs::write(&private_path, b"old-secret").unwrap();
            fs::set_permissions(&private_path, fs::Permissions::from_mode(0o600)).unwrap();

            let tmp_dir_for_check = tmp.clone();
            let mut saw_temp_mode: Option<u32> = None;
            let (written, ()) = write_output_file_streamed(private_path.to_str().unwrap(), |w| {
                w.write_all(&vec![0x42u8; 4096]).unwrap();
                w.flush().unwrap();
                for entry in fs::read_dir(&tmp_dir_for_check).unwrap().flatten() {
                    let name = entry.file_name();
                    if name.to_string_lossy().contains(".qtmp-") {
                        saw_temp_mode = Some(entry.metadata().unwrap().mode() & 0o777);
                    }
                }
                Ok(())
            })
            .expect("private overwrite succeeds");
            assert_eq!(written, 4096);
            assert_eq!(
                saw_temp_mode,
                Some(0o600),
                "sibling temp file must be 0o600 while streaming an overwrite"
            );
            assert_eq!(
                fs::metadata(&private_path).unwrap().mode() & 0o777,
                0o600,
                "final overwritten file must retain 0o600 permissions"
            );

            // 3. FIFO target supports `Seek` inside `write_fn`, reports exact bytes (never 0),
            //    and never publishes partial bytes when post-write validation fails.
            let fifo_path = tmp.join("out.fifo");
            let status = std::process::Command::new("mkfifo")
                .arg(&fifo_path)
                .status();
            assert!(status.is_ok_and(|s| s.success()));

            // 3a. Failing write_fn must fail BEFORE opening/writing to the FIFO.
            let err = write_output_file_streamed(fifo_path.to_str().unwrap(), |w| {
                w.write_all(b"partial-invalid").unwrap();
                Err::<(), _>(McpToolError::invalid_input("validation failed"))
            })
            .expect_err("failed write_fn must not block on FIFO or succeed");
            assert!(err.contains("validation failed"));

            // 3b. Succeeding seek-using write_fn streams exact bytes to the FIFO reader.
            let fifo_reader_path = fifo_path.clone();
            let reader = std::thread::spawn(move || fs::read(&fifo_reader_path).unwrap());
            let (fifo_written, pos_after_write) =
                write_output_file_streamed(fifo_path.to_str().unwrap(), |w| {
                    w.write_all(&vec![0x5Au8; 100_000]).unwrap();
                    let pos = w.stream_position().unwrap();
                    Ok(pos)
                })
                .expect("seekable output to FIFO succeeds");
            let received = reader.join().unwrap();
            assert_eq!(pos_after_write, 100_000);
            assert_eq!(fifo_written, 100_000);
            assert_eq!(received.len(), 100_000);
        }

        let _ = fs::remove_dir_all(&tmp);
    }
}

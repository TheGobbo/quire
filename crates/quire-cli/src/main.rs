mod assets;
mod bookshelf;
mod embedded_ui;
mod files;
mod host;
mod http;
mod mcp;

#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use quire_core::error::format_error_chain;
use quire_core::importer::Importer;
use quire_core::impose::{
    FlipEdge, ImpositionSpec, generate_calibration_sheet_pdf, impose_folio_pdf,
};
use quire_core::model::{
    AssetStore, ChapterStart, DEFAULT_PAPER_CALIPER_MM, DropCapStyle, LayoutSpec, NodeKind,
    PhysicalBook, QUIRE_VERSION, TocConfig, format_f64_compact,
};
use quire_core::typeset::{FontRegistry, compile_book};
use quire_import_epub::EpubImporter;

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    // macOS LaunchServices passes `-psn_<pid>` to an app opened from Finder on older systems.
    let args: Vec<String> = env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with("-psn_"))
        .collect();
    if args.is_empty() {
        return run_serve_interactive();
    }
    if matches!(args[0].as_str(), "--help" | "-h" | "help") {
        print_usage();
        return Ok(());
    }

    match args[0].as_str() {
        "--version" | "-V" | "version" => {
            println!("quire {QUIRE_VERSION}");
            Ok(())
        }
        "mcp" => run_mcp(&args[1..]),
        "mcp-config" => run_mcp_config(&args[1..]),
        "serve" => run_serve(&args[1..]),
        "calibrate" => run_calibrate(&args[1..]),
        "stress" => run_stress(&args[1..]),
        other => {
            if Path::new(other).is_file() {
                run_stress(&args)
            } else {
                Err(format!(
                    "unknown command '{other}'. Run `quire --help` to see available commands."
                ))
            }
        }
    }
}

fn run_mcp(args: &[String]) -> Result<(), String> {
    let mut verbose = mcp::env_verbose_enabled();
    for arg in args {
        match arg.as_str() {
            "--verbose" | "-v" => verbose = true,
            "--help" | "-h" => {
                println!(
                    "Usage: quire mcp [--verbose]\n\nOptions:\n  --verbose, -v  Mirror structured trace logs to stderr (or set QUIRE_LOG=debug)"
                );
                return Ok(());
            }
            other => return Err(format!("unknown mcp argument: {other}")),
        }
    }
    mcp::run_stdio(verbose)
}

fn run_mcp_config(args: &[String]) -> Result<(), String> {
    let mut port: u16 = 7420;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" | "-p" => {
                i += 1;
                port = args
                    .get(i)
                    .ok_or("--port requires value")?
                    .parse()
                    .map_err(|_| "invalid port")?;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: quire mcp-config [--port PORT]\n\nOptions:\n  --port PORT      Server port for generated snippets (default: 7420)"
                );
                return Ok(());
            }
            other => return Err(format!("unknown mcp-config argument: {other}")),
        }
        i += 1;
    }

    let exe = env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "quire".to_string());
    let output = render_mcp_config(&exe, port)?;
    print!("{output}");
    Ok(())
}

fn render_mcp_config(exe: &str, port: u16) -> Result<String, String> {
    use std::fmt::Write as _;

    let http_url = format!("http://127.0.0.1:{port}/mcp");
    let upload_url = format!("http://127.0.0.1:{port}/api/upload?filename=book.epub");
    let http_json = serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "quire": {
                "type": "http",
                "url": http_url
            }
        }
    }))
    .map_err(|e| e.to_string())?;
    let stdio_json = serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "quire": {
                "command": exe,
                "args": ["mcp"]
            }
        }
    }))
    .map_err(|e| e.to_string())?;
    let indent_json = |s: &str| {
        s.lines()
            .map(|l| format!("     {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let codex_toml = format!("[mcp_servers.quire]\nurl = \"{http_url}\"");
    let antigravity_json = serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "quire": {
                "serverUrl": http_url
            }
        }
    }))
    .map_err(|e| e.to_string())?;

    let mut out = String::new();
    let _ = writeln!(out, "=== Quire v{QUIRE_VERSION} MCP Client Setup ===\n");
    let _ = writeln!(
        out,
        "1) Streamable HTTP (run `quire serve --port {port}` first; for another machine, forward port {port} over SSH with `ssh -L {port}:127.0.0.1:{port} user@host`):"
    );
    let _ = writeln!(out, "   Codex CLI (recommended):");
    let _ = writeln!(out, "     codex mcp add quire --url {http_url}");
    let _ = writeln!(out, "     # Or add to ~/.codex/config.toml:");
    let _ = writeln!(out, "{}", indent_json(&codex_toml));
    let _ = writeln!(
        out,
        "\n   Antigravity (~/.gemini/antigravity/mcp_config.json):"
    );
    let _ = writeln!(out, "{}", indent_json(&antigravity_json));
    let _ = writeln!(
        out,
        "\n   Claude Code CLI (available in all projects via --scope user):"
    );
    let _ = writeln!(
        out,
        "     claude mcp add --scope user --transport http quire {http_url}"
    );
    let _ = writeln!(
        out,
        "     # Remove later: claude mcp remove --scope user quire\n"
    );
    let _ = writeln!(
        out,
        "   Generic JSON (Claude Desktop / Cursor / T3 Code / generic MCP client):"
    );
    let _ = writeln!(out, "{}", indent_json(&http_json));
    let _ = writeln!(
        out,
        "\n   HTTP file upload helper (pass your Mcp-Session-Id; returns `upload_id` for `import_source`):"
    );
    let _ = writeln!(
        out,
        "     curl -X POST -H 'Mcp-Session-Id: <session-id>' --data-binary @book.epub \"{upload_url}\"\n"
    );

    let _ = writeln!(out, "2) Local stdio (no background server needed):");
    let _ = writeln!(out, "   Codex CLI:");
    let _ = writeln!(out, "     codex mcp add quire -- \"{exe}\" mcp\n");
    let _ = writeln!(
        out,
        "   Claude Code CLI (available in all projects via --scope user):"
    );
    let _ = writeln!(
        out,
        "     claude mcp add --scope user quire -- \"{exe}\" mcp"
    );
    let _ = writeln!(
        out,
        "     # Remove later: claude mcp remove --scope user quire\n"
    );
    let _ = writeln!(out, "   Generic JSON:");
    let _ = writeln!(out, "{}", indent_json(&stdio_json));
    Ok(out)
}

fn run_serve_interactive() -> Result<(), String> {
    if env::var_os("QUIRE_TOKEN").is_some() {
        eprintln!(
            "Note: QUIRE_TOKEN is no longer used; `quire serve` is loopback-only. Use an SSH tunnel or `adb reverse` for remote access."
        );
    }
    http::run_http_server(http::HttpServerOptions {
        host: String::from("127.0.0.1"),
        port: 7420,
        verbose: mcp::env_verbose_enabled(),
        open_browser: true,
        fallback_port_on_busy: true,
    })
}

fn run_serve(args: &[String]) -> Result<(), String> {
    let mut host = String::from("127.0.0.1");
    let mut open_browser = false;
    let mut verbose = mcp::env_verbose_enabled();
    let mut port: u16 = 7420;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--open" => {
                open_browser = true;
            }
            "--no-open" => {
                open_browser = false;
            }
            "--verbose" | "-v" => {
                verbose = true;
            }
            "--host" => {
                i += 1;
                host = args.get(i).ok_or("--host requires value")?.clone();
            }
            "--port" | "-p" => {
                i += 1;
                port = args
                    .get(i)
                    .ok_or("--port requires value")?
                    .parse()
                    .map_err(|_| "invalid port")?;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: quire serve [--open] [--host ADDR] [--port PORT] [--verbose]\n\nOptions:\n  --open           Open the Quire Studio UI in your default web browser\n  --host ADDR      Loopback bind address (default: 127.0.0.1; non-loopback addresses are rejected)\n  --port PORT      TCP port to listen on (default: 7420)\n  --verbose, -v    Mirror structured trace logs to stderr (or set QUIRE_LOG=debug)"
                );
                return Ok(());
            }
            other => return Err(format!("unknown serve argument: {other}")),
        }
        i += 1;
    }
    if env::var_os("QUIRE_TOKEN").is_some() {
        eprintln!(
            "Note: QUIRE_TOKEN is no longer used; `quire serve` is loopback-only. Use an SSH tunnel or `adb reverse` for remote access."
        );
    }
    http::run_http_server(http::HttpServerOptions {
        host,
        port,
        verbose,
        open_browser,
        fallback_port_on_busy: false,
    })
}

fn run_calibrate(args: &[String]) -> Result<(), String> {
    let mut out = PathBuf::from("quire-calibration-a4.pdf");
    let mut spec = ImpositionSpec::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                out = PathBuf::from(args.get(i).ok_or("--out requires path")?);
            }
            "--flip" => {
                i += 1;
                spec.flip_edge = match args.get(i).map(String::as_str) {
                    Some("short") => FlipEdge::ShortEdge,
                    Some("long") => FlipEdge::LongEdge,
                    _ => return Err("--flip must be 'short' or 'long'".into()),
                };
            }
            "--offset-x" => {
                i += 1;
                spec.back_offset_x_mm = args
                    .get(i)
                    .ok_or("--offset-x requires mm")?
                    .parse()
                    .map_err(|_| "invalid offset-x")?;
            }
            "--offset-y" => {
                i += 1;
                spec.back_offset_y_mm = args
                    .get(i)
                    .ok_or("--offset-y requires mm")?
                    .parse()
                    .map_err(|_| "invalid offset-y")?;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: quire calibrate [--out FILE] [--flip short|long] [--offset-x MM] [--offset-y MM]\n\nOptions:\n  --out, -o FILE   Output PDF path (default: quire-calibration-a4.pdf)\n  --flip MODE      Duplex flip edge: short or long (default: short)\n  --offset-x MM    Back-side horizontal shift in mm\n  --offset-y MM    Back-side vertical shift in mm"
                );
                return Ok(());
            }
            other => return Err(format!("unknown calibrate argument: {other}")),
        }
        i += 1;
    }

    spec.validate()?;
    let pdf = generate_calibration_sheet_pdf(&spec).map_err(|e| format_error_chain(&e))?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    fs::write(&out, &pdf).map_err(|e| format!("write {}: {e}", out.display()))?;
    println!(
        "Wrote 1-sheet (2-page) duplex calibration PDF: {} ({} bytes)",
        out.display(),
        pdf.len()
    );
    Ok(())
}

fn run_stress(args: &[String]) -> Result<(), String> {
    let mut epub_path: Option<PathBuf> = None;
    let mut font_paths: Vec<PathBuf> = Vec::new();
    let mut font_family = String::from("Liberation Serif");
    let mut chapter_range: Option<(usize, usize)> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut creep_mm: f64 = 0.8;
    let mut flip_edge = FlipEdge::ShortEdge;
    let mut demo_woodcut = false;
    let mut chapter_start = ChapterStart::Recto;
    let mut inspect_only = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--font" => {
                i += 1;
                font_paths.push(PathBuf::from(args.get(i).ok_or("--font requires path")?));
            }
            "--font-family" => {
                i += 1;
                font_family = args.get(i).ok_or("--font-family requires name")?.clone();
            }
            "--chapters" => {
                i += 1;
                let spec = args
                    .get(i)
                    .ok_or("--chapters requires START..END (1-based)")?;
                let (a, b) = spec
                    .split_once("..")
                    .ok_or("--chapters expects START..END (e.g. 1..20)")?;
                let start: usize = a.parse().map_err(|_| "invalid chapter start")?;
                let end: usize = b.parse().map_err(|_| "invalid chapter end")?;
                if start == 0 || end < start {
                    return Err("--chapters uses 1-based inclusive range START..END".into());
                }
                chapter_range = Some((start - 1, end));
            }
            "--out-dir" => {
                i += 1;
                out_dir = Some(PathBuf::from(args.get(i).ok_or("--out-dir requires path")?));
            }
            "--creep" => {
                i += 1;
                creep_mm = args
                    .get(i)
                    .ok_or("--creep requires mm")?
                    .parse()
                    .map_err(|_| "invalid creep mm")?;
            }
            "--flip" => {
                i += 1;
                flip_edge = match args.get(i).map(String::as_str) {
                    Some("short") => FlipEdge::ShortEdge,
                    Some("long") => FlipEdge::LongEdge,
                    _ => return Err("--flip must be 'short' or 'long'".into()),
                };
            }
            "--demo-woodcut" => demo_woodcut = true,
            "--no-recto" => chapter_start = ChapterStart::NextPage,
            "--inspect-only" => inspect_only = true,
            "--help" | "-h" => {
                println!(
                    "Usage: quire stress <epub-path> [OPTIONS]\n\nOptions:\n  --chapters START..END   1-based inclusive chapter range (default: 1..20)\n  --font PATH             Additional TTF/OTF font file (repeatable)\n  --font-family NAME      Primary font family (default: Liberation Serif)\n  --creep MM              Signature creep in mm (default: 0.8)\n  --flip short|long       Duplex flip edge (default: short)\n  --out-dir DIR           Write typeset/imposed PDFs and diagnostics JSON\n  --demo-woodcut          Use generated woodcut drop caps\n  --no-recto              Start chapters on next page instead of recto\n  --inspect-only          Only run ingestion and print stats"
                );
                return Ok(());
            }
            other if !other.starts_with("--") && epub_path.is_none() => {
                epub_path = Some(PathBuf::from(other));
            }
            other => return Err(format!("unknown argument: {other}")),
        }
        i += 1;
    }

    let epub_path = epub_path.ok_or("missing EPUB path")?;
    println!("Quire v{QUIRE_VERSION} - Stress Runner");
    println!("Input: {}", epub_path.display());

    let t_read = Instant::now();
    let raw_bytes = fs::read(&epub_path).map_err(|e| format!("read epub: {e}"))?;
    let raw_size = raw_bytes.len();
    let read_ms = t_read.elapsed().as_secs_f64() * 1000.0;

    let importer: &dyn Importer = &EpubImporter;
    if !importer.can_import(
        epub_path.to_str().unwrap_or_default(),
        &raw_bytes[..raw_bytes.len().min(64)],
    ) {
        return Err("file not recognized by EPUB importer".into());
    }

    let t_ingest = Instant::now();
    let work = importer
        .import(&raw_bytes)
        .map_err(|e| format!("import failed: {}", format_error_chain(&e)))?;
    drop(raw_bytes);
    let ingest_ms = t_ingest.elapsed().as_secs_f64() * 1000.0;

    let all_nodes = work.reading_order_nodes();
    let chapters = work.chapter_nodes();
    let front_count = all_nodes
        .iter()
        .filter(|n| n.kind == NodeKind::FrontMatter)
        .count();
    let back_count = all_nodes
        .iter()
        .filter(|n| n.kind == NodeKind::BackMatter)
        .count();

    println!("\n=== 1. Ingestion ===");
    println!(
        "  File size:    {:.2} MiB (disk read: {:.1} ms)",
        raw_size as f64 / 1_048_576.0,
        read_ms
    );
    println!("  Ingest time:  {:.1} ms", ingest_ms);
    println!("  Title:        {}", work.metadata.title);
    println!("  Authors:      {}", work.metadata.authors.join(", "));
    println!(
        "  Nodes:        {} total ({} chapters, {} front, {} back)",
        work.total_nodes(),
        chapters.len(),
        front_count,
        back_count
    );
    println!("  Words:        {}", work.total_words());
    println!(
        "  Assets:       {} ({:.2} MiB)",
        work.assets.len(),
        work.assets.total_bytes() as f64 / 1_048_576.0
    );
    if let Some(hwm) = read_peak_rss_mib() {
        println!("  Peak RSS:     {hwm:.1} MiB (post-ingest)");
    }

    if inspect_only {
        return Ok(());
    }

    if font_paths.is_empty() {
        for candidate in [
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
        ] {
            if Path::new(candidate).exists() {
                font_paths.push(PathBuf::from(candidate));
            }
        }
    }

    let mut fonts = FontRegistry::new();
    for p in &font_paths {
        let bytes = fs::read(p).map_err(|e| format!("read font {}: {e}", p.display()))?;
        fonts.add_font_bytes(bytes);
    }

    let (slice_start, slice_end) = chapter_range.unwrap_or((0, chapters.len().min(20)));
    let slice_end = slice_end.min(chapters.len());
    let chosen_nodes = &chapters[slice_start.min(slice_end)..slice_end];

    let mut extra_assets = AssetStore::default();
    let mut layout = LayoutSpec {
        font_family,
        chapter_start,
        ..LayoutSpec::default()
    };

    if demo_woodcut {
        let mut by_letter = BTreeMap::new();
        for letter in 'A'..='Z' {
            let id = extra_assets.insert(
                format!("woodcut-{letter}"),
                "image/svg+xml",
                make_demo_woodcut_svg(letter).into_bytes(),
            );
            by_letter.insert(letter, id);
        }
        layout.drop_cap = DropCapStyle::WoodcutImages {
            assets_by_letter: by_letter,
            lines: 3,
            gap_mm: 2.2,
        };
    }

    let imp_spec = ImpositionSpec {
        creep_mm,
        flip_edge,
        ..ImpositionSpec::default()
    };
    imp_spec.validate()?;
    let trim_label = mm_size_label(layout.trim_width_mm, layout.trim_height_mm);
    let sheet_label = mm_size_label(imp_spec.sheet_width_mm, imp_spec.sheet_height_mm);

    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: Some(format!("Chapters {}–{}", slice_start + 1, slice_end)),
        author_line: work.metadata.authors.first().cloned(),
        node_ids: chosen_nodes.iter().map(|n| n.id).collect(),
        toc: TocConfig::default(),
        layout,
        imposition: imp_spec.clone(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };

    let t_compile = Instant::now();
    let compiled = compile_book(&work, &book, &fonts, &extra_assets, &imp_spec)
        .map_err(|e| format!("typeset failed: {}", format_error_chain(&e)))?;
    let compile_ms = t_compile.elapsed().as_secs_f64() * 1000.0;

    let d = &compiled.diagnostics;
    println!("\n=== 2. Typst Compile & Diagnostics ===");
    println!("  Compile + PDF export: {:.1} ms", compile_ms);
    println!(
        "  Pages / Spine:        {} pages at {trim_label} trim (~{:.1} mm spine), blank versos: {:?}",
        d.total_pages, d.estimated_spine_mm, d.blank_verso_pages
    );
    println!(
        "  Signature plan:       {} sigs ({:?} sheets/sig) = {} sheets of {sheet_label} ({} blanks)",
        d.signature_plan.sheets_per_sig.len(),
        d.signature_plan.sheets_per_sig,
        d.signature_plan.total_sheets,
        d.signature_plan.blank_pages
    );
    println!(
        "  Short trailing pages: {} | Widows/orphans: {} | Image warnings: {}",
        d.short_trailing_pages.len(),
        d.widows_and_orphans.len(),
        d.image_warnings.len()
    );

    let t_impose = Instant::now();
    let imposed = impose_folio_pdf(&compiled.pdf_bytes, &imp_spec)
        .map_err(|e| format!("imposition failed: {}", format_error_chain(&e)))?;
    let impose_ms = t_impose.elapsed().as_secs_f64() * 1000.0;

    println!("\n=== 3. Pure-Rust Vector Imposition ===");
    println!(
        "  Impose time:          {:.1} ms ({} sides of {sheet_label}, {:.1} KiB)",
        impose_ms,
        imposed.output_pdf_pages,
        imposed.pdf_bytes.len() as f64 / 1024.0
    );
    if let Some(hwm) = read_peak_rss_mib() {
        println!("  Peak RSS (VmHWM):     {hwm:.1} MiB");
    }

    if let Some(dir) = out_dir {
        fs::create_dir_all(&dir).map_err(|e| format!("create out dir: {e}"))?;
        fs::write(dir.join("typeset-a5.pdf"), &compiled.pdf_bytes)
            .map_err(|e| format!("write raw pdf: {e}"))?;
        fs::write(dir.join("imposed-a4-folio.pdf"), &imposed.pdf_bytes)
            .map_err(|e| format!("write imposed pdf: {e}"))?;
        let diag_json =
            serde_json::to_string_pretty(&compiled.diagnostics).map_err(|e| e.to_string())?;
        fs::write(dir.join("diagnostics.json"), diag_json)
            .map_err(|e| format!("write diagnostics: {e}"))?;
    }
    Ok(())
}

/// Formats a page or sheet size for CLI output, such as `148 x 210 mm`.
fn mm_size_label(width_mm: f64, height_mm: f64) -> String {
    format!(
        "{} x {} mm",
        format_f64_compact(width_mm),
        format_f64_compact(height_mm)
    )
}

fn make_demo_woodcut_svg(letter: char) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="100" height="100">
  <rect x="2" y="2" width="96" height="96" fill="#ffffff" stroke="#111111" stroke-width="3.5"/>
  <rect x="8" y="8" width="84" height="84" fill="none" stroke="#111111" stroke-width="1.2"/>
  <path d="M8 22 L22 8 M78 8 L92 22 M8 78 L22 92 M78 92 L92 78" stroke="#111111" stroke-width="1.4"/>
  <text x="50" y="73" text-anchor="middle" font-family="Liberation Serif, Georgia, serif" font-size="68" font-weight="bold" fill="#111111">{letter}</text>
</svg>"##
    )
}

fn read_peak_rss_mib() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

fn print_usage() {
    println!(
        "Quire {QUIRE_VERSION} - Local-First Craft Bookbinding Engine

Usage:
  quire                                            Launch local Studio UI + MCP server and open browser
  quire serve [--open] [--host ADDR] [--port PORT] [--verbose]
                                                   Start loopback-only HTTP + Studio UI + Streamable HTTP MCP server (default 127.0.0.1:7420)
  quire mcp [--verbose]                            Start local MCP server over stdio
  quire mcp-config [--port PORT]
                                                   Print ready-to-paste MCP client setup snippets
  quire calibrate [--out FILE] [--flip short|long] [--offset-x MM] [--offset-y MM]
                                                   Generate 1-sheet A4 duplex alignment calibration PDF
  quire stress <epub-path> [OPTIONS]               Benchmark ingest, typesetting, diagnostics, and imposition
  quire --version                                  Print CalVer version
  quire --help                                     Show this help message

Environment:
  QUIRE_LOG=debug                                  Mirror privacy-safe trace logs to stderr"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_config_renders_loopback_snippets_and_serve_rejects_lan_or_token_flags() {
        let rendered = render_mcp_config("/usr/local/bin/quire", 7420).expect("render mcp-config");
        assert!(rendered.contains("http://127.0.0.1:7420/mcp"));
        assert!(rendered.contains("codex mcp add quire --url http://127.0.0.1:7420/mcp"));
        assert!(rendered.contains("ssh -L 7420:127.0.0.1:7420"));
        assert!(!rendered.contains("--lan"));
        assert!(!rendered.contains("Authorization"));

        assert!(run_serve(&["--lan".into()]).is_err());
        assert!(run_serve(&["--token".into(), "secret".into()]).is_err());
        assert!(run_mcp_config(&["--lan".into()]).is_err());
        assert!(run_mcp_config(&["--token".into(), "secret".into()]).is_err());
    }

    #[test]
    fn cli_production_sources_contain_no_em_dash() {
        fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .expect("read src dir")
                .map(|e| e.expect("dir entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    if path.file_name().and_then(|n| n.to_str()) == Some("tests") {
                        continue;
                    }
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
                    && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
                {
                    out.push(path);
                }
            }
        }

        let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_root, &mut files);
        assert!(
            files.len() >= 15,
            "expected to scan all quire-cli production sources, found only {}",
            files.len()
        );

        let mut checked_mcp_mod = false;
        let mut checked_router = false;
        let mut checked_main = false;
        for path in &files {
            let rel = path.strip_prefix(&src_root).unwrap();
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if rel_str == "mcp/mod.rs" {
                checked_mcp_mod = true;
            } else if rel_str == "http/router.rs" {
                checked_router = true;
            } else if rel_str == "main.rs" {
                checked_main = true;
            }
            let src = fs::read_to_string(path).expect("read source file");
            let lines: Vec<&str> = src.lines().collect();
            let mut prod_end = lines.len();
            for (idx, line) in lines.iter().enumerate() {
                if line.trim() == "#[cfg(test)]"
                    && let Some(next) = lines.get(idx + 1..)
                    && let Some(first_non_empty) = next.iter().find(|l| !l.trim().is_empty())
                {
                    let trimmed = first_non_empty.trim();
                    if trimmed.starts_with("mod ") && trimmed.ends_with('{') {
                        prod_end = idx;
                        break;
                    }
                }
            }
            for (idx, line) in lines[..prod_end].iter().enumerate() {
                assert!(
                    !line.contains('\u{2014}'),
                    "src/{rel_str}:{} contains a literal em-dash in production source",
                    idx + 1
                );
            }
        }
        assert!(
            checked_mcp_mod && checked_router && checked_main,
            "expected key production sources to be scanned"
        );
    }
}

#![allow(dead_code)]

use std::io::Cursor;
use std::path::Path;
use std::sync::OnceLock;

use image::{ImageBuffer, ImageFormat, Luma, Rgb, Rgba};
use quire_core::archive::export_project_archive;
use quire_core::model::{Project, Work};
use quire_core::session::QuireSession;
use quire_core::typeset::FontRegistry;
use typst::layout::{Frame, FrameItem, Transform};

pub fn load_test_font_bytes() -> Option<Vec<u8>> {
    static BYTES: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    BYTES
        .get_or_init(|| {
            let bundled = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../web/public/fonts/LiberationSerif-Regular.ttf");
            if let Ok(bytes) = std::fs::read(&bundled) {
                return Some(bytes);
            }
            for candidate in [
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                "/usr/share/fonts/opentype/noto/NotoSerif-Regular.ttf",
                "/System/Library/Fonts/Supplemental/Georgia.ttf",
            ] {
                if let Ok(bytes) = std::fs::read(Path::new(candidate)) {
                    return Some(bytes);
                }
            }
            None
        })
        .clone()
}

fn shared_regular_font() -> Option<&'static FontRegistry> {
    static REG: OnceLock<Option<FontRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        let bytes = load_test_font_bytes()?;
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(bytes);
        Some(fonts)
    })
    .as_ref()
}

fn shared_full_font() -> Option<&'static FontRegistry> {
    static REG: OnceLock<Option<FontRegistry>> = OnceLock::new();
    REG.get_or_init(|| {
        let bytes = load_test_font_bytes()?;
        let mut fonts = FontRegistry::new();
        fonts.add_font_bytes(bytes);
        // Also load italic/bold faces from the repo's bundled Liberation Serif (falling back to system paths)
        // so emphasis/strong/drop-cap tests exercise real faces identically across every OS.
        let bundled_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/public/fonts");
        for (bundled_name, system_path) in [
            (
                "LiberationSerif-Italic.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
            ),
            (
                "LiberationSerif-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
            ),
            (
                "LiberationSerif-BoldItalic.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
            ),
        ] {
            if let Ok(extra_bytes) = std::fs::read(bundled_dir.join(bundled_name))
                .or_else(|_| std::fs::read(system_path))
            {
                fonts.add_font_bytes(extra_bytes);
            }
        }
        Some(fonts)
    })
    .as_ref()
}

pub fn load_test_font() -> Option<FontRegistry> {
    let shared = shared_full_font()?;
    let mut fonts = FontRegistry::new();
    fonts.extend_from(shared);
    Some(fonts)
}

pub fn make_session(work: Work, with_font: bool) -> Option<QuireSession> {
    let mut session = QuireSession::new();
    if with_font {
        session.add_shared_fonts(shared_regular_font()?);
    }
    let archive = export_project_archive(&Project::from_work(work)).expect("export work");
    session
        .load_project_archive(&archive)
        .expect("load work into session");
    Some(session)
}

pub fn make_png(width: u32, height: u32) -> Vec<u8> {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(width, height, Rgb([180, 90, 45]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .expect("encode png");
    cursor.into_inner()
}

pub fn make_rgba_png(width: u32, height: u32) -> Vec<u8> {
    let mut img: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_pixel(width, height, Rgba([0, 0, 0, 0]));
    if width > 2 && height > 2 {
        img.put_pixel(width / 2, height / 2, Rgba([20, 20, 20, 255]));
    }
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .expect("encode rgba png");
    cursor.into_inner()
}

pub fn make_gray_png(width: u32, height: u32) -> Vec<u8> {
    let img: ImageBuffer<Luma<u8>, Vec<u8>> = ImageBuffer::from_pixel(width, height, Luma([120]));
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .expect("encode gray png");
    cursor.into_inner()
}

#[derive(Debug, Clone)]
pub struct LaidOutLine {
    pub y_pt: f64,
    pub min_x_pt: f64,
    pub max_x_pt: f64,
    pub text: String,
}

/// Extracts merged text lines with exact Typst baseline coordinates `(y_pt, min_x_pt, max_x_pt)`
/// from a laid-out page `Frame`.
pub fn extract_frame_lines(frame: &Frame, min_y_pt: f64, max_y_pt: f64) -> Vec<LaidOutLine> {
    let mut spans = Vec::new();
    collect_spans(frame, Transform::identity(), min_y_pt, max_y_pt, &mut spans);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));

    let mut lines: Vec<LaidOutLine> = Vec::new();
    for (y, x0, x1, txt) in spans {
        if let Some(prev) = lines.last_mut()
            && (y - prev.y_pt).abs() <= 2.0
        {
            prev.min_x_pt = prev.min_x_pt.min(x0);
            prev.max_x_pt = prev.max_x_pt.max(x1);
            if !prev.text.is_empty() && !prev.text.ends_with(' ') && !txt.starts_with(' ') {
                prev.text.push(' ');
            }
            prev.text.push_str(&txt);
        } else {
            lines.push(LaidOutLine {
                y_pt: y,
                min_x_pt: x0,
                max_x_pt: x1,
                text: txt,
            });
        }
    }
    lines
}

fn collect_spans(
    frame: &Frame,
    transform: Transform,
    min_y_pt: f64,
    max_y_pt: f64,
    out: &mut Vec<(f64, f64, f64, String)>,
) {
    for (pos, item) in frame.items() {
        let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                let child = local.pre_concat(group.transform);
                collect_spans(&group.frame, child, min_y_pt, max_y_pt, out);
            }
            FrameItem::Text(text) => {
                if text.text.trim().is_empty() {
                    continue;
                }
                let y = local.ty.to_pt();
                if y >= min_y_pt && y <= max_y_pt {
                    let x0 = local.tx.to_pt();
                    let w: f64 = text
                        .glyphs
                        .iter()
                        .map(|g| g.x_advance.at(text.size).to_pt())
                        .sum();
                    out.push((y, x0, x0 + w, text.text.to_string()));
                }
            }
            _ => {}
        }
    }
}

/// Read the text and positions in a real PDF, or `None` without Poppler.
pub fn pdftotext(pdf: &[u8], flags: &[&str]) -> Option<String> {
    poppler("pdftotext", &[flags, &["-", "-"]].concat(), pdf)
}

/// Run a Poppler tool with a PDF on standard input, or return `None` when Poppler is absent.
///
/// Xpdf ships tools with the same names that cannot read standard input, and Git for Windows puts
/// one on PATH, so a tool that does not name Poppler in its version counts as absent.
/// `QUIRE_REQUIRE_POPPLER=1` makes absence a failure, so CI cannot skip these checks unseen.
pub fn poppler(tool: &str, args: &[&str], pdf: &[u8]) -> Option<String> {
    use std::io::{ErrorKind, Write};
    use std::process::{Command, Stdio};
    let is_poppler = match Command::new(tool).arg("-v").output() {
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        version => {
            let version = version.unwrap_or_else(|err| panic!("start {tool}: {err}"));
            String::from_utf8_lossy(&version.stderr).contains("Poppler")
        }
    };
    if !is_poppler {
        let required = std::env::var_os("QUIRE_REQUIRE_POPPLER").is_some_and(|v| v == "1");
        assert!(!required, "{tool} from Poppler is required");
        return None;
    }
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|err| panic!("start {tool}: {err}"));
    child.stdin.take().unwrap().write_all(pdf).unwrap();
    let out = child.wait_with_output().expect("wait for Poppler");
    assert!(
        out.status.success(),
        "{tool} {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(String::from_utf8(out.stdout).expect("Poppler output is UTF-8"))
}

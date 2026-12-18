//! Real books: every `.epub`, `.docx` and `.md` under `QUIRE_CORPUS_DIR`, audited one by one.
//!
//! The corpus is local and never committed. Run with
//! `QUIRE_CORPUS_DIR=/path/to/corpus cargo test --release -p quire-cli --test export_round_trip -- --ignored`.
//! `QUIRE_CORPUS_DIR` takes several folders separated like `PATH`. Set
//! `QUIRE_CORPUS_FILTER=<text>` to audit only books whose path contains it, and
//! `QUIRE_ROUND_TRIP_REPORT=<file.tsv>` to write one row per change for the loss table.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use quire_core::model::{ImagePlacement, ImageRotation, ImageSpec, Project};
use quire_core::session::QuireSession;

use std::time::Instant;

use crate::audit::{Audit, audit, image_ids, warning_name};
use crate::invariants;
use crate::trip::registry;

const CORPUS_ENV: &str = "QUIRE_CORPUS_DIR";
const FILTER_ENV: &str = "QUIRE_CORPUS_FILTER";
const REPORT_ENV: &str = "QUIRE_ROUND_TRIP_REPORT";

type Rule = fn(&Audit) -> Vec<String>;

/// Audits every corpus book against the four rules, then fails listing each violation.
pub fn run() {
    let Some(dirs) = std::env::var_os(CORPUS_ENV) else {
        eprintln!("{CORPUS_ENV} is not set; skipping the corpus");
        return;
    };
    let filter = std::env::var(FILTER_ENV).unwrap_or_default();
    let rules: [(&str, Rule); 5] = [
        ("failed", invariants::failures),
        (
            "one trip",
            invariants::one_trip_loses_only_what_the_format_cannot_hold,
        ),
        ("second trip", invariants::second_trip_changes_nothing),
        (
            "chain",
            invariants::chains_lose_no_more_than_their_weakest_hop,
        ),
        (
            "replace",
            invariants::replacing_with_own_export_keeps_the_book,
        ),
    ];
    let mut report = String::new();
    let mut violations = Vec::new();
    let mut audited = 0;
    for dir in std::env::split_paths(&dirs) {
        if !dir.is_dir() {
            eprintln!("{} is not a folder; skipping", dir.display());
            continue;
        }
        for path in books(&dir) {
            let name = path
                .strip_prefix(&dir)
                .unwrap_or(&path)
                .display()
                .to_string();
            if !name.contains(&filter) {
                continue;
            }
            let started = Instant::now();
            let book = match open_book(&path) {
                Ok(book) => book,
                Err(e) => {
                    eprintln!("{name}: not opened: {e}");
                    continue;
                }
            };
            let audit = audit(&book);
            audited += 1;
            report_rows(&name, &audit, &mut report);
            for (rule, check) in rules {
                for v in check(&audit) {
                    violations.push(format!("{rule}\t{name}\t{v}"));
                }
            }
            eprintln!("{name}: {:.1}s", started.elapsed().as_secs_f64());
        }
    }
    if let Some(path) = std::env::var_os(REPORT_ENV) {
        fs::write(path, report).expect("write report");
    }
    assert!(
        violations.is_empty(),
        "{} violation(s) in {audited} book(s):\n{}",
        violations.len(),
        violations.join("\n")
    );
}

fn books(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e, "epub" | "docx" | "md"))
                && !path
                    .file_name()
                    .is_some_and(|n| n == "README.md" || n == "readme.md")
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out.sort();
    out
}

/// Imports a corpus file, then gives it what a binder adds in Quire: framing on the first
/// picture and an edited caption on the second.
fn open_book(path: &Path) -> Result<Project, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string);
    let mut session = QuireSession::new();
    session
        .import_with_registry(&registry(), name.as_deref(), bytes)
        .map_err(|e| e.to_string())?;
    let mut project = session.project().map_err(|e| e.to_string())?.clone();
    if project.work().is_none() {
        return Err("not a literary book".into());
    }
    let images = image_ids(&project);
    if let Some(first) = images.first() {
        project.image_overrides.insert(
            first.clone(),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                rotation: ImageRotation::Deg90,
                ..ImageSpec::default()
            },
        );
    }
    if let Some(second) = images.get(1) {
        project.image_overrides.insert(
            second.clone(),
            ImageSpec {
                caption_override: Some("A caption written in Quire".into()),
                ..ImageSpec::default()
            },
        );
    }
    Ok(project)
}

/// One TSV row per change: book, scenario, feature, before, after, warnings shown.
fn report_rows(book: &str, audit: &Audit, out: &mut String) {
    let warned = |ws: &[quire_core::diagnostics::StructuredWarning]| {
        let mut names: Vec<String> = ws.iter().map(warning_name).collect();
        names.sort();
        names.dedup();
        names.join(",")
    };
    for t in &audit.trips {
        let scenario = format!("trip {}", t.format.name());
        for c in &t.changes {
            let _ = writeln!(
                out,
                "{book}\t{scenario}\t{}\t{}\t{}\t{}",
                c.feature,
                c.before,
                c.after,
                warned(&t.warnings)
            );
        }
        if !t.drift.is_empty() {
            let first = t.drift[0].replace(['\n', '\t'], " ");
            let _ = writeln!(
                out,
                "{book}\tsecond trip {}\tdrift\t{}\t0\t{}",
                t.format.name(),
                t.drift.len(),
                first.chars().take(300).collect::<String>()
            );
        }
        if !t.exact.is_empty() {
            let first = t.exact[0].replace(['\n', '\t'], " ");
            let _ = writeln!(
                out,
                "{book}\tfirst trip {}\tnot exact\t{}\t0\t{}",
                t.format.name(),
                t.exact.len(),
                first.chars().take(300).collect::<String>()
            );
        }
    }
    for c in &audit.chains {
        let scenario = format!(
            "chain {}",
            c.formats
                .iter()
                .map(|f| f.name())
                .collect::<Vec<_>>()
                .join(">")
        );
        for ch in &c.changes {
            let _ = writeln!(
                out,
                "{book}\t{scenario}\t{}\t{}\t{}\t{}",
                ch.feature,
                ch.before,
                ch.after,
                warned(&c.warnings)
            );
        }
    }
    for r in &audit.replaced {
        let scenario = format!("replace {} {:?}", r.format.name(), r.chapters);
        for q in &r.questions {
            let q = q.replace(['\n', '\t'], " ");
            let _ = writeln!(out, "{book}\t{scenario}\tquestion\t0\t0\t{q}");
        }
        for q in &r.container_questions {
            let q = q.replace(['\n', '\t'], " ");
            let _ = writeln!(out, "{book}\t{scenario}\tcontainer question\t0\t0\t{q}");
        }
        for s in &r.settings_lost {
            let _ = writeln!(out, "{book}\t{scenario}\tsetting lost\t0\t0\t{s}");
        }
        for c in &r.changes {
            let _ = writeln!(
                out,
                "{book}\t{scenario}\t{}\t{}\t{}\t",
                c.feature, c.before, c.after
            );
        }
    }
    for f in &audit.failures {
        let f = f.replace(['\n', '\t'], " ");
        let _ = writeln!(out, "{book}\tfailure\t\t0\t0\t{f}");
    }
}

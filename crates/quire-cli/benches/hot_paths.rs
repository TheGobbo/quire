//! Times the core hot paths on the 3,000-chapter book from `web/bench/large-book.mjs`.
//!
//! `make bench` runs it. Every scenario gets its own process, so its peak memory is its own and no
//! cache crosses over. A scenario reports the fastest and the median sample: the fastest is the
//! stable one on a busy machine, and `scripts/bench.mjs` compares it with the checked-in baseline.

use std::env;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use quire_core::command::{
    CompileBookArgs, CoreCommand, CoreOutput, EditTextCommand, ImposePdfArgs, InspectStructureArgs,
    PhysicalSplitsCommand, PreviewChapterArgs, SetImpositionArgs,
};
use quire_core::error::format_error_chain;
use quire_core::importer::ImporterRegistry;
use quire_core::model::{ImpositionFormat, NodeId};
use quire_core::session::{ImpositionPatch, QuireSession};
use quire_core::typeset::PreviewFormat;
use quire_import_epub::EpubImporter;
use serde_json::{Value, json};

/// The allocator and thread count match the `quire` binary, which would otherwise not be timed.
#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const MAX_RAYON_THREADS: usize = 8;

/// Pages per book of the split. 800 pages sew into one thick but bindable book.
const SPLIT_TARGET_PAGES: usize = 800;

/// Pages the Studio asks for in one live preview window.
const PREVIEW_WINDOW: usize = 6;

type Failure = Box<dyn std::error::Error>;

struct Scenario {
    name: &'static str,
    run: fn(&mut Bench) -> Result<(), Failure>,
    /// Takes minutes and several GiB, so it runs only with `--unlimited`.
    unlimited: bool,
}

const SCENARIOS: &[Scenario] = &[
    scenario("epub_import", epub_import),
    scenario("structure_report", structure_report),
    scenario("split_preview", split_preview),
    scenario("split_apply", split_apply),
    scenario("preview_chapter", preview_chapter),
    scenario("preview_next_window", preview_next_window),
    scenario("paragraph_edit", paragraph_edit),
    scenario("edit_to_preview", edit_to_preview),
    scenario("project_save", project_save),
    scenario("project_open", project_open),
    scenario("compile_volume", compile_volume),
    scenario("impose_folio", impose_folio),
    scenario("impose_again", impose_again),
    scenario("impose_quarto", impose_quarto),
    scenario("pdf_import", pdf_import),
    Scenario {
        name: "unlimited_compile",
        run: unlimited_compile,
        unlimited: true,
    },
    Scenario {
        name: "unlimited_impose",
        run: unlimited_impose,
        unlimited: true,
    },
];

const fn scenario(name: &'static str, run: fn(&mut Bench) -> Result<(), Failure>) -> Scenario {
    Scenario {
        name,
        run,
        unlimited: false,
    }
}

struct Bench {
    book: PathBuf,
    samples_ms: Vec<f64>,
    /// The highest of the timed parts, without the setup before each of them.
    peak_rss_mib: Option<f64>,
    /// What the scenario worked on, so a faster time on less work is visible.
    work: Value,
}

impl Bench {
    fn time<T>(&mut self, op: impl FnOnce() -> T) -> T {
        reset_peak_rss();
        let start = Instant::now();
        let out = black_box(op());
        self.samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        if let Some(peak) = peak_rss_mib() {
            self.peak_rss_mib = Some(self.peak_rss_mib.map_or(peak, |highest| highest.max(peak)));
        }
        out
    }

    fn import(&self) -> Result<QuireSession, Failure> {
        let mut session = session_with_fonts()?;
        session.import_with_registry(&registry(), Some("book.epub"), fs::read(&self.book)?)?;
        Ok(session)
    }

    /// The imported book split into bindable volumes, with the chapters of the first one.
    fn split_book(&self) -> Result<(QuireSession, Vec<NodeId>), Failure> {
        let mut session = self.import()?;
        let CoreOutput::PhysicalSplits(volumes) = session.execute(auto_split(false))? else {
            return Err("auto split returned another output".into());
        };
        let chapters = volumes.first().ok_or("no volumes")?.node_ids.clone();
        Ok((session, chapters))
    }

    fn compiled_book(&self) -> Result<QuireSession, Failure> {
        let (mut session, _) = self.split_book()?;
        compile(&mut session)?;
        Ok(session)
    }
}

/// A session with the same four bundled faces both runtimes start with.
fn session_with_fonts() -> Result<QuireSession, Failure> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/public/fonts");
    let mut session = QuireSession::new();
    for face in ["Regular", "Italic", "Bold", "BoldItalic"] {
        session.add_font_bytes(fs::read(dir.join(format!("LiberationSerif-{face}.ttf")))?);
    }
    Ok(session)
}

fn registry() -> ImporterRegistry {
    ImporterRegistry::new().with_importer(EpubImporter)
}

fn auto_split(dry_run: bool) -> CoreCommand {
    CoreCommand::SetPhysicalSplits(PhysicalSplitsCommand::Auto {
        node_ids: None,
        target_pages: SPLIT_TARGET_PAGES,
        title_prefix: None,
        subtitle_pattern: None,
        respect_containers: false,
        dry_run,
        expected_state_version: None,
    })
}

fn preview(
    session: &mut QuireSession,
    node_id: NodeId,
    page_offset: usize,
) -> Result<usize, Failure> {
    let output = session.execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
        volume_id: 1,
        node_id: Some(node_id),
        max_pages: PREVIEW_WINDOW,
        page_offset,
        allow_unassigned: true,
        format: PreviewFormat::Svg,
        page_kind: None,
        added_page_id: None,
    }))?;
    let CoreOutput::ChapterPreview(preview) = output else {
        return Err("preview returned another output".into());
    };
    Ok(preview.svgs.len())
}

/// Replaces the second paragraph, with text that differs per `round` so no edit is a no-op.
fn edit(session: &mut QuireSession, node_id: NodeId, round: usize) -> Result<(), Failure> {
    session.execute(CoreCommand::EditText(EditTextCommand::EditBlock {
        node_id,
        block_index: 2,
        new_text: Some(format!(
            "The binder corrected this paragraph by hand, pass {round}, then read the spread again."
        )),
        format: None,
        align: None,
        expected_state_version: None,
    }))?;
    Ok(())
}

fn compile(session: &mut QuireSession) -> Result<usize, Failure> {
    let output = session.execute(CoreCommand::CompileBook(CompileBookArgs { volume_id: 1 }))?;
    let CoreOutput::BookCompiled(diagnostics) = output else {
        return Err("compile returned another output".into());
    };
    Ok(diagnostics.total_pages)
}

fn impose(session: &mut QuireSession) -> Result<Value, Failure> {
    let output = session.execute(CoreCommand::ImposePdf(ImposePdfArgs {
        volume_id: 1,
        signature_index: None,
        all_signatures_zip: false,
    }))?;
    let CoreOutput::ImposedPdf(imposed) = output else {
        return Err("imposition returned another output".into());
    };
    Ok(json!({ "sides": imposed.output_pdf_pages, "bytes": imposed.pdf_bytes.len() }))
}

fn set_imposition(session: &mut QuireSession, patch: ImpositionPatch) -> Result<(), Failure> {
    session.execute(CoreCommand::SetImposition(Box::new(SetImpositionArgs {
        volume_id: 1,
        patch,
        reset_page_paper: false,
    })))?;
    Ok(())
}

fn epub_import(bench: &mut Bench) -> Result<(), Failure> {
    for _ in 0..4 {
        let bytes = fs::read(&bench.book)?;
        let mut session = session_with_fonts()?;
        let report =
            bench.time(|| session.import_with_registry(&registry(), Some("book.epub"), bytes))?;
        bench.work = json!({ "chapters": report.chapter_count, "words": report.total_words });
    }
    Ok(())
}

fn structure_report(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, _) = bench.split_book()?;
    for tree_offset in 0..12 {
        bench.time(|| {
            session.execute(CoreCommand::InspectStructure(InspectStructureArgs {
                tree_offset,
                tree_limit: 4_000,
            }))
        })?;
    }
    Ok(())
}

fn split_preview(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = bench.import()?;
    for _ in 0..8 {
        bench.time(|| session.execute(auto_split(true)))?;
    }
    Ok(())
}

fn split_apply(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = bench.import()?;
    for _ in 0..6 {
        let output = bench.time(|| session.execute(auto_split(false)))?;
        if let CoreOutput::PhysicalSplits(volumes) = output {
            bench.work = json!({ "volumes": volumes.len() });
        }
        session.undo()?;
    }
    Ok(())
}

/// Opening a chapter that was not open before.
fn preview_chapter(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for &chapter in chapters.iter().skip(20).step_by(5).take(16) {
        let pages = bench.time(|| preview(&mut session, chapter, 0))?;
        bench.work = json!({ "pages": pages });
    }
    Ok(())
}

/// Scrolling on inside the chapter that is already open.
fn preview_next_window(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for &chapter in chapters.iter().skip(20).step_by(5).take(16) {
        preview(&mut session, chapter, 0)?;
        let pages = bench.time(|| preview(&mut session, chapter, 2))?;
        bench.work = json!({ "pages": pages });
    }
    Ok(())
}

fn paragraph_edit(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for round in 0..12 {
        bench.time(|| edit(&mut session, chapters[20], round))?;
    }
    Ok(())
}

/// Typing in the open chapter: the edit, the structure refresh and the redrawn spread.
fn edit_to_preview(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    preview(&mut session, chapters[20], 0)?;
    for round in 0..12 {
        bench.time(|| -> Result<(), Failure> {
            edit(&mut session, chapters[20], round)?;
            session.execute(CoreCommand::InspectStructure(
                InspectStructureArgs::default(),
            ))?;
            preview(&mut session, chapters[20], 0)?;
            Ok(())
        })?;
    }
    Ok(())
}

fn project_save(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for round in 0..4 {
        // An edit in between, as every autosave follows one.
        edit(&mut session, chapters[20], round)?;
        let bytes = bench.time(|| session.export_project_archive())?;
        bench.work = json!({ "bytes": bytes.len() });
    }
    Ok(())
}

fn project_open(bench: &mut Bench) -> Result<(), Failure> {
    let archive = bench.split_book()?.0.export_project_archive()?;
    for _ in 0..4 {
        let mut session = session_with_fonts()?;
        bench.time(|| session.load_project_archive(&archive))?;
    }
    Ok(())
}

fn compile_volume(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for round in 0..4 {
        // The edit drops the compiled book, so every sample typesets it again.
        edit(&mut session, chapters[20], round)?;
        let pages = bench.time(|| compile(&mut session))?;
        bench.work = json!({ "pages": pages });
    }
    Ok(())
}

/// The first imposed sheets after a compile, which also parses the typeset PDF.
fn impose_folio(bench: &mut Bench) -> Result<(), Failure> {
    let (mut session, chapters) = bench.split_book()?;
    for round in 0..4 {
        edit(&mut session, chapters[20], round)?;
        compile(&mut session)?;
        bench.work = bench.time(|| impose(&mut session))?;
    }
    Ok(())
}

/// Changing an imposition setting with the sheets already on screen.
fn impose_again(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = bench.compiled_book()?;
    impose(&mut session)?;
    for round in 0..8 {
        let creep_mm = Some(0.1 * f64::from(round));
        set_imposition(
            &mut session,
            ImpositionPatch {
                creep_mm,
                ..ImpositionPatch::default()
            },
        )?;
        bench.work = bench.time(|| impose(&mut session))?;
    }
    Ok(())
}

fn impose_quarto(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = bench.compiled_book()?;
    set_imposition(
        &mut session,
        ImpositionPatch {
            format: Some(ImpositionFormat::Quarto),
            ..ImpositionPatch::default()
        },
    )?;
    for _ in 0..6 {
        bench.work = bench.time(|| impose(&mut session))?;
    }
    Ok(())
}

fn pdf_import(bench: &mut Bench) -> Result<(), Failure> {
    let session = bench.compiled_book()?;
    let pdf = session.compiled_pdf(1).ok_or("no compiled PDF")?.to_vec();
    drop(session);
    for _ in 0..6 {
        let (mut session, bytes) = (session_with_fonts()?, pdf.clone());
        let report = bench.time(|| session.import_pdf(Some("book.pdf"), bytes))?;
        bench.work = json!({ "pages": report.pdf_source.map(|source| source.page_count) });
    }
    Ok(())
}

/// The whole serial as one book, with the page ceiling off.
fn unlimited_book(bench: &Bench) -> Result<QuireSession, Failure> {
    let mut session = bench.import()?;
    session.set_session_limits(None, Some(Some(0)));
    Ok(session)
}

fn unlimited_compile(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = unlimited_book(bench)?;
    let pages = bench.time(|| compile(&mut session))?;
    let bytes = session.compiled_pdf(1).map(<[u8]>::len);
    bench.work = json!({ "pages": pages, "bytes": bytes });
    Ok(())
}

fn unlimited_impose(bench: &mut Bench) -> Result<(), Failure> {
    let mut session = unlimited_book(bench)?;
    compile(&mut session)?;
    bench.work = bench.time(|| impose(&mut session))?;
    Ok(())
}

/// Starts a new high-water mark at the memory in use now.
fn reset_peak_rss() {
    #[cfg(target_os = "linux")]
    let _ = fs::write("/proc/self/clear_refs", "5");
}

/// Peak resident memory in MiB, or `None` where the system has no such counter.
fn peak_rss_mib() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kib: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024.0)
}

fn round(value: f64, digits: i32) -> f64 {
    let scale = 10f64.powi(digits);
    (value * scale).round() / scale
}

fn run_scenario(scenario: &Scenario, book: &Path) -> Result<Value, Failure> {
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.min(MAX_RAYON_THREADS))
        .build_global()?;
    let mut bench = Bench {
        book: book.to_path_buf(),
        samples_ms: Vec::new(),
        peak_rss_mib: None,
        work: Value::Null,
    };
    (scenario.run)(&mut bench)?;
    bench.samples_ms.sort_by(f64::total_cmp);
    let samples = &bench.samples_ms;
    Ok(json!({
        "min_ms": round(samples[0], 2),
        "median_ms": round(samples[samples.len() / 2], 2),
        "samples": samples.len(),
        "peak_rss_mib": bench.peak_rss_mib.map(|mib| round(mib, 0)),
        "work": bench.work,
    }))
}

/// Runs one scenario in a fresh process and returns the JSON it prints.
fn spawn_scenario(name: &str, book: &Path) -> Result<Value, Failure> {
    let output = Command::new(env::current_exe()?)
        .arg("--scenario")
        .arg(name)
        .arg("--book")
        .arg(book)
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!("{name} failed: {}", output.status).into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn run() -> Result<(), Failure> {
    let (mut book, mut out, mut only, mut scenario) = (None, None, None, None);
    let mut unlimited = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--book" => book = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--only" => only = Some(value()?),
            "--scenario" => scenario = Some(value()?),
            "--unlimited" => unlimited = true,
            // Cargo adds it to every bench run.
            "--bench" => {}
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let book = book.ok_or("--book PATH is required; `make bench` passes it")?;
    if let Some(name) = scenario {
        let scenario = SCENARIOS
            .iter()
            .find(|s| s.name == name)
            .ok_or("unknown scenario")?;
        println!("{}", run_scenario(scenario, &book)?);
        return Ok(());
    }

    let mut results = serde_json::Map::new();
    println!(
        "{:<22}{:>12}{:>12}{:>12}",
        "core", "min ms", "median ms", "peak MiB"
    );
    for scenario in SCENARIOS {
        let wanted = only
            .as_ref()
            .map_or(unlimited || !scenario.unlimited, |filter| {
                scenario.name.contains(filter.as_str())
            });
        if !wanted {
            continue;
        }
        let result = spawn_scenario(scenario.name, &book)?;
        println!(
            "{:<22}{:>12}{:>12}{:>12}  {}",
            scenario.name,
            result["min_ms"].to_string(),
            result["median_ms"].to_string(),
            result["peak_rss_mib"].to_string(),
            result["work"],
        );
        results.insert(scenario.name.into(), result);
    }
    if let Some(out) = out {
        fs::write(out, serde_json::to_string_pretty(&results)?)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bench: {}", format_error_chain(error.as_ref()));
            ExitCode::FAILURE
        }
    }
}

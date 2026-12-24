//! Measures every part of the round-trip guarantee on one book.

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};

use quire_core::archive::export_project_archive;
use quire_core::diagnostics::StructuredWarning;
use quire_core::model::{AssetId, Block, ImageSpec, LiteraryNode, NodeId, Project};
use quire_core::session::ApplyReplaceManuscriptArgs;
use quire_core::testkit::book_diff::{
    Change, Inventory, manuscript_as_exported, printed_titles, work_differences,
};

use crate::limits::{Allowance, limits};
use crate::trip::{Chapters, Format, Trip, chain, export, open, registry};

/// The chains the guarantee covers: every manuscript format feeds every other one.
pub const CHAINS: [&[Format]; 4] = [
    &[Format::Epub, Format::Docx, Format::Markdown, Format::Epub],
    &[
        Format::DocxBook,
        Format::Epub,
        Format::Docx,
        Format::DocxBook,
    ],
    &[Format::Docx, Format::Markdown, Format::Epub, Format::Docx],
    &[
        Format::Markdown,
        Format::Epub,
        Format::Docx,
        Format::Markdown,
    ],
];

/// What one trip through a format did to a book.
pub struct OneTrip {
    pub format: Format,
    pub changes: Vec<Change>,
    pub warnings: Vec<StructuredWarning>,
    /// Differences between the first and second trip: a fixed point has none.
    pub drift: Vec<String>,
    /// Differences between the book and its first trip through a manuscript format that declares
    /// no limits beyond Quire settings: such a format holds the whole manuscript, so it comes
    /// back exactly.
    pub exact: Vec<String>,
}

pub struct ChainTrip {
    pub formats: &'static [Format],
    pub changes: Vec<Change>,
    pub warnings: Vec<StructuredWarning>,
}

/// Replacing a book's manuscript with Quire's own export of it.
pub struct Replaced {
    pub format: Format,
    pub chapters: Chapters,
    /// Questions the staged plan asks the user (review rows, removed or added chapters), apart
    /// from those about containers.
    pub questions: Vec<String>,
    /// Questions about the book's containers (parts, volumes): lost, or renamed. A format that
    /// flattens nesting changes them.
    pub container_questions: Vec<String>,
    /// Chapters left out of print that the file lacked and the replacement kept.
    pub excluded_chapters_kept: usize,
    /// Settings, framing and captions that differ after the replacement.
    pub settings_lost: Vec<String>,
    pub changes: Vec<Change>,
}

pub struct Audit {
    pub trips: Vec<OneTrip>,
    pub chains: Vec<ChainTrip>,
    pub replaced: Vec<Replaced>,
    /// Steps that failed outright, with their panic message.
    pub failures: Vec<String>,
}

fn guarded<T>(label: String, failures: &mut Vec<String>, f: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(e) => {
            let msg = e
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            failures.push(format!("{label}: {msg}"));
            None
        }
    }
}

pub fn audit(project: &Project) -> Audit {
    let before = Inventory::of_project(project);
    let mut failures = Vec::new();
    let mut trips = Vec::new();
    for format in Format::ALL {
        let Some(t) = guarded(format!("trip {}", format.name()), &mut failures, || {
            one_trip(project, &before, format)
        }) else {
            continue;
        };
        trips.push(t);
    }
    let mut chains = Vec::new();
    for formats in CHAINS {
        let label = formats
            .iter()
            .map(|f| f.name())
            .collect::<Vec<_>>()
            .join(">");
        if let Some(Trip {
            project: after,
            warnings,
        }) = guarded(format!("chain {label}"), &mut failures, || {
            chain(project, formats, Chapters::All)
        }) {
            chains.push(ChainTrip {
                formats,
                changes: before.changes_to(&Inventory::of_project(&after)),
                warnings,
            });
        }
    }
    let mut replaced = Vec::new();
    for chapters in [Chapters::Printed, Chapters::All] {
        for format in Format::MANUSCRIPT {
            let label = format!("replace {} {chapters:?}", format.name());
            if let Some(r) = guarded(label, &mut failures, || {
                replace_with_own_export(project, &before, format, chapters)
            }) {
                replaced.push(r);
            }
        }
    }
    Audit {
        trips,
        chains,
        replaced,
        failures,
    }
}

/// Trips and chains export every chapter, so that what a format holds is measured apart from the
/// default export leaving out chapters that are left out of print.
fn one_trip(project: &Project, before: &Inventory, format: Format) -> OneTrip {
    let first = chain(project, &[format], Chapters::All);
    let second = chain(&first.project, &[format], Chapters::All);
    let drift = if format == Format::Quire {
        // A copy must hold the whole project, so it is compared with the book itself.
        let archive = |p: &Project| export_project_archive(p).expect("write .quire");
        let mut d = work_differences(
            project.work().expect("literary"),
            first.project.work().expect("literary"),
        );
        d.extend(settings_lost(project, &first.project));
        if d.is_empty() && archive(project) != archive(&first.project) {
            d.push("the .quire copy writes different bytes".to_string());
        }
        d
    } else {
        work_differences(
            first.project.work().expect("literary"),
            second.project.work().expect("literary"),
        )
    };
    // Quire settings live outside the manuscript, which is all the comparison looks at.
    let holds_whole_manuscript = limits(format)
        .iter()
        .all(|l| l.allowance == Allowance::QuireSetting);
    let exact = if format != Format::Quire && holds_whole_manuscript {
        work_differences(
            &manuscript_as_exported(project).expect("literary"),
            first.project.work().expect("literary"),
        )
    } else {
        Vec::new()
    };
    OneTrip {
        format,
        changes: before.changes_to(&Inventory::of_project(&first.project)),
        warnings: first.warnings,
        drift,
        exact,
    }
}

fn replace_with_own_export(
    project: &Project,
    before: &Inventory,
    format: Format,
    chapters: Chapters,
) -> Replaced {
    let mut session = open(project);
    let file = export(project, format, chapters);
    let report = session
        .stage_replace_manuscript(
            &registry(),
            Some(&file.filename),
            file.bytes,
            Default::default(),
        )
        .unwrap_or_else(|e| panic!("stage: {e}"));
    let mut questions = Vec::new();
    for row in &report.review_rows {
        questions.push(format!("review {row:?}"));
    }
    for c in &report.removed_chapters {
        questions.push(format!("removed chapter {c:?}"));
    }
    for c in &report.added_chapters {
        questions.push(format!("added chapter {c:?}"));
    }
    let containers = container_titles(project);
    let mut container_questions = Vec::new();
    for c in &report.lost_containers {
        container_questions.push(format!("lost container {c:?}"));
    }
    for c in &report.lost_user_renames_or_exclusions {
        let q = format!("lost rename or exclusion {c:?}");
        if containers.contains(c) {
            container_questions.push(q);
        } else {
            questions.push(q);
        }
    }
    if report.images_dropped_overrides > 0 {
        questions.push(format!(
            "dropped {} picture setting(s)",
            report.images_dropped_overrides
        ));
    }
    for c in &report.added_pages_dropped {
        questions.push(format!("dropped added page {c:?}"));
    }
    session
        .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: report.stage_id.clone(),
            expected_state_version: report.state_version,
            source_digest: report.source_digest.clone(),
        })
        .unwrap_or_else(|e| panic!("apply: {e}"));
    let after = session.project().expect("replaced project").clone();
    // A replacement forgets which blocks stay with the next one, and its report says how many.
    let mut expected = project.clone();
    let mut forgotten = 0;
    for volume in &mut expected.volumes {
        let kept = std::mem::take(&mut volume.layout.keep_with_next_blocks);
        forgotten += kept.values().map(BTreeSet::len).sum::<usize>();
    }
    if report.keep_with_next_cleared != forgotten {
        questions.push(format!(
            "forgot {forgotten} kept block(s), said {}",
            report.keep_with_next_cleared
        ));
    }
    Replaced {
        format,
        chapters,
        questions,
        container_questions,
        excluded_chapters_kept: report.excluded_chapters_kept,
        settings_lost: settings_lost(&expected, &after),
        changes: before.changes_to(&Inventory::of_project(&after)),
    }
}

/// Book settings and per-picture settings that a replacement did not carry over. Pictures match
/// by their bytes, because a re-import gives them new asset IDs.
fn settings_lost(before: &Project, after: &Project) -> Vec<String> {
    let mut lost = Vec::new();
    for (i, (b, a)) in before.volumes.iter().zip(&after.volumes).enumerate() {
        if with_pictures(before, json(&b.layout)) != with_pictures(after, json(&a.layout)) {
            lost.push(format!("volume {i} layout"));
        }
        if json(&b.imposition) != json(&a.imposition) {
            lost.push(format!("volume {i} imposition"));
        }
        if json(&b.toc) != json(&a.toc) {
            lost.push(format!("volume {i} contents"));
        }
    }
    if before.volumes.len() != after.volumes.len() {
        lost.push(format!(
            "volumes {} -> {}",
            before.volumes.len(),
            after.volumes.len()
        ));
    }
    let specs_by_bytes = |p: &Project| -> BTreeSet<(Vec<u8>, String)> {
        let Some(work) = p.work() else {
            return BTreeSet::new();
        };
        p.image_overrides
            .iter()
            .filter(|(_, spec)| **spec != ImageSpec::default())
            .filter_map(|(id, spec)| {
                let asset = work.assets.get(id)?;
                Some((asset.bytes.to_vec(), format!("{spec:?}")))
            })
            .collect()
    };
    let (sb, sa) = (specs_by_bytes(before), specs_by_bytes(after));
    let dropped = sb.difference(&sa).count();
    if dropped > 0 {
        lost.push(format!("{dropped} picture setting(s)"));
    }
    lost
}

/// Settings structs do not implement `PartialEq`, so they compare as JSON.
fn json<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).expect("settings json")
}

/// `settings` with the bytes of each picture of `project` in place of its asset ID.
fn with_pictures(project: &Project, settings: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match settings {
        Value::String(s) => {
            let id = AssetId(s);
            let of_book = project.work().and_then(|w| w.assets.get(&id));
            match of_book.or_else(|| project.custom_assets.get(&id)) {
                Some(asset) => Value::from(asset.bytes.as_slice()),
                None => Value::String(id.0),
            }
        }
        Value::Array(items) => items
            .into_iter()
            .map(|v| with_pictures(project, v))
            .collect(),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(k, v)| (k, with_pictures(project, v)))
            .collect(),
        other => other,
    }
}

/// Every image asset in reading order, for books that decorate their own pictures.
pub fn image_ids(project: &Project) -> Vec<AssetId> {
    fn walk(nodes: &[LiteraryNode], out: &mut Vec<AssetId>) {
        for n in nodes {
            blocks(&n.blocks, out);
            walk(&n.children, out);
        }
    }
    fn blocks(bs: &[Block], out: &mut Vec<AssetId>) {
        for b in bs {
            match b {
                Block::Image { asset_id, .. } if !out.contains(asset_id) => {
                    out.push(asset_id.clone())
                }
                Block::BlockQuote(inner) => blocks(inner, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    if let Some(w) = project.work() {
        walk(&w.tree, &mut out);
    }
    out
}

/// A short name for the warning a user saw, for reports.
pub fn warning_name(w: &StructuredWarning) -> String {
    w.detail
        .as_ref()
        .and_then(|d| serde_json::to_value(d).ok())
        .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_string))
        .unwrap_or_else(|| format!("{:?}", w.code))
}

/// Printed titles of the nodes that hold other nodes, as the Replace report names them. A title
/// that a chapter also prints is left out, so a question about that chapter is never taken for a
/// question about a container.
fn container_titles(project: &Project) -> BTreeSet<String> {
    fn walk(
        nodes: &[LiteraryNode],
        titles: &HashMap<NodeId, String>,
        containers: &mut BTreeSet<String>,
        chapters: &mut BTreeSet<String>,
    ) {
        for n in nodes {
            let title = titles
                .get(&n.id)
                .cloned()
                .unwrap_or_else(|| n.title.clone());
            if n.children.is_empty() {
                chapters.insert(title);
            } else {
                containers.insert(title);
                walk(&n.children, titles, containers, chapters);
            }
        }
    }
    let titles = printed_titles(project);
    let (mut containers, mut chapters) = (BTreeSet::new(), BTreeSet::new());
    if let Some(work) = project.work() {
        walk(&work.tree, &titles, &mut containers, &mut chapters);
    }
    containers.difference(&chapters).cloned().collect()
}

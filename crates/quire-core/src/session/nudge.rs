//! Tighten short endings in a copy of the volume. Check and Apply share the verified result.

use std::collections::{HashMap, HashSet};

use crate::diagnostics::{BookDiagnostics, StructuredWarning, WarningCode, WarningDetail};
use crate::error::SessionError;
use crate::model::bounds::BOUNDS;
use crate::model::{ChapterStart, LayoutSpec, NodeId, PhysicalBook};
use crate::trace::Stopwatch;
use crate::typeset::{
    CompileOptions, CompiledBook, MemoryProfile, compile_book_with_cache,
    compile_document_with_cache, encode_compiled_pdf, markup::body_leading_gap_pt, shared_library,
};

use super::layout_ops::append_unassigned_chapter_warning;
use super::{NudgeAction, NudgeReport, QuireSession};

pub(super) struct CachedNudgePreview {
    pub(super) report: NudgeReport,
    max_leading_delta_pt: f64,
    max_tracking_em: f64,
    compiled: Option<CompiledBook>,
}

/// A saved adjustment may already be below solid. Never loosen it or rewrite a disabled axis.
fn tighten(current: f64, reduction: f64, floor: f64) -> f64 {
    (current - reduction).max(floor).min(current)
}

fn propose(
    layout: &LayoutSpec,
    before: &BookDiagnostics,
    spans: &HashMap<NodeId, usize>,
    max_lead: f64,
    max_track: f64,
) -> Vec<NudgeAction> {
    let bounds = &BOUNDS.chapter_override;
    let min_lead = bounds
        .leading_delta_pt
        .min
        .max(-body_leading_gap_pt(layout));
    let mut actions = Vec::new();
    for tail in &before.short_trailing_pages {
        let Some(&pages) = spans.get(&tail.node_id) else {
            continue;
        };
        // A long chapter needs a gentler reduction per line to pull back the same short ending.
        let raw = tail.trailing_lines as f64 * 0.65 / pages.max(2) as f64;
        let (lead, fraction) = if max_lead > 1e-6 {
            let needed = raw.clamp(0.12_f64.min(max_lead), max_lead);
            let rounded = (needed * 100.0).round() / 100.0;
            (rounded.min(max_lead), (needed / max_lead).clamp(0.25, 1.0))
        } else {
            (0.0, (raw / 0.5).clamp(0.25, 1.0))
        };
        let track = (max_track * fraction * 10000.0).round() / 10000.0;
        let current = layout.chapter_overrides.get(&tail.node_id);
        let old_lead = current.map_or(0.0, |o| o.leading_delta_pt);
        let old_track = current.map_or(0.0, |o| o.tracking_em);
        let leading_delta_pt = tighten(old_lead, lead, min_lead);
        let tracking_em = tighten(old_track, track.min(max_track), bounds.tracking_em.min);
        if leading_delta_pt != old_lead || tracking_em != old_track {
            actions.push(NudgeAction {
                node_id: tail.node_id,
                title: tail.title.clone(),
                before_trailing_lines: tail.trailing_lines,
                leading_delta_pt,
                tracking_em,
                resolved: false,
            });
        }
    }
    actions
}

fn apply_adjustments<'a>(book: &mut PhysicalBook, actions: impl Iterator<Item = &'a NudgeAction>) {
    for action in actions {
        let entry = book
            .layout
            .chapter_overrides
            .entry(action.node_id)
            .or_default();
        entry.leading_delta_pt = action.leading_delta_pt;
        entry.tracking_em = action.tracking_em;
    }
}

/// A longer final page also disappears from the short-end list. Require a real page saved.
fn shorter_chapters(spans: &HashMap<NodeId, usize>, after: &BookDiagnostics) -> HashSet<NodeId> {
    let mut shorter: HashSet<_> = after
        .chapters
        .iter()
        .filter_map(|c| {
            spans
                .get(&c.node_id)
                .is_some_and(|&old| c.page_span < old)
                .then_some(c.node_id)
        })
        .collect();
    for tail in &after.short_trailing_pages {
        shorter.remove(&tail.node_id);
    }
    shorter
}

fn print_damage(
    warning: &StructuredWarning,
) -> Option<(WarningCode, Option<usize>, &str, &[usize])> {
    let text = match warning.detail.as_ref()? {
        WarningDetail::TextOutsideTrim { sample, .. }
        | WarningDetail::ChapterFolioOverlap { sample, .. } => sample.as_str(),
        WarningDetail::LineOverflow {
            clipped: true,
            snippet,
            ..
        } => snippet.as_str(),
        WarningDetail::BackPageClipped { .. } | WarningDetail::CreepClipsPage { .. } => "",
        _ => return None,
    };
    Some((
        warning.code,
        warning.page,
        text,
        warning.hidden_page_signatures(),
    ))
}

fn adds_print_damage(before: &BookDiagnostics, after: &BookDiagnostics) -> bool {
    let original: HashSet<_> = before
        .structured_warnings
        .iter()
        .filter_map(print_damage)
        .collect();
    after
        .structured_warnings
        .iter()
        .filter_map(print_damage)
        .any(|issue| !original.contains(&issue))
}

impl QuireSession {
    /// Applies additional reductions within each limit only when they save the chapter a page.
    pub fn nudge_trailing_pages(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
    ) -> Result<NudgeReport, SessionError> {
        self.nudge_trailing_pages_with_version(
            volume_id,
            max_leading_delta_pt,
            max_tracking_em,
            dry_run,
            None,
        )
    }

    pub fn nudge_trailing_pages_with_version(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
        dry_run: bool,
        expected_state_version: Option<u64>,
    ) -> Result<NudgeReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("nudge_trailing_pages")?;
            self.check_expected_state_version(expected_state_version)?;
            BOUNDS.nudge.max_leading_delta_pt.check(
                "max_leading_delta_pt",
                max_leading_delta_pt,
                None,
            )?;
            BOUNDS
                .nudge
                .max_tracking_em
                .check("max_tracking_em", max_tracking_em, None)?;

            let matches = self.nudge_cache.as_ref().is_some_and(|c| {
                c.report.volume_id == volume_id
                    && c.report.state_version == self.state_version
                    && c.max_leading_delta_pt == max_leading_delta_pt
                    && c.max_tracking_em == max_tracking_em
            });
            let mut checked = if matches {
                self.nudge_cache.take().expect("checked cache key")
            } else {
                self.check_nudge(volume_id, max_leading_delta_pt, max_tracking_em)?
            };
            let mut candidate = self
                .project()?
                .volume(volume_id)
                .ok_or(SessionError::VolumeNotFound(volume_id))?
                .clone();
            apply_adjustments(
                &mut candidate,
                checked.report.actions.iter().filter(|a| a.resolved),
            );
            if dry_run {
                self.book_edit_capacity(&candidate)?;
                if self.memory_profile == MemoryProfile::LowMemory {
                    checked.compiled = None;
                }
                let report = checked.report.clone();
                self.nudge_cache = Some(checked);
                return Ok(report);
            }

            let mut report = checked.report;
            report.dry_run = false;
            if !report.actions.iter().any(|a| a.resolved) {
                return Ok(report);
            }
            let resolved = || report.actions.iter().filter(|a| a.resolved);
            let compiled = match checked.compiled {
                Some(book) => book,
                None => {
                    // LowMemory retains the checked offsets but no second PDF. Rebuild the same
                    // subset before touching the project, so a compile error costs no undo step.
                    let start = Stopwatch::start();
                    let result = self.compile_nudge_candidate(volume_id, resolved());
                    self.record_result("compile_book", &start, result, |book| {
                        format!(
                            "vol={volume_id} pages={} nudge",
                            book.diagnostics.total_pages
                        )
                    })?
                }
            };
            self.commit_book(
                "nudge_trailing_pages",
                candidate,
                Self::invalidate_nudge_volume,
            )?;
            self.insert_compiled_book(volume_id, compiled);
            report.state_version = self.state_version;
            Ok(report)
        })();
        self.record_result("nudge_trailing_pages", &sw, res, |r| {
            format!(
                "vol={volume_id} dry_run={dry_run} pages={}->{} short={}->{}",
                r.before_pages, r.after_pages, r.before_short_trailing, r.after_short_trailing
            )
        })
    }

    fn check_nudge(
        &mut self,
        volume_id: u32,
        max_leading_delta_pt: f64,
        max_tracking_em: f64,
    ) -> Result<CachedNudgePreview, SessionError> {
        let before = self.compile_and_inspect(volume_id)?;
        let layout = &self
            .project()?
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?
            .layout;
        let same_page = layout.chapter_start == ChapterStart::SamePage;
        let spans = before
            .chapters
            .iter()
            .map(|c| (c.node_id, c.page_span))
            .collect();
        let mut actions = propose(
            layout,
            &before,
            &spans,
            max_leading_delta_pt,
            max_tracking_em,
        );
        let mut structured_warnings = Vec::new();
        let mut compiled = None;
        let mut accepted_diagnostics: Option<BookDiagnostics> = None;
        if !actions.is_empty() {
            // Trial passes compile to a Typst `PagedDocument` without running `typst_pdf::pdf`,
            // avoiding 1-3 wasted full PDF encodings on discarded candidates or LowMemory dry runs.
            let (mut doc, mut diag, mut warns) =
                self.compile_nudge_trial(volume_id, actions.iter())?;
            let shorter = shorter_chapters(&spans, &diag);
            for action in &mut actions {
                action.resolved = shorter.contains(&action.node_id);
            }
            let selected = actions.iter().filter(|a| a.resolved).count();
            // Removing unsuccessful attempts can move other chapters. Check the exact subset
            // once, then decline the group if it no longer works instead of compiling per chapter.
            let mut stable = selected > 0;
            if selected > 0 && selected < actions.len() {
                drop(doc);
                self.memory_profile.evict_typst_cache();
                (doc, diag, warns) =
                    self.compile_nudge_trial(volume_id, actions.iter().filter(|a| a.resolved))?;
                let shorter = shorter_chapters(&spans, &diag);
                stable = actions
                    .iter()
                    .all(|a| !a.resolved || shorter.contains(&a.node_id));
            }
            let improves = diag.short_trailing_pages.len() < before.short_trailing_pages.len();
            if same_page && !improves {
                structured_warnings.push(StructuredWarning::from(
                    WarningDetail::NudgeSamePageSkipped {
                        before_count: before.short_trailing_pages.len(),
                        after_count: diag.short_trailing_pages.len(),
                    },
                ));
            }
            if stable
                && improves
                && diag.total_pages <= before.total_pages
                && diag.signature_plan.total_sheets <= before.signature_plan.total_sheets
                && !adds_print_damage(&before, &diag)
            {
                if self.memory_profile == MemoryProfile::LowMemory {
                    drop(doc);
                    self.memory_profile.evict_typst_cache();
                    accepted_diagnostics = Some(diag);
                } else {
                    let book = encode_compiled_pdf(doc, diag, warns, self.memory_profile)?;
                    compiled = Some(book);
                }
            } else {
                drop(doc);
                self.memory_profile.evict_typst_cache();
                for action in &mut actions {
                    action.resolved = false;
                }
            }
        }
        let after = compiled
            .as_ref()
            .map(|c| &c.diagnostics)
            .or(accepted_diagnostics.as_ref())
            .unwrap_or(&before);
        Ok(CachedNudgePreview {
            report: NudgeReport {
                dry_run: true,
                volume_id,
                before_pages: before.total_pages,
                after_pages: after.total_pages,
                before_short_trailing: before.short_trailing_pages.len(),
                after_short_trailing: after.short_trailing_pages.len(),
                before_sheets: before.signature_plan.total_sheets,
                after_sheets: after.signature_plan.total_sheets,
                actions,
                warnings: structured_warnings
                    .iter()
                    .map(|w| w.message.clone())
                    .collect(),
                structured_warnings,
                state_version: self.state_version,
            },
            max_leading_delta_pt,
            max_tracking_em,
            compiled,
        })
    }

    fn compile_nudge_trial<'a>(
        &mut self,
        volume_id: u32,
        changes: impl Iterator<Item = &'a NudgeAction>,
    ) -> Result<(typst_layout::PagedDocument, BookDiagnostics, Vec<String>), SessionError> {
        let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
        let mut candidate = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?
            .clone();
        apply_adjustments(&mut candidate, changes);
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("nudge_trailing_pages"))?;
        let continued = project.containers_continued_in(volume_id);
        let numbers = project.chapter_numbers();
        let (doc, mut diag, warnings) = compile_document_with_cache(
            work,
            &candidate,
            &self.fonts,
            &project.custom_assets,
            &project.image_overrides,
            &candidate.imposition,
            &CompileOptions {
                library: shared_library(),
                memory_profile: self.memory_profile,
                max_actual_pages_override: self.effective_compile_limits().2,
                continued_containers: &continued,
                chapter_numbers: &numbers,
            },
            Some(&mut self.prepared_asset_cache),
        )?;
        append_unassigned_chapter_warning(project, &self.exclusions.ids, &mut diag);
        Ok((doc, diag, warnings))
    }

    fn compile_nudge_candidate<'a>(
        &mut self,
        volume_id: u32,
        changes: impl Iterator<Item = &'a NudgeAction>,
    ) -> Result<CompiledBook, SessionError> {
        let project = self.project.as_ref().ok_or(SessionError::NoProject)?;
        let mut candidate = project
            .volume(volume_id)
            .ok_or(SessionError::VolumeNotFound(volume_id))?
            .clone();
        apply_adjustments(&mut candidate, changes);
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("nudge_trailing_pages"))?;
        let continued = project.containers_continued_in(volume_id);
        let numbers = project.chapter_numbers();
        let mut book = compile_book_with_cache(
            work,
            &candidate,
            &self.fonts,
            &project.custom_assets,
            &project.image_overrides,
            &candidate.imposition,
            &CompileOptions {
                library: shared_library(),
                memory_profile: self.memory_profile,
                max_actual_pages_override: self.effective_compile_limits().2,
                continued_containers: &continued,
                chapter_numbers: &numbers,
            },
            Some(&mut self.prepared_asset_cache),
        )?;
        append_unassigned_chapter_warning(project, &self.exclusions.ids, &mut book.diagnostics);
        Ok(book)
    }
}

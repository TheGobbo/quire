//! Session staging and atomic commit shell for Replace Manuscript Source.
//!
//! Pure matching, split migration, asset resolution, occurrence caption migration, and plan
//! validation live in [`crate::replace_plan`]. This module only handles source intake,
//! `StagedReplacePlan` lifecycle, atomic project swap with rollback, and single-step undo
//! accounting.

use std::collections::BTreeMap;

use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::{ErrorReason, SessionError};
use crate::importer::budget::{ImportContentBudget, ImportWarningLog};
use crate::importer::zip_io::ZipBudget;
use crate::importer::{ImportContext, ImporterRegistry, SniffedSource};
use crate::model::{Asset, AssetId};
use crate::replace_plan::{
    ApplyReplaceManuscriptArgs, ReplaceManuscriptStageOptions, ReplaceManuscriptStageReport,
    ReplacePlanRequest, build_replace_plan,
};
use crate::sha256::sha256_hex;
use crate::trace::Stopwatch;

use super::{
    AssetDeltaSnapshot, HistoryScope, ProjectSnapshot, QuireSession, StructureReport, TreeSnapshot,
};

fn unsupported_replacement() -> SessionError {
    SessionError::Rejected {
        reason: ErrorReason::ReplacePdfOrQuire,
        message: "PDF and .quire files cannot replace a literary manuscript source".into(),
    }
}

fn expired_replacement(message: impl Into<String>) -> SessionError {
    SessionError::Rejected {
        reason: ErrorReason::ReplacementExpired,
        message: message.into(),
    }
}

impl QuireSession {
    /// Stages a literary manuscript replacement against the active project. Validates every
    /// [`crate::model::Project::validate`] invariant without cloning existing book or custom asset
    /// buffers, evicts unchanged incoming asset bytes immediately, and returns an exact dry-run
    /// migration report keyed by `stage_id`, `state_version`, and `source_digest`.
    pub fn stage_replace_manuscript(
        &mut self,
        registry: &ImporterRegistry,
        filename: Option<&str>,
        bytes: Vec<u8>,
        options: ReplaceManuscriptStageOptions,
    ) -> Result<ReplaceManuscriptStageReport, SessionError> {
        // Drop any prior staged plan immediately so re-staging frees memory right away and a
        // failed re-stage can never leave an older plan appliable.
        self.staged_replace = None;
        let sw = Stopwatch::start();
        let input_bytes = bytes.len();
        let res = (|| {
            self.require_editable_work("replace_manuscript_source")?;
            let max_archive_total_bytes = self.archive_total_limit_bytes;
            if bytes.len() > max_archive_total_bytes {
                return Err(SessionError::InvalidInput(format!(
                    "replacement manuscript exceeds maximum {} MiB limit",
                    max_archive_total_bytes / (1024 * 1024)
                )));
            }
            let importer = match registry.sniff(filename, &bytes) {
                Ok(SniffedSource::Literary(imp)) => imp,
                Ok(SniffedSource::Pdf) => return Err(unsupported_replacement()),
                Err(rej) if rej.is_quire_archive() => return Err(unsupported_replacement()),
                Err(rej) => return Err(rej.into_session_error()),
            };

            let source_digest = sha256_hex(&bytes);

            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::with_limits(
                max_archive_total_bytes,
                crate::policy::runtime_max_media_entry_bytes(),
            );
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename,
                structure_policy: options.structure_policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let mut incoming = importer
                .import_with_context(&bytes, &mut ctx)
                .map_err(SessionError::Import)?;
            drop(bytes);
            incoming.attach_import_warnings(warnings);
            incoming.validate().map_err(SessionError::InvalidInput)?;

            let project = self.project()?;
            let old_work = project
                .work()
                .ok_or(SessionError::UnsupportedForPdf("replace_manuscript_source"))?;
            let referenced_font_bytes = self.referenced_custom_font_bytes(project);

            let next_seq = self.next_batch_seq.wrapping_add(1);
            let stage_id = format!("replace-{next_seq}");
            let (staged, report) = build_replace_plan(
                project,
                old_work,
                incoming,
                ReplacePlanRequest {
                    stage_id,
                    state_version: self.state_version,
                    source_digest,
                    options,
                    referenced_font_bytes,
                    max_undo_asset_bytes: self.max_undo_asset_bytes,
                    max_archive_total_bytes,
                },
            )?;
            self.next_batch_seq = next_seq;
            self.staged_replace = Some(staged);
            Ok(report)
        })();
        self.record_result("stage_replace_manuscript", &sw, res, |r| {
            format!(
                "input={input_bytes}B chapters={}->{} matched={} fallback={} review={} conflicts={}",
                r.before_chapters,
                r.after_chapters,
                r.matched_chapters,
                r.matched_by_position_fallback,
                r.review_rows.len().saturating_add(r.review_rows_omitted),
                r.replaced_image_conflicts
                    .len()
                    .saturating_add(r.replaced_image_conflicts_omitted)
            )
        })
    }

    /// Commits the currently staged manuscript replacement in-place with zero-duplication move for
    /// surviving assets, verifying `stage_id`, `expected_state_version`, `source_digest`, final
    /// `Project::validate()`, archive headroom, and undo memory limits.
    pub fn apply_replace_manuscript(
        &mut self,
        args: ApplyReplaceManuscriptArgs,
    ) -> Result<StructureReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            self.require_editable_work("replace_manuscript_source")?;
            if args.expected_state_version != self.state_version {
                return Err(SessionError::StalePreview {
                    expected: args.expected_state_version,
                    actual: self.state_version,
                });
            }
            {
                let staged = self.staged_replace.as_ref().ok_or_else(|| {
                    expired_replacement(
                        "no staged manuscript replacement is active; stage a replacement first",
                    )
                })?;
                if staged.stage_id != args.stage_id {
                    return Err(expired_replacement(format!(
                        "staged manuscript replacement '{}' not found or superseded; stage again",
                        args.stage_id
                    )));
                }
                if staged.source_digest != args.source_digest {
                    return Err(expired_replacement(
                        "staged manuscript source_digest mismatch; stage the replacement again",
                    ));
                }
                if staged.state_version != self.state_version {
                    return Err(SessionError::StalePreview {
                        expected: staged.state_version,
                        actual: self.state_version,
                    });
                }
            }

            let staged = self
                .staged_replace
                .take()
                .expect("validated staged_replace");
            let old_work_meta = self
                .capture_work_meta_snapshot()
                .ok_or(SessionError::NoProject)?;

            // Materialize promoted chrome clones BEFORE mutating `project` so any missing asset
            // aborts cleanly before touching `project.custom_assets`.
            let promoted_pairs: Vec<(AssetId, Asset)> = {
                let project = self.project()?;
                let work = project
                    .work()
                    .ok_or(SessionError::UnsupportedForPdf("replace_manuscript_source"))?;
                let mut pairs = Vec::with_capacity(staged.promoted_chrome.len());
                for (orig_id, target_id) in staged.promoted_chrome {
                    let asset = work
                        .assets
                        .get(&orig_id)
                        .cloned()
                        .ok_or_else(|| SessionError::AssetNotFound(orig_id.0.clone()))?;
                    pairs.push((target_id, asset));
                }
                pairs
            };

            let snapshot = ProjectSnapshot {
                action: "replace_manuscript_source".into(),
                scope: HistoryScope::whole_book(),
                tree: TreeSnapshot::Unchanged,
                volumes: Vec::new(),
                image_overrides: BTreeMap::new(),
                work_meta: Some(old_work_meta),
                asset_delta: AssetDeltaSnapshot {
                    restore_assets: Vec::new(),
                    remove_asset_ids: Vec::with_capacity(staged.new_assets.len()),
                    custom_assets_added: Vec::with_capacity(promoted_pairs.len()),
                    restore_custom_assets: Vec::new(),
                },
                replaced_asset_ids_delta: Vec::new(),
                accepted_words: None,
            };

            let mut pending = self.begin_edit(Some(snapshot))?;
            let before_snap = &mut pending.history.snap;
            // Infallible swap block: records every delta directly into `before_snap` so any
            // post-swap validation or headroom rejection rolls back atomically.
            {
                self.bump_work_gen();
                let project = self.project.as_mut().expect("validated active project");
                for (target_id, asset_clone) in promoted_pairs {
                    match project
                        .custom_assets
                        .items
                        .insert(target_id.clone(), asset_clone)
                    {
                        Some(prev) => before_snap
                            .asset_delta
                            .restore_custom_assets
                            .push((target_id, prev)),
                        None => before_snap.asset_delta.custom_assets_added.push(target_id),
                    }
                }

                let old_tree = {
                    let work = project.work_mut().expect("validated editable work");
                    for old_id in staged.removed_old_asset_ids {
                        if let Some(removed) = work.assets.items.remove(&old_id) {
                            before_snap
                                .asset_delta
                                .restore_assets
                                .push((old_id, removed));
                        }
                    }
                    for (surviving_id, new_asset) in staged.overwrite_assets {
                        if let Some(prev) =
                            work.assets.items.insert(surviving_id.clone(), new_asset)
                        {
                            before_snap
                                .asset_delta
                                .restore_assets
                                .push((surviving_id, prev));
                        } else {
                            before_snap.asset_delta.remove_asset_ids.push(surviving_id);
                        }
                    }
                    for (final_id, new_asset) in staged.new_assets {
                        work.assets.items.insert(final_id.clone(), new_asset);
                        before_snap.asset_delta.remove_asset_ids.push(final_id);
                    }

                    let mut next_work = staged.incoming_work;
                    next_work.next_node_id = Some(
                        next_work
                            .next_node_id
                            .unwrap_or(1)
                            .max(work.next_node_id.unwrap_or(1)),
                    );
                    next_work.assets.items = std::mem::take(&mut work.assets.items);
                    std::mem::replace(work, next_work).tree
                };

                before_snap.tree = TreeSnapshot::Full(old_tree);
                before_snap.volumes =
                    std::mem::replace(&mut project.volumes, staged.planned_volumes);
                before_snap.image_overrides =
                    std::mem::replace(&mut project.image_overrides, staged.planned_image_overrides);
            }

            self.prune_structural_metadata();
            let result = self
                .project()?
                .validate()
                .map_err(SessionError::from)
                .and_then(|()| self.check_active_project_container_fit());
            let (_, history_dropped) = self.finish_edit(pending, result)?;
            self.invalidate_compiled_all();
            let project = self
                .project
                .as_ref()
                .expect("committed replace_manuscript_source project");
            let mut report = self.inspect_structure_for_project(project, 0, 40);
            for warning in staged.selection_warnings {
                report.warnings.push(warning.message.clone());
                report.structured_warnings.push(warning);
            }
            if history_dropped {
                let warn = StructuredWarning::from(WarningDetail::UndoBudgetExceeded);
                report.warnings.push(warn.message.clone());
                report.structured_warnings.push(warn);
            }
            Ok(report)
        })();
        self.record_result("apply_replace_manuscript", &sw, res, |r| {
            format!(
                "chapters={} words={} assets={}",
                r.chapter_count, r.total_words, r.asset_count
            )
        })
    }

    /// Discards any currently staged manuscript replacement and frees its memory immediately.
    /// Returns `true` if a staged replacement was active.
    pub fn discard_replace_manuscript(&mut self) -> bool {
        self.discard_replace_manuscript_matching(None)
    }

    /// Discards the currently staged manuscript replacement when it matches `expected_stage_id`
    /// (or unconditionally when `expected_stage_id` is `None`) and frees its memory immediately.
    /// Leaving a newer staged plan intact prevents a late cancel from wiping a subsequent stage.
    pub fn discard_replace_manuscript_matching(&mut self, expected_stage_id: Option<&str>) -> bool {
        let matches = match (&self.staged_replace, expected_stage_id) {
            (Some(staged), Some(id)) => staged.stage_id == id,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if matches {
            self.staged_replace = None;
        }
        matches
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::archive::export_project_archive;
    use crate::importer::{ImportError, Importer};
    use crate::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetStore, Block,
        ChapterOverride, DropCapStyle, ImagePlacement, ImageSpec, Inline, LiteraryNode, NodeId,
        NodeKind, Project, Work, WorkMetadata,
    };
    use crate::replace_plan::{
        ChromeAssetAction, ChromeAssetPolicy, MAX_DISPLAY_ITEMS, ReplaceImageConflictPolicy,
        ReplaceMatchDecision, ReplaceMatchEvidence, ReplaceMatchReviewKind, SplitsMigrationStatus,
    };
    use crate::warning_classify::WarningDetail;

    const PNG_1: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    const SVG_ALPHA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='#111'/></svg>";
    const SVG_BETA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><circle cx='32' cy='32' r='24' fill='#222'/></svg>";
    const SVG_GAMMA: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='96' height='96'><polygon points='48,4 92,92 4,92' fill='#333'/></svg>";
    const SVG_CHROME: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='120'><rect x='8' y='8' width='104' height='104' fill='none' stroke='#444'/></svg>";

    /// Test fixture serialized via `JsonWorkImporter` (`Work.assets` bytes are `#[serde(skip)]` in
    /// JSON, so binary asset payloads travel explicitly alongside the `Work` metadata/tree).
    #[derive(Serialize, Deserialize)]
    struct TestWorkFixture {
        work: Work,
        assets: Vec<(String, String, Vec<u8>)>,
    }

    fn encode_test_work(work: &Work) -> Vec<u8> {
        let assets = work
            .assets
            .items
            .iter()
            .map(|(id, a)| (id.0.clone(), a.mime.clone(), a.bytes.to_vec()))
            .collect();
        serde_json::to_vec(&TestWorkFixture {
            work: work.clone(),
            assets,
        })
        .unwrap()
    }

    /// Test importer that decodes a serialized `TestWorkFixture` under the `.md` format slot
    /// so unit tests can assert exact `AssetId` names (e.g. shifted Word `image1.png` -> `image2.png`).
    struct JsonWorkImporter;

    impl Importer for JsonWorkImporter {
        fn format_id(&self) -> &'static str {
            "md"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["md"]
        }

        fn can_import(&self, filename: &str, _head: &[u8]) -> bool {
            filename.to_ascii_lowercase().ends_with(".md")
        }

        fn import_with_context(
            &self,
            bytes: &[u8],
            _ctx: &mut ImportContext<'_>,
        ) -> Result<Work, ImportError> {
            let mut fixture: TestWorkFixture = serde_json::from_slice(bytes)
                .map_err(|e| ImportError::InvalidArchive(format!("test json work: {e}")))?;
            fixture.work.assets.items.clear();
            for (id, mime, data) in fixture.assets {
                fixture.work.assets.insert(id, mime, data);
            }
            Ok(fixture.work)
        }
    }

    fn json_registry() -> ImporterRegistry {
        let mut reg = ImporterRegistry::new();
        reg.register(JsonWorkImporter);
        reg
    }

    fn text_registry() -> ImporterRegistry {
        ImporterRegistry::new().with_builtin_text_importers()
    }

    fn chapter(id: u32, title: &str, text: &str) -> LiteraryNode {
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(text.into())])],
            children: Vec::new(),
        }
    }

    fn image_chapter(id: u32, title: &str, asset_ids: &[&str]) -> LiteraryNode {
        let mut blocks = vec![Block::paragraph(vec![Inline::Text(format!(
            "Prose for {title}."
        ))])];
        for aid in asset_ids {
            blocks.push(Block::Image {
                asset_id: AssetId((*aid).into()),
                alt: format!("Alt {aid}"),
                caption: None,
            });
        }
        LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks,
            children: Vec::new(),
        }
    }

    fn make_two_volume_session() -> QuireSession {
        let work = Work {
            metadata: WorkMetadata {
                title: "Chronicles".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Chapter One", "Opening prose v1."),
                chapter(2, "Chapter Two", "Second prose v1."),
                chapter(3, "Chapter Three", "Third prose v1."),
                chapter(4, "Chapter Four", "Fourth prose v1."),
            ],
            next_node_id: Some(5),
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        project
            .custom_assets
            .insert("initials/C.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let base = project.volumes[0].clone();
        let mut vol1 = base.clone();
        vol1.id = 1;
        vol1.title = "Chronicles".into();
        vol1.subtitle = Some("Book I".into());
        vol1.node_ids = vec![NodeId(1), NodeId(2)];
        vol1.layout.trim_width_mm = 138.0;
        vol1.layout.chapter_overrides.insert(
            NodeId(2),
            ChapterOverride {
                leading_delta_pt: -0.4,
                tracking_em: -0.015,
                drop_cap_asset: Some(AssetId("initials/C.svg".into())),
                ..Default::default()
            },
        );
        vol1.layout
            .keep_with_next_blocks
            .insert(NodeId(1), BTreeSet::from([0]));
        vol1.layout.added_pages.push(AddedPage {
            id: "front-ded".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterTitle,
            starts_on: AddedPageStart::Recto,
            name: "Dedication".into(),
            heading: Some("Dedication".into()),
            text: Some("For readers.".into()),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
            enabled: true,
        });
        let mut vol2 = base;
        vol2.id = 2;
        vol2.title = "Chronicles".into();
        vol2.subtitle = Some("Book II".into());
        vol2.node_ids = vec![NodeId(3), NodeId(4)];
        project.volumes = vec![vol1, vol2];

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());
        session
    }

    #[test]
    fn replace_report_names_untitled_chapters_as_the_tree_does() {
        let reg = text_registry();
        let leaf = |id: u32| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: String::new(),
            blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                "Opening of chapter number {id}, unlike any other, closes with word{id}."
            ))])],
            children: Vec::new(),
        };
        let markdown = |ids: &[u32]| {
            ids.iter()
                .map(|&id| format!("#\n\n{}\n\n", leaf(id).blocks[0].plain_text()))
                .collect::<String>()
                .into_bytes()
        };
        for left_out in 1..=3u32 {
            let work = Work {
                tree: (1..=5).map(leaf).collect(),
                ..Default::default()
            };
            let mut project = Project::from_work(work);
            project.volumes[0].node_ids.retain(|id| id.0 != left_out);
            let tree = project
                .work()
                .unwrap()
                .resolved_titles_across(&project.volumes);
            let mut session = QuireSession::new();
            session.replace_project(project, AssetStore::default());
            for removed in (1..=5u32).filter(|&id| id != left_out) {
                let kept: Vec<u32> = (1..=5).filter(|&id| id != removed).collect();
                let stage = session
                    .stage_replace_manuscript(
                        &reg,
                        Some("next.md"),
                        markdown(&kept),
                        ReplaceManuscriptStageOptions::default(),
                    )
                    .expect("stage");
                assert_eq!(stage.removed_chapters, [tree[&NodeId(removed)].clone()]);
            }
            // An added chapter is named as the tree names it once the replacement applies.
            let stage = session
                .stage_replace_manuscript(
                    &reg,
                    Some("next.md"),
                    markdown(&[1, 2, 3, 4, 5, 6]),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage");
            assert_eq!(stage.added_chapters, ["Chapter 5"]);
        }
    }

    #[test]
    fn replace_source_preserves_multi_volume_splits_reviewable_positional_match_and_nudge_policy() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        // Chapter Two is renamed and rewritten with equal chapter count (4 -> 4): positional
        // candidate MUST NOT apply silently; it surfaces as a review row defaulting to `Drop` and
        // migrates overrides + splits cleanly only when explicitly accepted via `match_overrides`.
        let v2_renamed_md = b"# Chapter One\n\nRevised opening prose.\n\n# The Second Act\n\nRenamed second chapter.\n\n# Chapter Three\n\nRevised third prose.\n\n# Chapter Four\n\nRevised fourth prose.\n";

        // 1. Default options (`match_overrides` empty): Chapter Two -> The Second Act defaults to
        //    `Drop`, so uncorroborated overrides are not silently transferred.
        let stage_default = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2.md"),
                v2_renamed_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage replace default");
        assert_eq!(stage_default.before_chapters, 4);
        assert_eq!(stage_default.after_chapters, 4);
        assert_eq!(stage_default.matched_chapters, 3);
        assert_eq!(stage_default.matched_by_position_fallback, 0);
        assert_eq!(stage_default.added_chapters, vec!["The Second Act"]);
        assert_eq!(stage_default.removed_chapters, vec!["Chapter Two"]);
        assert_eq!(stage_default.chapter_overrides_migrated, 0);
        assert_eq!(stage_default.chapter_overrides_dropped, 1);
        assert_eq!(stage_default.keep_with_next_cleared, 1);
        assert_eq!(stage_default.added_pages_preserved, 1);
        assert!(stage_default.undo_available);
        assert_eq!(stage_default.review_rows.len(), 1);
        let review_row = &stage_default.review_rows[0];
        assert_eq!(review_row.kind, ReplaceMatchReviewKind::ChapterOverride);
        assert_eq!(review_row.old_label, "Chapter Two");
        assert_eq!(review_row.candidate_new_label, "The Second Act");
        assert_eq!(review_row.evidence, ReplaceMatchEvidence::PositionalOnly);
        assert_eq!(review_row.decision, ReplaceMatchDecision::Drop);
        assert_eq!(
            stage_default.splits_status,
            SplitsMigrationStatus::Preserved
        );
        let review_row_id = review_row.row_id.clone();

        // Applying default `Drop` drops Chapter Two's override while keeping "The Second Act" in
        // Volume 1 (no silent cross-volume shift!), and Undo restores v1 cleanly before `Keep`.
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_default.stage_id,
                expected_state_version: stage_default.state_version,
                source_digest: stage_default.source_digest,
            })
            .expect("apply default drop");
        let after_drop = session.project().unwrap();
        let after_drop_work = after_drop.work().unwrap();
        let vol1_drop_titles: Vec<&str> = after_drop.volumes[0]
            .node_ids
            .iter()
            .map(|id| after_drop_work.find_node(*id).unwrap().title.as_str())
            .collect();
        let vol2_drop_titles: Vec<&str> = after_drop.volumes[1]
            .node_ids
            .iter()
            .map(|id| after_drop_work.find_node(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(vol1_drop_titles, vec!["Chapter One", "The Second Act"]);
        assert_eq!(vol2_drop_titles, vec!["Chapter Three", "Chapter Four"]);
        assert!(after_drop.volumes[0].layout.chapter_overrides.is_empty());
        session
            .undo()
            .expect("undo default drop before testing keep");

        // 2. Re-stage with `match_overrides[row_id] = Keep` + `preserve_nudges: true`:
        //    the accepted positional match transfers overrides, nudges, and multi-volume splits!
        let stage_keep = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2.md"),
                v2_renamed_md.to_vec(),
                ReplaceManuscriptStageOptions {
                    preserve_nudges: true,
                    match_overrides: BTreeMap::from([(
                        review_row_id.clone(),
                        ReplaceMatchDecision::Keep,
                    )]),
                    ..Default::default()
                },
            )
            .expect("stage replace preserve nudges with explicit keep");
        assert_eq!(stage_keep.matched_chapters, 4);
        assert_eq!(stage_keep.matched_by_position_fallback, 1);
        assert!(stage_keep.added_chapters.is_empty());
        assert!(stage_keep.removed_chapters.is_empty());
        assert_eq!(stage_keep.splits_status, SplitsMigrationStatus::Preserved);
        assert_eq!(stage_keep.chapter_overrides_migrated, 1);
        assert_eq!(stage_keep.review_rows.len(), 1);
        assert_eq!(stage_keep.review_rows[0].row_id, review_row_id);
        assert_eq!(
            stage_keep.review_rows[0].decision,
            ReplaceMatchDecision::Keep
        );
        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_keep.stage_id,
                expected_state_version: stage_keep.state_version,
                source_digest: stage_keep.source_digest,
            })
            .expect("apply replace");
        assert_eq!(applied.chapter_count, 4);
        assert_eq!(applied.volumes.len(), 2);
        let v1_after = session.get_volume_settings(1).unwrap();
        assert_eq!(v1_after.layout.trim_width_mm, 138.0);
        assert!(v1_after.layout.keep_with_next_blocks.is_empty());
        assert_eq!(v1_after.layout.added_pages.len(), 1);
        let ov = v1_after
            .layout
            .chapter_overrides
            .values()
            .next()
            .expect("migrated chapter override");
        assert!((ov.leading_delta_pt - (-0.4)).abs() < 1e-9);
        assert!((ov.tracking_em - (-0.015)).abs() < 1e-9);
        assert_eq!(ov.drop_cap_asset, Some(AssetId("initials/C.svg".into())));

        // Undo restores v1 cleanly.
        let undone = session.undo().expect("undo replace source");
        assert_eq!(undone.reverted_action, "replace_manuscript_source");
        let struct_v1 = session.inspect_structure(0, 20).unwrap();
        assert_eq!(struct_v1.chapter_count, 4);
        assert_eq!(struct_v1.tree[1].title, "Chapter Two");

        // 3. Apply with `preserve_nudges: false` + an added Epilogue (4 -> 5): nudges reset to 0.0
        //    while drop cap, splits, and newly added chapter all work together. Chapter Two keeps
        //    most of its prose, so its unique title alone is enough to carry the drop cap.
        let v2_plus_md = b"# Chapter One\n\nRevised opening prose.\n\n# Chapter Two\n\nSecond prose v1, revised.\n\n# Chapter Three\n\nRevised third prose.\n\n# Chapter Four\n\nRevised fourth prose.\n\n# Epilogue\n\nAdded ending.\n";
        let stage_reset = session
            .stage_replace_manuscript(
                &reg,
                Some("chronicles-v2-epilogue.md"),
                v2_plus_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage reset nudges");
        assert_eq!(stage_reset.before_chapters, 4);
        assert_eq!(stage_reset.after_chapters, 5);
        assert_eq!(stage_reset.matched_chapters, 4);
        assert_eq!(stage_reset.added_chapters, vec!["Epilogue"]);
        assert_eq!(stage_reset.splits_status, SplitsMigrationStatus::Preserved);
        let applied_plus = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_reset.stage_id,
                expected_state_version: stage_reset.state_version,
                source_digest: stage_reset.source_digest,
            })
            .expect("apply reset nudges");
        // The Epilogue is back matter: the book gains a fifth node but keeps four chapters.
        assert_eq!(applied_plus.chapter_count, 4);
        assert_eq!(applied_plus.volumes.len(), 2);
        let v1_reset = session.get_volume_settings(1).unwrap();
        let ov_reset = v1_reset
            .layout
            .chapter_overrides
            .values()
            .next()
            .expect("drop cap override survived");
        assert_eq!(ov_reset.leading_delta_pt, 0.0);
        assert_eq!(ov_reset.tracking_em, 0.0);
        assert_eq!(
            ov_reset.drop_cap_asset,
            Some(AssetId("initials/C.svg".into()))
        );
    }

    #[test]
    fn replace_source_resets_splits_when_volume_chapters_deleted_or_swapped() {
        let reg = text_registry();

        // Case A: Volume 2 chapters swapped before Volume 1 chapters -> non-monotonic -> reset.
        let mut session = make_two_volume_session();
        let swapped_md = b"# Chapter Three\n\nMoved early.\n\n# Chapter Four\n\nMoved early.\n\n# Chapter One\n\nMoved late.\n\n# Chapter Two\n\nMoved late.\n";
        let stage_swapped = session
            .stage_replace_manuscript(
                &reg,
                Some("swapped.md"),
                swapped_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage swapped");
        assert_eq!(
            stage_swapped.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );

        // Case B: All Volume 2 chapters deleted -> reset to 1 volume.
        let pruned_md = b"# Chapter One\n\nOnly one.\n\n# Chapter Two\n\nOnly two.\n";
        let stage_pruned = session
            .stage_replace_manuscript(
                &reg,
                Some("pruned.md"),
                pruned_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage pruned");
        assert_eq!(
            stage_pruned.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );
        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_pruned.stage_id,
                expected_state_version: stage_pruned.state_version,
                source_digest: stage_pruned.source_digest,
            })
            .expect("apply pruned");
        assert_eq!(applied.volumes.len(), 1);
    }

    #[test]
    fn replace_source_tier1_shifted_word_images_keep_surviving_id_with_zero_undo_bytes() {
        let reg = json_registry();

        // Old work has `word/media/image1.png` (SVG_ALPHA bytes) with an image override.
        let mut old_assets = AssetStore::default();
        old_assets.cover =
            Some(old_assets.insert("word/media/image1.png", "image/svg+xml", SVG_ALPHA.to_vec()));
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Word Shifts".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Chapter 1", &["word/media/image1.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.image_overrides.insert(
            AssetId("word/media/image1.png".into()),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                caption_override: Some("Surviving Plate".into()),
                ..Default::default()
            },
        );
        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        // Incoming v2 inserts a brand-new image as `word/media/image1.png` (SVG_BETA bytes),
        // shifting the original SVG_ALPHA image to `word/media/image2.png`!
        let mut inc_assets = AssetStore::default();
        inc_assets.cover =
            Some(inc_assets.insert("word/media/image1.png", "image/svg+xml", SVG_BETA.to_vec()));
        inc_assets.insert("word/media/image2.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Word Shifts".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["word/media/image1.png", "word/media/image2.png"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("shifted.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage shifted word images");
        assert_eq!(stage.images_preserved_overrides, 1);
        assert_eq!(stage.images_dropped_overrides, 0);

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply shifted images");

        // Original SVG_ALPHA MUST retain `word/media/image1.png` + its override!
        let proj = session.project().unwrap();
        let w = proj.work().unwrap();
        assert_eq!(
            w.assets
                .get(&AssetId("word/media/image1.png".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );
        assert_eq!(
            proj.image_overrides
                .get(&AssetId("word/media/image1.png".into()))
                .and_then(|o| o.caption_override.as_deref()),
            Some("Surviving Plate")
        );
        // New SVG_BETA was assigned a collision-safe AssetId (not clobbering `image1.png`).
        assert_eq!(w.assets.len(), 2);
        let new_entry = w
            .assets
            .items
            .iter()
            .find(|(id, _)| id.0 != "word/media/image1.png")
            .expect("collision-safe renamed new image");
        assert_eq!(new_entry.1.bytes, SVG_BETA);
        let new_cover = new_entry.0.clone();
        assert_eq!(w.assets.cover.as_ref(), Some(&new_cover));
        // Undo delta holds 0 restore bytes because SVG_ALPHA was reused in-place and new asset is just removed on Undo!
        assert_eq!(session.total_history_asset_bytes(), 0);

        // Undo removes the newly added image and restores exact v1 block list.
        session.undo().expect("undo shifted images");
        let w_undo = session.project().unwrap().work().unwrap();
        assert_eq!(w_undo.assets.len(), 1);
        assert_eq!(
            w_undo.assets.cover,
            Some(AssetId("word/media/image1.png".into()))
        );
        assert_eq!(
            w_undo
                .assets
                .get(&AssetId("word/media/image1.png".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );
        session.redo().expect("redo shifted images");
        assert_eq!(
            session.project().unwrap().work().unwrap().assets.cover,
            Some(new_cover)
        );
    }

    #[test]
    fn replace_source_replaced_asset_ids_persistence_undo_and_conflict_policies() {
        let reg = json_registry();

        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/plate.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let old_work = Work {
            metadata: WorkMetadata {
                title: "OD-11 Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Plate Chapter", &["OEBPS/plate.svg"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());

        // Replace book asset inside Quire -> marks `replaced_asset_ids`!
        session
            .replace_book_asset(
                &AssetId("OEBPS/plate.svg".into()),
                "image/svg+xml",
                SVG_GAMMA.to_vec(),
            )
            .expect("replace book asset");
        assert!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Undo MUST roll back `replaced_asset_ids` cleanly via `replaced_asset_ids_delta`,
        // and Redo MUST restore it!
        session.undo().expect("undo replace_book_asset");
        assert!(
            !session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );
        session.redo().expect("redo replace_book_asset");
        assert!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Save to `.quire` archive and reload -> `replaced_asset_ids` MUST persist!
        let archive = export_project_archive(session.project().unwrap()).unwrap();
        let mut reloaded = QuireSession::new();
        reloaded
            .load_project_archive(&archive)
            .expect("reload archive");
        assert!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Incoming manuscript carries DIFFERENT bytes (SVG_BETA) for `OEBPS/plate.svg`.
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("OEBPS/plate.svg", "image/svg+xml", SVG_BETA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "OD-11 Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Plate Chapter", &["OEBPS/plate.svg"])],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        // Policy 1: PreserveQuireReplaced (default) -> keeps SVG_GAMMA!
        let stage_preserve = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::PreserveQuireReplaced,
                    ..Default::default()
                },
            )
            .expect("stage preserve quire replaced");
        assert_eq!(stage_preserve.replaced_image_conflicts.len(), 1);
        assert_eq!(
            stage_preserve.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::PreserveQuireReplaced
        );
        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_preserve.stage_id,
                expected_state_version: stage_preserve.state_version,
                source_digest: stage_preserve.source_digest,
            })
            .expect("apply preserve");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_GAMMA
        );
        assert!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Policy 2: OverwriteWithIncoming -> replaces with SVG_BETA and clears `replaced_asset_ids`!
        let stage_overwrite = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::OverwriteWithIncoming,
                    ..Default::default()
                },
            )
            .expect("stage overwrite");
        assert_eq!(stage_overwrite.replaced_image_conflicts.len(), 1);
        assert_eq!(
            stage_overwrite.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::OverwriteWithIncoming
        );
        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_overwrite.stage_id,
                expected_state_version: stage_overwrite.state_version,
                source_digest: stage_overwrite.source_digest,
            })
            .expect("apply overwrite");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_BETA
        );
        assert!(
            !reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );

        // Undo restores SVG_GAMMA + `replaced_asset_ids`!
        reloaded.undo().expect("undo overwrite");
        let w_restored = reloaded.project().unwrap().work().unwrap();
        assert_eq!(
            w_restored
                .assets
                .get(&AssetId("OEBPS/plate.svg".into()))
                .unwrap()
                .bytes,
            SVG_GAMMA
        );
        assert!(
            w_restored
                .replaced_asset_ids
                .contains(&AssetId("OEBPS/plate.svg".into()))
        );
    }

    #[test]
    fn replace_source_chrome_book_assets_preserve_promote_clear_and_undo_custom_assets() {
        let reg = json_registry();

        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/kept-cover.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert(
            "OEBPS/old-ornament.svg",
            "image/svg+xml",
            SVG_CHROME.to_vec(),
        );
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Chrome Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Chapter 1", "Opening.")],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.volumes[0].layout.title_page_asset = Some(AssetId("OEBPS/kept-cover.svg".into()));
        project.volumes[0].layout.scene_break_asset =
            Some(AssetId("OEBPS/old-ornament.svg".into()));
        {
            let l = &mut project.volumes[0].layout;
            for ornament in [
                &mut l.title_page_ornament,
                &mut l.divider_ornament,
                &mut l.end_page_ornament,
            ] {
                ornament.asset = Some(AssetId("OEBPS/old-ornament.svg".into()));
            }
        }

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        // Incoming keeps `OEBPS/kept-cover.svg` (matched!) and drops `OEBPS/old-ornament.svg`.
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("OEBPS/kept-cover.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Chrome Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Chapter 1", "Revised opening.")],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        // 1. Default `PromoteToCustom`: kept-cover -> Preserved, old-ornament -> PromotedToCustom!
        let stage_promote = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    chrome_asset_policy: ChromeAssetPolicy::PromoteToCustom,
                    ..Default::default()
                },
            )
            .expect("stage promote chrome");
        assert!(stage_promote.chrome_assets.iter().any(|c| {
            c.original_asset_id.0 == "OEBPS/kept-cover.svg"
                && c.action == ChromeAssetAction::Preserved
        }));
        let promoted_item = stage_promote
            .chrome_assets
            .iter()
            .find(|c| c.original_asset_id.0 == "OEBPS/old-ornament.svg")
            .expect("promoted chrome item");
        assert_eq!(promoted_item.action, ChromeAssetAction::PromotedToCustom);
        let promoted_id = promoted_item
            .target_asset_id
            .clone()
            .expect("promoted target id");

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_promote.stage_id,
                expected_state_version: stage_promote.state_version,
                source_digest: stage_promote.source_digest,
            })
            .expect("apply promote chrome");

        let proj_after = session.project().unwrap();
        assert_eq!(
            proj_after.volumes[0].layout.title_page_asset,
            Some(AssetId("OEBPS/kept-cover.svg".into()))
        );
        let ornaments = |project: &Project| {
            let l = &project.volumes[0].layout;
            [
                l.scene_break_asset.clone(),
                l.title_page_ornament.asset.clone(),
                l.divider_ornament.asset.clone(),
                l.end_page_ornament.asset.clone(),
            ]
        };
        assert_eq!(
            ornaments(proj_after),
            std::array::from_fn(|_| Some(promoted_id.clone()))
        );
        assert_eq!(
            proj_after.custom_assets.get(&promoted_id).unwrap().bytes,
            SVG_CHROME
        );

        // Undo MUST remove the promoted custom asset (`custom_assets_added`) cleanly!
        session.undo().expect("undo promoted chrome");
        let proj_undone = session.project().unwrap();
        assert!(proj_undone.custom_assets.get(&promoted_id).is_none());
        let original = Some(AssetId("OEBPS/old-ornament.svg".into()));
        assert_eq!(
            ornaments(proj_undone),
            std::array::from_fn(|_| original.clone())
        );

        // 2. `ClearUnmatched`: old-ornament -> Cleared (`None`), custom_assets untouched!
        let stage_clear = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions {
                    chrome_asset_policy: ChromeAssetPolicy::ClearUnmatched,
                    ..Default::default()
                },
            )
            .expect("stage clear chrome");
        assert!(stage_clear.chrome_assets.iter().any(|c| {
            c.original_asset_id.0 == "OEBPS/old-ornament.svg"
                && c.action == ChromeAssetAction::Cleared
                && c.target_asset_id.is_none()
        }));
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_clear.stage_id,
                expected_state_version: stage_clear.state_version,
                source_digest: stage_clear.source_digest,
            })
            .expect("apply clear chrome");
        assert_eq!(ornaments(session.project().unwrap()), [const { None }; 4]);
        assert!(session.project().unwrap().custom_assets.is_empty());
    }

    #[test]
    fn replace_source_guards_stale_wrong_args_pdf_and_validation_rollback() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        let md = b"# Chapter One\n\nUpdated text.\n";
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("update.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage replace");

        // A wrong stage ID or digest must not consume the staged plan.
        let wrong_id = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: "stage-wrong".into(),
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest.clone(),
            })
            .expect_err("wrong stage_id must fail");
        assert_eq!(wrong_id.reason(), Some(ErrorReason::ReplacementExpired));

        let wrong_digest = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id.clone(),
                expected_state_version: stage.state_version,
                source_digest: "0000".into(),
            })
            .expect_err("wrong source_digest must fail");
        assert_eq!(wrong_digest.reason(), Some(ErrorReason::ReplacementExpired));

        // Wrong expected_state_version -> StalePreview.
        let stale = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id.clone(),
                expected_state_version: stage.state_version + 99,
                source_digest: stage.source_digest.clone(),
            })
            .expect_err("stale expected_state_version must fail");
        assert!(matches!(stale, SessionError::StalePreview { .. }));

        // Stage-scoped discard ignores stale stage IDs and leaves the newer stage intact.
        assert!(
            !session.discard_replace_manuscript_matching(Some("stale-stage-id")),
            "stale stage_id must not discard an active newer stage"
        );
        assert!(
            session.discard_replace_manuscript_matching(Some(&stage.stage_id)),
            "matching stage_id must discard the active stage"
        );
        assert!(!session.discard_replace_manuscript());

        // Reject PDF and `.quire` archive as incoming replacement source.
        let pdf_bytes = crate::impose::generate_calibration_sheet_pdf(
            &crate::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let err_pdf_in = session
            .stage_replace_manuscript(
                &reg,
                Some("wrong.pdf"),
                pdf_bytes.clone(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("incoming PDF must be rejected");
        assert_eq!(err_pdf_in.reason(), Some(ErrorReason::ReplacePdfOrQuire));

        let archive_bytes = export_project_archive(session.project().unwrap()).unwrap();
        let err_quire_in = session
            .stage_replace_manuscript(
                &reg,
                Some("wrong.quire"),
                archive_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("incoming .quire must be rejected");
        assert_eq!(err_quire_in.reason(), Some(ErrorReason::ReplacePdfOrQuire));

        // Validation failure before commit rolls back without bumping state_version!
        let mut bad_proj = make_two_volume_session().project().unwrap().clone();
        bad_proj.volumes[0].paper_caliper_mm = f64::NAN;
        let mut bad_session = QuireSession::new();
        bad_session.replace_project(bad_proj, AssetStore::default());
        let ver_before = bad_session.state_version();
        let val_err = bad_session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("invalid volume caliper must fail pre-stage validation");
        assert_eq!(val_err.code(), crate::error::ErrorCode::InvalidInput);
        assert_eq!(bad_session.state_version(), ver_before);
        assert!(bad_session.staged_replace.is_none());

        // Active PDF project rejects stage_replace_manuscript with UnsupportedForPdf.
        let mut pdf_session = QuireSession::new();
        pdf_session
            .import_pdf(Some("press.pdf"), pdf_bytes)
            .expect("import pdf");
        let pdf_err = pdf_session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("PDF project must reject replace manuscript");
        assert!(matches!(pdf_err, SessionError::UnsupportedForPdf(_)));
    }

    #[test]
    fn replace_source_and_append_enforce_combined_undo_redo_budget() {
        let reg = json_registry();

        // 1. Replace exceeding `max_undo_asset_bytes` warns `undo_available: false` in dry-run
        //    and clears history + emits `UndoBudgetExceeded` on apply.
        let mut old_assets = AssetStore::default();
        old_assets.insert("OEBPS/big.png", "image/png", vec![0xAA; 256]);
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Heavy Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["OEBPS/big.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());
        session.set_max_undo_asset_bytes(100);

        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Heavy Book".into(),
                ..Default::default()
            },
            tree: vec![chapter(1, "Ch 1", "Image removed in v2.")],
            ..Default::default()
        };
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage heavy replace");
        assert!(!stage.undo_available);
        assert!(matches!(
            stage.undo_warning.as_ref().and_then(|w| w.detail.as_ref()),
            Some(WarningDetail::UndoBudgetExceeded)
        ));

        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply heavy replace");
        assert_eq!(session.undo_depth(), 0);
        assert!(
            applied
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::UndoBudgetExceeded)))
        );

        // 2. Undoing a large `append_manuscript` drops the oversized redo snapshot with `UndoBudgetExceeded`!
        let mut base_session = QuireSession::new();
        base_session.replace_project(
            Project::from_work(Work {
                metadata: WorkMetadata {
                    title: "Base".into(),
                    ..Default::default()
                },
                tree: vec![chapter(1, "Base 1", "Small base.")],
                next_node_id: Some(2),
                ..Default::default()
            }),
            AssetStore::default(),
        );
        base_session.set_max_undo_asset_bytes(100);

        let mut appended_assets = AssetStore::default();
        appended_assets.insert("appended.png", "image/png", vec![0xBB; 256]);
        let appended_work = Work {
            metadata: WorkMetadata {
                title: "Extra".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Extra 1", &["appended.png"])],
            assets: appended_assets,
            ..Default::default()
        };
        // Appending holds only `remove_asset_ids` (0 bytes!) in undo_snap, so append stays undoable.
        base_session
            .append_manuscript_with_registry(
                &reg,
                Some("extra.md"),
                encode_test_work(&appended_work),
                crate::importer::AppendOptions::default(),
            )
            .expect("append large asset");
        assert_eq!(base_session.undo_depth(), 1);

        // Undoing moves the 256-byte removed asset into `redo_snap.restore_assets` (> 100 byte budget),
        // so `undo()` MUST drop redo cleanly and emit `UndoBudgetExceeded`!
        let undo_report = base_session.undo().expect("undo large append");
        assert_eq!(undo_report.redo_depth, 0);
        assert_eq!(base_session.total_history_asset_bytes(), 0);
        assert!(
            undo_report
                .structured_warnings
                .iter()
                .any(|w| matches!(w.detail, Some(WarningDetail::UndoBudgetExceeded)))
        );

        // Sanity: PNG_1 used as valid raster fixture check.
        assert!(PNG_1.starts_with(b"\x89PNG"));
    }

    #[test]
    fn replace_source_multi_volume_preserves_auto_and_user_excluded_chapters() {
        let reg = text_registry();

        // 2-volume project where volume 1 spans Preface..=Ch2 containing BOTH an
        // auto-excluded `"Contents"` and a user-excluded `"Author Note"`.
        let work = Work {
            metadata: WorkMetadata {
                title: "Two Volume Excluded".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Preface", "Preface v1."),
                chapter(2, "Contents", "Table of contents v1."),
                chapter(3, "Chapter One", "Chapter 1 v1."),
                chapter(4, "Author Note", "User-excluded note v1."),
                chapter(5, "Chapter Two", "Chapter 2 v1."),
                chapter(6, "Chapter Three", "Chapter 3 v1."),
            ],
            next_node_id: Some(7),
            ..Default::default()
        };
        let mut project = Project::from_work(work);
        let base = project.volumes[0].clone();
        let mut vol1 = base.clone();
        vol1.id = 1;
        vol1.subtitle = Some("Vol I".into());
        vol1.node_ids = vec![NodeId(1), NodeId(3), NodeId(5)]; // Contents (2) & Author Note (4) excluded!
        let mut vol2 = base;
        vol2.id = 2;
        vol2.subtitle = Some("Vol II".into());
        vol2.node_ids = vec![NodeId(6)];
        project.volumes = vec![vol1, vol2];

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let v2_md = b"# Preface\n\nPreface v2.\n\n# Contents\n\nTable of contents v2.\n\n# Chapter One\n\nChapter 1 v2.\n\n# Author Note\n\nUser-excluded note v2.\n\n# Chapter Two\n\nChapter 2 v2.\n\n# Chapter Three\n\nChapter 3 v2.\n\n# Chapter Four\n\nBrand new chapter.\n";
        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                v2_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage multi-volume replace");
        assert_eq!(stage.splits_status, SplitsMigrationStatus::Preserved);
        assert!(
            stage.lost_user_renames_or_exclusions.is_empty(),
            "preserved exclusions must not be reported as lost: {:?}",
            stage.lost_user_renames_or_exclusions
        );

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply multi-volume replace");

        let proj_after = session.project().unwrap();
        let work_after = proj_after.work().unwrap();
        let vol1_titles: Vec<&str> = proj_after.volumes[0]
            .node_ids
            .iter()
            .map(|id| work_after.find_node(*id).unwrap().title.as_str())
            .collect();
        let vol2_titles: Vec<&str> = proj_after.volumes[1]
            .node_ids
            .iter()
            .map(|id| work_after.find_node(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(vol1_titles, vec!["Preface", "Chapter One", "Chapter Two"]);
        assert_eq!(vol2_titles, vec!["Chapter Three", "Chapter Four"]);
    }

    #[test]
    fn replace_source_preserves_matched_node_ids_and_never_reuses_deleted_ids() {
        let reg = json_registry();

        // Container Part I (id=10) with Ch1 (id=1), Ch2 (id=2), Ch3 (id=3), next_node_id=11.
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Monotonic IDs".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![
                    chapter(1, "Chapter One", "Ch 1 v1."),
                    chapter(2, "Chapter Two", "Ch 2 v1 (will be deleted)."),
                    chapter(3, "Chapter Three", "Ch 3 v1."),
                ],
            }],
            next_node_id: Some(11),
            ..Default::default()
        };
        let mut session = QuireSession::new();
        session.replace_project(Project::from_work(old_work), AssetStore::default());

        // Incoming v2 deletes Chapter Two and adds Epilogue (with raw IDs 1..=4).
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Monotonic IDs".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part I".into(),
                blocks: Vec::new(),
                children: vec![
                    chapter(2, "Chapter One", "Ch 1 v2."),
                    chapter(3, "Chapter Three", "Ch 3 v2."),
                    chapter(4, "Epilogue", "Brand new ending."),
                ],
            }],
            next_node_id: Some(5),
            ..Default::default()
        };

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage monotonic replace");
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply monotonic replace");

        let work_after = session.project().unwrap().work().unwrap();
        let part = &work_after.tree[0];
        assert_eq!(
            part.id,
            NodeId(10),
            "matched container must keep old NodeId"
        );
        assert_eq!(
            part.children[0].id,
            NodeId(1),
            "Chapter One must keep NodeId(1)"
        );
        assert_eq!(
            part.children[1].id,
            NodeId(3),
            "Chapter Three must keep NodeId(3)"
        );
        assert_eq!(
            part.children[2].id,
            NodeId(11),
            "newly added Epilogue must allocate from old_next_node_id (11)"
        );
        assert_eq!(work_after.next_node_id, Some(12));
        // Deleted Chapter Two's NodeId(2) must NEVER be reused!
        assert!(matches!(
            session.read_chapter(NodeId(2), 0, 10),
            Err(SessionError::NodeNotFound(2))
        ));
    }

    #[test]
    fn replace_source_failed_restage_clears_previous_staged_plan() {
        let reg = text_registry();
        let mut session = make_two_volume_session();

        let valid_md = b"# Chapter One\n\nUpdated.\n\n# Chapter Two\n\nUpdated.\n";
        let stage1 = session
            .stage_replace_manuscript(
                &reg,
                Some("valid.md"),
                valid_md.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("initial stage succeeds");

        // Failed re-stage (PDF rejected) must clear prior `staged_replace` immediately.
        let pdf_bytes = crate::impose::generate_calibration_sheet_pdf(
            &crate::impose::ImpositionSpec::default(),
        )
        .unwrap();
        let err = session
            .stage_replace_manuscript(
                &reg,
                Some("bad.pdf"),
                pdf_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("re-stage with PDF must fail");
        assert_eq!(err.reason(), Some(ErrorReason::ReplacePdfOrQuire));

        assert!(
            !session.discard_replace_manuscript(),
            "prior staged plan must already have been cleared"
        );
        let apply_err = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage1.stage_id,
                expected_state_version: stage1.state_version,
                source_digest: stage1.source_digest,
            })
            .expect_err("applying cleared prior stage must fail");
        assert_eq!(apply_err.reason(), Some(ErrorReason::ReplacementExpired));
    }

    #[test]
    fn replace_source_docx_shifted_quire_replaced_image_matches_source_hash() {
        let reg = json_registry();

        // Original DOCX has `word/media/image1.png` carrying SVG_ALPHA bytes + an override.
        let mut old_assets = AssetStore::default();
        old_assets.insert("word/media/image1.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let old_work = Work {
            metadata: WorkMetadata {
                title: "Shifted Quire Replaced".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Chapter 1", &["word/media/image1.png"])],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project.image_overrides.insert(
            AssetId("word/media/image1.png".into()),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                caption_override: Some("High-Res Plate".into()),
                ..Default::default()
            },
        );
        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let orig_hash = sha256_hex(SVG_ALPHA);
        let img1_id = AssetId("word/media/image1.png".into());

        // Upgrade 1 in Quire: SVG_ALPHA -> SVG_GAMMA records original SVG_ALPHA SHA-256!
        session
            .replace_book_asset(&img1_id, "image/svg+xml", SVG_GAMMA.to_vec())
            .expect("upgrade 1");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Undo & Redo roll back and restore `replaced_asset_source_hashes` symmetrically!
        session.undo().expect("undo upgrade 1");
        assert!(
            !session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .contains_key(&img1_id)
        );
        session.redo().expect("redo upgrade 1");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Upgrade 2 in Quire: SVG_GAMMA -> PNG_1 MUST STILL preserve original SVG_ALPHA SHA-256!
        session
            .replace_book_asset(&img1_id, "image/png", PNG_1.to_vec())
            .expect("upgrade 2");
        assert_eq!(
            session
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Persist through `.quire` archive roundtrip.
        let archive = export_project_archive(session.project().unwrap()).unwrap();
        let mut reloaded = QuireSession::new();
        reloaded
            .load_project_archive(&archive)
            .expect("reload archive");
        assert_eq!(
            reloaded
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );

        // Incoming v2 DOCX inserts a brand-new image first (`SVG_BETA` at `word/media/image1.png`)
        // and Word shifts the original manuscript image (`SVG_ALPHA`) to `word/media/image2.png`!
        let mut inc_assets = AssetStore::default();
        inc_assets.insert("word/media/image1.png", "image/svg+xml", SVG_BETA.to_vec());
        inc_assets.insert("word/media/image2.png", "image/svg+xml", SVG_ALPHA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Shifted Quire Replaced".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["word/media/image1.png", "word/media/image2.png"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = reloaded
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes.clone(),
                ReplaceManuscriptStageOptions {
                    image_conflict_policy: ReplaceImageConflictPolicy::PreserveQuireReplaced,
                    ..Default::default()
                },
            )
            .expect("stage shifted v2");
        assert_eq!(stage.replaced_image_conflicts.len(), 1);
        assert_eq!(stage.replaced_image_conflicts[0].asset_id, img1_id);
        assert_eq!(
            stage.replaced_image_conflicts[0].incoming_asset_id,
            AssetId("word/media/image2.png".into())
        );
        assert_eq!(
            stage.replaced_image_conflicts[0].resolution,
            ReplaceImageConflictPolicy::PreserveQuireReplaced
        );

        reloaded
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply shifted v2");

        let proj_after = reloaded.project().unwrap();
        let w_after = proj_after.work().unwrap();
        // Original `word/media/image1.png` MUST keep Quire's high-res PNG_1 + override + source hash!
        assert_eq!(w_after.assets.get(&img1_id).unwrap().bytes, PNG_1);
        assert_eq!(
            proj_after
                .image_overrides
                .get(&img1_id)
                .and_then(|o| o.caption_override.as_deref()),
            Some("High-Res Plate")
        );
        assert_eq!(
            w_after
                .replaced_asset_source_hashes
                .get(&img1_id)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );
        // Verify block order: block 1 is the NEW image (`SVG_BETA` under collision-safe ID),
        // block 2 is the shifted original image bound to `word/media/image1.png` (`PNG_1`)!
        let blocks = &w_after.tree[0].blocks;
        let (first_img_id, second_img_id) = match (&blocks[1], &blocks[2]) {
            (Block::Image { asset_id: a, .. }, Block::Image { asset_id: b, .. }) => (a, b),
            other => panic!("expected two image blocks, got {other:?}"),
        };
        assert_ne!(
            first_img_id, &img1_id,
            "new v2 image must not hijack replaced art"
        );
        assert_eq!(w_after.assets.get(first_img_id).unwrap().bytes, SVG_BETA);
        assert_eq!(
            second_img_id, &img1_id,
            "shifted v2 image2.png must bind to replaced art"
        );

        // Also verify `apply_book_asset_batch` records & undoes `replaced_asset_source_hashes`.
        let mut batch_assets = AssetStore::default();
        batch_assets.insert("OEBPS/fig1.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        let batch_work = Work {
            metadata: WorkMetadata {
                title: "Batch Source Hash".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["OEBPS/fig1.svg"])],
            assets: batch_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut batch_sess = QuireSession::new();
        batch_sess.replace_project(Project::from_work(batch_work), AssetStore::default());
        let batch_stage = batch_sess
            .stage_book_asset_batch(
                crate::images::AssetBatchPayload::Files(vec![
                    crate::images::StagedBatchFileInput {
                        filename: "fig1.svg".into(),
                        mime: Some("image/svg+xml".into()),
                        bytes: SVG_GAMMA.to_vec(),
                        declared_size_bytes: None,
                    },
                ]),
                Some(1),
            )
            .expect("stage batch");
        batch_sess
            .apply_book_asset_batch(&batch_stage.batch_id, None, Some(batch_stage.state_version))
            .expect("apply batch");
        let fig1 = AssetId("OEBPS/fig1.svg".into());
        assert_eq!(
            batch_sess
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&fig1)
                .map(String::as_str),
            Some(orig_hash.as_str())
        );
        batch_sess.undo().expect("undo batch");
        assert!(
            !batch_sess
                .project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .contains_key(&fig1)
        );
    }

    #[test]
    fn replace_source_tier1_order_independent_chrome_precedence_and_display_caps() {
        let reg = json_registry();

        // 1. Order-independent Tier 1 matching (exact ID & unique basename never stolen
        //    by an alphabetically-earlier unmatched duplicate with identical bytes).
        let mut old_assets = AssetStore::default();
        old_assets.insert("b.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert("z.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_assets.insert("dir1/fig.svg", "image/svg+xml", SVG_BETA.to_vec());
        old_assets.insert("dir1/other.svg", "image/svg+xml", SVG_BETA.to_vec());
        // Work asset shadowing a same-ID custom asset used in layout chrome.
        old_assets.insert("shared-chrome.svg", "image/svg+xml", SVG_CHROME.to_vec());

        let old_work = Work {
            metadata: WorkMetadata {
                title: "Order And Chrome".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["b.svg", "z.svg", "dir1/fig.svg", "dir1/other.svg"],
            )],
            assets: old_assets,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut project = Project::from_work(old_work);
        project
            .custom_assets
            .insert("shared-chrome.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        project.volumes[0].layout.title_page_asset = Some(AssetId("shared-chrome.svg".into()));

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let mut inc_assets = AssetStore::default();
        inc_assets.insert("a_new.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        inc_assets.insert("b.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        inc_assets.insert("a_extra.svg", "image/svg+xml", SVG_BETA.to_vec());
        inc_assets.insert("dir2/fig.svg", "image/svg+xml", SVG_BETA.to_vec());
        let inc_work = Work {
            metadata: WorkMetadata {
                title: "Order And Chrome".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Chapter 1",
                &["a_new.svg", "b.svg", "a_extra.svg", "dir2/fig.svg"],
            )],
            assets: inc_assets,
            ..Default::default()
        };
        let inc_bytes = encode_test_work(&inc_work);

        let stage = session
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                inc_bytes,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage order-independent & chrome precedence");
        // `shared-chrome.svg` resolved from `old_work.assets` (shadowing custom_assets),
        // so it MUST be promoted to `promoted/shared-chrome.svg`!
        assert_eq!(stage.chrome_assets.len(), 1);
        assert_eq!(
            stage.chrome_assets[0].original_asset_id.0,
            "shared-chrome.svg"
        );
        assert_eq!(
            stage.chrome_assets[0].action,
            ChromeAssetAction::PromotedToCustom
        );
        let promoted_target = stage.chrome_assets[0].target_asset_id.clone().unwrap();

        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .expect("apply");

        let proj_after = session.project().unwrap();
        let w_after = proj_after.work().unwrap();
        // Verify Tier 1 order-independent mapping on rewritten blocks:
        // a_new.svg -> z.svg, b.svg -> b.svg, a_extra.svg -> dir1/other.svg, dir2/fig.svg -> dir1/fig.svg
        let block_asset_ids: Vec<&str> = w_after.tree[0]
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image { asset_id, .. } => Some(asset_id.0.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            block_asset_ids,
            vec!["z.svg", "b.svg", "dir1/other.svg", "dir1/fig.svg"]
        );
        // Verify chrome precedence: promoted asset has SVG_CHROME (book asset bytes), original custom asset untouched.
        assert_eq!(
            proj_after.volumes[0].layout.title_page_asset.as_ref(),
            Some(&promoted_target)
        );
        assert_eq!(
            proj_after
                .custom_assets
                .get(&promoted_target)
                .unwrap()
                .bytes,
            SVG_CHROME
        );
        assert_eq!(
            proj_after
                .custom_assets
                .get(&AssetId("shared-chrome.svg".into()))
                .unwrap()
                .bytes,
            SVG_ALPHA
        );

        // 2. Display cap at MAX_DISPLAY_ITEMS (50) for `replaced_image_conflicts` & `chrome_assets`.
        let mut cap_old_assets = AssetStore::default();
        let mut cap_inc_assets = AssetStore::default();
        let mut cap_replaced_ids = BTreeSet::new();
        let mut cap_woodcut = BTreeMap::new();
        let mut cap_img_ids = Vec::new();
        for i in 0..55u32 {
            let cid = format!("img/c{i:02}.svg");
            let svg_old = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='10'/>",
                10 + i
            );
            let svg_new = format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='20'/>",
                100 + i
            );
            cap_old_assets.insert(cid.clone(), "image/svg+xml", svg_old.into_bytes());
            cap_inc_assets.insert(cid.clone(), "image/svg+xml", svg_new.into_bytes());
            cap_replaced_ids.insert(AssetId(cid.clone()));
            cap_img_ids.push(cid);

            let ch = char::from_u32(0x0041 + i).unwrap();
            let chrome_id = format!("chrome/dc{i:02}.svg");
            cap_old_assets.insert(chrome_id.clone(), "image/svg+xml", SVG_CHROME.to_vec());
            cap_woodcut.insert(ch, AssetId(chrome_id));
        }
        let cap_img_refs: Vec<&str> = cap_img_ids.iter().map(String::as_str).collect();
        let cap_old_work = Work {
            metadata: WorkMetadata {
                title: "Cap Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &cap_img_refs)],
            assets: cap_old_assets,
            next_node_id: Some(2),
            replaced_asset_ids: cap_replaced_ids,
            ..Default::default()
        };
        let mut cap_proj = Project::from_work(cap_old_work);
        cap_proj.volumes[0].layout.drop_cap = DropCapStyle::WoodcutImages {
            assets_by_letter: cap_woodcut,
            lines: 3,
            gap_mm: 2.0,
        };
        let mut cap_sess = QuireSession::new();
        cap_sess.replace_project(cap_proj, AssetStore::default());

        let cap_inc_work = Work {
            metadata: WorkMetadata {
                title: "Cap Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &cap_img_refs)],
            assets: cap_inc_assets,
            ..Default::default()
        };
        let cap_stage = cap_sess
            .stage_replace_manuscript(
                &reg,
                Some("cap-v2.md"),
                encode_test_work(&cap_inc_work),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage capped report");
        assert_eq!(cap_stage.replaced_image_conflicts.len(), MAX_DISPLAY_ITEMS);
        assert_eq!(cap_stage.replaced_image_conflicts_omitted, 5);
        assert_eq!(cap_stage.chrome_assets.len(), MAX_DISPLAY_ITEMS);
        assert_eq!(cap_stage.chrome_assets_omitted, 5);
        // Apply must still promote ALL 55 chrome assets cleanly (cap is display-only)!
        cap_sess
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: cap_stage.stage_id,
                expected_state_version: cap_stage.state_version,
                source_digest: cap_stage.source_digest,
            })
            .expect("apply capped report");
        assert_eq!(cap_sess.project().unwrap().custom_assets.len(), 55);
    }

    #[test]
    fn a_title_that_differs_only_in_its_kind_of_space_is_no_rename() {
        let reg = json_registry();
        let work_v1 = Work {
            metadata: WorkMetadata {
                title: "Tomes".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Tome 2", "Le premier chapitre."),
                chapter(2, "Fin", "La fin."),
            ],
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut sess = QuireSession::new();
        sess.replace_project(Project::from_work(work_v1.clone()), AssetStore::default());

        // The same book, now with a no-break space where the stored title has a plain one.
        let mut work_v2 = work_v1;
        work_v2.tree[0].title = "Tome\u{a0}2".into();
        let stage = sess
            .stage_replace_manuscript(
                &reg,
                Some("tomes.md"),
                encode_test_work(&work_v2),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage");
        assert!(
            stage.lost_user_renames_or_exclusions.is_empty(),
            "{:?}",
            stage.lost_user_renames_or_exclusions
        );
    }

    #[test]
    fn replace_source_single_volume_preserves_exclusions_and_manual_boilerplate_inclusions() {
        let reg = json_registry();
        let mut copyright = chapter(1, "Copyright", "All rights reserved.");
        copyright.kind = NodeKind::FrontMatter;
        let ch1 = chapter(2, "Chapter 1", "Opening v1.");
        let ch2 = chapter(
            3,
            "Chapter 2",
            "The middle chapter takes the road north, v1.",
        );
        let work_v1 = Work {
            metadata: WorkMetadata {
                title: "Single Vol Inclusion Book".into(),
                ..Default::default()
            },
            tree: vec![copyright, ch1, ch2],
            next_node_id: Some(4),
            ..Default::default()
        };
        let mut proj = Project::from_work(work_v1);
        // Manually include boilerplate "Copyright" (1) and exclude ordinary "Chapter 2" (3).
        proj.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];

        let mut sess = QuireSession::new();
        sess.replace_project(proj, AssetStore::default());

        let mut copyright_v2 = chapter(1, "Copyright", "All rights reserved v2.");
        copyright_v2.kind = NodeKind::FrontMatter;
        let ch1_v2 = chapter(2, "Chapter 1", "Opening v2.");
        let ch2_v2 = chapter(
            3,
            "Chapter 2",
            "The middle chapter takes the road north, v2.",
        );
        let ch3_v2 = chapter(4, "Chapter 3", "Brand new v2.");
        let work_v2 = Work {
            metadata: WorkMetadata {
                title: "Single Vol Inclusion Book".into(),
                ..Default::default()
            },
            tree: vec![copyright_v2, ch1_v2, ch2_v2, ch3_v2],
            ..Default::default()
        };

        let stage = sess
            .stage_replace_manuscript(
                &reg,
                Some("single-v2.md"),
                encode_test_work(&work_v2),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage single-volume inclusion preserve");
        assert!(
            stage.lost_user_renames_or_exclusions.is_empty(),
            "preserved manual inclusion/exclusion must not report losses: {:?}",
            stage.lost_user_renames_or_exclusions
        );
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage.stage_id,
            expected_state_version: stage.state_version,
            source_digest: stage.source_digest,
        })
        .expect("apply single-volume inclusion preserve");

        let proj_after = sess.project().unwrap();
        let included_titles: Vec<&str> = proj_after.volumes[0]
            .node_ids
            .iter()
            .filter_map(|id| proj_after.work().unwrap().find_node(*id))
            .map(|n| n.title.as_str())
            .collect();
        assert_eq!(
            included_titles,
            vec!["Copyright", "Chapter 1", "Chapter 3"],
            "single-volume replace must keep manually included Copyright, keep Chapter 2 excluded, and include brand-new Chapter 3"
        );
    }

    #[test]
    fn replace_source_preserves_refreshed_source_hash_across_v2_conflict_and_v3_shift() {
        let reg = json_registry();
        const FIG_V1: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='1'/></svg>";
        const FIG_HIRES: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='9'/></svg>";
        const FIG_V2: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><circle r='2'/></svg>";
        const NEW_FIRST: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'><rect width='3' height='3'/></svg>";

        // v1: image1.svg imported, then upgraded in Quire to FIG_HIRES.
        let mut assets_v1 = AssetStore::default();
        assets_v1.insert("word/media/image1.svg", "image/svg+xml", FIG_V1.to_vec());
        let work_v1 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["word/media/image1.svg"])],
            assets: assets_v1,
            next_node_id: Some(2),
            ..Default::default()
        };
        let mut sess = QuireSession::new();
        sess.replace_project(Project::from_work(work_v1), AssetStore::default());
        sess.replace_book_asset(
            &AssetId("word/media/image1.svg".into()),
            "image/svg+xml",
            FIG_HIRES.to_vec(),
        )
        .expect("upgrade image1 in Quire");

        // v2: author edits image1.svg (FIG_V2); default PreserveQuireReplaced keeps FIG_HIRES
        // and refreshes source hash to sha256(FIG_V2).
        let mut assets_v2 = AssetStore::default();
        assets_v2.insert("word/media/image1.svg", "image/svg+xml", FIG_V2.to_vec());
        let work_v2 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(1, "Ch 1", &["word/media/image1.svg"])],
            assets: assets_v2,
            ..Default::default()
        };
        let stage_v2 = sess
            .stage_replace_manuscript(
                &reg,
                Some("rev2.md"),
                encode_test_work(&work_v2),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage v2");
        assert_eq!(stage_v2.replaced_image_conflicts.len(), 1);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_v2.stage_id,
            expected_state_version: stage_v2.state_version,
            source_digest: stage_v2.source_digest,
        })
        .expect("apply v2");
        assert_eq!(
            sess.project()
                .unwrap()
                .work()
                .unwrap()
                .replaced_asset_source_hashes
                .get(&AssetId("word/media/image1.svg".into()))
                .map(String::as_str),
            Some(crate::sha256::sha256_hex(FIG_V2).as_str()),
            "v2 preserved conflict must refresh stored source hash to FIG_V2"
        );

        // v3: author inserts NEW_FIRST before the figure so Word renumbers:
        // image1.svg = NEW_FIRST, image2.svg = FIG_V2.
        let mut assets_v3 = AssetStore::default();
        assets_v3.insert("word/media/image1.svg", "image/svg+xml", NEW_FIRST.to_vec());
        assets_v3.insert("word/media/image2.svg", "image/svg+xml", FIG_V2.to_vec());
        let work_v3 = Work {
            metadata: WorkMetadata {
                title: "Multi-Revision Shift Book".into(),
                ..Default::default()
            },
            tree: vec![image_chapter(
                1,
                "Ch 1",
                &["word/media/image1.svg", "word/media/image2.svg"],
            )],
            assets: assets_v3,
            ..Default::default()
        };
        let stage_v3 = sess
            .stage_replace_manuscript(
                &reg,
                Some("rev3.md"),
                encode_test_work(&work_v3),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage v3");
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_v3.stage_id,
            expected_state_version: stage_v3.state_version,
            source_digest: stage_v3.source_digest,
        })
        .expect("apply v3");

        let final_work = sess.project().unwrap().work().unwrap();
        let final_blocks = &final_work.tree[0].blocks;
        let first_img_id = match &final_blocks[1] {
            Block::Image { asset_id, .. } => asset_id,
            other => panic!("expected first Block::Image, got {other:?}"),
        };
        let second_img_id = match &final_blocks[2] {
            Block::Image { asset_id, .. } => asset_id,
            other => panic!("expected second Block::Image, got {other:?}"),
        };
        assert_eq!(
            final_work.assets.get(first_img_id).unwrap().bytes,
            NEW_FIRST,
            "first block must render the newly inserted illustration"
        );
        assert_eq!(
            second_img_id.0, "word/media/image1.svg",
            "shifted second image must bind to surviving Quire-replaced AssetId via Tier 1b"
        );
        assert_eq!(
            final_work.assets.get(second_img_id).unwrap().bytes,
            FIG_HIRES,
            "shifted second block must preserve Quire-replaced high-res artwork"
        );
    }

    #[test]
    fn replace_source_remaps_and_reviews_occurrence_caption_overrides() {
        const RED_SVG: &[u8] =
            b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='#c02020'/></svg>";

        fn make_two_plate_work(intro_paras: usize, include_east: bool) -> Work {
            let mut blocks = Vec::new();
            for i in 0..intro_paras {
                blocks.push(Block::paragraph(vec![Inline::Text(format!(
                    "Intro paragraph {i}."
                ))]));
            }
            if include_east {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: "red".into(),
                    caption: Some("Source caption East".into()),
                });
            }
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Middle paragraph.".into(),
            )]));
            blocks.push(Block::Image {
                asset_id: AssetId("OEBPS/red.svg".into()),
                alt: "red".into(),
                caption: Some("Source caption West".into()),
            });
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Closing paragraph.".into(),
            )]));

            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Two Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        let mut reg = ImporterRegistry::new();
        reg.register(JsonWorkImporter);
        let aid = AssetId("OEBPS/red.svg".into());

        // (a) Removing two intro paragraphs before East & West shifts East from 1:2 -> 1:0 and
        // West from 1:4 -> 1:2. East's edited caption must follow East to 1:0, not jump to West.
        let mut sess = QuireSession::new();
        sess.replace_project(
            Project::from_work(make_two_plate_work(2, true)),
            AssetStore::default(),
        );
        let mut spec = ImageSpec::default();
        spec.occurrence_caption_overrides
            .insert("1:2".into(), "EDITED East caption".into());
        sess.project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec);

        let stage_drop_intro = sess
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                encode_test_work(&make_two_plate_work(0, true)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage drop intro");
        assert_eq!(stage_drop_intro.images_preserved_overrides, 1);
        assert_eq!(stage_drop_intro.images_dropped_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_drop_intro.stage_id,
            expected_state_version: stage_drop_intro.state_version,
            source_digest: stage_drop_intro.source_digest,
        })
        .expect("apply drop intro");
        let after_drop =
            &sess.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(
            after_drop.get("1:0").map(String::as_str),
            Some("EDITED East caption")
        );
        assert!(
            !after_drop.contains_key("1:2"),
            "West must not inherit East's edited caption"
        );

        // (b) Adding a paragraph before East shifts East from 1:0 -> 1:1.
        let stage_add_intro = sess
            .stage_replace_manuscript(
                &reg,
                Some("v3.md"),
                encode_test_work(&make_two_plate_work(1, true)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage add intro");
        assert_eq!(stage_add_intro.images_preserved_overrides, 1);
        assert_eq!(stage_add_intro.images_dropped_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_add_intro.stage_id,
            expected_state_version: stage_add_intro.state_version,
            source_digest: stage_add_intro.source_digest,
        })
        .expect("apply add intro");
        let after_add = &sess.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(
            after_add.get("1:1").map(String::as_str),
            Some("EDITED East caption")
        );
        assert!(!after_add.contains_key("1:3"));

        // (c) Removing the East figure drops East's override and reports it in images_dropped_overrides.
        let stage_remove_east = sess
            .stage_replace_manuscript(
                &reg,
                Some("v4.md"),
                encode_test_work(&make_two_plate_work(1, false)),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage remove east");
        assert_eq!(
            stage_remove_east.images_dropped_overrides, 1,
            "dropping East's edited caption must be reported honestly"
        );
        assert_eq!(stage_remove_east.images_preserved_overrides, 0);
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage_remove_east.stage_id,
            expected_state_version: stage_remove_east.state_version,
            source_digest: stage_remove_east.source_digest,
        })
        .expect("apply remove east");
        assert!(
            !sess.project().unwrap().image_overrides.contains_key(&aid),
            "spec whose sole occurrence caption override was dropped should be removed cleanly"
        );

        fn make_custom_plate_work(captions: &[Option<&str>]) -> Work {
            let mut blocks = Vec::new();
            for (idx, cap) in captions.iter().enumerate() {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: format!("plate-{idx}"),
                    caption: cap.map(str::to_string),
                });
                blocks.push(Block::paragraph(vec![Inline::Text(format!(
                    "Spacer paragraph {idx}."
                ))]));
            }
            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Pass 2 and 3 Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        // (d) Removing captioned `C("a")` while uncaptioned `U1` and `U2` retain their unique
        // surrounding prose migrates `U1` (`1:2 -> 1:0`) and `U2` (`1:4 -> 1:2`) automatically
        // via prose-anchor corroboration with zero review rows.
        let mut sess_p3 = QuireSession::new();
        sess_p3.replace_project(
            Project::from_work(make_labeled_plate_work(&[
                (Some("a"), Some("Spacer A.")),
                (None, Some("Spacer U1.")),
                (None, Some("Spacer U2.")),
            ])),
            AssetStore::default(),
        );
        let mut spec_p3 = ImageSpec::default();
        spec_p3
            .occurrence_caption_overrides
            .insert("1:0".into(), "Override C(a)".into());
        spec_p3
            .occurrence_caption_overrides
            .insert("1:2".into(), "Override U1".into());
        spec_p3
            .occurrence_caption_overrides
            .insert("1:4".into(), "Override U2".into());
        sess_p3
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_p3);
        let stage_p3 = sess_p3
            .stage_replace_manuscript(
                &reg,
                Some("p3.md"),
                encode_test_work(&make_labeled_plate_work(&[
                    (None, Some("Spacer U1.")),
                    (None, Some("Spacer U2.")),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage corroborated remap");
        assert!(stage_p3.review_rows.is_empty());
        assert_eq!(stage_p3.images_preserved_overrides, 1);
        assert_eq!(stage_p3.images_dropped_overrides, 1);
        sess_p3
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_p3.stage_id,
                expected_state_version: stage_p3.state_version,
                source_digest: stage_p3.source_digest,
            })
            .expect("apply corroborated remap");
        let after_p3 =
            &sess_p3.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_p3.len(), 2);
        assert_eq!(after_p3.get("1:0").map(String::as_str), Some("Override U1"));
        assert_eq!(after_p3.get("1:2").map(String::as_str), Some("Override U2"));

        // (e) Reordering captioned `C("a")` ahead of prose-anchored uncaptioned `U1`, `U2`
        // preserves all three caption overrides automatically via caption + prose-anchor evidence.
        let mut sess_p2 = QuireSession::new();
        sess_p2.replace_project(
            Project::from_work(make_labeled_plate_work(&[
                (None, Some("Spacer U1.")),
                (None, Some("Spacer U2.")),
                (Some("a"), Some("Spacer A.")),
            ])),
            AssetStore::default(),
        );
        let mut spec_p2 = ImageSpec::default();
        spec_p2
            .occurrence_caption_overrides
            .insert("1:0".into(), "Override U1".into());
        spec_p2
            .occurrence_caption_overrides
            .insert("1:2".into(), "Override U2".into());
        spec_p2
            .occurrence_caption_overrides
            .insert("1:4".into(), "Override C(a)".into());
        sess_p2
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_p2);
        let stage_p2 = sess_p2
            .stage_replace_manuscript(
                &reg,
                Some("p2.md"),
                encode_test_work(&make_labeled_plate_work(&[
                    (Some("a"), Some("Spacer A.")),
                    (None, Some("Spacer U1.")),
                    (None, Some("Spacer U2.")),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage reordered remap");
        assert!(stage_p2.review_rows.is_empty());
        assert_eq!(stage_p2.images_preserved_overrides, 1);
        assert_eq!(stage_p2.images_dropped_overrides, 0);
        sess_p2
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_p2.stage_id,
                expected_state_version: stage_p2.state_version,
                source_digest: stage_p2.source_digest,
            })
            .expect("apply reordered remap");
        let after_p2 =
            &sess_p2.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_p2.len(), 3);
        assert_eq!(
            after_p2.get("1:0").map(String::as_str),
            Some("Override C(a)")
        );
        assert_eq!(after_p2.get("1:2").map(String::as_str), Some("Override U1"));
        assert_eq!(after_p2.get("1:4").map(String::as_str), Some("Override U2"));

        // (e2) Equal-count uncaptioned delete-one-add-one in different prose context MUST NOT
        // silently move the old caption override: it produces a review row defaulting to `Drop`,
        // and explicitly passing `Keep` on re-stage transfers the override cleanly.
        let mut sess_eq = QuireSession::new();
        sess_eq.replace_project(
            Project::from_work(make_labeled_plate_work(&[(
                None,
                Some("Old bridge prose."),
            )])),
            AssetStore::default(),
        );
        let mut spec_eq = ImageSpec::default();
        spec_eq
            .occurrence_caption_overrides
            .insert("1:0".into(), "Bridge Map".into());
        sess_eq
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_eq);
        let new_eq_bytes = encode_test_work(&make_labeled_plate_work(&[(
            None,
            Some("New harbor prose."),
        )]));
        let stage_eq_drop = sess_eq
            .stage_replace_manuscript(
                &reg,
                Some("eq.md"),
                new_eq_bytes.clone(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage equal-count uncaptioned shift");
        assert_eq!(stage_eq_drop.images_preserved_overrides, 0);
        assert_eq!(stage_eq_drop.images_dropped_overrides, 1);
        assert_eq!(stage_eq_drop.review_rows.len(), 1);
        assert_eq!(
            stage_eq_drop.review_rows[0].kind,
            ReplaceMatchReviewKind::FigureCaptionOverride
        );
        assert_eq!(
            stage_eq_drop.review_rows[0].evidence,
            ReplaceMatchEvidence::PositionalOnly
        );
        assert_eq!(
            stage_eq_drop.review_rows[0].decision,
            ReplaceMatchDecision::Drop
        );
        let fig_row_id = stage_eq_drop.review_rows[0].row_id.clone();

        let stage_eq_keep = sess_eq
            .stage_replace_manuscript(
                &reg,
                Some("eq.md"),
                new_eq_bytes,
                ReplaceManuscriptStageOptions {
                    match_overrides: BTreeMap::from([(
                        fig_row_id.clone(),
                        ReplaceMatchDecision::Keep,
                    )]),
                    ..Default::default()
                },
            )
            .expect("restage equal-count with explicit keep");
        assert_eq!(stage_eq_keep.images_preserved_overrides, 1);
        assert_eq!(stage_eq_keep.images_dropped_overrides, 0);
        assert_eq!(stage_eq_keep.review_rows.len(), 1);
        assert_eq!(stage_eq_keep.review_rows[0].row_id, fig_row_id);
        assert_eq!(
            stage_eq_keep.review_rows[0].decision,
            ReplaceMatchDecision::Keep
        );
        sess_eq
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_eq_keep.stage_id,
                expected_state_version: stage_eq_keep.state_version,
                source_digest: stage_eq_keep.source_digest,
            })
            .expect("apply explicit keep");
        assert_eq!(
            sess_eq.project().unwrap().image_overrides[&aid]
                .occurrence_caption_overrides
                .get("1:0")
                .map(String::as_str),
            Some("Bridge Map")
        );

        fn make_labeled_plate_work(entries: &[(Option<&str>, Option<&str>)]) -> Work {
            let mut blocks = Vec::new();
            for (idx, (cap, spacer)) in entries.iter().enumerate() {
                blocks.push(Block::Image {
                    asset_id: AssetId("OEBPS/red.svg".into()),
                    alt: format!("plate-{idx}"),
                    caption: cap.map(str::to_string),
                });
                if let Some(text) = spacer {
                    blocks.push(Block::paragraph(vec![Inline::Text((*text).to_string())]));
                }
            }
            // A shared closing paragraph longer than the closing fingerprint window matches the
            // chapter on prose evidence, so each case exercises figure matching alone.
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Survey notes: every plate in this chapter was drawn on site along the river, \
                 engraved during the winter after the expedition returned, and printed from the \
                 original copper once the surveyors had checked each bridge, ford, and harbor \
                 against their field books."
                    .into(),
            )]));
            let mut assets = AssetStore::default();
            assets.insert("OEBPS/red.svg", "image/svg+xml", RED_SVG.to_vec());
            Work {
                metadata: WorkMetadata {
                    title: "Labeled Plates".into(),
                    ..Default::default()
                },
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks,
                    children: Vec::new(),
                }],
                assets,
                next_node_id: Some(2),
                ..Default::default()
            }
        }

        // (f) Case 1: old `[C("Source East") + Spacer A, U_B + Spacer B]` ->
        // new `[U_B + Spacer B, U_C + Spacer C]`.
        // Removing captioned `C("Source East")` and adding uncaptioned `U_C` keeps total count
        // equal (2 -> 2), so Pass 2 MUST NOT match removed `C("Source East")` onto `U_B` or `U_C`.
        // `U_B` keeps its override at `1:0` via its unique adjacent spacer, `C("Source East")` is
        // dropped, and `U_C` has no override.
        let mut sess_r4_c1 = QuireSession::new();
        sess_r4_c1.replace_project(
            Project::from_work(make_labeled_plate_work(&[
                (Some("Source East"), Some("Spacer A.")),
                (None, Some("Spacer B.")),
            ])),
            AssetStore::default(),
        );
        let mut spec_c1 = ImageSpec::default();
        spec_c1
            .occurrence_caption_overrides
            .insert("1:0".into(), "EDITED EAST".into());
        spec_c1
            .occurrence_caption_overrides
            .insert("1:2".into(), "EDITED UNCAP B".into());
        sess_r4_c1
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_c1);
        let stage_c1 = sess_r4_c1
            .stage_replace_manuscript(
                &reg,
                Some("r4_c1.md"),
                encode_test_work(&make_labeled_plate_work(&[
                    (None, Some("Spacer B.")),
                    (None, Some("Spacer C.")),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage caption-drop vs uncaptioned-add Case 1");
        assert_eq!(stage_c1.images_preserved_overrides, 1);
        assert_eq!(stage_c1.images_dropped_overrides, 1);
        sess_r4_c1
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_c1.stage_id,
                expected_state_version: stage_c1.state_version,
                source_digest: stage_c1.source_digest,
            })
            .expect("apply caption-drop vs uncaptioned-add Case 1");
        let after_c1 =
            &sess_r4_c1.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_c1.len(), 1);
        assert_eq!(
            after_c1.get("1:0").map(String::as_str),
            Some("EDITED UNCAP B")
        );
        assert!(!after_c1.contains_key("1:2"));

        // (g) Case 2: old `[U_A, C("Source East")]` -> new `[C("Source East"), C("Source North")]`.
        // Removing uncaptioned `U_A` and adding captioned `C("Source North")` must drop `U_A`'s
        // override instead of shifting it onto `C("Source North")`.
        let mut sess_r4_c2 = QuireSession::new();
        sess_r4_c2.replace_project(
            Project::from_work(make_custom_plate_work(&[None, Some("Source East")])),
            AssetStore::default(),
        );
        let mut spec_c2 = ImageSpec::default();
        spec_c2
            .occurrence_caption_overrides
            .insert("1:0".into(), "EDITED UA".into());
        spec_c2
            .occurrence_caption_overrides
            .insert("1:2".into(), "EDITED EAST".into());
        sess_r4_c2
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_c2);
        let stage_c2 = sess_r4_c2
            .stage_replace_manuscript(
                &reg,
                Some("r4_c2.md"),
                encode_test_work(&make_custom_plate_work(&[
                    Some("Source East"),
                    Some("Source North"),
                ])),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage uncaptioned-drop vs captioned-add Case 2");
        assert_eq!(stage_c2.images_preserved_overrides, 1);
        assert_eq!(stage_c2.images_dropped_overrides, 1);
        sess_r4_c2
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_c2.stage_id,
                expected_state_version: stage_c2.state_version,
                source_digest: stage_c2.source_digest,
            })
            .expect("apply uncaptioned-drop vs captioned-add Case 2");
        let after_c2 =
            &sess_r4_c2.project().unwrap().image_overrides[&aid].occurrence_caption_overrides;
        assert_eq!(after_c2.len(), 1);
        assert_eq!(after_c2.get("1:0").map(String::as_str), Some("EDITED EAST"));
        assert!(!after_c2.contains_key("1:2"));

        // (h) Uncaptioned survivor disambiguation: old `[U_A (custom override), U_B]` -> new
        // `[1 uncaptioned figure]`. When uncaptioned counts differ (2 -> 1) and the survivor is not
        // uniquely anchored to A, matching must not zip positionally: A's custom override drops
        // cleanly and the survivor has no custom caption.
        for (label, old_entries, new_entries) in [
            (
                "ambiguous uncaptioned survivor",
                vec![
                    (None, Some("Shared spacer.")),
                    (None, Some("Shared spacer.")),
                ],
                vec![(None, Some("Shared spacer."))],
            ),
            (
                "B survives after deleting A",
                vec![(None, Some("Spacer A.")), (None, Some("Spacer B."))],
                vec![(None, Some("Spacer B."))],
            ),
        ] {
            let mut sess_amb = QuireSession::new();
            sess_amb.replace_project(
                Project::from_work(make_labeled_plate_work(&old_entries)),
                AssetStore::default(),
            );
            let mut spec_amb = ImageSpec::default();
            spec_amb
                .occurrence_caption_overrides
                .insert("1:0".into(), "CUSTOM A".into());
            sess_amb
                .project_mut()
                .unwrap()
                .image_overrides
                .insert(aid.clone(), spec_amb);
            let stage_amb = sess_amb
                .stage_replace_manuscript(
                    &reg,
                    Some("uncap-shrink.md"),
                    encode_test_work(&make_labeled_plate_work(&new_entries)),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage uncaptioned shrink");
            assert_eq!(
                stage_amb.images_preserved_overrides, 0,
                "({label}): must not preserve A's override"
            );
            assert_eq!(
                stage_amb.images_dropped_overrides, 1,
                "({label}): must report dropped override"
            );
            sess_amb
                .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                    stage_id: stage_amb.stage_id,
                    expected_state_version: stage_amb.state_version,
                    source_digest: stage_amb.source_digest,
                })
                .expect("apply uncaptioned shrink");
            assert!(
                !sess_amb
                    .project()
                    .unwrap()
                    .image_overrides
                    .contains_key(&aid),
                "({label}): survivor must have NO custom caption override"
            );
        }

        // (i) Duplicate-caption occurrences whose surrounding prose also changed must emit
        // AmbiguousCandidate review rows rather than silently zipping in document order.
        let mut sess_dup_cap = QuireSession::new();
        sess_dup_cap.replace_project(
            Project::from_work(make_labeled_plate_work(&[
                (Some("Map"), Some("Old valley prose.")),
                (Some("Map"), Some("Old coast prose.")),
            ])),
            AssetStore::default(),
        );
        let mut spec_dup_cap = ImageSpec::default();
        spec_dup_cap
            .occurrence_caption_overrides
            .insert("1:0".into(), "Valley Map".into());
        sess_dup_cap
            .project_mut()
            .unwrap()
            .image_overrides
            .insert(aid.clone(), spec_dup_cap);
        let dup_cap_bytes = encode_test_work(&make_labeled_plate_work(&[
            (Some("Map"), Some("Rewritten northern ridge.")),
            (Some("Map"), Some("Rewritten southern bay.")),
        ]));
        let stage_dup_drop = sess_dup_cap
            .stage_replace_manuscript(
                &reg,
                Some("dup-cap.md"),
                dup_cap_bytes.clone(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage duplicate caption drop");
        assert_eq!(stage_dup_drop.images_preserved_overrides, 0);
        assert_eq!(stage_dup_drop.images_dropped_overrides, 1);
        assert_eq!(stage_dup_drop.review_rows.len(), 1);
        assert_eq!(
            stage_dup_drop.review_rows[0].kind,
            ReplaceMatchReviewKind::FigureCaptionOverride
        );
        assert_eq!(
            stage_dup_drop.review_rows[0].evidence,
            ReplaceMatchEvidence::AmbiguousCandidate
        );
        assert_eq!(
            stage_dup_drop.review_rows[0].decision,
            ReplaceMatchDecision::Drop
        );
        let dup_cap_row = stage_dup_drop.review_rows[0].row_id.clone();
        let stage_dup_keep = sess_dup_cap
            .stage_replace_manuscript(
                &reg,
                Some("dup-cap.md"),
                dup_cap_bytes,
                ReplaceManuscriptStageOptions {
                    match_overrides: BTreeMap::from([(dup_cap_row, ReplaceMatchDecision::Keep)]),
                    ..Default::default()
                },
            )
            .expect("stage duplicate caption keep");
        assert_eq!(stage_dup_keep.images_preserved_overrides, 1);
        assert_eq!(stage_dup_keep.images_dropped_overrides, 0);
        assert_eq!(
            stage_dup_keep.review_rows[0].decision,
            ReplaceMatchDecision::Keep
        );
    }

    #[test]
    fn replace_source_content_bearing_containers_and_unique_part_bounds_never_collide() {
        let reg = text_registry();

        // Case A: Content-bearing Part ("Part One" with intro prose + Chapter 1 child) -> v2 moves
        // the intro prose into a new `## Prologue` leaf under `# Part One`. Must NOT collide on
        // duplicate final NodeId!
        use crate::importer::{Importer, MarkdownImporter, StructurePolicy};
        let two_tier_opts = ReplaceManuscriptStageOptions {
            structure_policy: StructurePolicy::H1PartsH2Chapters,
            ..Default::default()
        };
        let v1_part_intro = b"# Part One\n\nIntroductory part prose.\n\n## Chapter 1\n\nMain body.\n\n# Part Two\n\n## Chapter 2\n\nSecond part body.\n";
        let v2_split_prologue = b"# Part One\n\n## Prologue\n\nIntroductory part prose.\n\n## Chapter 1\n\nMain body.\n\n# Part Two\n\n## Chapter 2\n\nSecond part body.\n";
        let v1_work = MarkdownImporter
            .import_with_policy(v1_part_intro, StructurePolicy::H1PartsH2Chapters)
            .expect("import v1 content-bearing part");
        assert!(
            !v1_work.tree[0].children.is_empty() && !v1_work.tree[0].blocks.is_empty(),
            "fixture must produce a content-bearing Part container"
        );
        let mut sess_a = QuireSession::new();
        sess_a.replace_project(Project::from_work(v1_work), AssetStore::default());
        let stage_a = sess_a
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                v2_split_prologue.to_vec(),
                two_tier_opts.clone(),
            )
            .expect("splitting intro prose out of content-bearing part must stage cleanly");
        assert_eq!(stage_a.lost_containers, vec!["Part One".to_string()]);
        sess_a
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_a.stage_id,
                expected_state_version: stage_a.state_version,
                source_digest: stage_a.source_digest,
            })
            .expect("apply split prologue");
        sess_a
            .project()
            .unwrap()
            .validate()
            .expect("valid after case A");

        // Case B (mirror): v1 has `# Part One` + `## Prologue` (with drop cap & exclusion) ->
        // v2 removes `## Prologue` heading so the intro prose folds onto `# Part One`.
        // Must NOT overwrite Prologue's leaf id or leave dangling chapter_overrides!
        let v2_work = MarkdownImporter
            .import_with_policy(v2_split_prologue, StructurePolicy::H1PartsH2Chapters)
            .expect("import v1 with prologue");
        let mut sess_b = QuireSession::new();
        sess_b.replace_project(Project::from_work(v2_work.clone()), AssetStore::default());
        let pro_id = sess_b
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .find(|n| n.title == "Prologue")
            .unwrap()
            .id;
        sess_b.project_mut().unwrap().custom_assets.insert(
            "initials/P.svg",
            "image/svg+xml",
            SVG_CHROME.to_vec(),
        );
        sess_b.project_mut().unwrap().volumes[0]
            .layout
            .chapter_overrides
            .insert(
                pro_id,
                crate::model::ChapterOverride {
                    drop_cap_asset: Some(AssetId("initials/P.svg".into())),
                    ..Default::default()
                },
            );
        sess_b
            .update_node(pro_id, None, None, Some(true))
            .expect("exclude prologue");
        let stage_b = sess_b
            .stage_replace_manuscript(
                &reg,
                Some("v2.md"),
                v1_part_intro.to_vec(),
                two_tier_opts.clone(),
            )
            .expect("folding prologue into part must stage cleanly without dangling overrides");
        assert_eq!(stage_b.chapter_overrides_migrated, 1);
        assert_eq!(stage_b.lost_containers, vec!["Part One".to_string()]);
        sess_b
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_b.stage_id,
                expected_state_version: stage_b.state_version,
                source_digest: stage_b.source_digest,
            })
            .expect("apply fold prologue");
        let proj_b = sess_b.project().unwrap();
        proj_b.validate().expect("valid after case B");
        assert!(
            proj_b.volumes[0]
                .layout
                .chapter_overrides
                .contains_key(&pro_id)
        );
        assert!(!proj_b.volumes[0].node_ids.contains(&pro_id));

        // Case C: Uniquely titled bound Part with divider artwork + renamed/rewritten plain chapter
        // must NOT emit no-op chapter review rows because the Part matches by title either way.
        let mut sess_c = QuireSession::new();
        sess_c.replace_project(Project::from_work(v2_work), AssetStore::default());
        let part_id = sess_c.project().unwrap().work().unwrap().tree[0].id;
        sess_c.project_mut().unwrap().custom_assets.insert(
            "dividers/p1.svg",
            "image/svg+xml",
            SVG_CHROME.to_vec(),
        );
        sess_c.project_mut().unwrap().volumes[0]
            .layout
            .divider_page_assets
            .insert(part_id, AssetId("dividers/p1.svg".into()));
        let v2_rewritten_ch = b"# Part One\n\n## Overture\n\nBrand new overture words.\n\n## Chapter 1\n\nMain body.\n\n# Part Two\n\n## Chapter 2\n\nSecond part body.\n";
        let stage_c = sess_c
            .stage_replace_manuscript(&reg, Some("v2.md"), v2_rewritten_ch.to_vec(), two_tier_opts)
            .expect("stage unique bound part with rewritten chapter");
        assert!(
            stage_c.review_rows.is_empty(),
            "uniquely titled bound Part must not emit no-op chapter review rows: {:?}",
            stage_c.review_rows
        );
        assert_eq!(stage_c.divider_overrides_migrated, 1);

        // Case D: Untitled content-bearing Part whose child chapters are all rewritten keeps its
        // container identity and divider binding via its matched intro prose (no false loss).
        let json_reg = json_registry();
        let make_untitled_part = |part_id: u32, ch_id: u32, ch_title: &str, ch_body: &str| Work {
            metadata: WorkMetadata {
                title: "Untitled Content Part".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(part_id),
                kind: NodeKind::Part,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Stable untitled part intro prose.".into(),
                )])],
                children: vec![chapter(ch_id, ch_title, ch_body)],
            }],
            next_node_id: Some(part_id.max(ch_id) + 1),
            ..Default::default()
        };
        let mut proj_d = Project::from_work(make_untitled_part(1, 2, "Old Ch", "Old body."));
        proj_d
            .custom_assets
            .insert("dividers/u.svg", "image/svg+xml", SVG_CHROME.to_vec());
        proj_d.volumes[0]
            .layout
            .divider_page_assets
            .insert(NodeId(1), AssetId("dividers/u.svg".into()));
        let mut sess_d = QuireSession::new();
        sess_d.replace_project(proj_d, AssetStore::default());
        let stage_d = sess_d
            .stage_replace_manuscript(
                &json_reg,
                Some("v2.md"),
                encode_test_work(&make_untitled_part(10, 11, "New Ch", "Rewritten body.")),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage untitled content-bearing part");
        assert!(stage_d.lost_containers.is_empty());
        assert_eq!(stage_d.divider_overrides_migrated, 1);

        // Case E: Uniquely titled Part Two whose old leaves were removed while receiving a leaf
        // moved from Part One keeps its divider binding rather than being dropped.
        let part_move_old = Work {
            metadata: WorkMetadata {
                title: "Part Move".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Part,
                    title: "Part One".into(),
                    blocks: Vec::new(),
                    children: vec![chapter(2, "Alpha", "A."), chapter(3, "Beta", "B.")],
                },
                LiteraryNode {
                    id: NodeId(4),
                    kind: NodeKind::Part,
                    title: "Part Two".into(),
                    blocks: Vec::new(),
                    children: vec![chapter(5, "Gamma", "C."), chapter(6, "Delta", "D.")],
                },
            ],
            next_node_id: Some(7),
            ..Default::default()
        };
        let mut proj_e = Project::from_work(part_move_old);
        proj_e
            .custom_assets
            .insert("dividers/p2.svg", "image/svg+xml", SVG_CHROME.to_vec());
        proj_e.volumes[0]
            .layout
            .divider_page_assets
            .insert(NodeId(4), AssetId("dividers/p2.svg".into()));
        let part_move_new = Work {
            metadata: WorkMetadata {
                title: "Part Move".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(10),
                    kind: NodeKind::Part,
                    title: "Part One".into(),
                    blocks: Vec::new(),
                    children: vec![chapter(11, "Alpha", "A.")],
                },
                LiteraryNode {
                    id: NodeId(12),
                    kind: NodeKind::Part,
                    title: "Part Two".into(),
                    blocks: Vec::new(),
                    children: vec![chapter(13, "Beta", "B.")],
                },
            ],
            next_node_id: Some(14),
            ..Default::default()
        };
        let mut sess_e = QuireSession::new();
        sess_e.replace_project(proj_e, AssetStore::default());
        let stage_e = sess_e
            .stage_replace_manuscript(
                &json_reg,
                Some("v2.md"),
                encode_test_work(&part_move_new),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage part move");
        assert!(stage_e.lost_containers.is_empty());
        assert_eq!(stage_e.divider_overrides_migrated, 1);

        // Case F: Image-only plates under heading renumbering (`Plate 1 [A], Plate 2 [B]` ->
        // `Plate 1 [New], Plate 2 [A'], Plate 3 [B]`) must not silently move Plate 1's override
        // onto the brand-new Plate 1 just because both closing prose fingerprints are `None`.
        let mut old_plate_assets = AssetStore::default();
        old_plate_assets.insert("p1.svg", "image/svg+xml", SVG_ALPHA.to_vec());
        old_plate_assets.insert("p2.svg", "image/svg+xml", SVG_BETA.to_vec());
        let plate_leaf = |id: u32, title: &str, aid: &str| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![Block::Image {
                asset_id: AssetId(aid.into()),
                alt: "plate".into(),
                caption: None,
            }],
            children: Vec::new(),
        };
        let old_plates = Work {
            metadata: WorkMetadata {
                title: "Plates".into(),
                ..Default::default()
            },
            tree: vec![
                plate_leaf(1, "Plate 1", "p1.svg"),
                plate_leaf(2, "Plate 2", "p2.svg"),
            ],
            assets: old_plate_assets,
            next_node_id: Some(3),
            ..Default::default()
        };
        let mut proj_f = Project::from_work(old_plates);
        proj_f.volumes[0].node_ids = vec![NodeId(2)]; // Plate 1 user-excluded
        let mut new_plate_assets = AssetStore::default();
        new_plate_assets.insert("p1.svg", "image/svg+xml", SVG_GAMMA.to_vec());
        new_plate_assets.insert("p2.svg", "image/svg+xml", SVG_CHROME.to_vec());
        new_plate_assets.insert("p3.svg", "image/svg+xml", SVG_BETA.to_vec());
        let new_plates = Work {
            metadata: WorkMetadata {
                title: "Plates".into(),
                ..Default::default()
            },
            tree: vec![
                plate_leaf(10, "Plate 1", "p1.svg"),
                plate_leaf(11, "Plate 2", "p2.svg"),
                plate_leaf(12, "Plate 3", "p3.svg"),
            ],
            assets: new_plate_assets,
            next_node_id: Some(13),
            ..Default::default()
        };
        let mut sess_f = QuireSession::new();
        sess_f.replace_project(proj_f, AssetStore::default());
        let stage_f = sess_f
            .stage_replace_manuscript(
                &json_reg,
                Some("plates-v2.md"),
                encode_test_work(&new_plates),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage image-only renumbered plates");
        assert_eq!(stage_f.matched_chapters, 1);
        assert_eq!(stage_f.review_rows.len(), 1);
        assert_eq!(
            stage_f.review_rows[0].evidence,
            ReplaceMatchEvidence::AmbiguousCandidate
        );
        assert_eq!(stage_f.review_rows[0].decision, ReplaceMatchDecision::Drop);

        // Case G: Non-stateful boundary chapter refused by heading renumbering stays in Vol 1
        // instead of sliding into Vol 2 while `splits_status` reports `Preserved`.
        let mut sess_g = QuireSession::new();
        let vol_old = Work {
            metadata: WorkMetadata {
                title: "Vol Boundary".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Chapter 1", "One prose."),
                chapter(2, "Chapter 2", "Two prose."),
                chapter(3, "Chapter 3", "Three old prose."),
                chapter(4, "Chapter 4", "Four prose."),
                chapter(5, "Chapter 5", "Five prose."),
            ],
            next_node_id: Some(6),
            ..Default::default()
        };
        let mut proj_g = Project::from_work(vol_old);
        let mut v2 = proj_g.volumes[0].clone();
        v2.id = 2;
        proj_g.volumes[0].node_ids = vec![NodeId(1), NodeId(2), NodeId(3)];
        v2.node_ids = vec![NodeId(4), NodeId(5)];
        proj_g.volumes.push(v2);
        sess_g.replace_project(proj_g, AssetStore::default());
        let vol_new = b"# Chapter 1\n\nOne prose.\n\n# Chapter 2\n\nTwo prose.\n\n# Chapter 3\n\nThree completely rewritten.\n\n# Chapter 4\n\nBrand new inserted chapter.\n\n# Chapter 5\n\nFour prose.\n\n# Chapter 6\n\nFive prose.\n";
        let stage_g = sess_g
            .stage_replace_manuscript(
                &reg,
                Some("vol-v2.md"),
                vol_new.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage vol boundary renumbering");
        assert_eq!(stage_g.splits_status, SplitsMigrationStatus::Preserved);
        sess_g
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_g.stage_id,
                expected_state_version: stage_g.state_version,
                source_digest: stage_g.source_digest,
            })
            .expect("apply vol boundary renumbering");
        let after_g = sess_g.project().unwrap();
        let after_g_w = after_g.work().unwrap();
        let v1_titles: Vec<&str> = after_g.volumes[0]
            .node_ids
            .iter()
            .map(|id| after_g_w.find_node(*id).unwrap().title.as_str())
            .collect();
        let v2_titles: Vec<&str> = after_g.volumes[1]
            .node_ids
            .iter()
            .map(|id| after_g_w.find_node(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(v1_titles, vec!["Chapter 1", "Chapter 2", "Chapter 3"]);
        assert_eq!(v2_titles, vec!["Chapter 4", "Chapter 5", "Chapter 6"]);

        // Case H: Refused title pair must NOT overwrite a gap-consistent positional anchor when
        // inserting a leading chapter + rewriting two consecutive chapters across a volume split.
        let mut sess_h = QuireSession::new();
        let h_old = Work {
            metadata: WorkMetadata {
                title: "Positional Anchor Priority".into(),
                ..Default::default()
            },
            tree: vec![
                chapter(1, "Chapter 1", "Anchor alpha prose."),
                chapter(2, "Chapter 2", "Old beta prose."),
                chapter(3, "Chapter 3", "Old gamma prose."),
                chapter(4, "Chapter 4", "Anchor delta prose."),
            ],
            next_node_id: Some(5),
            ..Default::default()
        };
        let mut proj_h = Project::from_work(h_old);
        let mut h_v2 = proj_h.volumes[0].clone();
        h_v2.id = 2;
        proj_h.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];
        h_v2.node_ids = vec![NodeId(3), NodeId(4)];
        proj_h.volumes.push(h_v2);
        sess_h.replace_project(proj_h, AssetStore::default());
        let h_new = b"# Chapter 1\n\nInserted brand new intro.\n\n# Chapter 2\n\nAnchor alpha prose.\n\n# Chapter 3\n\nRewritten beta completely.\n\n# Chapter 4\n\nRewritten gamma completely.\n\n# Chapter 5\n\nAnchor delta prose.\n";
        let stage_h = sess_h
            .stage_replace_manuscript(
                &reg,
                Some("h-v2.md"),
                h_new.to_vec(),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage positional anchor priority");
        assert_eq!(stage_h.splits_status, SplitsMigrationStatus::Preserved);
        sess_h
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage_h.stage_id,
                expected_state_version: stage_h.state_version,
                source_digest: stage_h.source_digest,
            })
            .expect("apply positional anchor priority");
        let after_h = sess_h.project().unwrap();
        let after_h_w = after_h.work().unwrap();
        let hv1: Vec<&str> = after_h.volumes[0]
            .node_ids
            .iter()
            .map(|id| after_h_w.find_node(*id).unwrap().title.as_str())
            .collect();
        let hv2: Vec<&str> = after_h.volumes[1]
            .node_ids
            .iter()
            .map(|id| after_h_w.find_node(*id).unwrap().title.as_str())
            .collect();
        assert_eq!(hv1, vec!["Chapter 1", "Chapter 2", "Chapter 3"]);
        assert_eq!(hv2, vec!["Chapter 4", "Chapter 5"]);

        // Case I: Shared 240+ char footer on `(title, closing)` must NOT match old Chapter 1 onto
        // newly inserted Chapter 1 under renumbering, AND renumbered containers must not bind a
        // divider from rewritten old Part One onto newly inserted Part One.
        let footer = "Repeated serial footer text carried identically at the bottom of every chapter in this manuscript so its closing two hundred forty characters are shared across all chapters and must never corroborate a renumbered chapter heading.";
        let footer_ch = |id: u32, title: &str, open: &str| LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Chapter,
            title: title.into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text(format!("{open} {}", "pad ".repeat(65)))]),
                Block::paragraph(vec![Inline::Text(footer.into())]),
            ],
            children: Vec::new(),
        };
        let i_old = Work {
            metadata: WorkMetadata {
                title: "Footer And Part Renum".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Part,
                    title: "Part One".into(),
                    blocks: Vec::new(),
                    children: vec![footer_ch(2, "Chapter 1", "Opening alpha.")],
                },
                LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Part,
                    title: "Part Two".into(),
                    blocks: Vec::new(),
                    children: vec![footer_ch(4, "Chapter 2", "Opening beta.")],
                },
            ],
            next_node_id: Some(5),
            ..Default::default()
        };
        let mut proj_i = Project::from_work(i_old);
        proj_i.volumes[0].node_ids = vec![NodeId(4)]; // Chapter 1 excluded
        proj_i
            .custom_assets
            .insert("dividers/i1.svg", "image/svg+xml", SVG_CHROME.to_vec());
        proj_i.volumes[0]
            .layout
            .divider_page_assets
            .insert(NodeId(1), AssetId("dividers/i1.svg".into()));
        let i_new = Work {
            metadata: WorkMetadata {
                title: "Footer And Part Renum".into(),
                ..Default::default()
            },
            tree: vec![
                LiteraryNode {
                    id: NodeId(10),
                    kind: NodeKind::Part,
                    title: "Part One".into(),
                    blocks: Vec::new(),
                    children: vec![footer_ch(11, "Chapter 1", "Brand new inserted chapter.")],
                },
                LiteraryNode {
                    id: NodeId(12),
                    kind: NodeKind::Part,
                    title: "Part Two".into(),
                    blocks: Vec::new(),
                    children: vec![footer_ch(13, "Chapter 2", "Completely rewritten alpha.")],
                },
                LiteraryNode {
                    id: NodeId(14),
                    kind: NodeKind::Part,
                    title: "Part Three".into(),
                    blocks: Vec::new(),
                    children: vec![footer_ch(15, "Chapter 3", "Opening beta.")],
                },
            ],
            next_node_id: Some(16),
            ..Default::default()
        };
        let mut sess_i = QuireSession::new();
        sess_i.replace_project(proj_i, AssetStore::default());
        let stage_i = sess_i
            .stage_replace_manuscript(
                &json_reg,
                Some("i-v2.md"),
                encode_test_work(&i_new),
                ReplaceManuscriptStageOptions::default(),
            )
            .expect("stage footer + renumbered container guard");
        assert_eq!(stage_i.matched_chapters, 1);
        assert_eq!(stage_i.divider_overrides_migrated, 0);
        assert_eq!(stage_i.divider_overrides_dropped, 1);
        assert_eq!(stage_i.lost_containers, vec!["Part One".to_string()]);
        assert_eq!(stage_i.review_rows.len(), 1);
        assert_eq!(
            stage_i.review_rows[0].evidence,
            ReplaceMatchEvidence::AmbiguousCandidate
        );
        assert_eq!(stage_i.review_rows[0].decision, ReplaceMatchDecision::Drop);
    }

    #[test]
    fn append_and_replace_obey_session_archive_total_limit_not_hardcoded_wasm_cap() {
        use crate::importer::{AppendOptions, ImporterRegistry, MarkdownImporter};
        use crate::model::{Asset, AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work};

        let mut reg = ImporterRegistry::new();
        reg.register(MarkdownImporter);

        let make_heavy_project = |bytes: usize| {
            let mut work = Work {
                tree: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "One".into(),
                    blocks: vec![Block::Paragraph {
                        content: vec![Inline::Text("Hello world.".into())],
                        align: None,
                    }],
                    children: Vec::new(),
                }],
                next_node_id: Some(2),
                ..Default::default()
            };
            work.assets.items.insert(
                AssetId("plate.png".into()),
                Asset::new("image/png", vec![0u8; bytes]),
            );
            Project::from_work(work)
        };

        // 1. Tight custom limit (1 MiB) must reject appending to a 2 MiB book, while a 10 MiB
        //    limit accepts appending a small Markdown chapter without hitting a hardcoded ceiling.
        let mut tight = QuireSession::new().with_archive_total_limit(1024 * 1024);
        tight.replace_project(make_heavy_project(2 * 1024 * 1024), AssetStore::default());
        assert!(matches!(
            tight.append_manuscript_with_registry(
                &reg,
                Some("extra.md"),
                b"# Extra\n\nText.".to_vec(),
                AppendOptions::default(),
            ),
            Err(SessionError::ProjectArchiveFull { max_mib: 1 })
        ));

        let mut roomy = QuireSession::new().with_archive_total_limit(10 * 1024 * 1024);
        roomy.replace_project(make_heavy_project(2 * 1024 * 1024), AssetStore::default());
        let appended = roomy
            .append_manuscript_with_registry(
                &reg,
                Some("extra.md"),
                b"# Extra\n\nText.".to_vec(),
                AppendOptions::default(),
            )
            .expect("append succeeds within session archive_total_limit_bytes");
        assert_eq!(appended.chapter_count, 2);

        // 2. Replace Source likewise obeys `session.archive_total_limit_bytes` for staging input
        //    bytes and planned archive headroom.
        let mut tight_replace = QuireSession::new().with_archive_total_limit(1024 * 1024);
        tight_replace.replace_project(make_heavy_project(0), AssetStore::default());
        let big_md = vec![b'a'; 1024 * 1024 + 64];
        let err = tight_replace
            .stage_replace_manuscript(
                &reg,
                Some("big.md"),
                big_md,
                ReplaceManuscriptStageOptions::default(),
            )
            .expect_err("input exceeding session archive_total_limit_bytes must be rejected");
        assert!(err.to_string().contains("1 MiB"));
    }

    #[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
    #[test]
    fn replace_source_promote_to_custom_above_64mib_exports_and_reopens_cleanly() {
        use crate::importer::{ImporterRegistry, MarkdownImporter};
        use crate::model::{Asset, AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work};
        use crate::replace_plan::{
            ApplyReplaceManuscriptArgs, ChromeAssetAction, ChromeAssetPolicy,
            ReplaceManuscriptStageOptions,
        };

        let mut reg = ImporterRegistry::new();
        reg.register(MarkdownImporter);
        let big_len = crate::policy::MAX_ARCHIVE_ENTRY_BYTES + 1024 * 1024; // 65 MiB (> 64 MiB WASM cap, <= 256 MiB native media cap)
        let mut png_bytes = vec![0u8; big_len];
        png_bytes[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let mut work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::Paragraph {
                    content: vec![Inline::Text("Original text.".into())],
                    align: None,
                }],
                children: Vec::new(),
            }],
            next_node_id: Some(2),
            ..Default::default()
        };
        let plate_id = AssetId("hero-plate.png".into());
        work.assets
            .items
            .insert(plate_id.clone(), Asset::new("image/png", png_bytes));
        let mut project = Project::from_work(work);
        project.volumes[0].layout.title_page_asset = Some(plate_id.clone());

        let mut session = QuireSession::new();
        session.replace_project(project, AssetStore::default());

        let staged = session
            .stage_replace_manuscript(
                &reg,
                Some("rev2.md"),
                b"# Chapter 1\n\nUpdated revision text.".to_vec(),
                ReplaceManuscriptStageOptions {
                    chrome_asset_policy: ChromeAssetPolicy::PromoteToCustom,
                    ..Default::default()
                },
            )
            .expect("stage Replace Source");
        assert!(
            staged
                .chrome_assets
                .iter()
                .any(|c| c.original_asset_id == plate_id
                    && c.action == ChromeAssetAction::PromotedToCustom),
            "65 MiB title art should plan PromoteToCustom on 64-bit native"
        );

        let expected_version = session.state_version();
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: staged.stage_id,
                expected_state_version: expected_version,
                source_digest: staged.source_digest,
            })
            .expect("apply Replace Source");

        let promoted_id = session.project().unwrap().volumes[0]
            .layout
            .title_page_asset
            .clone()
            .expect("promoted title_page_asset must be set");

        // Promoted custom artwork must be reflected in StructureReport.asset_bytes so Studio's
        // Local Native recovery suppression sees the true archive payload footprint.
        let report_after = session.inspect_structure(0, 40).expect("inspect structure");
        assert!(
            report_after.asset_bytes >= big_len,
            "StructureReport.asset_bytes ({}) must include promoted custom artwork ({big_len})",
            report_after.asset_bytes
        );

        // Any applied Replace Source plan must export AND reopen cleanly.
        let exported = session
            .export_project_archive()
            .expect("export_project_archive must accept promoted >64 MiB native custom asset");
        let mut reopened = QuireSession::new();
        reopened
            .load_project_archive(&exported)
            .expect("load_project_archive must reopen promoted >64 MiB native custom asset");
        let reopened_proj = reopened.project().unwrap();
        assert_eq!(
            reopened_proj.volumes[0].layout.title_page_asset.as_ref(),
            Some(&promoted_id)
        );
        assert_eq!(
            reopened_proj
                .custom_assets
                .get(&promoted_id)
                .map(|a| a.bytes.len()),
            Some(big_len)
        );
    }
}

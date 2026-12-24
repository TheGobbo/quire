//! Direct and staged illustration replacement use the same archive projection and undo delta.

use std::collections::{HashMap, HashSet};

use super::{
    AssetDeltaSnapshot, QuireSession, ReplacedAssetMetaDelta, StagedAssetBatch,
    StagedBatchReplacement,
};
use crate::archive::{EditCapacity, json_bytes};
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::edit::EditError;
use crate::error::SessionError;
use crate::images::{
    AssetBatchApplyReport, AssetBatchSelectionReport, BatchTarget, ImageDiagnostic,
    measure_batch_dpi, validate_and_decode_image_asset,
};
use crate::model::{Asset, AssetId, Work};
use crate::trace::Stopwatch;

impl StagedBatchReplacement {
    pub(super) fn new(work: &Work, asset_id: AssetId, asset: Asset, existing: &Asset) -> Self {
        let source_hash = (!work.replaced_asset_ids.contains(&asset_id)
            && !work.replaced_asset_source_hashes.contains_key(&asset_id))
        .then(|| crate::sha256::sha256_hex(&existing.bytes));
        Self {
            asset_id,
            asset,
            source_hash,
        }
    }
}

pub(super) struct ReplacementImpact {
    pub before: EditCapacity,
    after: EditCapacity,
}

impl ReplacementImpact {
    fn check(&self) -> Result<(), SessionError> {
        self.after
            .check_change(self.before)
            .map_err(|n| EditError::ArchiveFull(n).into())
    }

    pub(super) fn projected_delta_bytes(&self) -> i64 {
        self.before.archive_left - self.after.archive_left
    }

    pub(super) fn over_limit_bytes(&self) -> usize {
        self.after.over_limit(self.before)
    }
}

impl QuireSession {
    /// A nonempty map needs a comma for each new entry. An empty map first
    /// needs its field on the wire. One existing marker in each collection
    /// lets the normal serializer handle both cases without reading the text.
    pub(super) fn replacement_impact<'a>(
        &self,
        rows: impl IntoIterator<Item = &'a StagedBatchReplacement> + Clone,
    ) -> Result<ReplacementImpact, SessionError> {
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
        let before = self.edit_archive_capacity()?;
        let after = self.after_image_repairs(
            project,
            before,
            rows.clone().into_iter().map(|row| &row.asset_id),
        );
        let mut markers = Work::default();
        if let Some(id) = work.replaced_asset_ids.first() {
            markers.replaced_asset_ids.insert(id.clone());
        }
        if let Some((id, hash)) = work.replaced_asset_source_hashes.first_key_value() {
            markers
                .replaced_asset_source_hashes
                .insert(id.clone(), hash.clone());
        }
        let mut manifest_delta = -json_bytes(&markers);
        let mut binary_delta = 0_i64;
        for row in rows {
            let id = &row.asset_id;
            let existing = work
                .assets
                .get(id)
                .ok_or_else(|| SessionError::AssetNotFound(id.0.clone()))?;
            manifest_delta += json_bytes(&row.asset) - json_bytes(existing);
            binary_delta += row.asset.bytes.len() as i64 - existing.bytes.len() as i64;
            if !work.replaced_asset_ids.contains(id) {
                markers.replaced_asset_ids.insert(id.clone());
            }
            if let Some(hash) = &row.source_hash {
                markers
                    .replaced_asset_source_hashes
                    .insert(id.clone(), hash.clone());
            }
        }
        manifest_delta += json_bytes(&markers);
        Ok(ReplacementImpact {
            before,
            after: after.changed(manifest_delta, binary_delta),
        })
    }

    /// Replaces an existing book illustration's raw bytes and canonical MIME type in `work.assets`.
    /// Enforces the `.quire` archive total byte cap (`MAX_ARCHIVE_TOTAL_BYTES`) so replacing images
    /// can never create a project that fails to reopen, and records only the single swapped
    /// `(AssetId, Asset)` in the undo stack.
    pub fn replace_book_asset(
        &mut self,
        asset_id: &AssetId,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<ImageDiagnostic, SessionError> {
        self.replace_book_asset_for_volume(asset_id, mime, bytes, None)
    }

    /// Volume-scoped variant of [`Self::replace_book_asset`] returning print DPI computed against
    /// `volume_id`'s layout (matching `inspect_images(volume_id)`).
    pub fn replace_book_asset_for_volume(
        &mut self,
        asset_id: &AssetId,
        mime: &str,
        bytes: Vec<u8>,
        volume_id: Option<u32>,
    ) -> Result<ImageDiagnostic, SessionError> {
        let sw = Stopwatch::start();
        let byte_len = bytes.len();
        let res = (|| {
            self.require_editable_work("replace_book_asset")?;
            let project = self.project()?;
            if let Some(vid) = volume_id
                && project.volume(vid).is_none()
            {
                return Err(SessionError::VolumeNotFound(vid));
            }
            let work = project.work().expect("editable work checked");
            let existing = work
                .assets
                .get(asset_id)
                .ok_or_else(|| SessionError::AssetNotFound(asset_id.0.clone()))?;
            let (canonical_mime, dims) = validate_and_decode_image_asset(mime, &bytes)?;
            if existing.mime == canonical_mime && existing.bytes == bytes {
                return self
                    .inspect_book_assets(volume_id, Some(std::slice::from_ref(asset_id)))?
                    .pop()
                    .ok_or_else(|| SessionError::AssetNotFound(asset_id.0.clone()));
            }
            let asset = Asset::with_intrinsic_dims(canonical_mime, bytes, Ok(dims));
            let replacement = StagedBatchReplacement::new(work, asset_id.clone(), asset, existing);
            let impact = self.replacement_impact([&replacement])?;
            impact.check()?;
            let mut report = self.commit_replacements(
                "replace_book_asset",
                vec![replacement],
                volume_id,
                impact.after,
            )?;
            let mut diag = report.diagnostics.pop().expect("one replacement");
            diag.warnings.extend(report.warnings);
            diag.structured_warnings.extend(report.structured_warnings);
            Ok(diag)
        })();
        self.record_result("replace_book_asset", &sw, res, |d| {
            format!(
                "replaced book asset ({byte_len} bytes, mime={}, dpi={:?})",
                d.mime, d.effective_dpi
            )
        })
    }

    /// The staged batch and the rows of it that `selected_asset_ids` names, or all of them.
    fn selected_replacements(
        &self,
        batch_id: &str,
        selected_asset_ids: Option<&[AssetId]>,
        expected_state_version: Option<u64>,
    ) -> Result<(&StagedAssetBatch, Vec<usize>, ReplacementImpact), SessionError> {
        self.require_editable_work("replace_book_asset")?;
        self.check_expected_state_version(expected_state_version)?;
        let batch = self.staged_asset_batch.as_ref().ok_or_else(|| {
            SessionError::InvalidInput(
                "no staged illustration batch is active; preview the batch first".into(),
            )
        })?;
        if batch.batch_id != batch_id {
            return Err(SessionError::InvalidInput(format!(
                "staged illustration batch '{batch_id}' not found or superseded; preview the batch again"
            )));
        }
        if batch.state_version != self.state_version {
            return Err(SessionError::StalePreview {
                expected: batch.state_version,
                actual: self.state_version,
            });
        }
        let indices: Vec<usize> = match selected_asset_ids {
            None => (0..batch.replacements.len()).collect(),
            Some(req_ids) => {
                let by_id: HashMap<&AssetId, usize> = batch
                    .replacements
                    .iter()
                    .enumerate()
                    .map(|(i, r)| (&r.asset_id, i))
                    .collect();
                let mut seen = HashSet::with_capacity(req_ids.len());
                let mut out = Vec::with_capacity(req_ids.len());
                for aid in req_ids {
                    let Some(&idx) = by_id.get(aid) else {
                        return Err(SessionError::InvalidInput(format!(
                            "asset '{}' is not a replaceable entry in batch '{batch_id}'",
                            aid.0
                        )));
                    };
                    if seen.insert(idx) {
                        out.push(idx);
                    }
                }
                out.sort_unstable();
                out
            }
        };
        let impact = self.replacement_impact(indices.iter().map(|&i| &batch.replacements[i]))?;
        Ok((batch, indices, impact))
    }

    /// What applying a selection of the staged batch would do, which may be nothing yet.
    pub fn preview_book_asset_batch(
        &self,
        batch_id: &str,
        selected_asset_ids: Option<&[AssetId]>,
        expected_state_version: Option<u64>,
    ) -> Result<AssetBatchSelectionReport, SessionError> {
        let (batch, selected, impact) =
            self.selected_replacements(batch_id, selected_asset_ids, expected_state_version)?;
        let project = self.project()?;
        let work = project
            .work()
            .ok_or(SessionError::UnsupportedForPdf("replace_book_asset"))?;
        let targets = (batch.replacements.iter().enumerate()).map(|(index, row)| BatchTarget {
            id: &row.asset_id,
            replacement: Some(&row.asset),
            selected: selected.binary_search(&index).is_ok(),
        });
        Ok(AssetBatchSelectionReport {
            batch_id: batch_id.to_owned(),
            state_version: self.state_version,
            projected_delta_bytes: impact.projected_delta_bytes(),
            over_limit_bytes: impact.over_limit_bytes(),
            dpi: measure_batch_dpi(project, work, targets)?,
        })
    }

    /// Applies the staged bulk illustration replacement batch (or a selected subset of its matched
    /// `AssetId`s) as ONE single undo step, invalidating caches and dropping the staged batch.
    pub fn apply_book_asset_batch(
        &mut self,
        batch_id: &str,
        selected_asset_ids: Option<&[AssetId]>,
        expected_state_version: Option<u64>,
    ) -> Result<AssetBatchApplyReport, SessionError> {
        let sw = Stopwatch::start();
        let res = (|| {
            let (_, indices, impact) =
                self.selected_replacements(batch_id, selected_asset_ids, expected_state_version)?;
            if indices.is_empty() {
                return Err(SessionError::InvalidInput(
                    "batch apply requires at least one matched illustration".into(),
                ));
            }
            // Keep the original batch available if this selection does not fit.
            impact.check()?;
            let batch = self
                .staged_asset_batch
                .take()
                .expect("validated staged_asset_batch");
            let mut indices = indices.into_iter().peekable();
            let replacements = batch
                .replacements
                .into_iter()
                .enumerate()
                .filter_map(|(i, row)| indices.next_if_eq(&i).map(|_| row))
                .collect();
            self.commit_replacements(
                "replace_book_asset_batch",
                replacements,
                Some(batch.volume_id),
                impact.after,
            )
        })();
        self.record_result("apply_book_asset_batch", &sw, res, |r| {
            format!("replaced {} illustrations", r.replaced_count)
        })
    }

    fn commit_replacements(
        &mut self,
        action: &'static str,
        replacements: Vec<StagedBatchReplacement>,
        volume_id: Option<u32>,
        after: EditCapacity,
    ) -> Result<AssetBatchApplyReport, SessionError> {
        let mut snapshot = self
            .capture_meta_snapshot(action)
            .ok_or(SessionError::NoProject)?;
        let work = self
            .project_mut()?
            .work_mut()
            .expect("editable work checked");
        let mut previous = Vec::with_capacity(replacements.len());
        let mut ids = Vec::with_capacity(replacements.len());
        for row in replacements {
            let id = row.asset_id;
            let slot = work
                .assets
                .items
                .get_mut(&id)
                .expect("validated replacement");
            previous.push((id.clone(), std::mem::replace(slot, row.asset)));
            snapshot
                .replaced_asset_ids_delta
                .push(ReplacedAssetMetaDelta {
                    asset_id: id.clone(),
                    was_replaced: !work.replaced_asset_ids.insert(id.clone()),
                    prev_source_hash: work.replaced_asset_source_hashes.get(&id).cloned(),
                });
            if let Some(hash) = row.source_hash {
                work.replaced_asset_source_hashes.insert(id.clone(), hash);
            }
            ids.push(id);
        }
        snapshot.asset_delta = AssetDeltaSnapshot::from_replaced_book_assets(previous);
        let diagnostics = match self.inspect_book_assets(volume_id, Some(&ids)) {
            Ok(diags) => diags,
            Err(error) => {
                self.apply_snapshot_to_project(snapshot)?;
                return Err(error);
            }
        };
        let history_dropped = self.push_snapshot(snapshot);
        self.invalidate_rendering();
        self.edit_capacity = after.into();
        let mut report = AssetBatchApplyReport {
            replaced_count: ids.len(),
            replaced_asset_ids: ids,
            diagnostics,
            state_version: self.state_version,
            warnings: Vec::new(),
            structured_warnings: Vec::new(),
        };
        if history_dropped {
            let warning = StructuredWarning::from(WarningDetail::UndoBudgetExceeded);
            report.warnings.push(warning.message.clone());
            report.structured_warnings.push(warning);
        }
        Ok(report)
    }
}

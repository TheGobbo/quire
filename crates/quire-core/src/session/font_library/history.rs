use super::*;
use crate::model::Work;
use crate::typeset::{FontScanSummary, SceneArtwork};

/// One temporary, read-only projection per history branch. Keep the outline for
/// generated labels and dividers, but reduce each chapter to its first glyph
/// occurrences. Metadata-only entries don't revisit the manuscript.
struct HistoryText<'a> {
    work: Work,
    summary: FontScanSummary<'a>,
    assets: HashMap<&'a AssetId, &'a Asset>,
    custom: HashMap<&'a AssetId, &'a Asset>,
}

impl<'a> HistoryText<'a> {
    fn new(project: &'a Project, original: &'a Work) -> Self {
        let mut text = Self {
            work: Work {
                metadata: original.metadata.clone(),
                detected_language: original.detected_language.clone(),
                ..Default::default()
            },
            summary: FontScanSummary::default(),
            assets: original.assets.items.iter().collect(),
            custom: project.custom_assets.items.iter().collect(),
        };
        text.work.tree = text
            .summary
            .outline(&original.tree, &project.image_overrides);
        text
    }

    fn restore(&mut self, snapshot: &'a ProjectSnapshot, captions_changed: bool) {
        let overrides = &snapshot.image_overrides;
        if let Some(meta) = &snapshot.work_meta {
            self.work.metadata.clone_from(&meta.metadata);
            self.work
                .detected_language
                .clone_from(&meta.detected_language);
        }
        let delta = &snapshot.asset_delta;
        for id in &delta.remove_asset_ids {
            self.assets.remove(id);
        }
        self.assets
            .extend(delta.restore_assets.iter().map(|(id, a)| (id, a)));
        for id in &delta.custom_assets_added {
            self.custom.remove(id);
        }
        self.custom
            .extend(delta.restore_custom_assets.iter().map(|(id, a)| (id, a)));
        let mut changed = HashMap::new();
        match &snapshot.tree {
            TreeSnapshot::Full(nodes) => {
                self.summary = FontScanSummary::default();
                self.work.tree = self.summary.outline(nodes, overrides);
                return;
            }
            TreeSnapshot::Unchanged => {}
            TreeSnapshot::Nodes(nodes) => {
                changed.extend(nodes.iter().map(|(id, node)| (*id, node)));
            }
            TreeSnapshot::Split(seams) => self.summary.split_seams(&mut self.work.tree, seams),
            TreeSnapshot::Merge(seams) => {
                self.summary
                    .merge_seams(&mut self.work.tree, seams, overrides);
            }
        }
        if !changed.is_empty() || captions_changed {
            self.summary
                .update(&mut self.work.tree, &changed, overrides, captions_changed);
        }
    }
}

impl QuireSession {
    pub(super) fn removal_font_families(
        &self,
        project: &Project,
        names: &BTreeSet<String>,
    ) -> HashSet<String> {
        let mut referenced = project.referenced_font_families();
        for entry in self.undo_stack.iter().chain(&self.redo_stack) {
            referenced.extend(project.referenced_font_families_for(&entry.snap.volumes));
        }
        let needed = |families: &HashSet<String>| {
            names
                .iter()
                .filter_map(|name| self.user_fonts.get(name))
                .any(|font| {
                    !self.is_font_quarantined(&font.digest)
                        && !font
                            .families_lower
                            .iter()
                            .any(|family| families.contains(family))
                })
        };
        let Some(work) = project.work().filter(|_| needed(&referenced)) else {
            return referenced;
        };
        referenced.extend(self.archive_font_families(project));
        if !needed(&referenced) {
            return referenced;
        }
        let fonts = self.fonts.without_system_fonts();
        for branch in [&self.undo_stack, &self.redo_stack] {
            let mut previous = &project.volumes;
            let mut overrides = &project.image_overrides;
            let mut text = None;
            for entry in branch.iter().rev() {
                let snapshot = &entry.snap;
                let delta = &snapshot.asset_delta;
                let captions_changed = overrides != &snapshot.image_overrides;
                if !captions_changed
                    && matches!(snapshot.tree, TreeSnapshot::Unchanged)
                    && snapshot.work_meta.is_none()
                    && delta.restore_assets.is_empty()
                    && delta.remove_asset_ids.is_empty()
                    && delta.restore_custom_assets.is_empty()
                    && delta.custom_assets_added.is_empty()
                    && previous.len() == snapshot.volumes.len()
                    && previous
                        .iter()
                        .zip(&snapshot.volumes)
                        .all(|(a, b)| changes::same_fallback_inputs(a, b))
                {
                    continue;
                }
                let view = text.get_or_insert_with(|| HistoryText::new(project, work));
                view.restore(snapshot, captions_changed);
                previous = &snapshot.volumes;
                overrides = &snapshot.image_overrides;
                extend_archive_fallbacks(
                    &view.work,
                    previous,
                    overrides,
                    SceneArtwork::History(&view.assets, &view.custom),
                    Some(&view.summary),
                    &fonts,
                    &mut referenced,
                );
                if !needed(&referenced) {
                    return referenced;
                }
            }
        }
        referenced
    }
}

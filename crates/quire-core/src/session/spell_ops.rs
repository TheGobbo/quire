//! Session operations for Hunspell dictionary caching, Review Words scanning,
//! occurrence inspection, and undoable `.quire`-persisted accepted spellings.

use serde::{Deserialize, Serialize};

use crate::error::SessionError;
use crate::model::{NodeId, SourceKind};
use crate::policy::MAX_ACCEPTED_WORDS;
use crate::spell::review::{SegmentScanOptions, list_word_occurrences_cached, review_words_cached};
use crate::spell::{
    DictionaryInfo, LoadedDictionary, WordOccurrencesReport, WordReviewOptions, WordReviewReason,
    WordReviewReport, canonical_bounded_key, normalize_accepted_word, validate_word_filter,
};

use super::{AssetDeltaSnapshot, HistoryScope, ProjectSnapshot, QuireSession, TreeSnapshot};

/// Response returned after listing, adding, or removing book-specific accepted words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
pub struct AcceptedWordsReport {
    pub state_version: u64,
    pub words: Vec<String>,
    pub total: usize,
}

impl QuireSession {
    /// Installs a parsed Hunspell dictionary as the active dictionary cached on this session.
    /// At most one parsed dictionary stays resident in session memory (`L8`).
    pub fn set_active_dictionary(&mut self, dict: LoadedDictionary) {
        self.lock_word_review_cache()
            .on_dictionary_changed(Some(&dict.info.sha256));
        self.active_dictionary = Some(dict);
    }

    /// Drops the cached active Hunspell dictionary from session memory.
    pub fn clear_active_dictionary(&mut self) {
        if self.active_dictionary.take().is_some() {
            self.lock_word_review_cache().on_dictionary_changed(None);
        }
    }

    /// Returns metadata for the currently loaded dictionary, if any.
    pub fn active_dictionary_info(&self) -> Option<&DictionaryInfo> {
        self.active_dictionary.as_ref().map(|d| &d.info)
    }

    /// Runs a grouped print-prep Review Words pass across included prose in `options.scope_node_ids`.
    pub fn review_words(
        &self,
        options: &WordReviewOptions,
    ) -> Result<WordReviewReport, SessionError> {
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("review_words"));
        }
        let work = project.work().ok_or(SessionError::NoProject)?;
        let active_vol_lang = project
            .volumes
            .first()
            .and_then(|v| work.language_for(&v.layout))
            .or_else(|| work.effective_language())
            .map(str::to_string);
        let mut printed_node_ids: std::collections::BTreeSet<NodeId> =
            project.included_leaf_set(work).into_iter().collect();
        for v in &project.volumes {
            printed_node_ids.extend(v.node_ids.iter().copied());
        }
        let mut cache = self.lock_word_review_cache();
        review_words_cached(
            work,
            &project.image_overrides,
            &self.exclusions.ids,
            &printed_node_ids,
            &project.accepted_words,
            self.active_dictionary.as_ref(),
            active_vol_lang,
            self.state_version,
            options,
            &mut cache,
        )
    }

    /// Lists paginated occurrences of one grouped word or artifact in scope.
    #[allow(clippy::too_many_arguments)]
    pub fn list_word_occurrences(
        &self,
        scope_node_ids: Option<&[NodeId]>,
        key: &str,
        reason: WordReviewReason,
        scan_opts: SegmentScanOptions,
        offset: usize,
        limit: usize,
    ) -> Result<WordOccurrencesReport, SessionError> {
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("list_word_occurrences"));
        }
        let work = project.work().ok_or(SessionError::NoProject)?;
        let mut printed_node_ids: std::collections::BTreeSet<NodeId> =
            project.included_leaf_set(work).into_iter().collect();
        for v in &project.volumes {
            printed_node_ids.extend(v.node_ids.iter().copied());
        }
        let mut cache = self.lock_word_review_cache();
        list_word_occurrences_cached(
            work,
            &project.image_overrides,
            &self.exclusions.ids,
            &printed_node_ids,
            &project.accepted_words,
            self.active_dictionary.as_ref(),
            self.state_version,
            scope_node_ids,
            key,
            reason,
            scan_opts,
            offset,
            limit,
            &mut cache,
        )
    }

    /// Returns the sorted book-specific accepted spellings stored on this project.
    pub fn list_accepted_words(&self) -> Result<AcceptedWordsReport, SessionError> {
        self.list_accepted_words_filtered(None)
    }

    /// Returns book-specific accepted spellings optionally filtered using the exact same
    /// canonical key normalization as `review_words`, while `total` reports the unfiltered book
    /// count.
    pub fn list_accepted_words_filtered(
        &self,
        filter: Option<&str>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("list_accepted_words"));
        }
        validate_word_filter(filter)?;
        let total = project.accepted_words.len();
        let query = filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(canonical_bounded_key);
        let words: Vec<String> = match query {
            Some(ref q) => project
                .accepted_words
                .iter()
                .filter(|w| canonical_bounded_key(w).contains(q.as_str()))
                .cloned()
                .collect(),
            None => project.accepted_words.iter().cloned().collect(),
        };
        Ok(AcceptedWordsReport {
            state_version: self.state_version,
            words,
            total,
        })
    }

    /// Adds one or more spellings to this project's accepted-words list (undoable, capacity-checked,
    /// revision-tracked, `.quire` persisted).
    pub fn accept_words(
        &mut self,
        words: &[String],
        expected_state_version: Option<u64>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        self.mutate_accepted_words("accept_words", words, true, expected_state_version)
    }

    /// Removes one or more spellings from this project's accepted-words list (undoable,
    /// capacity-checked, revision-tracked).
    pub fn remove_accepted_words(
        &mut self,
        words: &[String],
        expected_state_version: Option<u64>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        self.mutate_accepted_words(
            "remove_accepted_words",
            words,
            false,
            expected_state_version,
        )
    }

    fn mutate_accepted_words(
        &mut self,
        action: &'static str,
        words: &[String],
        add: bool,
        expected_state_version: Option<u64>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        self.check_expected_state_version(expected_state_version)?;
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf(action));
        }
        let mut normalized = Vec::with_capacity(words.len());
        for raw in words {
            normalized.push(normalize_accepted_word(raw)?);
        }

        let mut next = project.accepted_words.clone();
        let mut changed = false;
        let mut added_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
        if add {
            let mut existing_keys: std::collections::HashSet<String> =
                next.iter().map(|w| canonical_bounded_key(w)).collect();
            for w in normalized {
                let k = canonical_bounded_key(&w);
                if existing_keys.insert(k.clone()) {
                    added_keys.insert(k);
                    next.insert(w);
                    changed = true;
                }
            }
            if next.len() > MAX_ACCEPTED_WORDS {
                return Err(SessionError::InvalidInput(format!(
                    "accepted words list cannot exceed {MAX_ACCEPTED_WORDS} entries"
                )));
            }
        } else {
            let remove_keys: std::collections::HashSet<String> = normalized
                .iter()
                .map(|w| canonical_bounded_key(w))
                .collect();
            let before_len = next.len();
            next.retain(|w| !remove_keys.contains(&canonical_bounded_key(w)));
            changed = next.len() != before_len;
        }

        if changed {
            let prev_version = self.state_version;
            let snap = ProjectSnapshot {
                action: action.into(),
                scope: HistoryScope::default(),
                tree: TreeSnapshot::Unchanged,
                volumes: project.volumes.clone(),
                image_overrides: project.image_overrides.clone(),
                work_meta: None,
                asset_delta: AssetDeltaSnapshot::default(),
                replaced_asset_ids_delta: Vec::new(),
                accepted_words: Some(project.accepted_words.clone()),
            };
            let edit = self.begin_edit(Some(snap))?;
            self.project_mut_preserving_work()?.accepted_words = next;
            self.finish_edit(edit, Ok(()))?;
            self.bump_state_version();
            let mut cache = self.lock_word_review_cache();
            if add {
                cache.on_words_accepted(prev_version, self.state_version, &added_keys);
            } else {
                cache.clear_snapshot();
            }
        }
        self.list_accepted_words()
    }
}

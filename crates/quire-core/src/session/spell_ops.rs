//! Session operations for Hunspell dictionary caching, Review Words scanning,
//! occurrence inspection, and undoable `.quire`-persisted accepted spellings.

use serde::{Deserialize, Serialize};

use crate::error::SessionError;
use crate::model::{NodeId, SourceKind};
use crate::policy::MAX_ACCEPTED_WORDS;
use crate::spell::{
    DictionaryInfo, LoadedDictionary, WordOccurrencesReport, WordReviewOptions, WordReviewReason,
    WordReviewReport, list_word_occurrences, normalize_accepted_word, review_words,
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
        self.active_dictionary = Some(dict);
    }

    /// Drops the cached active Hunspell dictionary from session memory.
    pub fn clear_active_dictionary(&mut self) {
        self.active_dictionary = None;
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
        review_words(
            work,
            &self.exclusions.ids,
            &project.accepted_words,
            self.active_dictionary.as_ref(),
            active_vol_lang,
            self.state_version,
            options,
        )
    }

    /// Lists paginated occurrences of one grouped word or artifact in scope.
    pub fn list_word_occurrences(
        &self,
        scope_node_ids: Option<&[NodeId]>,
        key: &str,
        reason: WordReviewReason,
        offset: usize,
        limit: usize,
    ) -> Result<WordOccurrencesReport, SessionError> {
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("list_word_occurrences"));
        }
        let work = project.work().ok_or(SessionError::NoProject)?;
        list_word_occurrences(
            work,
            &self.exclusions.ids,
            &project.accepted_words,
            self.active_dictionary.as_ref(),
            self.state_version,
            scope_node_ids,
            key,
            reason,
            offset,
            limit,
        )
    }

    /// Returns the sorted book-specific accepted spellings stored on this project.
    pub fn list_accepted_words(&self) -> Result<AcceptedWordsReport, SessionError> {
        let project = self.project()?;
        let words: Vec<String> = project.accepted_words.iter().cloned().collect();
        let total = words.len();
        Ok(AcceptedWordsReport {
            state_version: self.state_version,
            words,
            total,
        })
    }

    /// Adds one or more spellings to this project's accepted-words list (undoable, `.quire` persisted).
    pub fn accept_words(
        &mut self,
        words: &[String],
        expected_state_version: Option<u64>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        self.check_expected_state_version(expected_state_version)?;
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("accept_words"));
        }
        let mut normalized = Vec::with_capacity(words.len());
        for raw in words {
            normalized.push(normalize_accepted_word(raw)?);
        }
        let mut next = project.accepted_words.clone();
        let mut changed = false;
        for w in normalized {
            if next.insert(w) {
                changed = true;
            }
        }
        if next.len() > MAX_ACCEPTED_WORDS {
            return Err(SessionError::InvalidInput(format!(
                "accepted words list cannot exceed {MAX_ACCEPTED_WORDS} entries"
            )));
        }
        if changed {
            let prev_words = project.accepted_words.clone();
            let snap = ProjectSnapshot {
                action: "accept_words".into(),
                scope: HistoryScope::default(),
                tree: TreeSnapshot::Unchanged,
                volumes: project.volumes.clone(),
                image_overrides: project.image_overrides.clone(),
                work_meta: None,
                asset_delta: AssetDeltaSnapshot::default(),
                replaced_asset_ids_delta: Vec::new(),
                accepted_words: Some(prev_words),
            };
            self.project_mut_preserving_work()?.accepted_words = next;
            self.push_snapshot(snap);
        }
        self.list_accepted_words()
    }

    /// Removes one or more spellings from this project's accepted-words list (undoable).
    pub fn remove_accepted_words(
        &mut self,
        words: &[String],
        expected_state_version: Option<u64>,
    ) -> Result<AcceptedWordsReport, SessionError> {
        self.check_expected_state_version(expected_state_version)?;
        let project = self.project()?;
        if project.source_kind() == SourceKind::Pdf {
            return Err(SessionError::UnsupportedForPdf("remove_accepted_words"));
        }
        let mut normalized = Vec::with_capacity(words.len());
        for raw in words {
            normalized.push(normalize_accepted_word(raw)?);
        }
        let mut next = project.accepted_words.clone();
        let mut changed = false;
        for w in normalized {
            if next.remove(&w) {
                changed = true;
            }
        }
        if changed {
            let prev_words = project.accepted_words.clone();
            let snap = ProjectSnapshot {
                action: "remove_accepted_words".into(),
                scope: HistoryScope::default(),
                tree: TreeSnapshot::Unchanged,
                volumes: project.volumes.clone(),
                image_overrides: project.image_overrides.clone(),
                work_meta: None,
                asset_delta: AssetDeltaSnapshot::default(),
                replaced_asset_ids_delta: Vec::new(),
                accepted_words: Some(prev_words),
            };
            self.project_mut_preserving_work()?.accepted_words = next;
            self.push_snapshot(snap);
        }
        self.list_accepted_words()
    }
}

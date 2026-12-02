use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use quire_core::error::format_error_chain;
use quire_core::model::SourceKind;
use quire_core::session::{QuireSession, StructureReport};

use crate::host::atomic_write;

const MAX_CHECKPOINTS: usize = 8;
static SLUG_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookshelfEntry {
    pub project_id: String,
    #[serde(default)]
    pub source_kind: SourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_count: Option<usize>,
    pub title: String,
    pub authors: Vec<String>,
    pub volume_count: usize,
    pub total_words: usize,
    pub saved_at_unix: u64,
    pub archive_bytes: usize,
    pub checkpoints: Vec<String>,
}

/// Persistent `.quire`-backed local Bookshelf bound to an injected root directory.
/// Serializes mutating saves/deletes within a server process so concurrent same-title
/// saves allocate distinct slugs without racing.
pub struct BookshelfStore {
    root: PathBuf,
    lock: RwLock<()>,
}

impl BookshelfStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            lock: RwLock::new(()),
        }
    }

    pub fn list(&self) -> Vec<BookshelfEntry> {
        let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
        list_bookshelf_in(&self.root)
    }

    pub fn save(
        &self,
        session: &mut QuireSession,
        project_id: Option<&str>,
        label: Option<&str>,
    ) -> Result<BookshelfEntry, String> {
        // Export archive bytes BEFORE taking the store write lock so compression never blocks
        // concurrent bookshelf reads or other sessions' listings.
        let (source_kind, page_count, title, authors, volume_count, total_words) = {
            let p = session.project().map_err(|e| format_error_chain(&e))?;
            (
                p.source_kind(),
                p.pdf_source().map(|info| info.page_count),
                p.title().to_string(),
                p.authors().to_vec(),
                p.volumes.len(),
                p.work().map_or(0, |w| w.total_words()),
            )
        };
        if let Some(raw) = project_id {
            validate_slug_id(raw, "project_id")?;
        }
        let archive_bytes = session
            .export_project_archive()
            .map_err(|e| format_error_chain(&e))?;

        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        commit_bookshelf_save(
            &self.root,
            source_kind,
            page_count,
            title,
            authors,
            volume_count,
            total_words,
            &archive_bytes,
            project_id,
            label,
        )
    }

    pub fn open(
        &self,
        session: &mut QuireSession,
        project_id: &str,
        checkpoint: Option<&str>,
    ) -> Result<StructureReport, String> {
        let bytes = {
            let _guard = self.lock.read().unwrap_or_else(|e| e.into_inner());
            read_bookshelf_archive_in(&self.root, project_id, checkpoint)?
        };
        session
            .load_project_archive(&bytes)
            .map_err(|e| format_error_chain(&e))
    }

    pub fn delete(&self, project_id: &str) -> Result<bool, String> {
        let _guard = self.lock.write().unwrap_or_else(|e| e.into_inner());
        delete_from_bookshelf_in(&self.root, project_id)
    }
}

fn list_bookshelf_in(root: &Path) -> Vec<BookshelfEntry> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let meta_path = dir.join("meta.json");
        if let Ok(raw) = fs::read_to_string(&meta_path)
            && let Ok(mut meta) = serde_json::from_str::<BookshelfEntry>(&raw)
        {
            meta.checkpoints = list_checkpoints(&dir.join("checkpoints"));
            out.push(meta);
        }
    }
    out.sort_by(|a, b| {
        b.saved_at_unix
            .cmp(&a.saved_at_unix)
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    out
}

#[allow(clippy::too_many_arguments)]
fn commit_bookshelf_save(
    root: &Path,
    source_kind: SourceKind,
    page_count: Option<usize>,
    title: String,
    authors: Vec<String>,
    volume_count: usize,
    total_words: usize,
    archive_bytes: &[u8],
    project_id: Option<&str>,
    label: Option<&str>,
) -> Result<BookshelfEntry, String> {
    let pid = match project_id {
        Some(raw) => raw.to_string(),
        None => unique_bookshelf_slug(root, &slugify_id(&title)),
    };

    let proj_dir = root.join(&pid);
    let cp_dir = proj_dir.join("checkpoints");
    fs::create_dir_all(&cp_dir).map_err(|e| format!("create bookshelf dir: {e}"))?;

    let now_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    // Preserve the previous saved archive as a rolling checkpoint before overwriting `current.quire`,
    // skipping redundant auto checkpoints when saving identical bytes twice in a row.
    // Whenever the user supplies an explicit checkpoint tag (initial save or re-save of unchanged
    // bytes), persist that tagged checkpoint atomically so it is always visible and restorable.
    let current_path = proj_dir.join("current.quire");
    let existing_bytes = match fs::read(&current_path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(format!(
                "read existing bookshelf project before checkpointing: {e}"
            ));
        }
    };
    let existed = existing_bytes.is_some();
    let unchanged = existing_bytes.as_deref() == Some(archive_bytes);
    let explicit_tag = label.map(slugify_id).filter(|s| !s.is_empty());
    if let Some(prev_bytes) = existing_bytes.as_deref()
        && !unchanged
    {
        let cp_tag = explicit_tag.as_deref().unwrap_or("auto");
        let cp_name = unique_checkpoint_name(&cp_dir, now_unix, cp_tag);
        let cp_path = cp_dir.join(&cp_name);
        atomic_write(&cp_path, prev_bytes)?;
        prune_old_checkpoints(&cp_dir, MAX_CHECKPOINTS);
    }

    if !unchanged {
        atomic_write(&current_path, archive_bytes)?;
    }

    if (!existed || unchanged)
        && let Some(cp_tag) = explicit_tag.as_deref()
    {
        // Avoid pushing out older history when an agent or user repeats the exact same tagged save.
        let duplicate_latest = unchanged
            && list_checkpoints(&cp_dir).first().is_some_and(|latest| {
                checkpoint_has_tag(latest, cp_tag)
                    && fs::read(cp_dir.join(latest))
                        .map(|b| b.as_slice() == archive_bytes)
                        .unwrap_or(false)
            });
        if !duplicate_latest {
            let cp_name = unique_checkpoint_name(&cp_dir, now_unix, cp_tag);
            let cp_path = cp_dir.join(&cp_name);
            atomic_write(&cp_path, archive_bytes)?;
            prune_old_checkpoints(&cp_dir, MAX_CHECKPOINTS);
        }
    }

    let checkpoints = list_checkpoints(&cp_dir);
    let entry = BookshelfEntry {
        project_id: pid,
        source_kind,
        page_count,
        title,
        authors,
        volume_count,
        total_words,
        saved_at_unix: now_unix,
        archive_bytes: archive_bytes.len(),
        checkpoints,
    };

    let meta_bytes = serde_json::to_vec_pretty(&entry).map_err(|e| e.to_string())?;
    atomic_write(&proj_dir.join("meta.json"), &meta_bytes)?;
    Ok(entry)
}

fn read_bookshelf_archive_in(
    root: &Path,
    project_id: &str,
    checkpoint: Option<&str>,
) -> Result<Vec<u8>, String> {
    validate_slug_id(project_id, "project_id")?;
    let proj_dir = root.join(project_id);
    let archive_path = match checkpoint {
        Some(cp) => {
            validate_checkpoint_name(cp)?;
            proj_dir.join("checkpoints").join(cp)
        }
        None => proj_dir.join("current.quire"),
    };
    fs::read(&archive_path)
        .map_err(|_| format!("bookshelf project '{project_id}' (or checkpoint) not found"))
}

fn delete_from_bookshelf_in(root: &Path, project_id: &str) -> Result<bool, String> {
    validate_slug_id(project_id, "project_id")?;
    let proj_dir = root.join(project_id);
    if !proj_dir.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&proj_dir).map_err(|e| format!("delete bookshelf project: {e}"))?;
    Ok(true)
}

/// Allocates a non-colliding bookshelf slug when saving a new project without an explicit
/// `project_id`, preventing a newly imported PDF or book with the same title from silently
/// overwriting a different project already on the shelf.
fn unique_bookshelf_slug(root: &Path, base: &str) -> String {
    if !root.join(base).exists() {
        return base.to_string();
    }
    for n in 2u32..10_000 {
        let suffix = format!("-{n}");
        let max_prefix = 64usize.saturating_sub(suffix.len());
        let prefix = if base.len() > max_prefix {
            base[..max_prefix].trim_end_matches('-')
        } else {
            base
        };
        let candidate = format!("{prefix}{suffix}");
        if !root.join(&candidate).exists() {
            return candidate;
        }
    }
    let seq = SLUG_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("project-{seq}")
}

fn checkpoint_has_tag(name: &str, tag: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("cp-")
        .and_then(|s| s.strip_suffix(".quire"))
    else {
        return false;
    };
    let Some((_, rest)) = stem.split_once('-') else {
        return false;
    };
    rest == tag
        || rest
            .strip_prefix(tag)
            .and_then(|s| s.strip_prefix('-'))
            .is_some_and(|suffix| suffix == "latest" || suffix.chars().all(|c| c.is_ascii_digit()))
}

fn unique_checkpoint_name(cp_dir: &Path, unix_sec: u64, tag: &str) -> String {
    let base = format!("cp-{unix_sec}-{tag}.quire");
    if !cp_dir.join(&base).exists() {
        return base;
    }
    for n in 2..=999u32 {
        let cand = format!("cp-{unix_sec}-{tag}-{n}.quire");
        if !cp_dir.join(&cand).exists() {
            return cand;
        }
    }
    format!("cp-{unix_sec}-{tag}-latest.quire")
}

fn list_checkpoints(cp_dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(cp_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(String::from))
        .filter(|n| n.ends_with(".quire"))
        .collect();
    names.sort();
    names.reverse();
    names
}

fn prune_old_checkpoints(cp_dir: &Path, keep: usize) {
    let mut names = list_checkpoints(cp_dir);
    if names.len() <= keep {
        return;
    }
    for old in names.drain(keep..) {
        let _ = fs::remove_file(cp_dir.join(old));
    }
}

fn validate_slug_id(id: &str, field: &str) -> Result<(), String> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed != id
        || trimmed.len() > 80
        || trimmed.starts_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(format!(
            "{field} must be 1..=80 ASCII letters, digits, '-' or '_' (not starting with '-')"
        ));
    }
    Ok(())
}

fn validate_checkpoint_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains("..")
        || name.contains('/')
        || name.contains('\\')
        || !name.ends_with(".quire")
    {
        return Err("invalid checkpoint filename".into());
    }
    Ok(())
}

fn slugify_id(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let clean = out.trim_matches('-');
    if clean.is_empty() {
        "untitled-book".to_string()
    } else {
        clean.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    fn sample_session() -> QuireSession {
        let work = Work {
            metadata: WorkMetadata {
                title: "Lord of the Mysteries".into(),
                authors: vec!["Cuttlefish".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Original text before edit.".into(),
                )])],
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = QuireSession::new();
        let bytes = export_project_archive(&Project::from_work(work)).unwrap();
        s.load_project_archive(&bytes).unwrap();
        s
    }

    #[test]
    fn bookshelf_saves_checkpoints_reopens_and_deletes_cleanly() {
        let tmp = std::env::temp_dir().join(format!("quire-bookshelf-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let store = BookshelfStore::new(tmp.clone());

        let mut s1 = sample_session();
        let first = store.save(&mut s1, Some("lotm-bind"), None).unwrap();
        assert_eq!(first.project_id, "lotm-bind");
        assert!(first.checkpoints.is_empty());

        // Saving identical bytes again must NOT create a duplicate checkpoint.
        let dup = store.save(&mut s1, Some("lotm-bind"), None).unwrap();
        assert!(
            dup.checkpoints.is_empty(),
            "identical re-save must not spawn redundant checkpoints"
        );

        // Edit text and save a second revision -> previous state becomes a checkpoint.
        s1.edit_block(NodeId(1), 0, "Revised craft copy.".into())
            .unwrap();
        let second = store
            .save(&mut s1, Some("lotm-bind"), Some("after-edit"))
            .unwrap();
        assert_eq!(second.checkpoints.len(), 1);

        // Explicitly tagging an unchanged project still records a named checkpoint,
        // and repeating the exact same tag on unchanged bytes does not flood history.
        let tagged_same = store
            .save(&mut s1, Some("lotm-bind"), Some("pre-print"))
            .unwrap();
        assert_eq!(tagged_same.checkpoints.len(), 2);
        assert!(
            tagged_same
                .checkpoints
                .iter()
                .any(|c| c.contains("pre-print")),
            "explicit tag on unchanged bytes should create a checkpoint: {:?}",
            tagged_same.checkpoints
        );
        let tagged_repeat = store
            .save(&mut s1, Some("lotm-bind"), Some("pre-print"))
            .unwrap();
        assert_eq!(
            tagged_repeat.checkpoints.len(),
            2,
            "repeating the exact same tag on unchanged bytes must not push out older checkpoints"
        );

        let listed = store.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].project_id, "lotm-bind");

        // Fresh session restores the latest saved copy.
        let mut s2 = QuireSession::new();
        store.open(&mut s2, "lotm-bind", None).unwrap();
        assert_eq!(
            s2.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
            "Revised craft copy."
        );

        // Fresh session can also roll back to the saved checkpoint.
        let mut s3 = QuireSession::new();
        store
            .open(&mut s3, "lotm-bind", Some(&second.checkpoints[0]))
            .unwrap();
        assert_eq!(
            s3.read_chapter(NodeId(1), 0, 5).unwrap().blocks[0].text,
            "Original text before edit."
        );

        assert!(store.delete("lotm-bind").unwrap());
        assert!(store.list().is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }
}

//! Shared per-document handwriting command history (page-scoped Undo / Redo) and
//! versioned JSON backup serialization for Desktop and Web readers.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::storage::{InkStroke, now_iso8601};

/// Default upper bound on commands kept per document to cap RAM during long study sessions.
pub const DEFAULT_MAX_INK_HISTORY: usize = 100;

/// One reversible handwriting mutation scoped to a 1-based page number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InkCommand {
    /// A single stroke was added to `page`.
    AddStroke { page: u32, stroke: InkStroke },
    /// One or more strokes on `page` were erased, storing their original indices in the document list.
    EraseStrokes {
        page: u32,
        removed: Vec<(usize, InkStroke)>,
    },
    /// All strokes on `page` were cleared, storing their original indices in the document list.
    ClearPage {
        page: u32,
        removed: Vec<(usize, InkStroke)>,
    },
}

impl InkCommand {
    /// The 1-based page number this command belongs to.
    pub fn page(&self) -> u32 {
        match self {
            Self::AddStroke { page, .. }
            | Self::EraseStrokes { page, .. }
            | Self::ClearPage { page, .. } => *page,
        }
    }
}

/// Storage delta produced when applying an undo or redo step to an in-memory stroke list.
#[derive(Debug, Clone, PartialEq)]
pub struct InkHistoryDelta {
    pub page: u32,
    /// Strokes that were restored into memory and must be persisted to storage.
    pub added: Vec<InkStroke>,
    /// Stroke IDs that were removed from memory and must be deleted from storage.
    pub removed_ids: Vec<String>,
}

/// Per-document bounded command history with page-scoped Undo and Redo semantics.
#[derive(Debug, Clone)]
pub struct InkHistory {
    undo_stack: VecDeque<InkCommand>,
    redo_stack: VecDeque<InkCommand>,
    max_entries: usize,
}

impl Default for InkHistory {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_INK_HISTORY)
    }
}

impl InkHistory {
    pub fn new(max_entries: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: VecDeque::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    fn push_undo(&mut self, cmd: InkCommand) {
        let page = cmd.page();
        self.redo_stack.retain(|c| c.page() != page);
        self.undo_stack.push_back(cmd);
        while self.undo_stack.len() > self.max_entries {
            self.undo_stack.pop_front();
        }
    }

    fn push_redo(&mut self, cmd: InkCommand) {
        self.redo_stack.push_back(cmd);
        while self.redo_stack.len() > self.max_entries {
            self.redo_stack.pop_front();
        }
    }

    /// Record a newly added stroke.
    pub fn record_add(&mut self, stroke: InkStroke) {
        self.push_undo(InkCommand::AddStroke {
            page: stroke.page,
            stroke,
        });
    }

    /// Record strokes erased on `page` (with their original indices before removal).
    pub fn record_erase(&mut self, page: u32, removed: Vec<(usize, InkStroke)>) {
        if removed.is_empty() {
            return;
        }
        self.push_undo(InkCommand::EraseStrokes { page, removed });
    }

    /// Record all strokes cleared on `page` (with their original indices before removal).
    pub fn record_clear_page(&mut self, page: u32, removed: Vec<(usize, InkStroke)>) {
        if removed.is_empty() {
            return;
        }
        self.push_undo(InkCommand::ClearPage { page, removed });
    }

    /// Whether `page` has at least one command that can be undone.
    pub fn can_undo_page(&self, page: u32) -> bool {
        self.undo_stack.iter().any(|c| c.page() == page)
    }

    /// Whether `page` has at least one command that can be redone.
    pub fn can_redo_page(&self, page: u32) -> bool {
        self.redo_stack.iter().any(|c| c.page() == page)
    }

    /// Undo the most recent command on `page`, updating `strokes` in place and returning
    /// the storage delta. Never touches strokes on other pages.
    pub fn undo_page(&mut self, page: u32, strokes: &mut Vec<InkStroke>) -> Option<InkHistoryDelta> {
        let pos = self.undo_stack.iter().rposition(|c| c.page() == page)?;
        let cmd = self.undo_stack.remove(pos)?;
        let delta = match &cmd {
            InkCommand::AddStroke { stroke, .. } => {
                let mut removed_ids = Vec::new();
                if let Some(idx) = strokes.iter().rposition(|s| s.id == stroke.id) {
                    strokes.remove(idx);
                    removed_ids.push(stroke.id.clone());
                }
                InkHistoryDelta {
                    page,
                    added: Vec::new(),
                    removed_ids,
                }
            }
            InkCommand::EraseStrokes { removed, .. } | InkCommand::ClearPage { removed, .. } => {
                let added = restore_indexed_strokes(strokes, removed);
                InkHistoryDelta {
                    page,
                    added,
                    removed_ids: Vec::new(),
                }
            }
        };
        self.push_redo(cmd);
        Some(delta)
    }

    /// Redo the most recent undone command on `page`, updating `strokes` in place and returning
    /// the storage delta. Never touches strokes on other pages.
    pub fn redo_page(&mut self, page: u32, strokes: &mut Vec<InkStroke>) -> Option<InkHistoryDelta> {
        let pos = self.redo_stack.iter().rposition(|c| c.page() == page)?;
        let cmd = self.redo_stack.remove(pos)?;
        let delta = match &cmd {
            InkCommand::AddStroke { stroke, .. } => {
                let mut added = Vec::new();
                if !strokes.iter().any(|s| s.id == stroke.id) {
                    strokes.push(stroke.clone());
                    added.push(stroke.clone());
                }
                InkHistoryDelta {
                    page,
                    added,
                    removed_ids: Vec::new(),
                }
            }
            InkCommand::EraseStrokes { removed, .. } | InkCommand::ClearPage { removed, .. } => {
                let ids: HashSet<&str> = removed.iter().map(|(_, s)| s.id.as_str()).collect();
                let mut removed_ids = Vec::new();
                strokes.retain(|s| {
                    if ids.contains(s.id.as_str()) {
                        removed_ids.push(s.id.clone());
                        false
                    } else {
                        true
                    }
                });
                InkHistoryDelta {
                    page,
                    added: Vec::new(),
                    removed_ids,
                }
            }
        };
        self.undo_stack.push_back(cmd);
        while self.undo_stack.len() > self.max_entries {
            self.undo_stack.pop_front();
        }
        Some(delta)
    }
}

/// Collect `(original_index, stroke)` for strokes matching `ids` and remove them from `strokes`.
pub fn remove_strokes_by_ids(
    strokes: &mut Vec<InkStroke>,
    ids: &[String],
) -> Vec<(usize, InkStroke)> {
    let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut removed = Vec::new();
    let mut kept = Vec::with_capacity(strokes.len());
    for (idx, stroke) in strokes.drain(..).enumerate() {
        if id_set.contains(stroke.id.as_str()) {
            removed.push((idx, stroke));
        } else {
            kept.push(stroke);
        }
    }
    *strokes = kept;
    removed
}

/// Collect `(original_index, stroke)` for all strokes on `page` and remove them from `strokes`.
pub fn clear_strokes_on_page(strokes: &mut Vec<InkStroke>, page: u32) -> Vec<(usize, InkStroke)> {
    let mut removed = Vec::new();
    let mut kept = Vec::with_capacity(strokes.len());
    for (idx, stroke) in strokes.drain(..).enumerate() {
        if stroke.page == page {
            removed.push((idx, stroke));
        } else {
            kept.push(stroke);
        }
    }
    *strokes = kept;
    removed
}

fn restore_indexed_strokes(
    strokes: &mut Vec<InkStroke>,
    removed: &[(usize, InkStroke)],
) -> Vec<InkStroke> {
    let mut existing: HashSet<String> = strokes.iter().map(|s| s.id.clone()).collect();
    let mut ordered: Vec<(usize, &InkStroke)> = removed.iter().map(|(i, s)| (*i, s)).collect();
    ordered.sort_by_key(|(i, _)| *i);

    let mut added = Vec::new();
    for (idx, stroke) in ordered {
        if existing.insert(stroke.id.clone()) {
            let pos = idx.min(strokes.len());
            strokes.insert(pos, stroke.clone());
            added.push(stroke.clone());
        }
    }
    added
}

// ============================================================================
// JSON Serialization & Backup Bundle (shared with Web IndexedDB / Backup UI)
// ============================================================================

/// Serialize a single document's strokes to compact JSON (for IndexedDB storage).
pub fn serialize_ink_strokes(strokes: &[InkStroke]) -> Result<String> {
    Ok(serde_json::to_string(strokes)?)
}

/// Deserialize a single document's strokes from JSON.
pub fn deserialize_ink_strokes(raw: &str) -> Result<Vec<InkStroke>> {
    Ok(serde_json::from_str(raw)?)
}

/// Versioned JSON backup of handwriting strokes across one or more documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InkBackupBundle {
    #[serde(default = "default_backup_version")]
    pub version: u32,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub documents: BTreeMap<String, Vec<InkStroke>>,
}

const fn default_backup_version() -> u32 {
    1
}

impl InkBackupBundle {
    pub fn from_map(map: &HashMap<String, Vec<InkStroke>>) -> Self {
        let mut documents = BTreeMap::new();
        for (k, v) in map {
            if !v.is_empty() {
                documents.insert(k.clone(), v.clone());
            }
        }
        Self {
            version: 1,
            exported_at: now_iso8601(),
            documents,
        }
    }

    pub fn to_json_pretty(&self) -> Result<String> {
        let mut s = serde_json::to_string_pretty(self)?;
        s.push('\n');
        Ok(s)
    }

    pub fn from_json(raw: &str) -> Result<Self> {
        Ok(serde_json::from_str(raw)?)
    }

    pub fn total_strokes(&self) -> usize {
        self.documents.values().map(Vec::len).sum()
    }

    /// Merge this backup into `target`, deduplicating strokes by ID.
    /// Returns `(docs_touched, strokes_added)`.
    pub fn merge_into(&self, target: &mut HashMap<String, Vec<InkStroke>>) -> (Vec<String>, usize) {
        let mut touched = Vec::new();
        let mut added = 0usize;
        for (doc_key, incoming) in &self.documents {
            let entry = target.entry(doc_key.clone()).or_default();
            let mut seen: HashSet<String> = entry.iter().map(|s| s.id.clone()).collect();
            let mut doc_added = 0usize;
            for stroke in incoming {
                if seen.insert(stroke.id.clone()) {
                    entry.push(stroke.clone());
                    doc_added += 1;
                }
            }
            if doc_added > 0 {
                touched.push(doc_key.clone());
                added += doc_added;
            }
        }
        (touched, added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::InkTool;

    fn sample_stroke(page: u32, color: &str) -> InkStroke {
        InkStroke::new(
            page,
            InkTool::Pen,
            color,
            0.003,
            vec![[0.1, 0.2, 0.5], [0.3, 0.4, 0.5]],
        )
    }

    #[test]
    fn undo_on_page_5_never_touches_page_3() {
        let mut strokes = Vec::new();
        let mut history = InkHistory::default();

        let s3 = sample_stroke(3, "#1F2328");
        strokes.push(s3.clone());
        history.record_add(s3.clone());

        assert!(history.can_undo_page(3));
        assert!(!history.can_undo_page(5));

        // Undo on page 5 must be a no-op and leave page 3 intact.
        assert!(history.undo_page(5, &mut strokes).is_none());
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].id, s3.id);

        // Add on page 5, undo on page 5, redo on page 5.
        let s5 = sample_stroke(5, "#C8463A");
        strokes.push(s5.clone());
        history.record_add(s5.clone());

        let delta = history.undo_page(5, &mut strokes).unwrap();
        assert_eq!(delta.removed_ids, vec![s5.id.clone()]);
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].page, 3);

        // Second undo on page 5 still leaves page 3 untouched.
        assert!(history.undo_page(5, &mut strokes).is_none());
        assert_eq!(strokes.len(), 1);

        // Redo on page 5 brings s5 back.
        let redo_delta = history.redo_page(5, &mut strokes).unwrap();
        assert_eq!(redo_delta.added.len(), 1);
        assert_eq!(redo_delta.added[0].id, s5.id);
        assert_eq!(strokes.len(), 2);
    }

    #[test]
    fn clear_page_and_erase_are_fully_undoable_and_redoable() {
        let mut strokes = Vec::new();
        let mut history = InkHistory::default();

        let s4a = sample_stroke(4, "#1F2328");
        let s2 = sample_stroke(2, "#2F5DA8");
        let s4b = sample_stroke(4, "#C8463A");
        for s in [&s4a, &s2, &s4b] {
            strokes.push(s.clone());
            history.record_add(s.clone());
        }

        // Erase s4a.
        let erased = remove_strokes_by_ids(&mut strokes, std::slice::from_ref(&s4a.id));
        history.record_erase(4, erased);
        assert_eq!(strokes.len(), 2);

        // Undo erase restores s4a at index 0.
        let d1 = history.undo_page(4, &mut strokes).unwrap();
        assert_eq!(d1.added.len(), 1);
        assert_eq!(strokes[0].id, s4a.id);
        assert_eq!(strokes[1].id, s2.id);
        assert_eq!(strokes[2].id, s4b.id);

        // Clear page 4 removes both s4a and s4b, leaving s2.
        let cleared = clear_strokes_on_page(&mut strokes, 4);
        assert_eq!(cleared.len(), 2);
        history.record_clear_page(4, cleared);
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].id, s2.id);

        // Undo ClearPage restores both strokes on page 4 in original order.
        let d2 = history.undo_page(4, &mut strokes).unwrap();
        assert_eq!(d2.added.len(), 2);
        assert_eq!(strokes.len(), 3);
        assert_eq!(strokes[0].id, s4a.id);
        assert_eq!(strokes[1].id, s2.id);
        assert_eq!(strokes[2].id, s4b.id);

        // Redo ClearPage removes them again.
        let d3 = history.redo_page(4, &mut strokes).unwrap();
        assert_eq!(d3.removed_ids.len(), 2);
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].id, s2.id);
    }

    #[test]
    fn history_respects_max_entries_cap() {
        let mut history = InkHistory::new(100);
        for _ in 0..150 {
            history.record_add(sample_stroke(1, "#1F2328"));
        }
        assert_eq!(history.undo_len(), 100);
    }

    #[test]
    fn backup_bundle_roundtrip_and_large_payload() {
        let mut map: HashMap<String, Vec<InkStroke>> = HashMap::new();
        let mut big = Vec::new();
        // Generate > 5 MB of serialized stroke JSON to prove large backups roundtrip cleanly.
        let pts: Vec<[f32; 3]> = (0..120)
            .map(|i| [i as f32 * 0.005, i as f32 * 0.004, 0.5])
            .collect();
        for p in 1..=2000u32 {
            big.push(InkStroke::new(
                (p % 100) + 1,
                InkTool::Pen,
                "#1F2328",
                0.0026,
                pts.clone(),
            ));
        }
        map.insert("textbook.pdf::999999".into(), big);

        let bundle = InkBackupBundle::from_map(&map);
        let json = bundle.to_json_pretty().unwrap();
        assert!(json.len() > 5 * 1024 * 1024, "payload should exceed 5 MB");

        let parsed = InkBackupBundle::from_json(&json).unwrap();
        assert_eq!(parsed.total_strokes(), 2000);

        let mut restored = HashMap::new();
        let (touched, added) = parsed.merge_into(&mut restored);
        assert_eq!(touched, vec!["textbook.pdf::999999".to_string()]);
        assert_eq!(added, 2000);

        // Merging a second time deduplicates all existing strokes.
        let (touched2, added2) = parsed.merge_into(&mut restored);
        assert!(touched2.is_empty());
        assert_eq!(added2, 0);
    }
}

//! Note domain types, daily naming rules, and logical-line selections.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Note {
    pub(super) id: u64,
    pub(super) title: String,
    pub(super) body: String,
    pub(super) updated_at: DateTime<Utc>,
}
impl Note {
    pub(super) fn name(&self) -> &str {
        if self.title.trim().is_empty() {
            "未命名笔记"
        } else {
            &self.title
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct NoteDb {
    pub(super) schema_version: u32,
    pub(super) next_id: u64,
    pub(super) notes: Vec<Note>,
    #[serde(default)]
    pub(super) tabs: Vec<u64>,
    #[serde(default)]
    pub(super) active: Option<u64>,
    #[serde(default)]
    pub(super) daily_sequences: BTreeMap<String, u64>,
}
impl Default for NoteDb {
    fn default() -> Self {
        Self {
            schema_version: 1,
            next_id: 1,
            notes: vec![],
            tabs: vec![],
            active: None,
            daily_sequences: BTreeMap::new(),
        }
    }
}
pub(super) const NOTE_TITLE_ERROR: &str = "请输入有效笔记名称（1–200 个字符，不含换行）。";
pub(super) fn valid_note_title(title: &str) -> bool {
    !title.trim().is_empty() && title.chars().count() <= 200 && !title.contains(['\0', '\r', '\n'])
}
pub(super) fn note_matches(note: &Note, query_lower: &str) -> bool {
    query_lower.is_empty()
        || note.name().to_lowercase().contains(query_lower)
        || note.body.to_lowercase().contains(query_lower)
}
impl NoteDb {
    fn next_name(&mut self, date: &str) -> Result<String, String> {
        let counter = self.daily_sequences.entry(date.to_owned()).or_insert(0);
        let prefix = format!("{date}-");
        // Account for old files and manually chosen names, but never reuse an
        // allocated suffix after its note is renamed or deleted.
        for note in &self.notes {
            if let Some(n) = note
                .title
                .strip_prefix(&prefix)
                .and_then(|s| s.parse::<u64>().ok())
            {
                *counter = (*counter).max(n);
            }
        }
        *counter = counter.checked_add(1).ok_or("当天笔记编号已达上限")?;
        Ok(format!("{date}-{counter}"))
    }
    pub(super) fn add(
        &mut self,
        date: &str,
        title: Option<String>,
        body: String,
    ) -> Result<u64, String> {
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or("笔记 ID 已达上限")?;
        let generated = self.next_name(date)?;
        let title = title.filter(|t| !t.trim().is_empty()).unwrap_or(generated);
        self.next_id = next_id;
        self.notes.push(Note {
            id,
            title,
            body,
            updated_at: Utc::now(),
        });
        self.tabs.push(id);
        self.active = Some(id);
        Ok(id)
    }
}

/// A selected range of a logical note, with one-based source (not wrapped-screen) lines.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteExcerpt {
    pub id: u64,
    pub title: String,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}
pub(super) fn excerpt_for_selection(
    id: u64,
    title: &str,
    body: &str,
    start: usize,
    end: usize,
) -> Option<NoteExcerpt> {
    let (start, end) = (start.min(end), start.max(end));
    if start == end {
        return None;
    }
    // egui cursor positions are Unicode character offsets, not byte offsets.
    let mut start_byte = None;
    let mut end_byte = None;
    let mut count = 0;
    for (byte, _) in body.char_indices() {
        if count == start {
            start_byte = Some(byte);
        }
        if count == end {
            end_byte = Some(byte);
            break;
        }
        count += 1;
    }
    let start_byte = start_byte?;
    let end_byte = end_byte.unwrap_or(body.len());
    if end_byte <= start_byte {
        return None;
    }
    let selected = &body[start_byte..end_byte];
    let start_line = body[..start_byte].bytes().filter(|&b| b == b'\n').count() + 1;
    let end_line = start_line
        + selected
            .strip_suffix('\n')
            .unwrap_or(selected)
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
    Some(NoteExcerpt {
        id,
        title: title.to_owned(),
        start_line,
        end_line,
        text: selected.to_owned(),
    })
}

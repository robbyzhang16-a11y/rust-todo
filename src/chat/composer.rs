//! Composer recall and user message revision. Revising a turn truncates its
//! display/protocol suffix transactionally; completed external operations are not undone.
use super::{
    agent::build_user_prompt,
    history::{now_seconds, ChatLog, ChatSession},
    ChatPanel,
};
use eframe::egui::Context;

#[derive(Default)]
pub(super) struct Recall {
    original: Option<String>,
    index: usize,
    shown: String,
}
impl Recall {
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
    pub(super) fn restore(&mut self, input: &mut String) {
        if let Some(original) = self.original.take() {
            if *input == self.shown {
                *input = original;
            }
        }
        self.reset();
    }
    pub(super) fn navigate(&mut self, input: &mut String, messages: &[String], up: bool) -> bool {
        if self.original.is_some() && *input != self.shown {
            self.reset();
        }
        if messages.is_empty() {
            return false;
        }
        if self.original.is_none() {
            if !up {
                return false;
            }
            self.original = Some(input.clone());
            self.index = messages.len();
        }
        if up {
            self.index = self.index.saturating_sub(1);
        } else {
            self.index += 1;
            if self.index >= messages.len() {
                *input = self.original.take().unwrap_or_default();
                self.reset();
                return true;
            }
        }
        self.shown = messages[self.index].clone();
        *input = self.shown.clone();
        true
    }
    // Save the actual draft, not the transient preview in history browsing.
    pub(super) fn persisted_input(&self, input: &str) -> String {
        if input == self.shown {
            self.original.clone().unwrap_or_else(|| input.to_owned())
        } else {
            input.to_owned()
        }
    }
}
pub(super) struct EditMessage {
    pub(super) index: usize,
    pub(super) text: String,
}
impl ChatLog {
    pub(super) fn revised(&self, index: usize, text: String) -> Result<Self, String> {
        let line = self
            .lines
            .get(index)
            .filter(|l| l.role == "user")
            .ok_or("找不到该用户消息")?;
        if text.trim().is_empty() && line.references.is_empty() {
            return Err("消息不能为空".into());
        }
        if self.native_thread.is_none() {
            return Err("旧会话或未建立 Codex 会话，无法修改历史；请新建对话。".into());
        }
        let turn = self
            .turn_ids
            .get(&index)
            .cloned()
            .ok_or("此消息没有独立 Codex turn（可能是运行中插入的消息），无法安全单独修改。")?;
        let mut next = self.clone();
        next.lines.truncate(index + 1);
        next.lines[index].text = text;
        next.turn_ids.retain(|i, _| *i < index);
        next.fork_before = Some(turn);
        next.queued.clear();
        Ok(next)
    }
}
impl ChatPanel {
    pub(super) fn begin_edit(&mut self, index: usize) {
        if self.busy() || self.log_error || self.history_selection_loading() {
            return;
        }
        if let Some(line) = self.log.lines.get(index).filter(|l| l.role == "user") {
            self.editing = Some(EditMessage {
                index,
                text: line.text.clone(),
            });
        }
    }
    pub(super) fn regenerate(&mut self, ctx: &Context) {
        if self.busy() || self.log_error || self.history_selection_loading() {
            return;
        }
        if !self.can_start_parallel() {
            self.message = "并行会话已达上限，请等待其中一个结束。".into();
            return;
        }
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        if let Err(e) = self
            .settings
            .validate()
            .and_then(|_| self.settings.executable().map(|_| ()))
        {
            self.message = e;
            self.settings_request = true;
            return;
        }
        let mut next = match self.log.revised(edit.index, edit.text.clone()) {
            Ok(v) => v,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        let line = next.lines.last().unwrap();
        let prompt = build_user_prompt(&line.text, &line.references);
        next.in_flight = true;
        let Some(id) = self.next_id.checked_add(1) else {
            self.message = "会话 ID 已耗尽".into();
            return;
        };
        let chosen = ChatSession {
            id: self.next_id,
            last_activity: now_seconds(),
            log: next,
        };
        self.next_id = id;
        // A revision is a native fork, not a destructive rewrite of Codex
        // history. Keep original session accessible and never replay tools.
        self.activate(chosen);
        if self.log_save_failed {
            self.log.in_flight = false;
            return;
        }
        self.editing = None;
        self.start_worker(ctx, prompt);
    }
    pub(super) fn recalled_messages(&self) -> Vec<String> {
        self.log
            .lines
            .iter()
            .filter(|l| l.role == "user")
            .map(|l| l.text.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::history::{ChatLine, ChatReference};

    #[test]
    fn recall_browses_and_restores_original_multiline_draft() {
        let mut recall = Recall::default();
        let messages = vec!["first".into(), "second\nline".into(), "第三条".into()];
        let draft = "original\nunsent";
        let mut input = draft.to_owned();
        assert!(!recall.navigate(&mut input, &messages, false));
        for expected in ["第三条", "second\nline", "first", "first"] {
            assert!(recall.navigate(&mut input, &messages, true));
            assert_eq!(input, expected);
            assert_eq!(recall.persisted_input(&input), draft);
        }
        for expected in ["second\nline", "第三条", draft] {
            assert!(recall.navigate(&mut input, &messages, false));
            assert_eq!(input, expected);
        }
        assert!(!recall.navigate(&mut input, &messages, false));
        recall.navigate(&mut input, &messages, true);
        recall.restore(&mut input);
        assert_eq!(input, draft);
    }

    #[test]
    fn revision_retains_prefix_and_original_references_and_removes_suffix() {
        let refs = vec![ChatReference::Note(crate::notes::NoteExcerpt {
            id: 3,
            title: "Reference".into(),
            start_line: 1,
            end_line: 2,
            text: "data".into(),
        })];
        let line = |role: &str, text: &str, references: Vec<ChatReference>| ChatLine {
            role: role.into(),
            text: text.into(),
            trace: None,
            references,
        };
        let log = ChatLog {
            native_thread: Some("native-thread".into()),
            turn_ids: [
                (0, "turn1".into()),
                (2, "turn2".into()),
                (5, "turn3".into()),
            ]
            .into(),
            lines: vec![
                line("user", "first", vec![]),
                line("assistant", "reply", vec![]),
                line("user", "old", refs.clone()),
                line("tool", "previous operation", vec![]),
                line("assistant", "old answer", vec![]),
                line("user", "later", vec![]),
            ],
            ..Default::default()
        };
        let revised = log.revised(2, "edited".into()).unwrap();
        assert_eq!(revised.fork_before.as_deref(), Some("turn2"));
        assert_eq!(revised.lines.len(), 3);
        assert_eq!(revised.lines[2].text, "edited");
        assert_eq!(revised.lines[2].references, refs);
        assert_eq!(revised.turn_ids.len(), 1);
        assert_eq!(log.lines.len(), 6);
        assert!(log.revised(1, "invalid".into()).is_err());
        let mut legacy = log.clone();
        legacy.native_thread = None;
        assert!(legacy.revised(2, "edit".into()).is_err());
    }
}

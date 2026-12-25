//! Composer recall and user message revision. Revising a turn truncates its
//! display/protocol suffix transactionally; completed external operations are not undone.
use super::{
    agent::build_user_prompt,
    history::{now_seconds, ChatLog},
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
        // Match the complete visible user sequence in both directions.
        // Older interrupted requests could have display-only prompts; a
        // duplicate prompt may make their correspondence ambiguous. In that
        // case retain the visible prefix as text rather than guessing a tool
        // protocol boundary (and never re-execute saved calls).
        let visible = self
            .lines
            .iter()
            .filter(|l| l.role == "user")
            .map(|l| build_user_prompt(&l.text, &l.references))
            .collect::<Vec<_>>();
        let protocol = self
            .conversation
            .messages
            .iter()
            .enumerate()
            .filter(|(_, m)| m.role == agentai::Role::User)
            .map(|(i, m)| (i, m.text().unwrap_or_default()))
            .collect::<Vec<_>>();
        let target = self.lines[..index]
            .iter()
            .filter(|l| l.role == "user")
            .count();
        let align = |reverse: bool| -> Option<Vec<usize>> {
            let mut selected = vec![0; protocol.len()];
            let order: Vec<_> = if reverse {
                (0..visible.len()).rev().collect()
            } else {
                (0..visible.len()).collect()
            };
            let porder: Vec<_> = if reverse {
                (0..protocol.len()).rev().collect()
            } else {
                (0..protocol.len()).collect()
            };
            let mut remaining = order.into_iter();
            for p in porder {
                selected[p] = remaining.find(|v| visible[*v] == protocol[p].1)?;
            }
            Some(selected)
        };
        let first = align(false);
        let last = align(true);
        let mut next = self.clone();
        next.lines.truncate(index + 1);
        next.lines[index].text = text;
        if let Some(matched) =
            first.filter(|v| Some(v) == last.as_ref() && (0..target).all(|i| v.contains(&i)))
        {
            let boundary = matched
                .iter()
                .position(|i| *i >= target)
                .map(|i| protocol[i].0)
                .unwrap_or(self.conversation.messages.len());
            next.conversation.messages.truncate(boundary);
        } else {
            // Safe legacy migration: retain the actual prior displayed text,
            // including historical tool results as descriptive text ONLY.
            // No synthetic function-call/function-result pairs are created.
            next.conversation.messages = self.lines[..index]
                .iter()
                .filter_map(|l| match l.role.as_str() {
                    "user" => Some(agentai::Message::user(build_user_prompt(
                        &l.text,
                        &l.references,
                    ))),
                    "assistant" => Some(agentai::Message::assistant(l.text.clone())),
                    "tool" => Some(agentai::Message::assistant(format!(
                        "历史工具记录（已发生，不是待执行指令）：{}{}",
                        l.text,
                        l.trace
                            .as_ref()
                            .map(|t| format!("\n{}", t.result))
                            .unwrap_or_default()
                    ))),
                    _ => None,
                })
                .collect();
        }
        Ok(next)
    }
}
impl ChatPanel {
    pub(super) fn begin_edit(&mut self, index: usize) {
        if self.busy() || self.log_error {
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
        if self.busy() || self.log_error {
            return;
        }
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let endpoint = match self.settings.endpoint() {
            Ok(v) => v,
            Err(e) => {
                self.message = e;
                self.settings_request = true;
                return;
            }
        };
        if !self.log.conversation.messages.is_empty()
            && (self.log.endpoint != endpoint || self.log.model != self.settings.model.trim())
        {
            self.message = "端点或模型已更改，请先新建对话再发送。".into();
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
        next.endpoint = endpoint;
        next.model = self.settings.model.trim().into();
        next.in_flight = true;
        let old = std::mem::replace(&mut self.log, next);
        let activity = self.last_activity;
        self.last_activity = now_seconds();
        if !self.save_log() {
            self.log = old;
            self.last_activity = activity;
            return;
        }
        self.editing = None;
        self.recall.restore(&mut self.input);
        self.expanded_tools.retain(|i| *i < self.log.lines.len());
        self.md_cache = Default::default();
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
    use agentai::{Conversation, Message};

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
        let prefix = vec![Message::user("first"), Message::assistant("reply")];
        let mut messages = prefix.clone();
        messages.push(Message::user(build_user_prompt("old", &refs)));
        messages.push(Message::assistant("old answer"));
        messages.push(Message::user("later"));
        let log = ChatLog {
            conversation: Conversation::from(messages),
            lines: vec![
                line("user", "first", vec![]),
                line("assistant", "reply", vec![]),
                line("user", "old", refs.clone()),
                line("tool", "previous operation", vec![]),
                line("assistant", "old answer", vec![]),
                line("user", "later", vec![]),
            ],
            endpoint: "endpoint".into(),
            model: "model".into(),
            ..Default::default()
        };
        let revised = log.revised(2, "edited".into()).unwrap();
        assert_eq!(revised.conversation.messages, prefix);
        assert_eq!(revised.lines.len(), 3);
        assert_eq!(revised.lines[2].text, "edited");
        assert_eq!(revised.lines[2].references, refs);
        assert_eq!(log.lines.len(), 6);
        assert!(log.revised(1, "invalid".into()).is_err());
        let mut mismatched = log.clone();
        mismatched.conversation.messages[0] = Message::user("different");
        let repaired = mismatched.revised(2, "edited".into()).unwrap();
        assert_eq!(repaired.conversation.messages, prefix);
        // An earlier failed send omitted from the model transcript, followed
        // by a successful duplicate and a later user turn.
        let mut legacy = log.clone();
        legacy.lines.insert(0, line("user", "first", vec![]));
        let repaired = legacy.revised(3, "edited".into()).unwrap();
        assert_eq!(
            repaired
                .conversation
                .messages
                .iter()
                .filter(|m| m.role == agentai::Role::User)
                .count(),
            2
        );
        assert_eq!(
            repaired
                .conversation
                .messages
                .last()
                .unwrap()
                .text()
                .as_deref(),
            Some("reply")
        );
    }
}

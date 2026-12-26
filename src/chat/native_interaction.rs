//! Native app-server input dialogs and model catalogue. Never persist drafts,
//! especially secrets: NativeInput lives only on a pending worker request.
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NativeOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct NativeQuestion {
    pub header: String,
    pub id: String,
    pub question: String,
    #[serde(default)]
    pub options: Option<Vec<NativeOption>>,
    #[serde(default)]
    pub is_other: bool,
    #[serde(default)]
    pub is_secret: bool,
}

#[derive(Clone, Default)]
pub(super) struct AnswerDraft {
    pub selected: Option<usize>,
    pub other: String,
}

#[derive(Clone, Deserialize)]
pub(crate) struct NativeInput {
    pub(super) item_id: String,
    pub(super) questions: Vec<NativeQuestion>,
    #[serde(skip)]
    pub(super) drafts: BTreeMap<String, AnswerDraft>,
}

impl std::fmt::Debug for NativeInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeInput")
            .field("item_id", &self.item_id)
            .field("question_count", &self.questions.len())
            .finish()
    }
}

impl NativeInput {
    pub fn parse(params: &Value) -> Result<Self, String> {
        let item_id = params["itemId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Missing native input item ID")?
            .to_string();
        let questions: Vec<NativeQuestion> = serde_json::from_value(params["questions"].clone())
            .map_err(|_| "Malformed native questions")?;
        let mut seen = HashSet::new();
        if questions.is_empty()
            || questions.len() > 32
            || questions.iter().any(|q| {
                q.id.is_empty()
                    || q.id.len() > 512
                    || q.question.len() > 16 * 1024
                    || q.header.len() > 512
                    || !seen.insert(q.id.as_str())
                    || q.options.as_ref().is_some_and(|opts| {
                        opts.len() > 64
                            || opts.iter().any(|o| {
                                o.label.is_empty()
                                    || o.label.len() > 2048
                                    || o.description.len() > 8192
                            })
                    })
            })
        {
            return Err("Invalid or excessive native questions".into());
        }
        Ok(Self {
            item_id,
            questions,
            drafts: BTreeMap::new(),
        })
    }
    fn answer<'a>(&'a self, q: &'a NativeQuestion) -> Option<&'a str> {
        let draft = self.drafts.get(&q.id)?;
        let options = q.options.as_deref().unwrap_or_default();
        let text = match draft.selected {
            Some(i) => options.get(i)?.label.as_str(),
            None if options.is_empty() || q.is_other => draft.other.as_str(),
            _ => return None,
        };
        if text.trim().is_empty() || text.len() > 16 * 1024 {
            return None;
        }
        Some(text)
    }
    pub fn can_submit(&self) -> bool {
        self.questions.iter().all(|q| self.answer(q).is_some())
    }
    pub fn response(&self) -> Option<Value> {
        let mut answers = serde_json::Map::new();
        for q in &self.questions {
            answers.insert(q.id.clone(), json!({"answers":[self.answer(q)?]}));
        }
        Some(json!({"answers":answers}))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct EffortChoice {
    pub reasoning_effort: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct ModelChoice {
    pub model: String,
    pub display_name: String,
    pub description: String,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub supported_reasoning_efforts: Vec<EffortChoice>,
}

pub(super) fn parse_catalog(value: &Value) -> Vec<ModelChoice> {
    let mut seen = HashSet::new();
    value["data"]
        .as_array()
        .into_iter()
        .flatten()
        .take(200)
        .filter_map(|v| serde_json::from_value::<ModelChoice>(v.clone()).ok())
        .filter(|v| !v.hidden && !v.model.is_empty() && seen.insert(v.model.clone()))
        .collect()
}

// Keep only the tail of command output; match UTF-8 boundaries during clipping.
const OUTPUT_MAX: usize = 16 * 1024;
#[derive(Default)]
pub(super) struct CommandOutput {
    raw: String,
    clipped: bool,
}
impl CommandOutput {
    pub fn append(&mut self, delta: &str) {
        self.raw.push_str(delta);
        if self.raw.len() > OUTPUT_MAX {
            let mut from = self.raw.len() - OUTPUT_MAX;
            while !self.raw.is_char_boundary(from) {
                from += 1;
            }
            self.raw.drain(..from);
            self.clipped = true;
        }
    }
    pub fn snapshot(&self) -> String {
        let mut redacted = crate::diagnostics::redact(&self.raw, &[]);
        let mut clipped = self.clipped;
        if redacted.len() > OUTPUT_MAX {
            let mut from = redacted.len() - OUTPUT_MAX;
            while !redacted.is_char_boundary(from) {
                from += 1;
            }
            redacted.drain(..from);
            clipped = true;
        }
        if clipped {
            format!("[较早输出已省略]\n{redacted}")
        } else {
            redacted
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_input_exact_ids_choices_and_secret_debug() {
        let mut input=NativeInput::parse(&json!({"itemId":"i","questions":[
            {"id":"a","header":"选项","question":"选择","options":[{"label":"A","description":"first"},{"label":"B","description":"second"}]},
            {"id":"b","header":"输入","question":"secret","isSecret":true}
        ]})).unwrap();
        assert!(input.response().is_none());
        input.drafts.insert(
            "a".into(),
            AnswerDraft {
                selected: Some(1),
                ..Default::default()
            },
        );
        input.drafts.insert(
            "b".into(),
            AnswerDraft {
                selected: None,
                other: "hidden-test-string".into(),
            },
        );
        assert_eq!(
            input.response().unwrap(),
            json!({"answers":{"a":{"answers":["B"]},"b":{"answers":["hidden-test-string"]}}})
        );
        assert!(!format!("{input:?}").contains("hidden-test-string"));
    }

    #[test]
    fn catalogue_excludes_hidden_and_keeps_native_effort_values() {
        let value = json!({"data":[{"model":"x","displayName":"X","description":"native","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"native-value","description":"d"}]},{"model":"y","displayName":"Y","description":"hidden","hidden":true}]});
        let models = parse_catalog(&value);
        assert_eq!(models.len(), 1);
        assert_eq!(
            models[0].supported_reasoning_efforts[0].reasoning_effort,
            "native-value"
        );
    }
    #[test]
    fn bounded_utf8_output() {
        let mut output = CommandOutput::default();
        output.append(&"中文".repeat(9000));
        output.append("tail");
        let result = output.snapshot();
        assert!(result.starts_with("[较早输出已省略]"));
        assert!(result.ends_with("tail"));
        assert!(result.len() < OUTPUT_MAX + 64);
    }
}

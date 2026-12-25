//! Explicit project context attachment and model-facing registry operations.
use super::{
    model::{validate_props, Area, ProjectDb, Target, GLOBAL},
    ProjectPanel,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const CONTEXT_LIMIT: usize = 32 * 1024;
pub(super) const REDACTED: &str = "[敏感值已隐藏]";

fn sensitive(key: &str) -> bool {
    let k = key.to_lowercase();
    if k.contains("密码") || k.contains("密钥") || k.contains("私钥") || k.contains("令牌")
    {
        return true;
    }
    let k: String = k.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    [
        "password",
        "passwd",
        "passphrase",
        "privatekey",
        "apikey",
        "clientsecret",
        "accesskeysecret",
        "authorization",
        "accesstoken",
        "refreshtoken",
        "authtoken",
        "bearertoken",
        "secret",
        "token",
    ]
    .iter()
    .any(|suffix| k.ends_with(suffix))
}
fn ai_value<'a>(key: &str, value: &'a str) -> &'a str {
    if sensitive(key) {
        REDACTED
    } else {
        value
    }
}
/// The selected project context is an explicit attachment, not an automatic
/// upload. Secrets identifiable from their key names are masked before AI use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectExcerpt {
    pub id: u64,
    pub title: String,
    pub path: String,
    pub text: String,
}
fn append_bounded(out: &mut String, s: &str) -> bool {
    if out.len() + s.len() <= CONTEXT_LIMIT - 100 {
        out.push_str(s);
        return true;
    }
    let mut end = (CONTEXT_LIMIT - 100).saturating_sub(out.len()).min(s.len());
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&s[..end]);
    out.push_str("\n[内容已截断；可分节点读取]\n");
    false
}
fn bounded_path(path: &str) -> String {
    let max = 4096;
    if path.len() <= max {
        return path.to_owned();
    }
    let mut end = max - 3;
    while !path.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &path[..end])
}
pub(super) fn excerpt(db: &ProjectDb, id: u64) -> Option<ProjectExcerpt> {
    let target = Target::project(id);
    if !db.exists(target) {
        return None;
    }
    let path = db.path(target);
    let mut text = String::new();
    let title = db.title(target).to_owned();
    if !append_bounded(&mut text,&format!("项目节点 #{}：{}\n继承顺序：当前节点 > 最近上级 > 已手动引用的公共配置。未引用公共键不生效。\n明显的密码、密钥、令牌字段值已遮蔽。\n",id,path)){
        return Some(ProjectExcerpt{id,title,path:bounded_path(&path),text});
    }
    'nodes: for node_id in db.descendants(target) {
        let t = Target::project(node_id);
        if !append_bounded(&mut text, &format!("\n[{}] #{}\n", db.path(t), node_id)) {
            break;
        }
        for p in db.effective(t, true) {
            let source = if p.source == node_id {
                "当前节点".into()
            } else if p.source == GLOBAL {
                "公共配置（手动引用）".into()
            } else {
                db.path(Target::project(p.source))
            };
            if !append_bounded(
                &mut text,
                &format!(
                    "{} = {} （来源：{}）\n",
                    p.key,
                    ai_value(&p.key, &p.value),
                    source
                ),
            ) {
                break 'nodes;
            }
        }
    }
    Some(ProjectExcerpt {
        id,
        title,
        path: bounded_path(&path),
        text,
    })
}
impl ProjectPanel {
    pub fn agent_list(&mut self, query: &str) -> Result<Value, String> {
        if self.load_failed || !self.flush() {
            return Err("项目尚未成功保存或无法读取。".into());
        }
        let query = query.trim().to_lowercase();
        let mut items = vec![];
        let mut total = 0;
        let mut budget = CONTEXT_LIMIT;
        let mut targets = vec![Target::project(GLOBAL)];
        targets.extend(self.db.projects.iter().map(|n| Target::project(n.id)));
        for t in targets {
            let path = self.db.path(t);
            let name = self.db.title(t);
            if !query.is_empty() && !path.to_lowercase().contains(&query) {
                continue;
            }
            total += 1;
            let item = json!({"id":t.id,"title":name,"path":path,"parent":self.db.node(t).and_then(|n|n.parent)});
            let bytes = item.to_string().len();
            if items.len() < 200 && bytes <= budget {
                items.push(item);
                budget -= bytes;
            }
        }
        Ok(json!({"total":total,"truncated":items.len()<total,"projects":items}))
    }
    pub fn agent_read(&mut self, id: u64) -> Result<Value, String> {
        if self.load_failed || !self.flush() {
            return Err("项目尚未成功保存或无法读取。".into());
        }
        let t = Target::project(id);
        if !self.db.exists(t) {
            return Err("项目节点不存在。".into());
        }
        let mut budget = CONTEXT_LIMIT;
        let mut properties = Vec::new();
        let mut children = Vec::new();
        let mut truncated = false;
        for p in self.db.effective(t, true) {
            let source = if p.source == id {
                "当前节点".into()
            } else if p.source == GLOBAL {
                "公共配置（手动引用）".into()
            } else {
                self.db.path(Target::project(p.source))
            };
            let item = json!({"key":p.key,"value":ai_value(&p.key,&p.value),"source":source,"source_id":p.source,"inherited":p.source!=id,"public_reference":id!=GLOBAL&&p.source==GLOBAL,"redacted":sensitive(&p.key)});
            let cost = item.to_string().len();
            if cost > budget {
                truncated = true;
                break;
            }
            budget -= cost;
            properties.push(item);
        }
        if id != GLOBAL {
            for n in self.db.projects.iter().filter(|n| n.parent == Some(id)) {
                let item = json!({"id":n.id,"title":n.name});
                let cost = item.to_string().len();
                if cost > budget || children.len() >= 200 {
                    truncated = true;
                    break;
                }
                budget -= cost;
                children.push(item);
            }
        }
        let mut public_keys = Vec::new();
        if let Some(keys) = self.db.direct_public_keys(t) {
            for key in keys {
                let cost = json!(key).to_string().len() + 1;
                if cost > budget {
                    truncated = true;
                    break;
                }
                budget -= cost;
                public_keys.push(key);
            }
        }
        Ok(
            json!({"id":id,"title":self.db.title(t),"path":bounded_path(&self.db.path(t)),"properties":properties,"children":children,"public_config_mode":"manual","direct_public_keys":public_keys,"redaction":"明显的密码、密钥、令牌字段值已遮蔽","truncated":truncated}),
        )
    }
    pub fn agent_write(
        &mut self,
        id: Option<u64>,
        parent: Option<u64>,
        title: Option<String>,
        properties: Option<BTreeMap<String, String>>,
    ) -> Result<Value, String> {
        if self.load_failed || self.dialog.is_some() || !self.flush() {
            return Err("请先完成项目编辑。".into());
        }
        let mut next = self.db.clone();
        let props = properties.unwrap_or_default();
        if props.len() > 200 {
            return Err("单次修改最多 200 个键。".into());
        }
        validate_props(&props)?;
        if props.iter().any(|(k, v)| sensitive(k) && v == REDACTED) {
            return Err("不能以脱敏占位符替换密钥值。".into());
        }
        let id = if let Some(id) = id {
            if parent.is_some() {
                return Err("修改已有节点不支持移动上级。".into());
            }
            let t = Target::project(id);
            if let Some(name) = title {
                next.rename(t, &name)?;
            }
            next.props_mut(t)?.extend(props);
            id
        } else {
            next.add(
                Area::Projects,
                parent,
                &title.ok_or("创建节点需要名称。")?,
                props,
            )?
        };
        self.commit(next)?;
        self.draft = None;
        Ok(
            json!({"id":id,"title":self.db.title(Target::project(id)),"path":bounded_path(&self.db.path(Target::project(id))),"saved":true}),
        )
    }
}

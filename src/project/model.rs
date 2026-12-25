//! Project registry domain model and tree operations; independent of UI, disk, and AI.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(super) const GLOBAL: u64 = 0;
const MAX_NODES: usize = 10_000;
const MAX_DEPTH: usize = 128;
const MAX_TITLE: usize = 200;
const MAX_KEY: usize = 256;
const MAX_VALUE: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) id: u64,
    pub(super) parent: Option<u64>,
    pub(super) name: String,
    #[serde(default)]
    pub(super) properties: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Template {
    pub(super) id: u64, // the template's root node id
    pub(super) nodes: Vec<Node>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct ProjectDb {
    pub(super) schema_version: u32,
    pub(super) next_id: u64,
    pub(super) global: BTreeMap<String, String>,
    pub(super) projects: Vec<Node>,
    // Legacy v1.4.0 template data is retained on disk, never displayed or modified.
    pub(super) templates: Vec<Template>,
    pub(super) selected: u64,
    pub(super) expanded: BTreeSet<u64>,
}
impl Default for ProjectDb {
    fn default() -> Self {
        Self {
            schema_version: 1,
            next_id: 1,
            global: BTreeMap::new(),
            projects: vec![],
            templates: vec![],
            selected: GLOBAL,
            expanded: BTreeSet::new(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(dead_code)] // Preserve legacy template-address types for old data validation.
pub(super) enum Area {
    Projects,
    Template(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct Target {
    pub(super) area: Area,
    pub(super) id: u64,
}
impl Target {
    pub(super) fn project(id: u64) -> Self {
        Self {
            area: Area::Projects,
            id,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Effective {
    pub(super) key: String,
    pub(super) value: String,
    pub(super) source: u64,
}
fn valid_name(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > MAX_TITLE || s.contains(['\0', '\r', '\n']) {
        return Err("请输入有效名称（1–200 个字符，不含换行）。".into());
    }
    Ok(s.to_owned())
}
fn valid_key(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > MAX_KEY || s.contains(['\0', '\r', '\n']) {
        return Err("请输入有效键名（1–256 个字符，不含换行）。".into());
    }
    Ok(s.to_owned())
}
fn valid_value(s: &str) -> Result<(), String> {
    if s.len() > MAX_VALUE || s.contains('\0') {
        Err("值不能超过 64 KB 或包含空字符。".into())
    } else {
        Ok(())
    }
}
pub(super) fn validate_props(props: &BTreeMap<String, String>) -> Result<(), String> {
    for (k, v) in props {
        if valid_key(k)? != *k {
            return Err("键名不能有首尾空格。".into());
        }
        valid_value(v)?;
    }
    Ok(())
}
impl ProjectDb {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 || self.next_id == 0 || self.node_count() > MAX_NODES {
            return Err("项目文件版本、ID 或节点数量异常，请保留原文件。".into());
        }
        validate_props(&self.global)?;
        let mut ids = HashSet::new();
        let mut groups: Vec<(&[Node], Option<u64>)> = vec![(&self.projects, None)];
        groups.extend(
            self.templates
                .iter()
                .map(|t| (t.nodes.as_slice(), Some(t.id))),
        );
        let mut template_names = HashSet::new();
        for (nodes, template) in groups {
            let map: HashMap<_, _> = nodes.iter().map(|n| (n.id, n)).collect();
            let mut siblings = HashSet::new();
            if let Some(id) = template {
                let Some(root) = map.get(&id) else {
                    return Err("模板根节点缺失。".into());
                };
                if root.parent.is_some()
                    || nodes.iter().filter(|n| n.parent.is_none()).count() != 1
                    || !template_names.insert(root.name.as_str())
                {
                    return Err("模板结构或名称无效。".into());
                }
            }
            for n in nodes {
                if n.id == GLOBAL
                    || n.id >= self.next_id
                    || !ids.insert(n.id)
                    || valid_name(&n.name)? != n.name
                    || !siblings.insert((n.parent, n.name.as_str()))
                {
                    return Err("节点 ID 或同级名称无效。".into());
                }
                validate_props(&n.properties)?;
                // The flat representation avoids recursive deserialization and
                // allows explicit checks for cycles and excessively deep trees.
                let mut at = n.parent;
                let mut depth = 1;
                while let Some(id) = at {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err("节点层级超过限制或包含循环。".into());
                    }
                    at = map.get(&id).ok_or("节点上级不存在。")?.parent;
                }
            }
        }
        Ok(())
    }
    fn node_count(&self) -> usize {
        self.projects.len() + self.templates.iter().map(|t| t.nodes.len()).sum::<usize>()
    }
    pub(super) fn nodes(&self, area: Area) -> &[Node] {
        match area {
            Area::Projects => &self.projects,
            Area::Template(id) => self
                .templates
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.nodes.as_slice())
                .unwrap_or(&[]),
        }
    }
    fn nodes_mut(&mut self, area: Area) -> Result<&mut Vec<Node>, String> {
        match area {
            Area::Projects => Ok(&mut self.projects),
            Area::Template(id) => self
                .templates
                .iter_mut()
                .find(|t| t.id == id)
                .map(|t| &mut t.nodes)
                .ok_or("模板不存在。".into()),
        }
    }
    pub(super) fn node(&self, target: Target) -> Option<&Node> {
        self.nodes(target.area).iter().find(|n| n.id == target.id)
    }
    pub(super) fn is_global(target: Target) -> bool {
        target == Target::project(GLOBAL)
    }
    pub(super) fn exists(&self, target: Target) -> bool {
        Self::is_global(target) || self.node(target).is_some()
    }
    pub(super) fn props(&self, target: Target) -> Option<&BTreeMap<String, String>> {
        if Self::is_global(target) {
            Some(&self.global)
        } else {
            self.node(target).map(|n| &n.properties)
        }
    }
    pub(super) fn props_mut(
        &mut self,
        target: Target,
    ) -> Result<&mut BTreeMap<String, String>, String> {
        if Self::is_global(target) {
            return Ok(&mut self.global);
        }
        self.nodes_mut(target.area)?
            .iter_mut()
            .find(|n| n.id == target.id)
            .map(|n| &mut n.properties)
            .ok_or("节点不存在。".into())
    }
    pub(super) fn title(&self, target: Target) -> &str {
        if Self::is_global(target) {
            "公共配置"
        } else {
            self.node(target)
                .map(|n| n.name.as_str())
                .unwrap_or("未找到节点")
        }
    }
    fn depth(&self, target: Target) -> usize {
        let mut depth = 0;
        let mut id = Some(target.id);
        while let Some(i) = id {
            let Some(n) = self.node(Target {
                area: target.area,
                id: i,
            }) else {
                break;
            };
            depth += 1;
            id = n.parent;
            if depth >= MAX_DEPTH {
                break;
            }
        }
        depth
    }
    pub(super) fn path(&self, target: Target) -> String {
        if Self::is_global(target) {
            return "公共配置".into();
        }
        let mut names = vec![];
        let mut id = Some(target.id);
        while let Some(i) = id {
            let Some(n) = self.node(Target {
                area: target.area,
                id: i,
            }) else {
                break;
            };
            names.push(n.name.as_str());
            id = n.parent;
            if names.len() >= MAX_DEPTH {
                break;
            }
        }
        names.reverse();
        names.join(" / ")
    }
    pub(super) fn alloc(&mut self) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or("项目 ID 上限。")?;
        Ok(id)
    }
    fn unique(&self, area: Area, parent: Option<u64>, name: &str, exclude: Option<u64>) -> bool {
        !self
            .nodes(area)
            .iter()
            .any(|n| n.parent == parent && n.name == name && Some(n.id) != exclude)
    }
    pub(super) fn add(
        &mut self,
        area: Area,
        parent: Option<u64>,
        name: &str,
        props: BTreeMap<String, String>,
    ) -> Result<u64, String> {
        let name = valid_name(name)?;
        validate_props(&props)?;
        if self.node_count() >= MAX_NODES {
            return Err("节点数量已达上限。".into());
        }
        if let Some(parent) = parent {
            let t = Target { area, id: parent };
            if self.node(t).is_none() {
                return Err("上级节点不存在。".into());
            }
            if self.depth(t) >= MAX_DEPTH {
                return Err("节点层级已达上限。".into());
            }
        } else if area != Area::Projects {
            return Err("模板只能有一个根节点。".into());
        }
        if !self.unique(area, parent, &name, None) {
            return Err("同级节点已经存在这个名称。".into());
        }
        let id = self.alloc()?;
        self.nodes_mut(area)?.push(Node {
            id,
            parent,
            name,
            properties: props,
        });
        if area == Area::Projects {
            self.selected = id;
            if let Some(p) = parent {
                self.expanded.insert(p);
            }
        }
        Ok(id)
    }
    pub(super) fn rename(&mut self, target: Target, name: &str) -> Result<(), String> {
        let name = valid_name(name)?;
        let n = self.node(target).ok_or("不能重命名公共配置或缺失节点。")?;
        if !self.unique(target.area, n.parent, &name, Some(target.id)) {
            return Err("同级节点已经存在这个名称。".into());
        }
        self.nodes_mut(target.area)?
            .iter_mut()
            .find(|n| n.id == target.id)
            .unwrap()
            .name = name;
        Ok(())
    }
    pub(super) fn descendants(&self, target: Target) -> Vec<u64> {
        if Self::is_global(target) {
            return vec![GLOBAL];
        }
        let nodes = self.nodes(target.area);
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        for n in nodes {
            if let Some(p) = n.parent {
                children.entry(p).or_default().push(n.id);
            }
        }
        let mut result = Vec::new();
        let mut stack = vec![target.id];
        while let Some(id) = stack.pop() {
            result.push(id);
            if let Some(list) = children.get(&id) {
                stack.extend(list.iter().rev().copied());
            }
        }
        result
    }
    pub(super) fn delete(&mut self, target: Target) -> Result<(), String> {
        let parent = self
            .node(target)
            .ok_or("不能删除公共配置或缺失节点。")?
            .parent;
        if matches!(target.area,Area::Template(id) if id==target.id) {
            return Err("请通过模板管理删除整个模板。".into());
        }
        let ids: HashSet<_> = self.descendants(target).into_iter().collect();
        self.nodes_mut(target.area)?
            .retain(|n| !ids.contains(&n.id));
        if target.area == Area::Projects {
            if ids.contains(&self.selected) {
                self.selected = parent.unwrap_or(GLOBAL);
            }
            self.expanded.retain(|id| !ids.contains(id));
        }
        Ok(())
    }
    pub(super) fn effective(&self, target: Target, inherited: bool) -> Vec<Effective> {
        let mut all: BTreeMap<String, Effective> = BTreeMap::new();
        let Some(props) = self.props(target) else {
            return vec![];
        };
        for (k, v) in props {
            all.insert(
                k.clone(),
                Effective {
                    key: k.clone(),
                    value: v.clone(),
                    source: target.id,
                },
            );
        }
        if inherited && !Self::is_global(target) {
            let mut at = self.node(target).and_then(|n| n.parent);
            let mut depth = 0;
            while let Some(id) = at {
                let Some(n) = self.node(Target {
                    area: target.area,
                    id,
                }) else {
                    break;
                };
                for (k, v) in &n.properties {
                    all.entry(k.clone()).or_insert_with(|| Effective {
                        key: k.clone(),
                        value: v.clone(),
                        source: id,
                    });
                }
                at = n.parent;
                depth += 1;
                if depth >= MAX_DEPTH {
                    break;
                }
            }
            if target.area == Area::Projects {
                for (k, v) in &self.global {
                    all.entry(k.clone()).or_insert_with(|| Effective {
                        key: k.clone(),
                        value: v.clone(),
                        source: GLOBAL,
                    });
                }
            }
        }
        all.into_values().collect()
    }
    pub(super) fn override_key(&mut self, target: Target, key: &str) -> Result<(), String> {
        let e = self
            .effective(target, true)
            .into_iter()
            .find(|p| p.key == key && p.source != target.id)
            .ok_or("没有可覆盖的继承属性。")?;
        self.props_mut(target)?.insert(e.key, e.value);
        Ok(())
    }
    pub(super) fn set_prop(
        &mut self,
        target: Target,
        old: Option<&str>,
        key: &str,
        value: &str,
    ) -> Result<(String, String), String> {
        let key = valid_key(key)?;
        valid_value(value)?;
        let props = self.props_mut(target)?;
        if Some(key.as_str()) != old && props.contains_key(&key) {
            return Err("当前节点已经存在这个键。".into());
        }
        if let Some(old) = old {
            if old != key {
                props.remove(old);
            }
        }
        props.insert(key.clone(), value.to_owned());
        Ok((key, value.to_owned()))
    }
    /// A copy is a detached in-memory snapshot, not a reference to the source
    /// or a system clipboard entry. Secret-bearing local values stay local.
    pub(super) fn copy_subtree(&self, source: Target) -> Result<ProjectClip, String> {
        if source.area != Area::Projects || !self.exists(source) {
            return Err("请选择有效项目节点。".into());
        }
        if Self::is_global(source) {
            return Ok(ProjectClip {
                nodes: vec![Node {
                    id: GLOBAL,
                    parent: None,
                    name: "公共配置 - 副本".into(),
                    properties: self.global.clone(),
                }],
            });
        }
        let mut nodes: Vec<_> = self
            .descendants(source)
            .into_iter()
            .filter_map(|id| self.node(Target::project(id)).cloned())
            .collect();
        nodes.first_mut().ok_or("找不到复制节点。")?.parent = None;
        Ok(ProjectClip { nodes })
    }
    pub(super) fn paste_subtree(
        &mut self,
        clip: &ProjectClip,
        parent: Option<u64>,
    ) -> Result<u64, String> {
        let root = clip.nodes.first().ok_or("没有已复制的节点。")?;
        if self.node_count() + clip.nodes.len() > MAX_NODES {
            return Err("节点数量已达上限。".into());
        }
        let base_depth = if let Some(parent) = parent {
            let target = Target::project(parent);
            if self.node(target).is_none() {
                return Err("粘贴位置不存在。".into());
            }
            self.depth(target)
        } else {
            0
        };
        let mut remap: HashMap<u64, (u64, usize)> = HashMap::new();
        let mut cloned = Vec::with_capacity(clip.nodes.len());
        let mut root_name = root.name.clone();
        if !self.unique(Area::Projects, parent, &root_name, None) {
            let mut seq = 1;
            loop {
                let suffix = if seq == 1 {
                    " - 副本".to_owned()
                } else {
                    format!(" - 副本 {seq}")
                };
                let base: String = root
                    .name
                    .chars()
                    .take(MAX_TITLE.saturating_sub(suffix.chars().count()))
                    .collect();
                root_name = format!("{base}{suffix}");
                if self.unique(Area::Projects, parent, &root_name, None) {
                    break;
                }
                seq += 1;
            }
        }
        for (idx, original) in clip.nodes.iter().enumerate() {
            let (new_parent, depth) = if idx == 0 {
                (parent, base_depth + 1)
            } else {
                let (id, depth) = original
                    .parent
                    .and_then(|p| remap.get(&p).copied())
                    .ok_or("复制节点的上级无效。")?;
                (Some(id), depth + 1)
            };
            if depth > MAX_DEPTH {
                return Err("粘贴后节点层级超过限制。".into());
            }
            let id = self.alloc()?;
            remap.insert(original.id, (id, depth));
            cloned.push(Node {
                id,
                parent: new_parent,
                name: if idx == 0 {
                    root_name.clone()
                } else {
                    original.name.clone()
                },
                properties: original.properties.clone(),
            });
        }
        let new_root = cloned[0].id;
        if let Some(parent) = parent {
            self.expanded.insert(parent);
        }
        if cloned.len() > 1 {
            self.expanded.insert(new_root);
        }
        self.projects.extend(cloned);
        self.selected = new_root;
        Ok(new_root)
    }
    pub(super) fn create_project(&mut self, name: &str) -> Result<u64, String> {
        self.add(Area::Projects, None, name, BTreeMap::new())
    }
}

#[derive(Clone, Debug)]
pub(super) struct ProjectClip {
    pub(super) nodes: Vec<Node>,
}

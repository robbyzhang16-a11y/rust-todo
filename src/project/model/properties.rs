//! Effective project properties and explicit live public configuration references.
use super::{valid_key, valid_value, Area, Effective, ProjectDb, Target, GLOBAL, MAX_DEPTH};
use std::collections::{BTreeMap, BTreeSet};

impl ProjectDb {
    /// Explicit selections belong to a node, not to its local property map.
    /// Descendants may inherit their ancestor's selections, but unrelated
    /// projects never acquire a public key automatically.
    pub(in crate::project) fn direct_public_keys(
        &self,
        target: Target,
    ) -> Option<&BTreeSet<String>> {
        if target.area != Area::Projects || Self::is_global(target) {
            return None;
        }
        self.node(target).map(|n| &n.public_keys)
    }

    pub(in crate::project) fn inherited_public_keys(&self, target: Target) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        if target.area != Area::Projects || Self::is_global(target) {
            return keys;
        }
        let mut at = self.node(target).and_then(|n| n.parent);
        let mut depth = 0;
        while let Some(id) = at {
            let Some(node) = self.node(Target::project(id)) else {
                break;
            };
            keys.extend(
                node.public_keys
                    .iter()
                    .filter(|key| self.global.contains_key(*key))
                    .cloned(),
            );
            at = node.parent;
            depth += 1;
            if depth >= MAX_DEPTH {
                break;
            }
        }
        keys
    }

    pub(in crate::project) fn referenced_public_keys(&self, target: Target) -> BTreeSet<String> {
        let mut keys = self.inherited_public_keys(target);
        if let Some(direct) = self.direct_public_keys(target) {
            keys.extend(
                direct
                    .iter()
                    .filter(|key| self.global.contains_key(*key))
                    .cloned(),
            );
        }
        keys
    }

    pub(in crate::project) fn set_public_reference(
        &mut self,
        target: Target,
        key: &str,
        selected: bool,
    ) -> Result<(), String> {
        if target.area != Area::Projects || Self::is_global(target) {
            return Err("请选择要引用公共配置的项目节点。".into());
        }
        if selected && !self.global.contains_key(key) {
            return Err("公共配置键不存在。".into());
        }
        let node = self
            .projects
            .iter_mut()
            .find(|n| n.id == target.id)
            .ok_or("节点不存在。")?;
        if selected {
            node.public_keys.insert(key.to_owned());
        } else {
            node.public_keys.remove(key);
        }
        Ok(())
    }

    pub(in crate::project) fn effective(&self, target: Target, inherited: bool) -> Vec<Effective> {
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
            // Public values are a live, opt-in fallback, after all local
            // and inherited local properties have resolved.
            for k in self.referenced_public_keys(target) {
                if let Some(v) = self.global.get(&k) {
                    all.entry(k.clone()).or_insert_with(|| Effective {
                        key: k,
                        value: v.clone(),
                        source: GLOBAL,
                    });
                }
            }
        }
        all.into_values().collect()
    }
    pub(in crate::project) fn override_key(
        &mut self,
        target: Target,
        key: &str,
    ) -> Result<(), String> {
        let e = self
            .effective(target, true)
            .into_iter()
            .find(|p| p.key == key && p.source != target.id)
            .ok_or("没有可覆盖的继承属性。")?;
        self.props_mut(target)?.insert(e.key, e.value);
        Ok(())
    }
    pub(in crate::project) fn set_prop(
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
        // Global key renames preserve live links; values are never materialized
        // into local property maps.
        if Self::is_global(target) {
            if let Some(old) = old.filter(|old| *old != key) {
                for node in &mut self.projects {
                    if node.public_keys.remove(old) {
                        node.public_keys.insert(key.clone());
                    }
                }
            }
        }
        Ok((key, value.to_owned()))
    }
    pub(in crate::project) fn delete_prop(
        &mut self,
        target: Target,
        key: &str,
    ) -> Result<(), String> {
        self.props_mut(target)?.remove(key);
        if Self::is_global(target) {
            // Removing a public key also unlinks it so a new, unrelated key
            // with the same name does not unexpectedly apply in old projects.
            for node in &mut self.projects {
                node.public_keys.remove(key);
            }
        }
        Ok(())
    }
}

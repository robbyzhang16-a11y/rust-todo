//! Locate and read bounded, enabled local SKILL.md bundles without executing them.
use super::output::clipped;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_SKILLS: usize = 128;
const SKILL_LIMIT: usize = 64 * 1024;

#[derive(Clone)]
pub(super) struct Skill {
    pub(super) name: String,
    pub(super) description: String,
    path: PathBuf,
    root: PathBuf,
}
fn read_skill(path: &Path, root: &Path) -> Result<String, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Skill 文件不可读")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > SKILL_LIMIT as u64 {
        return Err("Skill 文件缺失、过大或为符号链接".into());
    }
    let canonical = path.canonicalize().map_err(|_| "Skill 路径不可读")?;
    if !canonical.starts_with(root) {
        return Err("Skill 路径不在配置目录内".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(canonical)
        .map_err(|_| "Skill 文件不可读")?
        .take((SKILL_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Skill 文件不可读")?;
    if bytes.len() > SKILL_LIMIT {
        return Err("Skill 文件过大".into());
    }
    let text = String::from_utf8(bytes).map_err(|_| "Skill 文件不是 UTF-8 文本")?;
    Ok(text.trim_start_matches('\u{feff}').into())
}
fn frontmatter(text: &str, fallback: &str) -> (String, String) {
    let mut name = fallback.to_owned();
    let mut description = String::new();
    let mut lines = text.lines();
    if lines.next().is_some_and(|l| l.trim() == "---") {
        let mut desc_cont = false;
        for line in lines.take(100) {
            if line.trim() == "---" {
                break;
            }
            if desc_cont && line.starts_with([' ', '\t']) {
                description.push(' ');
                description.push_str(line.trim());
                continue;
            }
            desc_cont = false;
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim().trim_matches(['"', '\'']);
            match key.trim() {
                "name" if !value.is_empty() => name = value.chars().take(96).collect(),
                "description" => {
                    if value.starts_with(['>', '|']) {
                        desc_cont = true;
                    } else {
                        description = value.to_owned();
                    }
                }
                _ => {}
            }
        }
    }
    (name, clipped(&description, 1500))
}
pub(super) fn skill_catalog(dirs: &[String], disabled: &[PathBuf]) -> BTreeMap<String, Skill> {
    let mut result = BTreeMap::new();
    let mut files_seen = HashSet::<PathBuf>::new();
    let mut inspected = 0usize;
    for dir in dirs {
        let Ok(root) = PathBuf::from(dir).canonicalize() else {
            continue;
        };
        if !root.is_dir() {
            continue;
        }
        let mut stack = vec![(root.clone(), 0)];
        while let Some((path, depth)) = stack.pop() {
            if result.len() >= MAX_SKILLS || inspected >= 2000 {
                return result;
            }
            inspected += 1;
            let actual = path.canonicalize().unwrap_or_else(|_| path.clone());
            if disabled.iter().any(|d| actual.starts_with(d)) {
                continue;
            }
            let candidate = path.join("SKILL.md");
            if candidate.exists() && files_seen.insert(candidate.clone()) {
                if let Ok(text) = read_skill(&candidate, &root) {
                    let fallback = path.file_name().and_then(|s| s.to_str()).unwrap_or("skill");
                    let (name, description) = frontmatter(&text, fallback);
                    let mut id = name.clone();
                    let mut seq = 2;
                    while result.contains_key(&id) {
                        id = format!("{name}#{seq}");
                        seq += 1;
                    }
                    result.insert(
                        id,
                        Skill {
                            name,
                            description,
                            path: candidate,
                            root: root.clone(),
                        },
                    );
                }
            }
            if depth < 3 {
                if let Ok(entries) = fs::read_dir(path) {
                    let mut children = entries
                        .take(256)
                        .filter_map(Result::ok)
                        .filter(|e| {
                            !e.file_name().to_string_lossy().starts_with('.')
                                && e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink())
                        })
                        .map(|e| e.path())
                        .collect::<Vec<_>>();
                    children.sort_by(|a, b| b.cmp(a));
                    stack.extend(children.into_iter().map(|c| (c, depth + 1)));
                }
            }
        }
    }
    result
}

impl Skill {
    pub(super) fn read(&self) -> Result<String, String> {
        read_skill(&self.path, &self.root)
    }
}

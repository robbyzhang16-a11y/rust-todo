//! User-level Codex configuration loading and validation (read-only).
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_SERVERS: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Transport {
    #[default]
    Stdio,
    Http,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Server {
    pub(super) name: String,
    pub(super) enabled: bool,
    pub(super) transport: Transport,
    pub(super) command: String,
    pub(super) args: Vec<String>,
    pub(super) env_names: Vec<String>,
    pub(super) env: BTreeMap<String, String>,
    pub(super) cwd: Option<PathBuf>,
    pub(super) url: String,
    pub(super) bearer_token_env: String,
    pub(super) http_headers: BTreeMap<String, String>,
    pub(super) env_http_headers: BTreeMap<String, String>,
    pub(super) enabled_tools: Option<Vec<String>>,
    pub(super) disabled_tools: Vec<String>,
    pub(super) startup_timeout: Option<Duration>,
    pub(super) tool_timeout: Option<Duration>,
    pub(super) issue: Option<String>,
}
impl Server {
    pub(super) fn allows_tool(&self, name: &str) -> bool {
        self.enabled_tools
            .as_ref()
            .is_none_or(|l| l.iter().any(|s| s == name))
            && !self.disabled_tools.iter().any(|s| s == name)
    }
}
#[derive(Clone, Default)]
pub(super) struct ExtensionSettings {
    pub(super) servers: Vec<Server>,
    pub(super) skill_dirs: Vec<String>,
    pub(super) disabled_skills: Vec<PathBuf>,
    pub(super) source: Option<PathBuf>,
    pub(super) warnings: Vec<String>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct CodexServer {
    enabled: Option<bool>,
    command: Option<String>,
    args: Vec<String>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    env_vars: Vec<CodexEnvVar>,
    url: Option<String>,
    bearer_token_env_var: Option<String>,
    http_headers: BTreeMap<String, String>,
    env_http_headers: BTreeMap<String, String>,
    enabled_tools: Option<Vec<String>>,
    disabled_tools: Vec<String>,
    startup_timeout_sec: Option<f64>,
    startup_timeout_ms: Option<f64>,
    tool_timeout_sec: Option<f64>,
    experimental_environment: Option<String>,
    http_headers_helper: Option<String>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum CodexEnvVar {
    Name(String),
    Source {
        name: String,
        source: Option<String>,
    },
}
#[derive(Deserialize)]
struct CodexSkillConfig {
    path: String,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
}
fn enabled_by_default() -> bool {
    true
}

fn resolve_user_path(raw: &str, home: &Path, base: &Path) -> PathBuf {
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return home.join(rest);
    }
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        base.join(p)
    }
}
fn duration_from_secs(value: Option<f64>, min: f64, max: f64) -> Option<Duration> {
    value
        .filter(|v| v.is_finite() && *v > 0.)
        .map(|v| Duration::from_secs_f64(v.clamp(min, max)))
}
fn find_codex_home() -> Option<(PathBuf, PathBuf)> {
    #[cfg(test)]
    {
        None
    } // Never load machine configuration from generic integration tests.
    #[cfg(not(test))]
    {
        let home = if cfg!(windows) {
            std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
        } else {
            std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        }
        .map(PathBuf::from)?;
        let codex_home = std::env::var_os("CODEX_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        Some((home, codex_home))
    }
}
fn valid_env_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}
fn valid_server_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c == '-' || c == '_' || c.is_ascii_alphanumeric())
}
pub(super) fn loopback(url: &url::Url) -> bool {
    url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    })
}
pub(super) fn http_url(s: &str, has_token: bool) -> Result<url::Url, String> {
    let u = url::Url::parse(s.trim()).map_err(|_| "MCP HTTP 地址无效")?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host_str().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.query().is_some()
        || u.fragment().is_some()
    {
        return Err("请输入不含凭证、查询参数或片段的 HTTP/HTTPS MCP 地址".into());
    }
    if has_token && !loopback(&u) && u.scheme() != "https" {
        return Err("非本机 MCP 服务使用认证信息时必须使用 HTTPS".into());
    }
    Ok(u)
}
impl ExtensionSettings {
    pub(super) fn load(_dir: &Path) -> Result<Self, String> {
        let Some((home, codex_home)) = find_codex_home() else {
            return Ok(Self::default());
        };
        Self::load_at(&home, &codex_home)
    }
    pub(super) fn load_at(home: &Path, codex_home: &Path) -> Result<Self, String> {
        // Only user-level config. Project overrides require a trusted project
        // context in Codex, which this personal Todo app does not have.
        let path = codex_home.join("config.toml");
        let mut result = Self {
            source: Some(path.clone()),
            skill_dirs: vec![
                home.join(".agents/skills").to_string_lossy().into_owned(),
                codex_home.join("skills").to_string_lossy().into_owned(),
            ],
            ..Self::default()
        };
        let root = match fs::File::open(&path) {
            Ok(f) => {
                let mut bytes = Vec::new();
                f.take(1024 * 1024 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "无法读取 Codex config.toml")?;
                if bytes.len() > 1024 * 1024 {
                    return Err("Codex config.toml 过大".into());
                }
                let content =
                    String::from_utf8(bytes).map_err(|_| "Codex config.toml 不是 UTF-8")?;
                toml::from_str::<toml::Value>(content.trim_start_matches('\u{feff}'))
                    .map_err(|_| "Codex config.toml 格式错误")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                result
                    .warnings
                    .push("未找到 Codex config.toml；仍可使用已安装的个人 Skill。".into());
                return Ok(result);
            }
            Err(_) => return Err("无法读取 Codex config.toml".into()),
        };
        if let Some(servers) = root.get("mcp_servers").and_then(toml::Value::as_table) {
            let mut names = HashSet::new();
            if servers.len() > MAX_SERVERS {
                result.warnings.push(format!(
                    "MCP 服务数量超过上限 {MAX_SERVERS}，仅加载前 {MAX_SERVERS} 项。"
                ));
            }
            for (name, raw) in servers.iter().take(MAX_SERVERS) {
                if !valid_server_name(name) || !names.insert(name.to_ascii_lowercase()) {
                    continue;
                }
                let Ok(c) = raw.clone().try_into::<CodexServer>() else {
                    result.servers.push(Server {
                        name: name.clone(),
                        issue: Some("配置格式不受支持".into()),
                        ..Server::default()
                    });
                    continue;
                };
                let mut issue = None;
                let transport = if c.url.is_some() {
                    Transport::Http
                } else {
                    Transport::Stdio
                };
                if c.experimental_environment
                    .as_deref()
                    .is_some_and(|s| s != "local")
                {
                    issue = Some("远程 stdio 执行环境需由 Codex 管理".into());
                }
                if c.command.is_some() == c.url.is_some() {
                    issue = Some("必须且只能配置命令或 HTTP 地址".into());
                }
                if c.http_headers_helper.is_some() {
                    issue = Some("动态 HTTP 认证辅助命令需由 Codex 管理".into());
                }
                if c.args.len() > 100 || c.args.iter().any(|s| s.len() > 8192 || s.contains('\0')) {
                    issue = Some("命令参数无效".into());
                }
                let mut env_names = vec![];
                for env in c.env_vars {
                    match env {
                        CodexEnvVar::Name(name) => env_names.push(name),
                        CodexEnvVar::Source { name, source }
                            if source.as_deref().is_none_or(|s| s == "local") =>
                        {
                            env_names.push(name)
                        }
                        _ => issue = Some("远程环境变量需由 Codex 管理".into()),
                    }
                }
                if env_names
                    .iter()
                    .chain(c.env.keys())
                    .any(|s| !valid_env_name(s))
                    || c.env_http_headers.values().any(|s| !valid_env_name(s))
                    || c.bearer_token_env_var
                        .as_deref()
                        .is_some_and(|s| !valid_env_name(s))
                {
                    issue = Some("环境变量名无效".into());
                }
                let mut server = Server {
                    name: name.clone(),
                    enabled: c.enabled.unwrap_or(true),
                    transport,
                    command: c.command.unwrap_or_default(),
                    args: c.args,
                    env_names,
                    env: c.env,
                    cwd: c
                        .cwd
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| resolve_user_path(s, home, codex_home)),
                    url: c.url.unwrap_or_default(),
                    bearer_token_env: c.bearer_token_env_var.unwrap_or_default(),
                    http_headers: c.http_headers,
                    env_http_headers: c.env_http_headers,
                    enabled_tools: c.enabled_tools,
                    disabled_tools: c.disabled_tools,
                    startup_timeout: duration_from_secs(
                        c.startup_timeout_sec
                            .or(c.startup_timeout_ms.map(|v| v / 1000.)),
                        0.1,
                        120.,
                    ),
                    tool_timeout: duration_from_secs(c.tool_timeout_sec, 0.1, 600.),
                    issue,
                };
                if server.transport == Transport::Stdio {
                    if server.command.trim().is_empty()
                        || server.command.contains(['\0', '\r', '\n'])
                    {
                        server.issue = Some("stdio 命令无效".into());
                    }
                } else if http_url(
                    &server.url,
                    !server.bearer_token_env.is_empty()
                        || !server.http_headers.is_empty()
                        || !server.env_http_headers.is_empty(),
                )
                .is_err()
                {
                    server.issue = Some("HTTP 地址或认证传输不受支持".into());
                }
                result.servers.push(server);
            }
        }
        if let Some(skills) = root
            .get("skills")
            .and_then(|v| v.get("config"))
            .and_then(toml::Value::as_array)
        {
            for entry in skills.iter().take(512) {
                let Ok(c) = entry.clone().try_into::<CodexSkillConfig>() else {
                    continue;
                };
                if c.path.trim().is_empty() {
                    continue;
                }
                let mut p = resolve_user_path(&c.path, home, codex_home);
                if p.file_name()
                    .is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case("SKILL.md"))
                {
                    if let Some(parent) = p.parent() {
                        p = parent.to_path_buf();
                    }
                }
                if c.enabled {
                    // Only an actual skill bundle may extend the default roots.
                    if p.join("SKILL.md").is_file() {
                        result.skill_dirs.push(p.to_string_lossy().into_owned());
                    }
                } else {
                    result.disabled_skills.push(p.canonicalize().unwrap_or(p));
                }
            }
        }
        Ok(result)
    }
}

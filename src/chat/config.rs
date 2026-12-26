//! Codex CLI preferences and incomplete-form recovery; native auth is managed by Codex.
use super::{
    storage::{atomic_json, remove_if_present},
    ChatPanel,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
pub(super) const DEFAULT_PROMPT:&str="你是我的个人工作助手，帮助我管理任务、整理笔记、管理项目、分析信息。回答清晰、简洁，使用我当前的语言。需要真实数据时使用 Todo、Note 和 Project 工具，不要编造。";
pub(super) fn default_system_prompt() -> String {
    DEFAULT_PROMPT.to_owned()
}
fn default_history_days() -> u32 {
    30
}
pub(super) const MAX_HISTORY_DAYS: u32 = 36500;
pub(super) const SETTINGS_RECOVERY_FILE: &str = "codex-settings-draft.json";
pub(super) const SETTINGS_FILE: &str = "codex-settings.json";
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub(super) codex_path: String,
    pub(super) model: String,
    pub(super) effort: String,
    pub(super) system_prompt: String,
    pub(super) full_access: bool,
    pub(super) history_days: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            codex_path: String::new(),
            model: String::new(),
            effort: String::new(),
            system_prompt: default_system_prompt(),
            // Legacy Full Access authorized only named app/MCP tools. Codex can
            // execute native shell commands, so require an explicit new choice.
            full_access: false,
            history_days: default_history_days(),
        }
    }
}
impl Settings {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.codex_path.contains(['\r', '\n', '\0']) || self.model.contains(['\r', '\n', '\0']) {
            return Err("Codex 路径或模型名称无效".into());
        }
        if self.effort.len() > 128 || self.effort.contains(['\r', '\n', '\0']) {
            return Err("推理强度无效".into());
        }
        if self.system_prompt.len() > 128 * 1024 {
            return Err("系统提示语过长".into());
        }
        if !(1..=MAX_HISTORY_DAYS).contains(&self.history_days) {
            return Err("会话保留天数超出范围".into());
        }
        Ok(())
    }
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        self.persist_draft(path)
    }
    fn persist_draft(&self, path: &Path) -> Result<(), String> {
        atomic_json(path, self)
    }
    pub(super) fn executable(&self) -> Result<std::path::PathBuf, String> {
        if !self.codex_path.trim().is_empty() {
            let p = std::path::PathBuf::from(self.codex_path.trim());
            if p.is_absolute() && p.is_file() {
                #[cfg(windows)]
                if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
                    return Err("请选择 Codex 原生 codex.exe，而非 .cmd 或脚本".into());
                }
                return Ok(p);
            }
            return Err("Codex CLI 路径无效，请在设置中选择可执行文件".into());
        }
        detect_codex()
            .ok_or_else(|| "未检测到 Codex CLI，请安装 Codex 或在设置中填写 codex.exe 路径".into())
    }
}
pub(super) fn detect_codex() -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&path)
                .map(|d| d.join(if cfg!(windows) { "codex.exe" } else { "codex" })),
        );
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let npm = std::path::PathBuf::from(appdata).join("npm");
            candidates.push(npm.join("codex.exe"));
            for suffix in [
                "node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe",
                "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe",
                "node_modules/@openai/codex/vendor/x86_64-pc-windows-msvc/bin/codex.exe",
                "node_modules/@openai/codex/node_modules/@openai/codex-win32-arm64/vendor/aarch64-pc-windows-msvc/bin/codex.exe",
                "node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/codex/codex.exe",
                "node_modules/@openai/codex/vendor/x86_64-pc-windows-msvc/codex/codex.exe",
                "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/codex/codex.exe",
            ] { candidates.push(npm.join(suffix)); }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let local = std::path::PathBuf::from(local);
            for suffix in [
                "Programs/Codex/resources/codex.exe",
                "OpenAI/Codex/codex.exe",
                "OpenAI/Codex/bin/codex.exe",
                "Microsoft/WinGet/Links/codex.exe",
            ] {
                candidates.push(local.join(suffix));
            }
        }
        if let Some(home) = std::env::var_os("USERPROFILE") {
            let home = std::path::PathBuf::from(home);
            candidates.push(home.join(".local/bin/codex.exe"));
            for root in [
                home.join(".vscode/extensions"),
                home.join(".vscode-insiders/extensions"),
            ] {
                if let Ok(entries) = std::fs::read_dir(root) {
                    for entry in entries.take(512).filter_map(Result::ok) {
                        if entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("openai.chatgpt-")
                        {
                            for sub in [
                                "bin/windows-x86_64/codex.exe",
                                "bin/windows-aarch64/codex.exe",
                                "bin/win32-x64/codex.exe",
                            ] {
                                candidates.push(entry.path().join(sub));
                            }
                        }
                    }
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_absolute() && p.is_file())
}
// Encrypt the complete in-progress settings recovery on Windows, since
// custom instructions or accidental pasted text can contain sensitive data.
#[cfg(windows)]
#[derive(Serialize, Deserialize)]
struct EncryptedSettingsRecovery {
    version: u32,
    protected: Vec<u8>,
}
#[cfg(windows)]
fn save_settings_recovery(draft: &Settings, path: &Path) -> Result<(), String> {
    let data = serde_json::to_vec(draft).map_err(|e| e.to_string())?;
    let protected = crypt(&data, true)?;
    atomic_json(
        path,
        &EncryptedSettingsRecovery {
            version: 1,
            protected,
        },
    )
}
#[cfg(windows)]
fn read_settings_recovery(path: &Path) -> Result<Settings, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let encrypted: EncryptedSettingsRecovery =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if encrypted.version != 1 {
        return Err("不支持的 AI 配置草稿版本".into());
    }
    let decoded = crypt(&encrypted.protected, false)?;
    serde_json::from_slice(&decoded).map_err(|e| e.to_string())
}
// Development/Linux fixtures may contain only keyless settings. The same
// existing storage protection still rejects nonempty API keys without DPAPI.
#[cfg(not(windows))]
fn save_settings_recovery(draft: &Settings, path: &Path) -> Result<(), String> {
    draft.persist_draft(path)
}
#[cfg(not(windows))]
fn read_settings_recovery(path: &Path) -> Result<Settings, String> {
    Settings::load(path)
}

#[cfg(windows)]
fn crypt(bytes: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    let mut input = bytes.to_vec();
    let blob = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| "密钥过长")?,
        pbData: input.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return Err(format!(
            "Windows 密钥保护失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let value = unsafe {
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        v
    };
    Ok(value)
}
/// Settings loading does not open an editor or modify any file. The panel
/// decides when to surface a recovered draft to the user.
pub(super) struct LoadedConfig {
    pub(super) settings: Settings,
    pub(super) setting_draft: Option<Settings>,
    pub(super) settings_error: Option<String>,
    pub(super) settings_recovery_failed: bool,
}
pub(super) fn load_config(dir: &Path) -> LoadedConfig {
    let config_path = dir.join(SETTINGS_FILE);
    let (settings, settings_error) = match Settings::load(&config_path) {
        Ok(s) => (s, None),
        Err(e) => (Settings::default(), Some(format!("AI 配置读取失败：{e}"))),
    };
    let settings = if !config_path.exists() && settings_error.is_none() {
        #[derive(Deserialize)]
        struct LegacyPreferences {
            system_prompt: Option<String>,
            history_days: Option<u32>,
        }
        if let Ok(bytes) = fs::read(dir.join("ai-settings.json")) {
            if let Ok(old) = serde_json::from_slice::<LegacyPreferences>(&bytes) {
                Settings {
                    system_prompt: old.system_prompt.unwrap_or_else(default_system_prompt),
                    history_days: old.history_days.unwrap_or(30).clamp(1, MAX_HISTORY_DAYS),
                    ..settings
                }
            } else {
                settings
            }
        } else {
            settings
        }
    } else {
        settings
    };
    let mut settings_recovery_failed = false;
    let mut setting_draft = None;
    let recovery_path = dir.join(SETTINGS_RECOVERY_FILE);
    match fs::metadata(&recovery_path) {
        Ok(_) => match read_settings_recovery(&recovery_path) {
            Ok(draft) => setting_draft = Some(draft),
            Err(_) => {
                settings_recovery_failed = true;
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {
            settings_recovery_failed = true;
        }
    }
    LoadedConfig {
        settings,
        setting_draft,
        settings_error,
        settings_recovery_failed,
    }
}

impl ChatPanel {
    pub fn take_settings_request(&mut self) -> bool {
        std::mem::take(&mut self.settings_request)
    }
    pub fn begin_settings(&mut self) {
        if self.setting_draft.is_none() {
            self.setting_draft = Some(self.settings.clone());
        }
    }
    pub fn close_settings(&mut self) {
        self.setting_draft = None;
        // User explicitly left/saved the settings page. Discard only then.
        self.update_settings_recovery_created = false;
        if !self.settings_recovery_failed {
            if let Err(e) = remove_if_present(&self.dir.join(SETTINGS_RECOVERY_FILE)) {
                self.message = format!("未完成的 AI 配置恢复记录清理失败：{e}");
            }
        }
    }
    pub(super) fn persist_settings_recovery(&mut self) -> bool {
        let path = self.dir.join(SETTINGS_RECOVERY_FILE);
        let result = match self
            .setting_draft
            .as_ref()
            .filter(|draft| *draft != &self.settings)
        {
            Some(draft) if !self.settings_recovery_failed => save_settings_recovery(draft, &path),
            Some(_) => Err("原 AI 配置恢复记录无法读取，未覆盖".into()),
            None if !self.settings_recovery_failed => remove_if_present(&path),
            None => Ok(()),
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.message = format!("AI 配置草稿保存失败：{e}");
                false
            }
        }
    }
    /// The updater could not start. Only remove the recovery file newly created
    /// by this attempt, never a pre-existing or unreadable user recovery file.
    /// The editable settings draft remains in memory, as does all chat history.
    pub fn cancel_update_restart(&mut self) {
        if std::mem::take(&mut self.update_settings_recovery_created)
            && !self.settings_recovery_failed
        {
            if let Err(e) = remove_if_present(&self.dir.join(SETTINGS_RECOVERY_FILE)) {
                self.message = format!("AI 配置草稿恢复记录清理失败：{e}");
            }
        }
    }
}

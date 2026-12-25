//! Model configuration, credential protection, and incomplete-form recovery.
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
fn default_full_access() -> bool {
    true
}
fn default_history_days() -> u32 {
    30
}
pub(super) const MAX_HISTORY_DAYS: u32 = 36500;
pub(super) const SETTINGS_RECOVERY_FILE: &str = "ai-settings-draft.json";
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Settings {
    pub(super) base_url: String,
    pub(super) model: String,
    pub(super) api_key: String,
    pub(super) system_prompt: String,
    pub(super) full_access: bool,
    pub(super) history_days: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".into(),
            model: String::new(),
            api_key: String::new(),
            system_prompt: default_system_prompt(),
            full_access: true,
            history_days: default_history_days(),
        }
    }
}
#[derive(Serialize, Deserialize)]
struct DiskSettings {
    base_url: String,
    model: String,
    #[serde(default)]
    protected_key: Vec<u8>,
    #[serde(default = "default_system_prompt")]
    system_prompt: String,
    #[serde(default = "default_full_access")]
    full_access: bool,
    #[serde(default = "default_history_days")]
    history_days: u32,
}
impl Settings {
    pub(super) fn endpoint(&self) -> Result<String, String> {
        let mut url = url::Url::parse(self.base_url.trim()).map_err(|_| "Base URL 无效")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("请输入 HTTP/HTTPS API 基础地址，不包含凭证、查询参数或片段".into());
        }
        if url
            .path()
            .trim_end_matches('/')
            .ends_with("/chat/completions")
        {
            return Err("已切换到 Responses API，请填写 /v1 或 /v1/responses 地址".into());
        }
        let base = url.path().trim_end_matches('/');
        let base = base.strip_suffix("/responses").unwrap_or(base);
        let path = format!("{base}/");
        url.set_path(&path);
        if self.model.trim().is_empty() {
            return Err("请填写模型名称".into());
        }
        if self.api_key.contains(['\r', '\n']) {
            return Err("API Key 不能包含换行".into());
        }
        if self.system_prompt.len() > 128 * 1024 {
            return Err("系统提示语过长".into());
        }
        Ok(url.into())
    }
    pub(super) fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(b) => {
                let v: DiskSettings = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
                let key = if v.protected_key.is_empty() {
                    String::new()
                } else {
                    String::from_utf8(crypt(&v.protected_key, false)?)
                        .map_err(|_| "API Key 无法解码")?
                };
                Ok(Self {
                    base_url: v.base_url,
                    model: v.model,
                    api_key: key,
                    system_prompt: v.system_prompt,
                    full_access: v.full_access,
                    history_days: v.history_days.clamp(1, MAX_HISTORY_DAYS),
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub(super) fn save(&self, path: &Path) -> Result<(), String> {
        // A user may configure retention before choosing a model. Validate the address
        // and other settings without requiring a model until they send a message.
        let mut validated = self.clone();
        if validated.model.trim().is_empty() {
            validated.model = "_".into();
        }
        validated.endpoint()?;
        if !(1..=MAX_HISTORY_DAYS).contains(&self.history_days) {
            return Err("会话保留天数超出范围".into());
        }
        self.persist_draft(path)
    }
    // Recovery keeps even incomplete or invalid UI edits without applying them.
    // Never bypass DPAPI for the API key, even in recovery files.
    fn persist_draft(&self, path: &Path) -> Result<(), String> {
        let protected_key = if self.api_key.is_empty() {
            vec![]
        } else {
            crypt(self.api_key.as_bytes(), true)?
        };
        atomic_json(
            path,
            &DiskSettings {
                base_url: self.base_url.clone(),
                model: self.model.clone(),
                protected_key,
                system_prompt: self.system_prompt.clone(),
                full_access: self.full_access,
                history_days: self.history_days,
            },
        )
    }
}
// The in-progress settings form can even contain credentials accidentally
// pasted into a field other than API Key. On the Windows target encrypt the
// complete recovery document, not merely the normal API Key field.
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
#[cfg(not(windows))]
fn crypt(_: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Err("此平台不提供 Windows DPAPI 密钥存储".into())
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
    let (settings, settings_error) = match Settings::load(&dir.join("ai-settings.json")) {
        Ok(s) => (s, None),
        Err(e) => (Settings::default(), Some(format!("AI 配置读取失败：{e}"))),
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

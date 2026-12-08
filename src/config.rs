use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

pub const APP_NAME: &str = "ClipLine";
pub const REG_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const DEFAULT_AUTO_CLEAR_HOURS: u32 = 48;
pub const MIN_AUTO_CLEAR_HOURS: u32 = 1;
pub const MAX_AUTO_CLEAR_HOURS: u32 = 24 * 365;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SnippetRecord {
    pub id: String,
    pub text: String,
    pub time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_time: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StoredV2 {
    #[serde(default)]
    pub screenshots: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<SnippetRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub screenshot_last_used: BTreeMap<String, f64>,
}

fn default_true() -> bool {
    true
}
fn default_hotkey() -> String {
    "Ctrl+Alt+T".to_string()
}
fn default_language() -> String {
    "zh".to_string()
}
fn default_max_screenshots() -> usize {
    10
}
fn default_auto_clear_hours() -> u32 {
    DEFAULT_AUTO_CLEAR_HOURS
}

pub fn format_auto_clear_label(hours: u32, is_zh: bool) -> String {
    if hours == 0 {
        return if is_zh { "已关闭" } else { "Off" }.to_string();
    }
    match (hours, is_zh) {
        (24, true) => "24 小时".to_string(),
        (24, false) => "24h".to_string(),
        (48, true) => "48 小时".to_string(),
        (48, false) => "48h".to_string(),
        (168, true) => "7 天".to_string(),
        (168, false) => "7d".to_string(),
        (h, true) if h > 48 && h % 24 == 0 => format!("{} 天", h / 24),
        (h, false) if h > 48 && h % 24 == 0 => format!("{}d", h / 24),
        (h, true) => format!("{h} 小时"),
        (h, false) => format!("{h}h"),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigData {
    #[serde(default = "default_true")]
    pub sound_on: bool,
    #[serde(default = "default_true")]
    pub inbox_mode: bool,
    #[serde(default = "default_true")]
    pub watch_clipboard: bool,
    #[serde(default = "default_true")]
    pub watch_pictures: bool,
    #[serde(default)]
    pub watch_desktop: bool,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_max_screenshots")]
    pub max_screenshots: usize,
    #[serde(default = "default_auto_clear_hours")]
    pub auto_clear_hours: u32,
    #[serde(default)]
    pub stored_items: Vec<String>,
    #[serde(default)]
    pub welcomed: bool,
    #[serde(default)]
    pub stored_v2: Option<StoredV2>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for ConfigData {
    fn default() -> Self {
        Self {
            sound_on: true,
            inbox_mode: true,
            watch_clipboard: true,
            watch_pictures: true,
            watch_desktop: false,
            launch_at_login: false,
            hotkey: default_hotkey(),
            language: default_language(),
            max_screenshots: default_max_screenshots(),
            auto_clear_hours: DEFAULT_AUTO_CLEAR_HOURS,
            stored_items: Vec::new(),
            welcomed: false,
            stored_v2: None,
            extra: BTreeMap::new(),
        }
    }
}

pub fn get_app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join("AppData").join("Local")
        });

    let app_dir = base.join(APP_NAME);
    if !app_dir.exists() {
        let old_dir = base.join("Tendedero");
        if old_dir.exists() {
            let _ = copy_dir_recursive(&old_dir, &app_dir);
        }
    }
    let _ = fs::create_dir_all(&app_dir);
    app_dir
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_file() {
            let _ = fs::copy(entry.path(), &dst_path);
        }
    }
    Ok(())
}

pub fn get_inbox_dir() -> PathBuf {
    let inbox = get_app_data_dir().join("Screenshots");
    let _ = fs::create_dir_all(&inbox);
    inbox
}

pub fn get_default_pictures_screenshots() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Pictures").join("Screenshots")
}

pub fn get_desktop_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Desktop")
}

pub struct Config {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub data: ConfigData,
}

impl Config {
    pub fn load_default() -> Self {
        let config_dir = get_app_data_dir();
        let config_file = config_dir.join("settings.json");
        Self::load_from_file(config_dir, config_file)
    }

    pub fn load_from_file(config_dir: PathBuf, config_file: PathBuf) -> Self {
        let _ = fs::create_dir_all(&config_dir);
        let mut data = ConfigData::default();
        if config_file.exists() {
            if let Ok(content) = fs::read_to_string(&config_file) {
                if let Ok(parsed) = serde_json::from_str::<ConfigData>(&content) {
                    data = parsed;
                    if data.auto_clear_hours > MAX_AUTO_CLEAR_HOURS {
                        data.auto_clear_hours = MAX_AUTO_CLEAR_HOURS;
                    }
                }
            }
        }
        Self {
            config_dir,
            config_file,
            data,
        }
    }

    pub fn save(&self) {
        let _ = fs::create_dir_all(&self.config_dir);
        if let Ok(json) = serde_json::to_string_pretty(&self.data) {
            let tmp = self.config_file.with_extension("json.tmp");
            if fs::write(&tmp, json.as_bytes()).is_ok() {
                if fs::rename(&tmp, &self.config_file).is_err() {
                    let _ = fs::write(&self.config_file, json.as_bytes());
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::write(&self.config_file, json.as_bytes());
            }
        }
    }

    pub fn notes_file(&self) -> PathBuf {
        self.config_dir.join("notes.json")
    }

    pub fn is_zh(&self) -> bool {
        self.data.language != "en"
    }

    pub fn is_launch_at_login(&self) -> bool {
        is_launch_at_login_registered()
    }

    pub fn set_launch_at_login(&mut self, enable: bool) {
        if set_launch_at_login_registry(enable) {
            self.data.launch_at_login = enable;
            self.save();
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_launch_at_login_registered() -> bool {
    unsafe {
        let key_w = to_wide_null(REG_RUN_KEY);
        let val_w = to_wide_null(APP_NAME);
        let mut hkey = Default::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), 0, KEY_READ, &mut hkey).is_err() {
            return false;
        }
        let mut buf = [0u16; 512];
        let mut bytes = (buf.len() * 2) as u32;
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut bytes),
        );
        let _ = RegCloseKey(hkey);
        res.is_ok() && bytes > 2 && buf[0] != 0
    }
}

pub fn set_launch_at_login_registry(enable: bool) -> bool {
    unsafe {
        let key_w = to_wide_null(REG_RUN_KEY);
        let val_w = to_wide_null(APP_NAME);
        let mut hkey = Default::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            0,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }

        let ok = if enable {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let cmd_w = to_wide_null(&cmd);
                let byte_slice = std::slice::from_raw_parts(
                    cmd_w.as_ptr() as *const u8,
                    cmd_w.len() * 2,
                );
                RegSetValueExW(
                    hkey,
                    PCWSTR(val_w.as_ptr()),
                    0,
                    REG_SZ,
                    Some(byte_slice),
                )
                .is_ok()
            } else {
                false
            }
        } else {
            let _ = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()));
            true
        };
        let _ = RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("clipline_cfg_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn roundtrip_preserves_python_schema_and_unknown_fields() {
        let dir = temp_dir("roundtrip");
        let file = dir.join("settings.json");

        let legacy_json = r#"{
          "sound_on": false,
          "inbox_mode": true,
          "watch_clipboard": true,
          "watch_pictures": false,
          "watch_desktop": true,
          "launch_at_login": false,
          "hotkey": "Ctrl+Alt+T",
          "language": "zh",
          "stored_items": ["C:\\old.png"],
          "welcomed": true,
          "custom_unknown_flag": 42,
          "stored_v2": {
            "screenshots": ["C:\\shot1.png"],
            "snippets": [
              {"id": "abc", "text": "hello world", "time": 1700000000.0}
            ]
          }
        }"#;
        fs::write(&file, legacy_json).unwrap();

        let mut cfg = Config::load_from_file(dir.clone(), file.clone());
        assert!(!cfg.data.sound_on);
        assert!(cfg.data.inbox_mode);
        assert!(!cfg.data.watch_pictures);
        assert!(cfg.data.watch_desktop);
        assert_eq!(cfg.data.auto_clear_hours, 48);
        assert_eq!(cfg.data.stored_items, vec!["C:\\old.png".to_string()]);
        assert_eq!(cfg.data.extra.get("custom_unknown_flag").and_then(|v| v.as_i64()), Some(42));
        let sv2 = cfg.data.stored_v2.as_ref().unwrap();
        assert_eq!(sv2.screenshots, vec!["C:\\shot1.png".to_string()]);
        assert_eq!(sv2.snippets.len(), 1);
        assert_eq!(sv2.snippets[0].text, "hello world");
        assert_eq!(sv2.snippets[0].last_used_time, None);

        cfg.data.sound_on = true;
        cfg.save();

        let reloaded = Config::load_from_file(dir.clone(), file);
        assert!(reloaded.data.sound_on);
        assert_eq!(reloaded.data.auto_clear_hours, 48);
        assert_eq!(reloaded.data.extra.get("custom_unknown_flag").and_then(|v| v.as_i64()), Some(42));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_clear_label_and_clamping() {
        assert_eq!(format_auto_clear_label(0, true), "已关闭");
        assert_eq!(format_auto_clear_label(0, false), "Off");
        assert_eq!(format_auto_clear_label(24, true), "24 小时");
        assert_eq!(format_auto_clear_label(24, false), "24h");
        assert_eq!(format_auto_clear_label(48, true), "48 小时");
        assert_eq!(format_auto_clear_label(48, false), "48h");
        assert_eq!(format_auto_clear_label(168, true), "7 天");
        assert_eq!(format_auto_clear_label(168, false), "7d");
        assert_eq!(format_auto_clear_label(72, true), "3 天");
        assert_eq!(format_auto_clear_label(72, false), "3d");
        assert_eq!(format_auto_clear_label(12, true), "12 小时");
        assert_eq!(format_auto_clear_label(12, false), "12h");

        let dir = temp_dir("clamp");
        let file = dir.join("settings.json");
        fs::write(&file, r#"{"auto_clear_hours": 999999}"#).unwrap();
        let cfg = Config::load_from_file(dir.clone(), file);
        assert_eq!(cfg.data.auto_clear_hours, MAX_AUTO_CLEAR_HOURS);
        let _ = fs::remove_dir_all(&dir);
    }
}

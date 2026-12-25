use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY_CURRENT_USER,
    KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Screenshots};

use crate::win::{known_folder_path, to_wide_null};

pub const APP_NAME: &str = "ClipLine";
pub const REG_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const DEFAULT_AUTO_CLEAR_HOURS: u32 = 48;
pub const MIN_AUTO_CLEAR_HOURS: u32 = 1;
pub const MAX_AUTO_CLEAR_HOURS: u32 = 24 * 365;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode { #[default] Auto, Light, Dark }

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopRect { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SnippetRecord {
    pub id: String, pub text: String, pub time: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub last_used_time: Option<f64>,
    #[serde(default)] pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PinnedShotRecord {
    pub path: String, pub rect: DesktopRect,
    #[serde(default = "default_true")] pub topmost: bool,
    #[serde(default = "default_opacity")] pub opacity: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub dpi: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct StoredV2 {
    #[serde(default)] pub screenshots: Vec<String>,
    #[serde(default)] pub snippets: Vec<SnippetRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub screenshot_last_used: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub pinned_shots: Vec<PinnedShotRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub starred_shots: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub ocr_cache: BTreeMap<String, String>,
}

fn default_true() -> bool { true }
fn default_opacity() -> u8 { 255 }
fn default_version() -> u32 { 1 }
fn default_hotkey() -> String { "Ctrl+Alt+T".into() }
fn default_language() -> String { "zh".into() }
fn default_max_screenshots() -> usize { 10 }
fn default_auto_clear_hours() -> u32 { DEFAULT_AUTO_CLEAR_HOURS }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigData {
    #[serde(default = "default_true")] pub sound_on: bool,
    #[serde(default = "default_true")] pub inbox_mode: bool,
    #[serde(default = "default_true")] pub watch_clipboard: bool,
    #[serde(default = "default_true")] pub watch_pictures: bool,
    #[serde(default = "default_true")] pub watch_desktop: bool,
    #[serde(default = "default_true")] pub glass: bool,
    #[serde(default)] pub exclude_capture: bool,
    #[serde(default)] pub launch_at_login: bool,
    #[serde(default = "default_hotkey")] pub hotkey: String,
    #[serde(default = "default_language")] pub language: String,
    #[serde(default)] pub theme: ThemeMode,
    #[serde(default = "default_max_screenshots")] pub max_screenshots: usize,
    #[serde(default = "default_auto_clear_hours")] pub auto_clear_hours: u32,
    #[serde(default)] pub stored_items: Vec<String>,
    #[serde(default)] pub welcomed: bool,
    #[serde(default)] pub stored_v2: Option<StoredV2>,
    #[serde(flatten)] pub extra: BTreeMap<String, Value>,
}

impl Default for ConfigData {
    fn default() -> Self {
        Self {
            sound_on: true, inbox_mode: true, watch_clipboard: true, watch_pictures: true,
            watch_desktop: false, glass: true, exclude_capture: false, launch_at_login: false, hotkey: default_hotkey(),
            language: default_language(), theme: ThemeMode::Auto,
            max_screenshots: default_max_screenshots(), auto_clear_hours: DEFAULT_AUTO_CLEAR_HOURS,
            stored_items: Vec::new(), welcomed: false, stored_v2: None, extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MemoRecord {
    pub id: String,
    #[serde(default)] pub content: String,
    #[serde(default)] pub color_idx: u8,
    #[serde(default)] pub created_time: f64,
    #[serde(default)] pub updated_time: f64,
    #[serde(default)] pub pinned_desktop: bool,
    #[serde(default = "default_true")] pub desktop_topmost: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub desktop_rect: Option<DesktopRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub desktop_dpi: Option<u32>,
    #[serde(default)] pub shaded: bool,
    #[serde(default = "default_opacity")] pub opacity: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NotesStore {
    #[serde(default = "default_version")] pub version: u32,
    #[serde(default)] pub memos: Vec<MemoRecord>,
}

impl Default for NotesStore {
    fn default() -> Self { Self { version: 1, memos: Vec::new() } }
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T) {
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    let Ok(json) = serde_json::to_string_pretty(value) else { return };
    let (tmp, bak) = (path.with_extension("json.tmp"), path.with_extension("json.bak"));
    let Ok(mut f) = File::create(&tmp) else { return };
    if f.write_all(json.as_bytes()).is_err() || f.sync_all().is_err() {
        drop(f);
        let _ = fs::remove_file(&tmp);
        return;
    }
    drop(f);
    if path.exists() { let _ = fs::copy(path, &bak); }
    let (tmp_w, dst_w) = (to_wide_null(&tmp.to_string_lossy()), to_wide_null(&path.to_string_lossy()));
    for delay_ms in [0u64, 15, 40, 90] {
        if delay_ms > 0 { std::thread::sleep(Duration::from_millis(delay_ms)); }
        let ok = unsafe { MoveFileExW(PCWSTR(tmp_w.as_ptr()), PCWSTR(dst_w.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH).is_ok() };
        if ok { return; }
    }
    let _ = fs::remove_file(&tmp);
}

pub fn load_json_with_backup<T: DeserializeOwned + Default>(path: &Path) -> T {
    if path.exists() {
        if let Some(parsed) = fs::read_to_string(path).ok().and_then(|s| serde_json::from_str::<T>(&s).ok()) {
            return parsed;
        }
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("data");
        let _ = fs::rename(path, path.with_file_name(format!("{stem}.corrupt.{ts}.json")));
    }
    let bak = path.with_extension("json.bak");
    if let Some(parsed) = fs::read_to_string(&bak).ok().and_then(|s| serde_json::from_str::<T>(&s).ok()) {
        let _ = fs::copy(&bak, path);
        return parsed;
    }
    T::default()
}

fn user_profile() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn get_app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| user_profile().join("AppData").join("Local"));
    let app_dir = base.join(APP_NAME);
    if !app_dir.exists() && base.join("Tendedero").exists() { let _ = copy_dir_recursive(&base.join("Tendedero"), &app_dir); }
    let _ = fs::create_dir_all(&app_dir);
    app_dir
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() { copy_dir_recursive(&entry.path(), &dst_path)?; }
        else if entry.file_type()?.is_file() { let _ = fs::copy(entry.path(), &dst_path); }
    }
    Ok(())
}

pub fn get_inbox_dir() -> PathBuf { let p = get_app_data_dir().join("Screenshots"); let _ = fs::create_dir_all(&p); p }
pub fn get_default_pictures_screenshots() -> PathBuf { known_folder_path(&FOLDERID_Screenshots).unwrap_or_else(|| user_profile().join("Pictures").join("Screenshots")) }
pub fn get_desktop_dir() -> PathBuf { known_folder_path(&FOLDERID_Desktop).unwrap_or_else(|| user_profile().join("Desktop")) }

pub fn parse_hotkey(spec: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let (mut mods, mut vk) = (HOT_KEY_MODIFIERS(0), None);
    for part in spec.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL, "ALT" => mods |= MOD_ALT,
            "SHIFT" => mods |= MOD_SHIFT, "WIN" | "SUPER" => mods |= MOD_WIN, "SPACE" => vk = Some(0x20),
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => vk = Some(k.as_bytes()[0] as u32),
            k if k.starts_with('F') => {
                let n: u32 = k[1..].parse().ok().filter(|n| (1..=12).contains(n))?;
                vk = Some(0x6F + n);
            }
            _ => return None,
        }
    }
    vk.map(|v| (mods, v))
}

pub struct Config { pub config_dir: PathBuf, pub config_file: PathBuf, pub data: ConfigData }
impl Config {
    pub fn load_default() -> Self { let dir = get_app_data_dir(); let file = dir.join("settings.json"); Self::load_from_file(dir, file) }
    pub fn load_from_file(config_dir: PathBuf, config_file: PathBuf) -> Self {
        let _ = fs::create_dir_all(&config_dir);
        let mut data: ConfigData = load_json_with_backup(&config_file);
        data.auto_clear_hours = data.auto_clear_hours.min(MAX_AUTO_CLEAR_HOURS);
        Self { config_dir, config_file, data }
    }
    pub fn save(&self) { atomic_write_json(&self.config_file, &self.data); }
    pub fn notes_file(&self) -> PathBuf { self.config_dir.join("notes.json") }
    pub fn is_zh(&self) -> bool { self.data.language != "en" }
    pub fn is_launch_at_login(&self) -> bool { is_launch_at_login_registered() }
    pub fn set_launch_at_login(&mut self, enable: bool) {
        if set_launch_at_login_registry(enable) { self.data.launch_at_login = enable; self.save(); }
    }
}

unsafe fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<windows::Win32::System::Registry::HKEY> {
    let key_w = to_wide_null(REG_RUN_KEY);
    let mut hkey = Default::default();
    RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), 0, access, &mut hkey).is_ok().then_some(hkey)
}

pub fn is_launch_at_login_registered() -> bool {
    unsafe {
        let Some(hkey) = open_run_key(KEY_READ) else { return false };
        let val_w = to_wide_null(APP_NAME);
        let (mut buf, mut bytes) = ([0u16; 512], 1024u32);
        let res = RegQueryValueExW(hkey, PCWSTR(val_w.as_ptr()), None, None, Some(buf.as_mut_ptr() as *mut u8), Some(&mut bytes));
        let _ = RegCloseKey(hkey);
        res.is_ok() && bytes > 2 && buf[0] != 0
    }
}

pub fn set_launch_at_login_registry(enable: bool) -> bool {
    unsafe {
        let Some(hkey) = open_run_key(KEY_SET_VALUE | KEY_QUERY_VALUE) else { return false };
        let val_w = to_wide_null(APP_NAME);
        let ok = if enable {
            std::env::current_exe().ok().is_some_and(|exe| {
                let cmd_w = to_wide_null(&format!("\"{}\"", exe.display()));
                let bytes = std::slice::from_raw_parts(cmd_w.as_ptr() as *const u8, cmd_w.len() * 2);
                RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_SZ, Some(bytes)).is_ok()
            })
        } else { let _ = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr())); true };
        let _ = RegCloseKey(hkey);
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("clipline_store_test_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn roundtrip_preserves_python_schema_and_unknown_fields() {
        let dir = temp_dir("roundtrip");
        let file = dir.join("settings.json");
        let legacy_json = r#"{
          "sound_on": false, "inbox_mode": true, "watch_clipboard": true,
          "watch_pictures": false, "watch_desktop": true, "launch_at_login": false,
          "hotkey": "Ctrl+Alt+T", "language": "zh", "stored_items": ["C:\\old.png"],
          "welcomed": true, "custom_unknown_flag": 42,
          "stored_v2": {"screenshots": ["C:\\shot1.png"], "snippets": [{"id": "abc", "text": "hello world", "time": 1700000000.0}]}
        }"#;
        fs::write(&file, legacy_json).unwrap();

        let mut cfg = Config::load_from_file(dir.clone(), file.clone());
        assert!(!cfg.data.sound_on && cfg.data.inbox_mode);
        assert_eq!(cfg.data.auto_clear_hours, 48);
        assert_eq!(cfg.data.extra.get("custom_unknown_flag").and_then(|v| v.as_i64()), Some(42));
        cfg.data.sound_on = true;
        cfg.save();

        let reloaded = Config::load_from_file(dir.clone(), file);
        assert!(reloaded.data.sound_on);
        assert_eq!(reloaded.data.extra.get("custom_unknown_flag").and_then(|v| v.as_i64()), Some(42));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_recovers_from_bak_and_archives_corrupt_file() {
        let dir = temp_dir("recover");
        let file = dir.join("notes.json");
        let store = NotesStore {
            version: 1,
            memos: vec![MemoRecord {
                id: "m1".into(), content: "important".into(), color_idx: 1,
                created_time: 100.0, updated_time: 100.0, pinned_desktop: false,
                desktop_topmost: true, desktop_rect: None, desktop_dpi: None, shaded: false, opacity: 255,
            }],
        };
        atomic_write_json(&file, &store);
        atomic_write_json(&file, &store);
        fs::write(&file, "{broken json").unwrap();

        let recovered: NotesStore = load_json_with_backup(&file);
        assert_eq!(recovered.memos.len(), 1);
        assert_eq!(recovered.memos[0].content, "important");
        assert!(fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().contains(".corrupt.")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hotkey_parser_and_clamping() {
        assert_eq!(parse_hotkey("Ctrl+Alt+T"), Some((MOD_CONTROL | MOD_ALT, 'T' as u32)));
        assert!(parse_hotkey("Shift+F12").is_some());
        assert!(parse_hotkey("InvalidKeyName").is_none());

        let dir = temp_dir("clamp");
        let file = dir.join("settings.json");
        fs::write(&file, r#"{"auto_clear_hours": 999999}"#).unwrap();
        let cfg = Config::load_from_file(dir.clone(), file);
        assert_eq!(cfg.data.auto_clear_hours, MAX_AUTO_CLEAR_HOURS);
        let _ = fs::remove_dir_all(&dir);
    }
}

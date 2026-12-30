use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// 应用设置。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppSettings {
    pub theme: String,
    pub accent_index: usize,
    pub refresh_interval_minutes: i64,
    pub mark_read_on_open: bool,
    pub reader_font_size: f64,
    pub minimize_to_tray: bool,
    pub new_article_notify: bool,
    pub proxy_address: String,
    pub proxy_enabled: bool,
    pub block_ads: bool,
    /// 优化页面：网页视图隐藏浮框（弹窗、悬浮工具条等）、隐藏右侧推荐/侧栏，
    /// 并让正文区域加宽占满原栏位。旧设置项 hide_floaters 读取时兼容映射到此项。
    #[serde(alias = "hide_floaters")]
    pub optimize_page: bool,
    pub sidebar_width: f64,
    pub list_width: f64,
    pub sidebar_visible: bool,
    pub sync_feed_selection: bool,
    pub reader_web_mode: bool,
    /// 显示/隐藏侧栏快捷键（如 Ctrl+B、F2；空 = 未设置）。
    pub sidebar_hotkey: String,
    /// 专注阅读（隐藏侧栏与文章列表）快捷键（如 Ctrl+L、F3；空 = 未设置）。
    pub web_full_hotkey: String,
    /// 上一篇文章 / 下一篇文章快捷键。
    pub prev_article_hotkey: String,
    pub next_article_hotkey: String,
    /// 网页视图深色模式（跟随应用深色主题自动启用）。
    pub web_dark_mode: bool,
    /// 窗口位置记忆（None = 首次启动交给系统居中）。
    pub window_left: Option<f64>,
    pub window_top: Option<f64>,
    pub window_width: f64,
    pub window_height: f64,
    pub window_maximized: bool,
    /// 上次选中的侧栏节点（all / unread / starred / feed / group）
    pub last_selected_kind: String,
    pub last_selected_id: i64,
    /// 上次打开的文章 id（0 = 无）
    pub last_article_id: i64,
    /// 自动同步：开启后订阅源、分组、已读/收藏等同步项发生改变时自动同步到服务器
    ///（仅同步订阅源列表与已读/收藏状态；设置本身不参与同步）
    pub sync_enabled: bool,
    pub sync_url: String,
    pub sync_token: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            theme: "浅色".into(),
            accent_index: 0,
            refresh_interval_minutes: 30,
            mark_read_on_open: true,
            reader_font_size: 15.0,
            minimize_to_tray: false,
            new_article_notify: true,
            proxy_address: String::new(),
            proxy_enabled: false,
            block_ads: true,
            optimize_page: true,
            sidebar_width: 260.0,
            list_width: 340.0,
            sidebar_visible: true,
            sync_feed_selection: true,
            reader_web_mode: true,
            sidebar_hotkey: "Ctrl+B".into(),
            web_full_hotkey: "Ctrl+L".into(),
            prev_article_hotkey: "Alt+ArrowUp".into(),
            next_article_hotkey: "Alt+ArrowDown".into(),
            web_dark_mode: true,
            window_left: None,
            window_top: None,
            window_width: 1200.0,
            window_height: 780.0,
            window_maximized: false,
            last_selected_kind: "all".into(),
            last_selected_id: 0,
            last_article_id: 0,
            sync_enabled: false,
            sync_url: String::new(),
            sync_token: String::new(),
        }
    }
}

pub fn settings_path() -> PathBuf {
    super::db::data_dir().join("settings.json")
}

pub fn load() -> AppSettings {
    let path = settings_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        if let Ok(s) = serde_json::from_str::<AppSettings>(&text) {
            return s;
        }
    }
    AppSettings::default()
}

use std::sync::Mutex;

static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// 原子写入设置文件：先写临时文件再重命名，避免并发写/中途退出留下半截 JSON。
pub fn save(settings: &AppSettings) -> Result<(), String> {
    let _guard = SAVE_LOCK.lock().map_err(|e| e.to_string())?;
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_values() {
        let s = AppSettings::default();
        assert_eq!(s.theme, "浅色");
        assert_eq!(s.accent_index, 0);
        assert_eq!(s.refresh_interval_minutes, 30);
        assert!(s.mark_read_on_open);
        assert_eq!(s.reader_font_size, 15.0);
        assert!(!s.minimize_to_tray);
        assert!(s.new_article_notify);
        assert!(s.proxy_address.is_empty());
        assert!(!s.proxy_enabled);
        assert!(s.block_ads);
        assert!(s.optimize_page);
        assert_eq!(s.sidebar_width, 260.0);
        assert_eq!(s.list_width, 340.0);
        assert!(s.sidebar_visible);
        assert!(s.sync_feed_selection);
        assert!(s.reader_web_mode);
        assert_eq!(s.sidebar_hotkey, "Ctrl+B");
        assert_eq!(s.web_full_hotkey, "Ctrl+L");
        assert_eq!(s.prev_article_hotkey, "Alt+ArrowUp");
        assert_eq!(s.next_article_hotkey, "Alt+ArrowDown");
        assert!(s.web_dark_mode);
        assert!(s.window_left.is_none() && s.window_top.is_none());
        assert_eq!(s.window_width, 1200.0);
        assert_eq!(s.window_height, 780.0);
        assert!(!s.window_maximized);
        assert_eq!(s.last_selected_kind, "all");
        assert_eq!(s.last_selected_id, 0);
        assert_eq!(s.last_article_id, 0);
        assert!(!s.sync_enabled);
        assert!(s.sync_url.is_empty());
        assert!(s.sync_token.is_empty());
    }

    #[test]
    fn empty_json_fills_defaults() {
        let s: AppSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s, AppSettings::default());
    }

    #[test]
    fn json_roundtrip_preserves_all_fields() {
        let s = AppSettings {
            theme: "深色".into(),
            accent_index: 3,
            refresh_interval_minutes: 10,
            mark_read_on_open: false,
            reader_font_size: 18.5,
            minimize_to_tray: true,
            new_article_notify: false,
            proxy_address: "http://127.0.0.1:7890".into(),
            proxy_enabled: true,
            block_ads: false,
            optimize_page: false,
            sidebar_width: 300.0,
            list_width: 380.0,
            sidebar_visible: false,
            sync_feed_selection: false,
            reader_web_mode: false,
            sidebar_hotkey: "Alt+Q".into(),
            web_full_hotkey: "Alt+L".into(),
            prev_article_hotkey: "Alt+ArrowLeft".into(),
            next_article_hotkey: "Alt+ArrowRight".into(),
            web_dark_mode: false,
            window_left: Some(12.5),
            window_top: Some(48.0),
            window_width: 1440.0,
            window_height: 900.0,
            window_maximized: true,
            last_selected_kind: "feed".into(),
            last_selected_id: 7,
            last_article_id: 123,
            sync_enabled: true,
            sync_url: "http://192.168.100.104:8787".into(),
            sync_token: "test-token".into(),
        };
        let text = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&text).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn partial_json_uses_defaults_for_missing() {
        let s: AppSettings = serde_json::from_str(r#"{"theme":"深色","accent_index":2}"#).unwrap();
        assert_eq!(s.theme, "深色");
        assert_eq!(s.accent_index, 2);
        // 未写出的字段落默认值
        assert_eq!(s.refresh_interval_minutes, 30);
        assert_eq!(s.sidebar_hotkey, "Ctrl+B");
        assert!(s.window_left.is_none());
    }

    #[test]
    fn legacy_hide_floaters_maps_to_optimize_page() {
        let s: AppSettings = serde_json::from_str(r#"{"hide_floaters":false}"#).unwrap();
        assert!(!s.optimize_page);
    }
}

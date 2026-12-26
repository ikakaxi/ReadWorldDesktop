//! 内置广告拦截（网页视图用）：规则表为 EasyList + EasyList China，
//! 与 AdBlock Plus 浏览器插件同源。规则引擎采用 Brave 的 adblock crate
//! （Rust 实现的 Adblock Plus 过滤格式 URL 匹配）。规则文件缓存于
//! data\adblock，每 7 天自动更新。加载失败静默（不拦截但程序正常）。
//!
//! 网络请求拦截：子 webview 的 on_web_resource_request 调 should_block；
//! 元素隐藏（## 规则）：页面加载完成时由 cosmetic_js 生成脚本注入。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use adblock::Engine;

use crate::{db, net};

const LIST_URL_GLOBAL: &str = "https://easylist-downloads.adblockplus.org/easylist.txt";
const LIST_URL_CHINA: &str = "https://easylist-downloads.adblockplus.org/easylistchina.txt";
const UPDATE_SECS: u64 = 7 * 24 * 3600;

// Engine 内含 RefCell（RegexManager），不是 Sync，用 Mutex 包装
static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// 临时暂停拦截
static PAUSED: AtomicBool = AtomicBool::new(false);
/// 广告过滤总开关（设置里的「网页视图拦截广告」，启动时按设置覆写）
static ENABLED: AtomicBool = AtomicBool::new(true);
/// 本次页面已拦截的请求数（每次请求 +1，不去重）与去重后的 URL 列表（盾牌点击展示）
static BLOCKED_COUNT: AtomicU64 = AtomicU64::new(0);
static BLOCKED_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 设置变更时切换总开关
pub fn set_enabled(e: bool) {
    ENABLED.store(e, Ordering::SeqCst);
}

pub fn set_paused(p: bool) {
    PAUSED.store(p, Ordering::SeqCst);
    reset_blocked();
}

/// 换文章/切换暂停时清空拦截记录
pub fn reset_blocked() {
    BLOCKED_COUNT.store(0, Ordering::SeqCst);
    if let Ok(mut v) = BLOCKED_URLS.lock() {
        v.clear();
    }
}

pub fn record_blocked(url: String) {
    BLOCKED_COUNT.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut v) = BLOCKED_URLS.lock() {
        if !v.contains(&url) {
            v.push(url);
        }
    }
}

fn dir() -> PathBuf {
    db::data_dir().join("adblock")
}

/// 规则文件缺失或已超过更新周期。
fn needs_file(p: &PathBuf) -> bool {
    match std::fs::metadata(p) {
        Ok(m) => m
            .modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .map(|d| d.as_secs() > UPDATE_SECS)
            .unwrap_or(true),
        Err(_) => true,
    }
}

/// 下载一份规则文件（走应用代理设置），先写临时文件再改名。
async fn download(path: &PathBuf, url: &str, proxy_enabled: bool, proxy_address: &str) -> Result<(), String> {
    let mut b = reqwest::Client::builder()
        .user_agent(net::CHROME_UA)
        .timeout(Duration::from_secs(60));
    let addr = proxy_address.trim();
    if proxy_enabled && !addr.is_empty() {
        let mut a = addr.to_string();
        if !a.contains("://") {
            a = format!("http://{a}");
        }
        b = b.proxy(reqwest::Proxy::all(&a).map_err(|e| e.to_string())?);
    }
    let client = b.build().map_err(|e| e.to_string())?;
    let text = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

fn modified_time(p: &PathBuf) -> Option<SystemTime> {
    std::fs::metadata(p).ok()?.modified().ok()
}

/// 编译缓存是否可用：缓存存在且不早于任何已存在的规则文件（至少有一个规则文件）。
fn cache_is_valid(cache: &PathBuf, rules: &[&PathBuf]) -> bool {
    let Some(cache_time) = modified_time(cache) else {
        return false;
    };
    let mut has_rule = false;
    for p in rules {
        if let Some(t) = modified_time(p) {
            has_rule = true;
            if cache_time < t {
                return false;
            }
        }
    }
    has_rule
}

/// 启动/设置变更时调用：规则缺失或过期则后台尝试下载（失败沿用本地已有规则），
/// 构建引擎并写入编译缓存供下次启动快速反序列化加载。
pub async fn init(proxy_enabled: bool, proxy_address: String) {
    let d = dir();
    if std::fs::create_dir_all(&d).is_err() {
        return;
    }
    let g = d.join("easylist.txt");
    let c = d.join("easylistchina.txt");
    if needs_file(&g) {
        let _ = download(&g, LIST_URL_GLOBAL, proxy_enabled, &proxy_address).await;
    }
    if needs_file(&c) {
        let _ = download(&c, LIST_URL_CHINA, proxy_enabled, &proxy_address).await;
    }
    let cache = d.join("engine.cache");
    if cache_is_valid(&cache, &[&g, &c]) {
        if let Ok(bytes) = std::fs::read(&cache) {
            let mut engine = Engine::default();
            if engine.deserialize(&bytes).is_ok() {
                if let Ok(mut slot) = ENGINE.lock() {
                    *slot = Some(engine);
                }
                return;
            }
        }
    }
    let mut rules = Vec::new();
    let mut has_rule_file = false;
    for p in [&g, &c] {
        if let Ok(text) = std::fs::read_to_string(p) {
            has_rule_file = true;
            for line in text.lines() {
                let t = line.trim();
                // 注释行（!）与元数据行（[Adblock Plus …]）剔除，避免解析成空规则
                if t.is_empty() || t.starts_with('!') || t.starts_with('[') {
                    continue;
                }
                rules.push(t.to_string());
            }
        }
    }
    if rules.is_empty() && !has_rule_file {
        return;
    }
    let engine = Engine::from_rules(&rules, adblock::lists::ParseOptions::default());
    if let Ok(bytes) = engine.serialize() {
        let tmp = cache.with_extension("cache.tmp");
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &cache);
        }
    }
    if let Ok(mut slot) = ENGINE.lock() {
        *slot = Some(engine);
    }
}

/// 判断一次网络请求是否命中拦截规则。
pub fn should_block(uri: &tauri::http::Uri) -> bool {
    if !ENABLED.load(Ordering::SeqCst) || PAUSED.load(Ordering::SeqCst) {
        return false;
    }
    let Ok(guard) = ENGINE.lock() else { return false };
    let Some(engine) = guard.as_ref() else { return false };
    let host = uri.host().unwrap_or("");
    if host.is_empty() {
        return false;
    }
    // 来源页 URL：带 $domain= 限定的规则按来源页域名判定，空来源会让这类规则
    // 误命中任意请求（实测 ifanr 的 at.alicdn.com 图标字体因此被拦成裂图），
    // 传最近导航目标（即当前文章页）后与浏览器拦截行为一致
    let src = crate::commands::LAST_NAV
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or_default();
    let req = match adblock::request::Request::new(&uri.to_string(), &src, "other") {
        Ok(r) => r,
        Err(_) => return false,
    };
    engine.check_network_request(&req).matched
}

/// 取当前页面（host）适用的元素隐藏选择器，返回注入用的 JS（无规则时返回 None）。
pub fn cosmetic_js(host: &str) -> Option<String> {
    if !ENABLED.load(Ordering::SeqCst) || PAUSED.load(Ordering::SeqCst) {
        return None;
    }
    let guard = ENGINE.lock().ok()?;
    let engine = guard.as_ref()?;
    let mut host = host.to_lowercase();
    if let Some(stripped) = host.strip_prefix("www.") {
        host = stripped.to_string();
    }
    if host.is_empty() {
        return None;
    }
    let res = engine.url_cosmetic_resources(&format!("https://{host}/"));
    let exceptions: std::collections::HashSet<String> = res.exceptions;
    let selectors: Vec<String> = res
        .hide_selectors
        .into_iter()
        .filter(|s| !exceptions.contains(s))
        .collect();
    if selectors.is_empty() {
        return None;
    }
    let json = serde_json::to_string(&selectors).ok()?;
    Some(format!(
        "(function(){{try{{var s=document.createElement('style');s.setAttribute('data-rw-adblock','1');s.textContent={}.join(',');(document.head||document.documentElement).appendChild(s);}}catch(e){{}}}})();",
        json
    ))
}

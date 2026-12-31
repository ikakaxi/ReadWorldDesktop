use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

use crate::db::{self, Db};
use crate::extract;
use crate::net;
use crate::settings::{self, AppSettings};

/// 刷新出新文章时弹托盘通知（设置开关控制）。
fn notify_new_articles(app: &tauri::AppHandle, state: &AppState, new_total: i64) {
    if new_total <= 0 || !state.settings().new_article_notify {
        return;
    }
    use tauri_plugin_notification::NotificationExt;
    let _ = app
        .notification()
        .builder()
        .title("Read World")
        .body(format!("有 {new_total} 篇新文章"))
        .show();
}

/// 把托盘 tooltip 更新为当前未读总数。
pub fn update_tray_tooltip(app: &tauri::AppHandle, state: &AppState) {
    let unread = state
        .db
        .unread_by_feed()
        .map(|m| m.values().sum::<i64>())
        .unwrap_or(0);
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(if unread > 0 {
            format!("Read World（{unread} 条未读）")
        } else {
            "Read World".into()
        }));
    }
}

pub struct AppState {
    pub db: Arc<Db>,
    pub settings: Mutex<AppSettings>,
    pub refreshing: AtomicBool,
}

impl AppState {
    pub fn new() -> Result<Self, String> {
        Ok(AppState {
            db: Arc::new(Db::open()?),
            settings: Mutex::new(settings::load()),
            refreshing: AtomicBool::new(false),
        })
    }

    pub fn settings(&self) -> AppSettings {
        self.settings.lock().unwrap().clone()
    }

    fn client_with_proxy(&self, use_proxy: bool) -> Result<reqwest::Client, String> {
        let s = self.settings();
        let enabled = use_proxy && !s.proxy_address.trim().is_empty();
        net::build_client(enabled, &s.proxy_address)
    }

    /// 是否已填写代理地址（未填写时代理开关无意义）
    fn proxy_address_configured(&self) -> bool {
        !self.settings().proxy_address.trim().is_empty()
    }

    /// 全局代理是否生效（全局开关打开且地址非空）
    fn global_proxy_active(&self) -> bool {
        let s = self.settings();
        s.proxy_enabled && !s.proxy_address.trim().is_empty()
    }

    /// 分组（或订阅源所属分组；None 归入默认分组）是否走代理。
    /// 全局代理打开时始终为真；否则看分组自身的 use_proxy 配置。
    fn group_proxy_enabled(&self, group_id: Option<i64>) -> bool {
        let s = self.settings();
        if !self.proxy_address_configured() {
            return false;
        }
        if s.proxy_enabled {
            return true;
        }
        let Ok(groups) = self.db.get_groups() else {
            return false;
        };
        let gid = match group_id {
            Some(id) => Some(id),
            None => groups
                .iter()
                .find(|g| g.is_default)
                .or_else(|| groups.first())
                .map(|g| g.id),
        };
        gid.and_then(|id| groups.iter().find(|g| g.id == id))
            .map(|g| g.use_proxy)
            .unwrap_or(false)
    }

    /// 单个订阅源有效代理：全局代理 > 订阅源自身开关 > 所属分组开关。
    fn feed_uses_proxy(&self, feed: &db::Feed) -> bool {
        let s = self.settings();
        if !self.proxy_address_configured() {
            return false;
        }
        if s.proxy_enabled || feed.use_proxy {
            return true;
        }
        self.group_proxy_enabled(feed.group_id)
    }
}

/// 刷新循环内按需缓存直连/代理两个 HTTP 客户端，避免每条订阅源重复建客户端。
fn cached_client(
    state: &AppState,
    use_proxy: bool,
    cache: &mut [Option<reqwest::Client>; 2],
) -> Result<reqwest::Client, String> {
    let idx = if use_proxy { 1 } else { 0 };
    if cache[idx].is_none() {
        cache[idx] = Some(state.client_with_proxy(use_proxy)?);
    }
    Ok(cache[idx].as_ref().unwrap().clone())
}

#[derive(Serialize, Clone)]
pub struct TreeDataFull {
    pub groups: Vec<db::Group>,
    pub feeds: Vec<db::Feed>,
    pub unread_by_feed: std::collections::HashMap<i64, i64>,
    pub total_unread: i64,
    pub starred_count: i64,
    pub default_group_id: i64,
}

fn emit_status(app: &tauri::AppHandle, text: &str) {
    let _ = app.emit("status", text.to_string());
}

#[derive(Serialize, Clone)]
struct Progress {
    done: usize,
    total: usize,
    message: String,
}

// ---------- 侧栏 / 列表 ----------

#[tauri::command]
pub fn get_tree(state: tauri::State<AppState>) -> Result<TreeDataFull, String> {
    let groups = state.db.get_groups()?;
    let feeds = state.db.get_feeds()?;
    let unread = state.db.unread_by_feed()?;
    let total = state.db.total_unread()?;
    let starred_count = state.db.starred_count()?;
    let default_group_id = groups
        .iter()
        .find(|g| g.is_default)
        .or_else(|| groups.first())
        .map(|g| g.id)
        .unwrap_or(-1);
    Ok(TreeDataFull {
        groups,
        feeds,
        unread_by_feed: unread,
        total_unread: total,
        starred_count,
        default_group_id,
    })
}

#[tauri::command]
pub fn get_articles(
    state: tauri::State<AppState>,
    scope: db::ArticleScope,
    search: String,
    unread_only: bool,
    limit: i64,
    offset: i64,
) -> Result<db::ArticlePage, String> {
    state.db.get_articles(
        &scope,
        &search,
        unread_only,
        limit.clamp(1, 200),
        offset.max(0),
    )
}

#[tauri::command]
pub fn get_article(state: tauri::State<AppState>, id: i64) -> Result<Option<db::Article>, String> {
    state.db.get_article(id)
}

/// 记录当前设备上最近一次打开阅读该文章的时间，供「最近阅读」筛选使用。
#[tauri::command]
pub fn touch_article_read(state: tauri::State<AppState>, id: i64) -> Result<(), String> {
    state.db.touch_article_read(id)
}

#[tauri::command]
pub fn set_article_read(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    read: bool,
) -> Result<(), String> {
    state.db.set_article_read(id, read)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn set_article_starred(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    starred: bool,
) -> Result<(), String> {
    state.db.set_article_starred(id, starred)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn mark_all_read(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    scope: db::ArticleScope,
    unread_only: bool,
) -> Result<(), String> {
    state.db.mark_all_read(&scope, unread_only)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn delete_read_articles(state: tauri::State<AppState>) -> Result<(), String> {
    state.db.delete_read_articles()
}

// ---------- 订阅源 / 分组管理 ----------

#[derive(Serialize, Deserialize, Clone)]
pub struct FeedCandidate {
    pub title: String,
    pub url: String,
    pub site_url: String,
}

#[derive(Serialize, Clone)]
pub struct DiscoveredSite {
    pub site_name: String,
    pub feeds: Vec<FeedCandidate>,
}

#[derive(Serialize, Clone)]
pub struct FailedFeed {
    pub title: String,
    pub url: String,
    pub reason: String,
}

#[derive(Serialize, Clone)]
pub struct AddFeedsResult {
    pub added: i64,
    pub moved: i64,
    pub skipped: i64,
    pub failed: Vec<FailedFeed>,
}

/// 把底层抓取/解析错误归类成简短中文原因，显示在失败提示里。
fn friendly_feed_error(e: &str) -> String {
    let lower = e.to_lowercase();
    if lower.contains("dns")
        || lower.contains("lookup")
        || lower.contains("resolve")
        || lower.contains("name or service not known")
        || lower.contains("failed to lookup address")
        || lower.contains("no such host")
        || lower.contains("11001")
        || e.contains("不知道这样的主机")
    {
        "域名无法解析".into()
    } else if lower.contains("timed out") || lower.contains("timeout") || e.contains("超时") {
        "请求超时".into()
    } else if lower.contains("certificate") || lower.contains("tls") || lower.contains("ssl") {
        "证书或 TLS 握手失败".into()
    } else if lower.contains("connection refused") {
        "连接被拒绝".into()
    } else if lower.contains("connection reset") {
        "连接被重置".into()
    } else if let Some(code) = e.strip_prefix("HTTP ") {
        format!("服务器返回 HTTP {}", code.trim())
    } else if e.contains("不是有效") || e.contains("解析失败") {
        "不是有效的 RSS/Atom 订阅源".into()
    } else if lower.contains("redirect") || e.contains("重定向") {
        "重定向过多或异常".into()
    } else {
        "网络请求失败".into()
    }
}

/// 第一步：抓取网页地址，发现其下的订阅源候选（只返回标题/地址，不写库）。
#[tauri::command]
pub async fn discover_feeds(
    state: tauri::State<'_, AppState>,
    url: String,
    group_id: Option<i64>,
) -> Result<DiscoveredSite, String> {
    let use_proxy = state.group_proxy_enabled(group_id);
    let client = state.client_with_proxy(use_proxy)?;
    let (site_name, candidates) = net::discover_feed_candidates(&client, &url).await?;
    let feeds = candidates
        .into_iter()
        .map(|(title, feed_url, site_url)| FeedCandidate {
            title,
            url: feed_url,
            site_url,
        })
        .collect();
    Ok(DiscoveredSite { site_name, feeds })
}

/// 第二步：按用户勾选的候选订阅源写入数据库。
/// as_group = true（网页地址下发现多个订阅源）时，网页地址对应一个站点分组，
/// 勾选的子源作为该分组下的内容；否则作为单个订阅源加入所选分组。
#[tauri::command]
pub async fn add_selected_feeds(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    group_id: Option<i64>,
    custom_name: Option<String>,
    site_name: Option<String>,
    as_group: bool,
    feeds: Vec<FeedCandidate>,
) -> Result<AddFeedsResult, String> {
    if feeds.is_empty() {
        return Err("请至少选择一个订阅源。".into());
    }
    let use_proxy = state.group_proxy_enabled(group_id);
    let client = state.client_with_proxy(use_proxy)?;
    let custom = custom_name.unwrap_or_default();
    // 并发抓取勾选的订阅源（保留用户勾选顺序），加快多子源添加
    let total = feeds.len();
    let mut js: tokio::task::JoinSet<(
        usize,
        FeedCandidate,
        Result<(net::ParsedFeedData, String, String), String>,
    )> = tokio::task::JoinSet::new();
    for (idx, item) in feeds.into_iter().enumerate() {
        let client = client.clone();
        js.spawn(async move {
            let r = match tokio::time::timeout(
                std::time::Duration::from_secs(12),
                net::fetch_feed(&client, &item.url),
            )
            .await
            {
                Ok(r) => r,
                Err(_) => Err("抓取超时".to_string()),
            };
            (idx, item, r)
        });
    }
    let mut ordered: Vec<Option<(
        FeedCandidate,
        Result<(net::ParsedFeedData, String, String), String>,
    )>> = (0..total).map(|_| None).collect();
    while let Some(res) = js.join_next().await {
        if let Ok((idx, item, r)) = res {
            if idx < ordered.len() {
                ordered[idx] = Some((item, r));
            }
        }
    }
    let mut pending: Vec<(net::ParsedFeedData, String, String, String)> = Vec::new();
    // 已存在订阅源：不重复抓取入库，但记录原分组，指定目标分组时移动到目标分组
    let mut existing: Vec<(i64, Option<i64>)> = Vec::new();
    let mut skipped = 0i64;
    let mut failed: Vec<FailedFeed> = Vec::new();
    let mut seen_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_feed_urls: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (item, r) in ordered.into_iter().flatten() {
        let display = if item.title.trim().is_empty() {
            item.url.clone()
        } else {
            item.title.trim().to_string()
        };
        if !seen_urls.insert(item.url.clone()) {
            skipped += 1;
            continue;
        }
        match r {
            Ok((parsed, feed_url, fetched_site_url)) => {
                let site_url = if item.site_url.trim().is_empty() {
                    fetched_site_url
                } else {
                    item.site_url.clone()
                };
                if !seen_feed_urls.insert(feed_url.clone()) {
                    skipped += 1;
                    continue;
                }
                if let Some(found) = state.db.get_feed_by_url(&feed_url)? {
                    existing.push((found.id, found.group_id));
                    continue;
                }
                pending.push((parsed, feed_url, site_url, display));
            }
            Err(e) => failed.push(FailedFeed {
                title: display,
                url: item.url.clone(),
                reason: friendly_feed_error(&e),
            }),
        }
    }
    if pending.is_empty() && existing.is_empty() {
        // 即使全部失败/全部已存在也返回结构化结果，前端提示格式与首次添加保持一致
        return Ok(AddFeedsResult {
            added: 0,
            moved: 0,
            skipped,
            failed,
        });
    }
    let items_of = |parsed: &net::ParsedFeedData| {
        parsed
            .items
            .iter()
            .map(|it| {
                (
                    it.guid.clone(),
                    it.title.clone(),
                    extract::to_plain_text(&it.summary, 220),
                    it.content.clone(),
                    it.author.clone(),
                    it.link.clone(),
                    it.published.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let mut added = 0i64;
    let mut moved = 0i64;
    // 确定本次添加/移动的目标分组：多子源站点分组按名称查找或新建；普通添加用所选分组
    let target_gid: Option<i64> = if as_group {
        let group_name = if !custom.trim().is_empty() {
            custom.trim().to_string()
        } else if let Some(sn) = site_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            sn.to_string()
        } else {
            url::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(|s| s.to_string()))
                .unwrap_or_else(|| url.clone())
        };
        let groups = state.db.get_groups()?;
        match groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(&group_name))
        {
            Some(g) => Some(g.id),
            None => Some(state.db.add_group(&group_name)?),
        }
    } else {
        group_id
    };
    // 已存在订阅源：目标分组不同时移动到目标分组；同组则跳过
    if let Some(gid) = target_gid {
        for (fid, old_group) in existing {
            if old_group != Some(gid) {
                state.db.move_feed(fid, Some(gid))?;
                moved += 1;
            } else {
                skipped += 1;
            }
        }
    } else {
        skipped += existing.len() as i64;
    }
    if as_group {
        let gid = target_gid.ok_or_else(|| "目标分组不存在".to_string())?;
        for (parsed, feed_url, site_url, title) in pending {
            let title = if !parsed.title.trim().is_empty() {
                parsed.title.clone()
            } else if !title.trim().is_empty() {
                title
            } else {
                feed_url.clone()
            };
            let feed = db::Feed {
                id: 0,
                group_id: Some(gid),
                title,
                url: feed_url,
                site_url,
                description: parsed.description.clone(),
                last_updated: String::new(),
                notify: true,
                use_proxy: false,
            };
            let new_id = state.db.add_feed(&feed)?;
            state.db.upsert_articles(new_id, &items_of(&parsed))?;
            added += 1;
        }
    } else {
        for (parsed, feed_url, site_url, title) in pending {
            let title = if !custom.trim().is_empty() {
                custom.trim().to_string()
            } else if !parsed.title.trim().is_empty() {
                parsed.title.clone()
            } else if !title.trim().is_empty() {
                title
            } else {
                feed_url.clone()
            };
            let feed = db::Feed {
                id: 0,
                group_id: target_gid,
                title,
                url: feed_url,
                site_url,
                description: parsed.description.clone(),
                last_updated: String::new(),
                notify: true,
                use_proxy: false,
            };
            let new_id = state.db.add_feed(&feed)?;
            state.db.upsert_articles(new_id, &items_of(&parsed))?;
            added += 1;
        }
    }
    crate::sync::trigger(app);
    Ok(AddFeedsResult {
        added,
        moved,
        skipped,
        failed,
    })
}

#[tauri::command]
pub fn add_group(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    name: String,
) -> Result<db::Group, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("分组名不能为空".into());
    }
    // 重名直接返回已有分组
    let groups = state.db.get_groups()?;
    if let Some(g) = groups.iter().find(|g| g.name.eq_ignore_ascii_case(name)) {
        return Ok(g.clone());
    }
    let id = state.db.add_group(name)?;
    crate::sync::trigger(app);
    let groups = state.db.get_groups()?;
    groups
        .into_iter()
        .find(|g| g.id == id)
        .ok_or_else(|| "新建分组失败".to_string())
}

#[tauri::command]
pub fn rename_feed(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    title: String,
) -> Result<(), String> {
    state.db.rename_feed(id, &title)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn rename_group(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    name: String,
) -> Result<(), String> {
    state.db.rename_group(id, &name)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn delete_feed(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
) -> Result<(), String> {
    state.db.delete_feed(id)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn delete_group(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
) -> Result<(), String> {
    if let Some(g) = state.db.get_groups()?.into_iter().find(|g| g.id == id) {
        if g.is_default {
            return Err("默认分组不能删除".into());
        }
    }
    state.db.delete_group(id)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn move_feed(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    group_id: Option<i64>,
) -> Result<(), String> {
    state.db.move_feed(id, group_id)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn set_feed_proxy(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    enabled: bool,
) -> Result<(), String> {
    state.db.set_feed_proxy(id, enabled)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn set_group_proxy(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    enabled: bool,
) -> Result<(), String> {
    state.db.set_group_proxy(id, enabled)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn set_group_pinned(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    id: i64,
    pinned: bool,
) -> Result<(), String> {
    state.db.set_group_pinned(id, pinned)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn reorder_groups(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    ids: Vec<i64>,
) -> Result<(), String> {
    state.db.reorder_groups(&ids)?;
    crate::sync::trigger(app);
    Ok(())
}

#[tauri::command]
pub fn reorder_feeds(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    ids: Vec<i64>,
) -> Result<(), String> {
    state.db.reorder_feeds(&ids)?;
    crate::sync::trigger(app);
    Ok(())
}

// ---------- 刷新 ----------

async fn fetch_and_store(
    db: &Db,
    client: &reqwest::Client,
    feed: &db::Feed,
) -> Result<i64, String> {
    let (parsed, _feed_url, site_url) = net::fetch_feed(client, &feed.url).await?;
    let items: Vec<(String, String, String, String, String, String, String)> = parsed
        .items
        .iter()
        .map(|it| {
            (
                it.guid.clone(),
                it.title.clone(),
                extract::to_plain_text(&it.summary, 220),
                it.content.clone(),
                it.author.clone(),
                it.link.clone(),
                it.published.clone(),
            )
        })
        .collect();
    let added = db.upsert_articles(feed.id, &items)?;
    let mut f = feed.clone();
    f.last_updated = db::now_iso();
    if f.site_url.is_empty() {
        f.site_url = site_url;
    }
    db.update_feed_meta(&f)?;
    Ok(added)
}

fn begin_refresh(state: &AppState) -> Result<(), String> {
    if state.refreshing.swap(true, Ordering::SeqCst) {
        return Err("已有刷新任务进行中".into());
    }
    Ok(())
}

fn end_refresh(state: &AppState) {
    state.refreshing.store(false, Ordering::SeqCst);
}

#[tauri::command]
pub async fn refresh_feed(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    feed_id: i64,
) -> Result<i64, String> {
    begin_refresh(&state)?;
    let feed = state.db.get_feed(feed_id)?.ok_or("订阅源不存在")?;
    let client = state.client_with_proxy(state.feed_uses_proxy(&feed))?;
    let result = async {
        emit_status(&app, &format!("正在刷新订阅源：{}…", feed.title));
        let added = fetch_and_store(&state.db, &client, &feed).await?;
        emit_status(
            &app,
            &format!("刷新完成：{} 新增 {added} 篇", feed.title),
        );
        let _ = app.emit("refresh-done", added);
        notify_new_articles(&app, &state, added);
        update_tray_tooltip(&app, &state);
        Ok::<i64, String>(added)
    }
    .await;
    end_refresh(&state);
    let _ = app.emit("refresh-end", ());
    crate::sync::trigger(app.clone());
    result
}

/// 并发刷新一批订阅源（最多 4 路），返回（新增总数, 失败订阅源标题）。
async fn refresh_feeds_batch(
    app: &tauri::AppHandle,
    state: &AppState,
    feeds: Vec<db::Feed>,
    label: &str,
) -> Result<(i64, Vec<String>), String> {
    let total = feeds.len();
    if total == 0 {
        return Ok((0, Vec::new()));
    }
    let db = state.db.clone();
    let mut clients: [Option<reqwest::Client>; 2] = [None, None];
    let mut plans: Vec<(db::Feed, reqwest::Client)> = Vec::with_capacity(total);
    for feed in feeds {
        let use_proxy = state.feed_uses_proxy(&feed);
        let client = cached_client(state, use_proxy, &mut clients)?;
        plans.push((feed, client));
    }
    let mut iter = plans.into_iter();
    let mut js: tokio::task::JoinSet<(db::Feed, Result<i64, String>)> =
        tokio::task::JoinSet::new();
    for _ in 0..4.min(total) {
        if let Some((feed, client)) = iter.next() {
            let db = db.clone();
            js.spawn(async move {
                let r = fetch_and_store(&db, &client, &feed).await;
                (feed, r)
            });
        }
    }
    let mut done = 0usize;
    let mut new_total = 0i64;
    let mut failed: Vec<String> = Vec::new();
    while done < total {
        let Some(res) = js.join_next().await else {
            break;
        };
        match res {
            Ok((feed, Ok(n))) => {
                new_total += n;
                let _ = app.emit(
                    "status",
                    format!("已刷新 {}/{}：{}", done + 1, total, feed.title),
                );
            }
            Ok((feed, Err(_))) => {
                let _ = app.emit(
                    "status",
                    format!("刷新失败 {}/{}：{}", done + 1, total, feed.title),
                );
                failed.push(feed.title);
            }
            Err(_) => {}
        }
        done += 1;
        let _ = app.emit(
            "refresh-progress",
            Progress {
                done,
                total,
                message: format!("正在刷新：{label}（{done}/{total}）"),
            },
        );
        if let Some((feed, client)) = iter.next() {
            let db = db.clone();
            js.spawn(async move {
                let r = fetch_and_store(&db, &client, &feed).await;
                (feed, r)
            });
        }
    }
    Ok((new_total, failed))
}

fn refresh_done_message(prefix: &str, new_total: i64, failed: &[String]) -> String {
    let mut msg = format!("{prefix} 新增 {new_total} 篇文章");
    if !failed.is_empty() {
        let shown: Vec<String> = failed.iter().take(3).cloned().collect();
        let more = if failed.len() > 3 {
            format!(" 等 {} 个", failed.len())
        } else {
            String::new()
        };
        msg.push_str(&format!("；{} 个订阅源刷新失败：{}{}", failed.len(), shown.join("、"), more));
    }
    msg
}

#[tauri::command]
pub async fn refresh_group(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    group_id: i64,
) -> Result<i64, String> {
    begin_refresh(&state)?;
    let result = async {
        let groups = state.db.get_groups()?;
        let default_id = groups
            .iter()
            .find(|g| g.is_default)
            .or_else(|| groups.first())
            .map(|g| g.id)
            .unwrap_or(-1);
        let feeds: Vec<db::Feed> = state
            .db
            .get_feeds()?
            .into_iter()
            .filter(|f| f.group_id == Some(group_id) || (f.group_id.is_none() && group_id == default_id))
            .collect();
        let group_name = groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let (new_total, failed) =
            refresh_feeds_batch(&app, &state, feeds, &format!("分组 {group_name}")).await?;
        emit_status(
            &app,
            &refresh_done_message(&format!("刷新完成：分组 {group_name}"), new_total, &failed),
        );
        let _ = app.emit("refresh-done", new_total);
        notify_new_articles(&app, &state, new_total);
        update_tray_tooltip(&app, &state);
        Ok::<i64, String>(new_total)
    }
    .await;
    end_refresh(&state);
    let _ = app.emit("refresh-end", ());
    crate::sync::trigger(app.clone());
    result
}

#[tauri::command]
pub async fn refresh_all(app: tauri::AppHandle, state: tauri::State<'_, AppState>) -> Result<i64, String> {
    begin_refresh(&state)?;
    let result = async {
        let feeds = state.db.get_feeds()?;
        let (new_total, failed) = refresh_feeds_batch(&app, &state, feeds, "全部订阅源").await?;
        emit_status(&app, &refresh_done_message("刷新完成", new_total, &failed));
        let _ = app.emit("refresh-done", new_total);
        notify_new_articles(&app, &state, new_total);
        update_tray_tooltip(&app, &state);
        Ok::<i64, String>(new_total)
    }
    .await;
    end_refresh(&state);
    let _ = app.emit("refresh-end", ());
    crate::sync::trigger(app.clone());
    result
}

// ---------- 全文按需抓取 ----------

#[tauri::command]
pub async fn fetch_article_full_text(
    state: tauri::State<'_, AppState>,
    article_id: i64,
) -> Result<String, String> {
    let article = state
        .db
        .get_article(article_id)?
        .ok_or("文章不存在")?;
    if article.url.trim().is_empty() {
        return Err("该文章没有原文链接".into());
    }
    let feed = state.db.get_feed(article.feed_id)?;
    let use_proxy = match feed {
        Some(f) => state.feed_uses_proxy(&f),
        None => state.global_proxy_active(),
    };
    let client = state.client_with_proxy(use_proxy)?;
    let (page_html, _ct, final_url) = net::get_text(&client, &article.url).await?;
    let extracted = extract::extract(&page_html, &article.summary, &final_url);
    if extracted.trim().is_empty() {
        return Err("未能提取出正文".into());
    }
    state
        .db
        .update_article_extracted_content(article_id, &extracted)?;
    Ok(extracted)
}

// ---------- OPML 导入 / 导出 ----------

// 原生对话框防重入闸门：进行中的第二次调用返回 __busy__；上一次结束后 1 秒内的补发调用返回 __replay__。
// WebView2 在原生对话框关闭后会补发点击导致命令被二次调用（文件对话框弹两次），
// 在命令入口兜底，无论补发从哪条路径进来都开不出第二个对话框。
// 两种拒绝用不同错误串区分，前端对 __replay__ 完全静默、对 __busy__ 提示导入进行中。
struct OpmlGate {
    in_flight: AtomicBool,
    last_done: Mutex<Option<std::time::Instant>>,
    in_flight_since: Mutex<Option<std::time::Instant>>,
    replay_ms: u64,
}

impl OpmlGate {
    const fn new(replay_ms: u64) -> Self {
        OpmlGate {
            in_flight: AtomicBool::new(false),
            last_done: Mutex::new(None),
            in_flight_since: Mutex::new(None),
            replay_ms,
        }
    }

    /// 返回空串表示放行，否则为拒绝错误串。
    fn enter(&self) -> &'static str {
        if self.in_flight.swap(true, Ordering::SeqCst) {
            // 已有操作在跑；但若在跑状态持续超过 10 分钟（如上一次异常退出没走到释放），
            // 视为卡死，接管放行，避免之后永远 __busy__ 假进度
            let stale = self
                .in_flight_since
                .lock()
                .ok()
                .and_then(|g| *g)
                .map(|t| t.elapsed() > std::time::Duration::from_secs(600))
                .unwrap_or(false);
            if stale {
                if let Ok(mut g) = self.in_flight_since.lock() {
                    *g = Some(std::time::Instant::now());
                }
                return "";
            }
            return "__busy__";
        }
        if let Ok(mut g) = self.in_flight_since.lock() {
            *g = Some(std::time::Instant::now());
        }
        if self.replay_ms > 0 {
            if let Ok(guard) = self.last_done.lock() {
                if let Some(t) = *guard {
                    if t.elapsed() < std::time::Duration::from_millis(self.replay_ms) {
                        self.in_flight.store(false, Ordering::SeqCst);
                        return "__replay__";
                    }
                }
            }
        }
        ""
    }

    fn exit(&self) {
        if let Ok(mut t) = self.last_done.lock() {
            *t = Some(std::time::Instant::now());
        }
        if let Ok(mut g) = self.in_flight_since.lock() {
            *g = None;
        }
        self.in_flight.store(false, Ordering::SeqCst);
    }
}

// 选文件与导出（原生保存对话框）各自独立闸门：导入取消后立刻点导出不会被导入的 __replay__ 窗口误伤。
static OPML_PICK_GATE: OpmlGate = OpmlGate::new(1000);
static OPML_EXPORT_GATE: OpmlGate = OpmlGate::new(1000);
// 导入本身不再开原生对话框，只防并发重入；不做 1 秒静默丢弃（选完文件点确认可能很快）
static OPML_IMPORT_GATE: OpmlGate = OpmlGate::new(0);

// 导入取消标志：前端「停止导入」置位，导入流程检测到后中止在途请求并入库已完成的部分
static OPML_CANCEL: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn cancel_import() {
    OPML_CANCEL.store(true, Ordering::SeqCst);
}

// 第一步：弹出原生文件对话框，解析 OPML 并把条目交给前端勾选（默认全选）。
#[tauri::command]
pub async fn pick_opml_file(app: tauri::AppHandle) -> Result<Vec<crate::opml::OpmlEntry>, String> {
    let gate = OPML_PICK_GATE.enter();
    if !gate.is_empty() {
        return Err(gate.into());
    }
    let r = pick_opml_file_impl(app).await;
    OPML_PICK_GATE.exit();
    r
}

async fn pick_opml_file_impl(app: tauri::AppHandle) -> Result<Vec<crate::opml::OpmlEntry>, String> {
    let _ = app.emit("status", "请在弹出的窗口中选择 OPML 文件…");
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("OPML 文件", &["opml", "xml"])
        .add_filter("所有文件", &["*"])
        .pick_file()
        .await
    else {
        return Err("__cancelled__".into());
    };
    let text = std::fs::read_to_string(file.path())
        .map_err(|e| format!("读取文件失败：{e}"))?;
    let entries = crate::opml::parse(&text)?;
    if entries.is_empty() {
        return Err("OPML 文件中没有订阅源。".into());
    }
    Ok(entries)
}

// 第二步：前端勾选完成后，只导入被选中的条目。
#[tauri::command]
pub async fn import_opml(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    entries: Vec<crate::opml::OpmlEntry>,
) -> Result<String, String> {
    let gate = OPML_IMPORT_GATE.enter();
    if !gate.is_empty() {
        return Err(gate.into());
    }
    // 新导入开始时清除上一次的取消标记
    OPML_CANCEL.store(false, Ordering::SeqCst);
    let r = import_opml_impl(app, state, entries).await;
    OPML_IMPORT_GATE.exit();
    r
}

async fn import_opml_impl(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    entries: Vec<crate::opml::OpmlEntry>,
) -> Result<String, String> {
    if entries.is_empty() {
        return Err("请至少选择一个订阅源。".into());
    }
    let _ = app.emit(
        "status",
        format!("已选择 {} 个订阅源，正在比对已有订阅…", entries.len()),
    );
    let feeds = state.db.get_feeds()?;
    let groups = state.db.get_groups()?;
    let default_group_id = groups
        .iter()
        .find(|g| g.is_default)
        .or_else(|| groups.first())
        .map(|g| g.id)
        .unwrap_or(-1);
    let mut existing_urls: std::collections::HashSet<String> =
        feeds.into_iter().map(|f| f.url).collect();
    let mut group_map: std::collections::HashMap<String, i64> =
        groups.into_iter().map(|g| (g.name, g.id)).collect();

    // 判重辅助：规范化比较（大小写/尾斜杠/http与https 等价）。
    // 抓取重定向后入库的是最终地址，与 OPML 里的原始地址可能不一致，
    // 只做精确匹配会导致同一文件重复导入时判重失效、重复抓取。
    fn norm_url(u: &str) -> String {
        let mut s = u.trim().to_lowercase();
        if let Some(r) = s.strip_prefix("http://") {
            s = format!("https://{r}");
        }
        while s.ends_with('/') {
            s.pop();
        }
        s
    }
    let mut existing_norm: std::collections::HashSet<String> =
        existing_urls.iter().map(|u| norm_url(u)).collect();

    // 第一步：串行登记分组、剔除已存在的地址
    struct Plan {
        title: String,
        url: String,
        site_url: String,
        group_id: Option<i64>,
        use_proxy: bool,
    }
    let mut plans: Vec<Plan> = Vec::new();
    let mut skipped = 0usize;
    for e in entries.iter() {
        if existing_urls.contains(&e.url) || existing_norm.contains(&norm_url(&e.url)) {
            skipped += 1;
            continue;
        }
        let group_id = match e.group.clone().filter(|s| !s.trim().is_empty()) {
            Some(gname) => {
                let gid = match group_map.get(&gname) {
                    Some(id) => *id,
                    None => {
                        let id = state.db.add_group(&gname)?;
                        group_map.insert(gname, id);
                        id
                    }
                };
                Some(gid)
            }
            None => Some(default_group_id),
        };
        let use_proxy = state.group_proxy_enabled(group_id);
        plans.push(Plan {
            title: e.title.clone(),
            url: e.url.clone(),
            site_url: e.site_url.clone(),
            group_id,
            use_proxy,
        });
    }

    // 第二步：并发抓取（8 路），每完成一个推进一次进度，避免逐条串行时长时间无进度。
    // 全部已存在时不发「开始抓取」事件，按钮保持「导入 / 导出」不变
    let total = plans.len();
    if total > 0 {
        let _ = app.emit("opml-import-start", ());
        let _ = app.emit("status", format!("其中 {} 个为新订阅源，开始抓取…", total));
    }
    let mut js = tokio::task::JoinSet::new();
    let mut clients: [Option<reqwest::Client>; 2] = [None, None];
    for (idx, p) in plans.iter().enumerate() {
        let client = cached_client(&state, p.use_proxy, &mut clients)?;
        let url = p.url.clone();
        js.spawn(async move { (idx, net::fetch_feed(&client, &url).await) });
    }
    let mut results: Vec<Option<Result<(net::ParsedFeedData, String, String), String>>> =
        (0..total).map(|_| None).collect();
    let mut done = 0usize;
    let mut cancelled = false;
    // select! 每 200ms 检查一次取消标志：取消时中止全部在途请求（不用等它们超时）
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(200));
    loop {
        tokio::select! {
            res = js.join_next() => {
                match res {
                    Some(Ok((idx, r))) => {
                        results[idx] = Some(r);
                        let _ = app.emit(
                            "status",
                            format!("正在导入 {}/{}：{}", done + 1, total, plans[idx].title),
                        );
                    }
                    Some(Err(_)) => {}
                    None => break,
                }
                done += 1;
            }
            _ = tick.tick() => {
                if OPML_CANCEL.load(Ordering::SeqCst) {
                    let _ = app.emit("status", "正在取消导入…");
                    js.abort_all();
                    while js.join_next().await.is_some() {}
                    cancelled = true;
                    break;
                }
            }
        }
    }

    // 第三步：按原顺序入库
    let mut added = 0usize;
    let mut failed_titles: Vec<String> = Vec::new();
    for (p, r) in plans.into_iter().zip(results) {
        let (parsed, feed_url, site_url_resolved) = match r {
            Some(Ok(v)) => v,
            Some(Err(_)) => {
                // 抓取失败（网络受限/站点反爬）：不入库，明细汇报，下次导入仍会重试
                failed_titles.push(p.title);
                continue;
            }
            None => {
                skipped += 1;
                continue;
            }
        };
        if existing_urls.contains(&feed_url) {
            skipped += 1;
            continue;
        }
        let feed = db::Feed {
            id: 0,
            group_id: p.group_id,
            title: p.title,
            url: feed_url.clone(),
            site_url: if p.site_url.trim().is_empty() { site_url_resolved } else { p.site_url },
            description: parsed.description,
            last_updated: String::new(),
            notify: true,
            use_proxy: false,
        };
        let new_id = state.db.add_feed(&feed)?;
        let items: Vec<(String, String, String, String, String, String, String)> = parsed
            .items
            .iter()
            .map(|it| {
                (
                    it.guid.clone(),
                    it.title.clone(),
                    extract::to_plain_text(&it.summary, 220),
                    it.content.clone(),
                    it.author.clone(),
                    it.link.clone(),
                    it.published.clone(),
                )
            })
            .collect();
        let _ = state.db.upsert_articles(new_id, &items);
        existing_urls.insert(feed_url.clone());
        existing_norm.insert(norm_url(&feed_url));
        added += 1;
    }
    let mut msg = if cancelled {
        format!("导入已取消：已新增 {added} 个订阅源")
    } else {
        format!("导入完成：新增 {added} 个订阅源，跳过 {skipped} 个")
    };
    if !failed_titles.is_empty() {
        let shown: Vec<String> = failed_titles.iter().take(3).cloned().collect();
        let more = if failed_titles.len() > 3 {
            format!(" 等{}个", failed_titles.len())
        } else {
            String::new()
        };
        msg.push_str(&format!(
            "，失败 {} 个：{}{}（可能被站点拦截或需要开启代理）",
            failed_titles.len(),
            shown.join("、"),
            more
        ));
    }
    let _ = app.emit("status", msg.clone());
    crate::sync::trigger(app.clone());
    Ok(msg)
}

#[tauri::command]
pub async fn export_opml(
    state: tauri::State<'_, AppState>,
    feed_ids: Vec<i64>,
) -> Result<String, String> {
    let gate = OPML_EXPORT_GATE.enter();
    if !gate.is_empty() {
        return Err(gate.into());
    }
    let r = export_opml_impl(state, feed_ids).await;
    OPML_EXPORT_GATE.exit();
    r
}

async fn export_opml_impl(
    state: tauri::State<'_, AppState>,
    feed_ids: Vec<i64>,
) -> Result<String, String> {
    // 只导出前端勾选的订阅源（默认全选）
    let selected: std::collections::HashSet<i64> = feed_ids.into_iter().collect();
    let feeds: Vec<_> = state
        .db
        .get_feeds()?
        .into_iter()
        .filter(|f| selected.contains(&f.id))
        .collect();
    if feeds.is_empty() {
        return Err("请至少选择一个订阅源。".into());
    }
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("OPML 文件", &["opml"])
        .set_file_name("readworld-subscriptions.opml")
        .save_file()
        .await
    else {
        return Err("__cancelled__".into());
    };
    let groups = state.db.get_groups()?;
    let xml = crate::opml::generate(
        &groups.iter().map(|g| (g.id, g.name.clone())).collect::<Vec<_>>(),
        &feeds
            .iter()
            .map(|f| (f.group_id, f.title.clone(), f.url.clone(), f.site_url.clone()))
            .collect::<Vec<_>>(),
    );
    file.write(xml.as_bytes()).await.map_err(|e| format!("写入文件失败：{e}"))?;
    Ok("导出完成".into())
}

// ---------- 图标 / 外链 / 设置 ----------

#[tauri::command]
pub async fn get_icon(
    state: tauri::State<'_, AppState>,
    feed_id: i64,
    site_url: String,
    feed_url: String,
) -> Result<Option<String>, String> {
    let use_proxy = match state.db.get_feed(feed_id)? {
        Some(f) => state.feed_uses_proxy(&f),
        None => state.global_proxy_active(),
    };
    let client = state.client_with_proxy(use_proxy)?;
    Ok(net::get_favicon_data_url(&client, &site_url, &feed_url).await)
}

#[tauri::command]
pub fn open_external(url: String) -> Result<(), String> {
    open::that_detached(url).map_err(|e| e.to_string())
}

/// 窗口标题带未读数（Read World (N)），同步更新托盘 tooltip。
#[tauri::command]
pub fn set_title(app: tauri::AppHandle, state: tauri::State<AppState>, total: i64) -> Result<(), String> {
    if let Some(win) = app.get_window("main") {
        let title = if total > 0 {
            format!("Read World ({total})")
        } else {
            "Read World".into()
        };
        win.set_title(&title).map_err(|e| e.to_string())?;
    }
    update_tray_tooltip(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> Result<AppSettings, String> {
    Ok(state.settings())
}

/// 后台自动刷新调度：设置变更/启动时按间隔重建任务（间隔 <= 0 关闭）。
pub static AUTO_REFRESH_HANDLE: Mutex<Option<tauri::async_runtime::JoinHandle<()>>> =
    Mutex::new(None);

pub fn start_auto_refresh(app: &tauri::AppHandle) {
    let mut guard = AUTO_REFRESH_HANDLE.lock().unwrap();
    if let Some(old) = guard.take() {
        old.abort();
    }
    let minutes = app
        .state::<AppState>()
        .settings
        .lock()
        .map(|s| s.refresh_interval_minutes)
        .unwrap_or(0);
    if minutes <= 0 {
        return;
    }
    let app2 = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let secs = (minutes as u64).saturating_mul(60).max(60);
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
            let state = app2.state::<AppState>();
            if !state.refreshing.load(Ordering::SeqCst) {
                let _ = refresh_all(app2.clone(), state).await;
            }
        }
    });
    *guard = Some(handle);
}

#[tauri::command]
pub fn save_settings(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    new_settings: AppSettings,
) -> Result<(), String> {
    let (old_ads, old_sync) = {
        let cur = state.settings.lock().unwrap();
        (
            cur.block_ads,
            (
                cur.sync_enabled,
                cur.sync_url.clone(),
                cur.sync_token.clone(),
            ),
        )
    };
    let new_ads = new_settings.block_ads;
    let new_sync = (
        new_settings.sync_enabled,
        new_settings.sync_url.clone(),
        new_settings.sync_token.clone(),
    );
    let new_proxy = (new_settings.proxy_enabled, new_settings.proxy_address.clone());
    settings::save(&new_settings)?;
    *state.settings.lock().unwrap() = new_settings;
    // 「网页视图拦截广告」开关立即生效（开启且规则未加载则后台加载）
    if new_ads != old_ads {
        crate::adblock::set_enabled(new_ads);
        if new_ads {
            let (pe, pa) = new_proxy;
            tauri::async_runtime::spawn(crate::adblock::init(pe, pa));
        }
    }
    start_auto_refresh(&app);
    // 仅当同步配置发生变化且启用同步时立即同步一次
    if old_sync != new_sync && new_sync.0 {
        crate::sync::trigger(app.clone());
    }
    Ok(())
}

// ---------- 同步 ----------

#[derive(Serialize)]
pub struct SyncStatus {
    pub enabled: bool,
    pub last_sync_at: String,
    pub last_error: String,
    pub cursor: i64,
    pub pending: i64,
}

#[tauri::command]
pub fn get_sync_status(state: tauri::State<AppState>) -> Result<SyncStatus, String> {
    let s = state.settings();
    Ok(SyncStatus {
        enabled: s.sync_enabled,
        last_sync_at: state.db.get_meta("last_sync_at")?.unwrap_or_default(),
        last_error: state.db.get_meta("last_error")?.unwrap_or_default(),
        cursor: state
            .db
            .get_meta("cursor")?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0),
        pending: state.db.outbox_count()?,
    })
}

#[tauri::command]
pub async fn sync_now(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: Option<String>,
    token: Option<String>,
    enabled: Option<bool>,
) -> Result<crate::sync::SyncSummary, String> {
    if url.is_some() || token.is_some() || enabled.is_some() {
        let mut s = state.settings.lock().unwrap().clone();
        if let Some(u) = url {
            s.sync_url = u.trim().to_string();
        }
        if let Some(t) = token {
            s.sync_token = t.trim().to_string();
        }
        if let Some(e) = enabled {
            s.sync_enabled = e;
        }
        settings::save(&s)?;
        *state.settings.lock().unwrap() = s;
    }
    crate::sync::sync_now_manual(app).await
}

// ---------- 网页视图（原生子 webview） ----------

pub const WEB_LABEL: &str = "web-article";

/// 子 webview 是否被要求保持隐藏（导航加载期间 / 弹窗期间）。
/// 页面加载完成事件据此决定是否 show，避免加载完成把弹窗盖住。
pub static WEB_HIDDEN: AtomicBool = AtomicBool::new(true);

/// 两段式导航的待导航目标：about:blank 清屏帧加载完成后，on_page_load 再导航到该目标。
pub static PENDING_NAV: Mutex<Option<tauri::Url>> = Mutex::new(None);

/// 取走待导航目标（有值说明当前加载的是清屏空白帧）。
pub fn take_pending_nav() -> Option<tauri::Url> {
    PENDING_NAV.lock().unwrap().take()
}

/// 清屏空白帧是否在途（已发起导航但加载完成事件还没到）。
/// 防止对同一空白帧重复导航产生多余的完成事件、误触发退出收起任务。
pub static BLANK_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// 最近一次发起的导航目标 URL。被新导航打断的旧导航也会发出加载完成事件，
/// 事件本身不带导航 ID，
/// 只能用「事件 URL == 最近导航目标」判定归属，废弃事件一律忽略。
pub static LAST_NAV: Mutex<Option<String>> = Mutex::new(None);

/// 发起导航并记录目标（加载完成事件按此过滤归属）。所有子 webview 导航必须走这里。
/// 非空白导航附带 6 秒兜底：站点资源挂死（被墙字体等）时 load 事件永不到达，
/// 这里提前发事件收起加载条（与内容揭示节奏一致），前端另有 20 秒硬兜底。
pub fn nav(
    wv: &tauri::Webview<tauri::Wry>,
    app: &tauri::AppHandle,
    url: &tauri::Url,
) -> Result<(), String> {
    *LAST_NAV.lock().unwrap() = Some(url.as_str().to_string());
    wv.navigate(url.clone()).map_err(|e| e.to_string())?;
    if url.as_str() == "about:blank" {
        schedule_blank_nav_fallback(wv, app);
    } else {
        let app2 = app.clone();
        let target = url.as_str().to_string();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(6));
            // 期间没有切走（仍是最近导航目标）且网页视图可见时，提前收起加载条
            let still_current = LAST_NAV.lock().unwrap().as_deref() == Some(target.as_str());
            if still_current && !WEB_HIDDEN.load(Ordering::SeqCst) {
                let _ = app2.emit("web-loaded", ());
            }
        });
    }
    Ok(())
}

/// 清屏空白帧的加载完成事件未到达（页面空白/导航异常/新建子视图同址导航不触发事件等）时兜底：
/// 短暂等待后若仍卡在空白帧导航中，直接导航待处理目标，避免之后点任何文章都停在空白页。
fn schedule_blank_nav_fallback(wv: &tauri::Webview<tauri::Wry>, app: &tauri::AppHandle) {
    let wv2 = wv.clone();
    let app2 = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1200));
        if BLANK_IN_FLIGHT.load(Ordering::SeqCst) {
            let pending = PENDING_NAV.lock().unwrap().take();
            if let Some(target) = pending {
                BLANK_IN_FLIGHT.store(false, Ordering::SeqCst);
                let _ = nav(&wv2, &app2, &target);
            }
        }
    });
}

/// 退出网页视图的代数：web_exit/web_show 各自推进，使过期的延时收起任务失效。
static WEB_EXIT_GEN: AtomicU64 = AtomicU64::new(0);

/// 重建网页子 webview 前复位导航/显隐状态，避免旧页面遗留的加载完成事件或延时收起任务误作用到新视图。
pub fn reset_web_state_for_recreate() {
    WEB_EXIT_GEN.fetch_add(1, Ordering::SeqCst);
    WEB_HIDDEN.store(true, Ordering::SeqCst);
    BLANK_IN_FLIGHT.store(false, Ordering::SeqCst);
    *PENDING_NAV.lock().unwrap() = None;
    *LAST_NAV.lock().unwrap() = None;
}

/// 延时收起网页视图：
/// 隐藏期间 Chromium 不产新帧、系统缓存最后一帧，带着旧页帧收起的话下次显示必闪现旧页面，
/// 因此清屏空白帧加载完成后留 100ms 一拍让空白帧上屏，再 hide。
/// 期间用户又进入网页视图（web_show/web_exit 推进代数）则不收起，由导航流程管理可见性。
pub fn spawn_delayed_hide(wv: tauri::Webview<tauri::Wry>) {
    std::thread::spawn(move || {
        let gen = WEB_EXIT_GEN.load(Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(100));
        if WEB_EXIT_GEN.load(Ordering::SeqCst) == gen && !WEB_HIDDEN.load(Ordering::SeqCst) {
            WEB_HIDDEN.store(true, Ordering::SeqCst);
            let _ = wv.hide();
        }
    });
}

/// 退出网页视图（选中订阅源/切回纯净视图）：先清屏到空白，空白帧上屏后再收起。
#[tauri::command]
pub fn web_exit(app: tauri::AppHandle) -> Result<(), String> {
    let wv = get_web(&app)?;
    if WEB_HIDDEN.load(Ordering::SeqCst) {
        return Ok(()); // 已隐藏
    }
    // 推进代数使在途的旧延时收起任务失效
    WEB_EXIT_GEN.fetch_add(1, Ordering::SeqCst);
    let current = wv.url().ok().map(|u| u.as_str().to_string());
    if current.as_deref() == Some("about:blank") {
        if BLANK_IN_FLIGHT.load(Ordering::SeqCst) {
            // 空白帧导航在途（如进入网页视图又立刻退出）：清掉待导航目标，
            // 其加载完成事件走 about:blank 分支触发延时收起，不再重复导航
            *PENDING_NAV.lock().unwrap() = None;
            return Ok(());
        }
        // 已在空白页且加载完成（清屏已在途/刚清完）：直接走延时收起
        spawn_delayed_hide(wv);
        return Ok(());
    }
    // 从正式页面清屏：空白帧导航在途，其加载完成事件触发延时收起
    BLANK_IN_FLIGHT.store(true, Ordering::SeqCst);
    *PENDING_NAV.lock().unwrap() = None; // 取消在途两段式导航
    let blank: tauri::Url = "about:blank".parse().expect("about:blank");
    nav(&wv, &app, &blank)?;
    Ok(())
}

fn get_web(app: &tauri::AppHandle) -> Result<tauri::Webview<tauri::Wry>, String> {
    app.get_webview(WEB_LABEL).ok_or_else(|| "网页视图未初始化".into())
}

/// 显示网页视图并导航到 url。url 与当前一致时不重新加载（保留页面状态）；
/// force = true 时强制重新加载（刷新按钮用）。
#[tauri::command]
pub async fn web_show(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    url: String,
    force: Option<bool>,
    feed_id: Option<i64>,
) -> Result<(), String> {
    // 网页视图按全局代理 / 订阅源及其分组配置决定是否走代理；
    // 代理状态变化时按新参数重建子 webview（WebView2 代理只能在环境创建时指定）
    let use_proxy = match feed_id {
        Some(fid) => match state.db.get_feed(fid)? {
            Some(f) => state.feed_uses_proxy(&f),
            None => state.global_proxy_active(),
        },
        None => state.global_proxy_active(),
    };
    crate::ensure_article_webview(&app, use_proxy)?;
    let wv = get_web(&app)?;
    let target: tauri::Url = url.parse().map_err(|e| format!("URL 解析失败：{e}"))?;
    let current = wv.url().ok().map(|u| u.as_str().to_string());
    if force.unwrap_or(false) || current.as_deref() != Some(target.as_str()) {
        // 换文章/强制重载：清空广告拦截记录，盾牌计数归零
        crate::adblock::reset_blocked();
        let _ = app.emit("adblock-reset", ());
        // 推进退出代数：取消在途的 web_exit 延时收起
        WEB_EXIT_GEN.fetch_add(1, Ordering::SeqCst);
        // 网页视图全程保持可见，
        // 严禁 hide/show——隐藏期间 WebView2 不渲染，show 时合成器里仍是旧帧，
        // 会先闪现上一次的页面。先导航 about:blank，空白帧直接覆盖旧画面
        // （旧页面立即消失），其加载完成后再导航真正目标
        if WEB_HIDDEN.load(Ordering::SeqCst) {
            WEB_HIDDEN.store(false, Ordering::SeqCst);
            let _ = wv.show();
        }
        let blank: tauri::Url = "about:blank".parse().expect("about:blank");
        // 新建子视图或加载失败时 url() 可能暂时为空/为 about:blank，按空白页直接导航目标
        let current_is_blank = current
            .as_deref()
            .map(|u| u == blank.as_str())
            .unwrap_or(true);
        if current_is_blank {
            if BLANK_IN_FLIGHT.load(Ordering::SeqCst) {
                // 空白帧导航在途：更新待导航目标即可，其加载完成事件（或兜底定时器）会接手导航
                *PENDING_NAV.lock().unwrap() = Some(target);
                schedule_blank_nav_fallback(&wv, &app);
            } else {
                // 已在空白页且加载完成（启动初始页/刚清完）：直接导航目标
                *PENDING_NAV.lock().unwrap() = None;
                nav(&wv, &app, &target)?;
            }
        } else {
            BLANK_IN_FLIGHT.store(true, Ordering::SeqCst);
            *PENDING_NAV.lock().unwrap() = Some(target);
            nav(&wv, &app, &blank)?;
        }
        Ok(())
    } else {
        WEB_HIDDEN.store(false, Ordering::SeqCst);
        wv.show().map_err(|e| e.to_string())
    }
}

/// 隐藏网页视图（不销毁、不导航，弹窗/切回纯净视图时用）。
#[tauri::command]
pub fn web_hide(app: tauri::AppHandle) -> Result<(), String> {
    let wv = get_web(&app)?;
    WEB_HIDDEN.store(true, Ordering::SeqCst);
    wv.hide().map_err(|e| e.to_string())
}

/// 最近一次同步的网页视图位置大小（逻辑坐标）。重建子视图时用于恢复布局，
/// 否则新建的子视图会停在初始的窗口外小尺寸位置，表现为页面加载了但一片空白。
static WEB_BOUNDS: Mutex<Option<(f64, f64, f64, f64)>> = Mutex::new(None);

pub fn saved_web_bounds() -> Option<(f64, f64, f64, f64)> {
    WEB_BOUNDS.lock().ok().and_then(|g| *g)
}

/// 同步网页视图位置大小（前端阅读器面板的 CSS 逻辑坐标）。
#[tauri::command]
pub fn web_bounds(app: tauri::AppHandle, x: f64, y: f64, width: f64, height: f64) -> Result<(), String> {
    let wv = get_web(&app)?;
    let rect = tauri::Rect {
        position: tauri::LogicalPosition::new(x, y).into(),
        size: tauri::LogicalSize::new(width, height).into(),
    };
    wv.set_bounds(rect).map_err(|e| e.to_string())?;
    if let Ok(mut b) = WEB_BOUNDS.lock() {
        *b = Some((x, y, width, height));
    }
    Ok(())
}

/// 主界面转发来的滚轮量：部分环境把 WM_MOUSEWHEEL 投递给有焦点的主 webview，
/// 而不是光标下的原生子 webview，网页区域就会滚不动；这里在子 webview 内执行 scrollBy 兜底。
#[tauri::command]
pub fn web_scroll(app: tauri::AppHandle, dy: f64, dx: Option<f64>) -> Result<(), String> {
    if WEB_HIDDEN.load(Ordering::SeqCst) {
        return Ok(()); // 弹窗/纯净视图期间子 webview 已隐藏
    }
    let wv = get_web(&app)?;
    let dx = dx.unwrap_or(0.0);
    let js = format!("try{{window.scrollBy({dx},{dy})}}catch(e){{}}");
    wv.eval(&js).map_err(|e| e.to_string())?;
    Ok(())
}

/// 重新加载网页视图当前页面（刷新按钮用）。
#[tauri::command]
pub fn web_reload(app: tauri::AppHandle) -> Result<(), String> {
    let wv = get_web(&app)?;
    wv.eval("location.reload()").map_err(|e| e.to_string())
}

/// 临时暂停/恢复广告拦截。
#[tauri::command]
pub fn adblock_pause(app: tauri::AppHandle, paused: bool) -> Result<(), String> {
    crate::adblock::set_paused(paused);
    let _ = app.emit("adblock-paused", paused);
    Ok(())
}

/// 盾牌下拉菜单里 URL 项的旁路表：菜单项 id 只存下标，选中时按 id 取回完整 URL 复制。
pub static SHIELD_URLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 菜单刚关闭的时刻：菜单开着时再点盾牌，关菜单的点击会穿透到按钮再次触发弹出，
/// 用关闭时间做 300ms 抑制，实现"再点一次=关闭菜单"。
static SHIELD_MENU_CLOSED: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// 菜单正在弹出中（TrackPopupMenu 模态期间）：新调用直接忽略。
static SHIELD_MENU_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 「导入 / 导出」按钮的原生弹出菜单：跨越主界面与文章子 WebView 的层级，
/// 始终绘制在网页视图之上，位置固定锚定在按钮下方，不受页面布局/滚动影响。
static OPML_MENU_OPEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static OPML_MENU_CLOSED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

#[cfg(windows)]
const OPML_ITEM_IMPORT: u32 = 1;
#[cfg(windows)]
const OPML_ITEM_EXPORT: u32 = 2;
#[cfg(windows)]
const OPML_MENU_SUBCLASS_ID: usize = 0x5257_4F50;
#[cfg(windows)]
static OPML_MENU_SCALE_MILLI: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(1000);

#[cfg(windows)]
fn opml_menu_label(item_id: u32) -> Option<&'static str> {
    if item_id == OPML_ITEM_IMPORT {
        Some("导入 OPML")
    } else if item_id == OPML_ITEM_EXPORT {
        Some("导出 OPML")
    } else {
        None
    }
}

#[cfg(windows)]
unsafe fn create_opml_menu_font(scale: f64) -> windows::Win32::Graphics::Gdi::HFONT {
    use windows::core::w;
    use windows::Win32::Graphics::Gdi::{
        CreateFontW, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, FF_DONTCARE,
        FW_NORMAL, OUT_DEFAULT_PRECIS, VARIABLE_PITCH,
    };
    let height = -((13.0 * scale).round() as i32).max(9);
    CreateFontW(
        height,
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY,
        (FF_DONTCARE.0 as u32) | (VARIABLE_PITCH.0 as u32),
        w!("Microsoft YaHei UI"),
    )
}

/// 紧凑 owner-draw 原生菜单：宽度按菜单文本实测尺寸 + 小内边距计算，
/// 避免系统默认菜单的大块图标/勾选留白导致菜单过宽。
#[cfg(windows)]
unsafe extern "system" fn opml_menu_subclass_proc(
    hwnd: windows::Win32::Foundation::HWND,
    umsg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    _uidsubclass: usize,
    _dwrefdata: usize,
) -> windows::Win32::Foundation::LRESULT {
    use std::sync::atomic::Ordering;
    use windows::Win32::Foundation::{COLORREF, LRESULT, RECT};
    use windows::Win32::Graphics::Gdi::{
        CreateSolidBrush, DeleteObject, DrawTextW, FillRect, GetDC, GetSysColor, ReleaseDC,
        SelectObject, SetBkMode, SetTextColor, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_MENU,
        COLOR_MENUTEXT, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, HGDIOBJ,
        TRANSPARENT,
    };
    use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
    use windows::Win32::UI::Shell::DefSubclassProc;
    use windows::Win32::UI::WindowsAndMessaging::{WM_DRAWITEM, WM_MEASUREITEM};

    let scale = OPML_MENU_SCALE_MILLI.load(Ordering::Relaxed) as f64 / 1000.0;
    if umsg == WM_MEASUREITEM {
        let mis = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
        if mis.CtlType == ODT_MENU {
            if let Some(label) = opml_menu_label(mis.itemID) {
                let font = create_opml_menu_font(scale);
                let hdc = GetDC(None);
                let old = SelectObject(hdc, HGDIOBJ(font.0));
                let mut text: Vec<u16> = label.encode_utf16().collect();
                let mut rc = RECT::default();
                DrawTextW(
                    hdc,
                    &mut text,
                    &mut rc,
                    DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
                );
                let pad_x = ((10.0 * scale).round() as i32).max(8);
                let pad_y = ((6.0 * scale).round() as i32).max(4);
                mis.itemWidth = (rc.right - rc.left + pad_x * 2).max(1) as u32;
                mis.itemHeight = (rc.bottom - rc.top + pad_y * 2).max(1) as u32;
                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(font.0));
                ReleaseDC(None, hdc);
                return LRESULT(1);
            }
        }
    } else if umsg == WM_DRAWITEM {
        let dis = &*(lparam.0 as *mut DRAWITEMSTRUCT);
        if dis.CtlType == ODT_MENU {
            if let Some(label) = opml_menu_label(dis.itemID) {
                let selected = (dis.itemState.0 & ODS_SELECTED.0) != 0;
                let bg = if selected {
                    GetSysColor(COLOR_HIGHLIGHT)
                } else {
                    GetSysColor(COLOR_MENU)
                };
                let fg = if selected {
                    GetSysColor(COLOR_HIGHLIGHTTEXT)
                } else {
                    GetSysColor(COLOR_MENUTEXT)
                };
                let brush = CreateSolidBrush(COLORREF(bg));
                FillRect(dis.hDC, &dis.rcItem, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
                let font = create_opml_menu_font(scale);
                let old = SelectObject(dis.hDC, HGDIOBJ(font.0));
                SetBkMode(dis.hDC, TRANSPARENT);
                SetTextColor(dis.hDC, COLORREF(fg));
                let mut text: Vec<u16> = label.encode_utf16().collect();
                let pad_x = ((10.0 * scale).round() as i32).max(8);
                let mut rc = dis.rcItem;
                rc.left += pad_x;
                rc.right -= pad_x;
                DrawTextW(
                    dis.hDC,
                    &mut text,
                    &mut rc,
                    DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX,
                );
                SelectObject(dis.hDC, old);
                let _ = DeleteObject(HGDIOBJ(font.0));
                return LRESULT(1);
            }
        }
    }
    DefSubclassProc(hwnd, umsg, wparam, lparam)
}

#[tauri::command]
pub fn opml_popup(app: tauri::AppHandle, x: f64, y: f64) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    let err = |e: tauri::Error| e.to_string();
    // 菜单开着（点击穿透）或刚关闭：忽略重复弹出
    if OPML_MENU_OPEN.load(Ordering::SeqCst) {
        return Ok(());
    }
    if let Some(t) = *OPML_MENU_CLOSED.lock().unwrap() {
        if t.elapsed() < std::time::Duration::from_millis(300) {
            return Ok(());
        }
    }
    let win = app.get_window("main").ok_or("主窗口不存在")?;
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
        use windows::Win32::UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, DestroyMenu, GetSystemMetrics, SetForegroundWindow,
            TrackPopupMenu, MF_OWNERDRAW, SM_CXFULLSCREEN, TPM_RETURNCMD, TPM_RIGHTALIGN,
        };
        let scale = win.scale_factor().map_err(err)?;
        OPML_MENU_SCALE_MILLI.store((scale * 1000.0).round() as u32, Ordering::Relaxed);
        let pos = win.outer_position().map_err(err)?;
        let px = pos.x as f64 + x * scale;
        let py = pos.y as f64 + y * scale;
        let hwnd = win.hwnd().map_err(err)?;
        unsafe {
            let hmenu = CreatePopupMenu().map_err(|e| e.to_string())?;
            let append = |id: u32| -> Result<(), String> {
                AppendMenuW(hmenu, MF_OWNERDRAW, id as usize, PCWSTR::null())
                    .map_err(|e| e.to_string())
            };
            if let Err(e) = append(OPML_ITEM_IMPORT).and_then(|_| append(OPML_ITEM_EXPORT)) {
                let _ = DestroyMenu(hmenu);
                return Err(e);
            }
            let screen_right = GetSystemMetrics(SM_CXFULLSCREEN);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetWindowSubclass(
                hwnd,
                Some(opml_menu_subclass_proc),
                OPML_MENU_SUBCLASS_ID,
                0,
            );
            OPML_MENU_OPEN.store(true, Ordering::SeqCst);
            let res = TrackPopupMenu(
                hmenu,
                TPM_RIGHTALIGN | TPM_RETURNCMD,
                px.min(screen_right as f64) as i32,
                py as i32,
                Some(0),
                hwnd,
                None,
            );
            OPML_MENU_OPEN.store(false, Ordering::SeqCst);
            *OPML_MENU_CLOSED.lock().unwrap() = Some(std::time::Instant::now());
            let _ = RemoveWindowSubclass(hwnd, Some(opml_menu_subclass_proc), OPML_MENU_SUBCLASS_ID);
            let _ = DestroyMenu(hmenu);
            if res.0 as u32 == OPML_ITEM_IMPORT {
                let _ = app.emit("opml-menu", "import");
            } else if res.0 as u32 == OPML_ITEM_EXPORT {
                let _ = app.emit("opml-menu", "export");
            }
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        use tauri::menu::{Menu, MenuItem};
        let menu = Menu::new(&app).map_err(err)?;
        let import = MenuItem::with_id(&app, "rw-opml-import", "导入 OPML", true, None::<&str>)
            .map_err(err)?;
        let export = MenuItem::with_id(&app, "rw-opml-export", "导出 OPML", true, None::<&str>)
            .map_err(err)?;
        menu.append(&import).map_err(err)?;
        menu.append(&export).map_err(err)?;
        use tauri::menu::ContextMenu as _;
        let _ = (x, y);
        menu.popup_at(win, tauri::LogicalPosition::new(x, y))
            .map_err(|e| e.to_string())
    }
}

/// 点盾牌：弹原生下拉菜单。
/// 第一项固定暂停/恢复，下面是本次页面已拦截的 URL 列表（点击复制）。
/// 选择结果通过 shield-toggle / shield-copy 事件回传前端。
#[tauri::command]
pub fn shield_popup(
    app: tauri::AppHandle,
    paused: bool,
    urls: Vec<String>,
    count: i64,
    x: f64,
    y: f64,
) -> Result<(), String> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let err = |e: tauri::Error| e.to_string();
    // 菜单开着（点击穿透进来）或刚被点击关闭：视为"再点一次=关闭"，忽略本次弹出
    use std::sync::atomic::Ordering;
    if SHIELD_MENU_OPEN.load(Ordering::SeqCst) {
        return Ok(());
    }
    if let Some(t) = *SHIELD_MENU_CLOSED.lock().unwrap() {
        if t.elapsed() < std::time::Duration::from_millis(300) {
            return Ok(());
        }
    }
    let win = app.get_window("main").ok_or("主窗口不存在")?;
    let menu = Menu::new(&app).map_err(err)?;
    let toggle = MenuItem::with_id(
        &app,
        "rw-shield-toggle",
        if paused { "本页恢复拦截" } else { "本页暂停拦截" },
        true,
        None::<&str>,
    )
    .map_err(err)?;
    menu.append(&toggle).map_err(err)?;
    menu.append(&PredefinedMenuItem::separator(&app).map_err(err)?).map_err(err)?;
    if urls.is_empty() {
        let info = MenuItem::with_id(
            &app,
            "rw-shield-info",
            if paused { "拦截已暂停" } else { "本次未拦截到广告请求" },
            false,
            None::<&str>,
        )
        .map_err(err)?;
        menu.append(&info).map_err(err)?;
    } else {
        let header = MenuItem::with_id(
            &app,
            "rw-shield-info",
            format!("已拦截 {count} 个请求，点击 URL 可复制："),
            false,
            None::<&str>,
        )
        .map_err(err)?;
        menu.append(&header).map_err(err)?;
        *SHIELD_URLS.lock().unwrap() = urls.clone();
        for (i, u) in urls.iter().enumerate() {
            // 原生菜单不自动截断，超长 URL 直接截到 80 字符
            let label: String = if u.chars().count() > 80 {
                let cut: String = u.chars().take(77).collect();
                format!("{cut}…")
            } else {
                u.clone()
            };
            let item =
                MenuItem::with_id(&app, format!("rw-shield-url:{i}"), label, true, None::<&str>).map_err(err)?;
            menu.append(&item).map_err(err)?;
        }
    }
    // muda 的 popup_at 固定 TPM_LEFTALIGN，宽菜单从锚点向右展开会溢出屏幕；
    // 这里直接用 Win32 TrackPopupMenu 右对齐（TPM_RIGHTALIGN）：锚点取按钮右缘，
    // 菜单向左展开，贴着按钮就不会超出窗口（按钮本身必在窗口内）。
    #[cfg(windows)]
    {
        use tauri::menu::ContextMenu as _;
        let hmenu = menu.hpopupmenu().map_err(|e| e.to_string())? as isize;
        let scale = win.scale_factor().map_err(err)?;
        let pos = win.outer_position().map_err(err)?;
        let px = pos.x as f64 + x * scale;
        let py = pos.y as f64 + y * scale;
        let hwnd = win.hwnd().map_err(err)?;
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetMenuItemCount, GetMenuItemInfoW, GetSystemMetrics, SetForegroundWindow,
                TrackPopupMenu, HMENU, MENUITEMINFOW, MIIM_ID, SM_CXFULLSCREEN, TPM_RETURNCMD,
                TPM_RIGHTALIGN,
            };
            // 屏幕右边界兜底（主屏全屏宽度）
            let screen_right = GetSystemMetrics(SM_CXFULLSCREEN);
            let _ = SetForegroundWindow(hwnd);
            SHIELD_MENU_OPEN.store(true, Ordering::SeqCst);
            // TPM_RETURNCMD：返回值即选中项的命令 ID（0=未选择）。muda 的事件分发
            // 不经过我们手动 TrackPopupMenu，选中结果自己按下标映射回菜单项再发事件
            let res = TrackPopupMenu(
                HMENU(hmenu as _),
                TPM_RIGHTALIGN | TPM_RETURNCMD,
                px.min(screen_right as f64) as i32,
                py as i32,
                Some(0),
                hwnd,
                None,
            );
            // 菜单已关闭（含点击项/点击外部），记录时刻供"再点盾牌=关闭"的抑制判断
            SHIELD_MENU_OPEN.store(false, Ordering::SeqCst);
            *SHIELD_MENU_CLOSED.lock().unwrap() = Some(std::time::Instant::now());
            if res.0 > 0 {
                // 按追加顺序定位：0=暂停/恢复，1=分隔线，2=说明行，3+=URL 项
                let hm = HMENU(hmenu as _);
                let count = GetMenuItemCount(Some(hm));
                for k in 0..count {
                    let mut mii = MENUITEMINFOW {
                        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                        fMask: MIIM_ID,
                        ..Default::default()
                    };
                    if GetMenuItemInfoW(hm, k as u32, true, &mut mii).is_ok() && mii.wID == res.0 as u32 {
                        if k == 0 {
                            let _ = app.emit("shield-toggle", ());
                        } else if k >= 3 {
                            if let Some(u) = urls.get((k - 3) as usize) {
                                let _ = app.emit("shield-copy", u.clone());
                            }
                        }
                        break;
                    }
                }
            }
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        use tauri::menu::ContextMenu as _;
        let _ = (x, y);
        menu.popup_at(win, tauri::LogicalPosition::new(x, y))
            .map_err(|e| e.to_string())
    }
}

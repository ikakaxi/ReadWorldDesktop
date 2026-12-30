//! 跨设备同步（仅同步订阅源列表 + 已读/收藏状态；设置不参与同步）
//!
//! 协议：
//! - 推送：POST {base}/api/sync/push  {"changes":[...]}
//! - 拉取：POST {base}/api/sync/pull  {"since":游标,"limit":...}
//! 服务端按到达顺序分配全局递增 rev，客户端记录拉取游标做增量同步。
//! 已读/收藏状态以（订阅源 url + 文章 guid）为键，先到的状态写入本地镜像表，
//! 本机尚未抓到的文章在之后刷新入库时自动套用。

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::commands::AppState;
use crate::db;
use crate::settings;

const PUSH_BATCH: i64 = 400;
const PULL_LIMIT: i64 = 2000;
const MAX_PUSH_ROUNDS: usize = 500;
const MAX_PULL_ROUNDS: usize = 20000;

const META_IDENTITY: &str = "identity";
const META_CURSOR: &str = "cursor";
const META_INITIALIZED: &str = "initialized";
const META_LAST_SYNC: &str = "last_sync_at";
const META_LAST_ERROR: &str = "last_error";

static SYNC_PENDING: AtomicBool = AtomicBool::new(false);
static SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
static OP_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Serialize, Clone, Debug, Default)]
pub struct SyncSummary {
    pub ok: bool,
    pub pushed: i64,
    pub applied: i64,
    pub message: String,
    /// 手动点击「立即同步」触发（前端据此决定是否弹状态栏提示）
    pub manual: bool,
}

fn direct_client() -> Result<reqwest::Client, String> {
    // 同步服务通常在局域网/NAS 上，固定直连，不跟随全局代理设置
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

async fn post_json(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    body: &Value,
) -> Result<Value, String> {
    let resp = client
        .post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| format!("连接同步服务失败：{e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !status.is_success() {
        let msg = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        return Err(if msg.is_empty() {
            format!("同步服务返回 HTTP {status}")
        } else {
            msg
        });
    }
    if !val.is_object() {
        return Err("同步服务返回了无效响应".into());
    }
    Ok(val)
}

fn summary_message(pushed: i64, applied: i64) -> String {
    if pushed == 0 && applied == 0 {
        "已是最新".into()
    } else {
        format!("同步完成：上传 {pushed} 条，应用 {applied} 条远端变更")
    }
}

async fn run_sync_inner(db: &db::Db, base: &str, token: &str) -> Result<SyncSummary, String> {
    let client = direct_client()?;
    let push_url = format!("{base}/api/sync/push");
    let pull_url = format!("{base}/api/sync/pull");

    // 同步服务地址变化时重置游标与状态镜像
    if db.get_meta(META_IDENTITY)?.as_deref() != Some(base) {
        db.set_meta(META_IDENTITY, base)?;
        db.set_meta(META_CURSOR, "0")?;
        db.set_meta(META_INITIALIZED, "0")?;
        db.reset_sync_mirror()?;
    }

    let mut pushed: i64 = 0;
    let mut applied: i64 = 0;

    // 首次启用同步：本地已有数据时先把本地快照（不传删除事件）上传到服务端
    let initialized = db.get_meta(META_INITIALIZED)?.as_deref() == Some("1");
    if !initialized {
        if !db.is_pristine()? {
            let snap = db.export_snapshot()?;
            let mut changes: Vec<Value> = Vec::new();
            for g in &snap.groups {
                changes.push(json!({
                    "kind": "group",
                    "uuid": g.uuid,
                    "name": g.name,
                    "sort_order": g.sort_order,
                    "is_default": g.is_default,
                    "pinned": g.pinned,
                    "use_proxy": g.use_proxy,
                    "deleted": false,
                }));
            }
            for f in &snap.feeds {
                changes.push(json!({
                    "kind": "feed",
                    "url": f.url,
                    "group_key": f.group_key,
                    "title": f.title,
                    "site_url": f.site_url,
                    "description": f.description,
                    "notify": f.notify,
                    "use_proxy": f.use_proxy,
                    "sort_order": f.sort_order,
                    "deleted": false,
                }));
            }
            for st in &snap.states {
                if st.is_read {
                    changes.push(json!({
                        "kind": "read",
                        "feed_url": st.feed_url,
                        "guid": st.guid,
                        "value": 1,
                    }));
                }
                if st.is_starred {
                    changes.push(json!({
                        "kind": "star",
                        "feed_url": st.feed_url,
                        "guid": st.guid,
                        "value": 1,
                    }));
                }
            }
            for chunk in changes.chunks(PUSH_BATCH as usize) {
                post_json(&client, &push_url, token, &json!({ "changes": chunk })).await?;
                pushed += chunk.len() as i64;
            }
        }
        db.set_meta(META_INITIALIZED, "1")?;
    }

    // 推送本地待同步队列
    let mut rounds = 0usize;
    loop {
        let items = db.pending_outbox(PUSH_BATCH)?;
        if items.is_empty() {
            break;
        }
        rounds += 1;
        if rounds > MAX_PUSH_ROUNDS {
            return Err("待推送变更过多，已中止本轮同步".into());
        }
        let mut changes: Vec<Value> = Vec::with_capacity(items.len());
        for it in &items {
            if let Ok(v) = serde_json::from_str::<Value>(&it.payload) {
                changes.push(v);
            }
        }
        if changes.is_empty() {
            let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
            db.delete_outbox_ids(&ids)?;
            continue;
        }
        post_json(&client, &push_url, token, &json!({ "changes": changes })).await?;
        let ids: Vec<i64> = items.iter().map(|i| i.id).collect();
        db.delete_outbox_ids(&ids)?;
        pushed += ids.len() as i64;
    }

    // 拉取服务端变更直到游标追平
    let mut cursor: i64 = db
        .get_meta(META_CURSOR)?
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let mut pull_rounds = 0usize;
    loop {
        pull_rounds += 1;
        if pull_rounds > MAX_PULL_ROUNDS {
            return Err("拉取同步变更轮次过多，已中止".into());
        }
        let resp = post_json(
            &client,
            &pull_url,
            token,
            &json!({ "since": cursor, "limit": PULL_LIMIT }),
        )
        .await?;
        // 服务端数据被清空/重置时（服务端 rev 小于本地游标），重置后下次同步重新上传本地快照
        let server_rev = resp.get("rev").and_then(|v| v.as_i64()).unwrap_or(-1);
        if server_rev >= 0 && server_rev < cursor {
            db.set_meta(META_CURSOR, "0")?;
            db.set_meta(META_INITIALIZED, "0")?;
            db.reset_sync_mirror()?;
            return Err("同步服务数据已被重置，下次同步将重新上传本地数据".into());
        }
        let items = resp
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        for it in &items {
            let kind = it.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            match kind {
                "group" => {
                    let uuid = it.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    if uuid.is_empty() {
                        continue;
                    }
                    let changed = db.apply_remote_group(
                        uuid,
                        it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                        it.get("sort_order").and_then(|v| v.as_i64()).unwrap_or(0),
                        it.get("is_default")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        it.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false),
                        it.get("use_proxy")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        it.get("deleted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    )?;
                    if changed {
                        applied += 1;
                    }
                }
                "feed" => {
                    let url = it.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    if url.is_empty() {
                        continue;
                    }
                    let changed = db.apply_remote_feed(
                        url,
                        it.get("group_key").and_then(|v| v.as_str()),
                        it.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        it.get("site_url").and_then(|v| v.as_str()).unwrap_or(""),
                        it.get("description")
                            .and_then(|v| v.as_str())
                            .unwrap_or(""),
                        it.get("notify").and_then(|v| v.as_bool()).unwrap_or(true),
                        it.get("use_proxy")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        it.get("sort_order").and_then(|v| v.as_i64()).unwrap_or(0),
                        it.get("deleted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                    )?;
                    if changed {
                        applied += 1;
                    }
                }
                "read" | "star" => {
                    let feed_url = it.get("feed_url").and_then(|v| v.as_str()).unwrap_or("");
                    let guid = it.get("guid").and_then(|v| v.as_str()).unwrap_or("");
                    if feed_url.is_empty() {
                        continue;
                    }
                    let value = it.get("value").and_then(|v| v.as_i64()).unwrap_or(0) != 0;
                    let changed = db.apply_remote_state(kind, feed_url, guid, value)?;
                    if changed {
                        applied += 1;
                    }
                }
                _ => {}
            }
        }
        let next_since = resp
            .get("next_since")
            .and_then(|v| v.as_i64())
            .unwrap_or(cursor);
        let has_more = resp
            .get("has_more")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if next_since != cursor {
            cursor = next_since;
            db.set_meta(META_CURSOR, &cursor.to_string())?;
        }
        if !has_more {
            break;
        }
    }

    Ok(SyncSummary {
        ok: true,
        pushed,
        applied,
        message: summary_message(pushed, applied),
        manual: false,
    })
}

async fn run_once(app: &tauri::AppHandle) -> Result<SyncSummary, String> {
    let _guard = OP_LOCK.lock().await;
    let state = app.state::<AppState>();
    let s = state.settings();
    let base = s.sync_url.trim().trim_end_matches('/').to_string();
    let token = s.sync_token.trim().to_string();
    if base.is_empty() || token.is_empty() {
        return Err("请先在设置中填写同步服务地址和令牌".into());
    }
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err("同步服务地址需以 http:// 或 https:// 开头".into());
    }
    let db = state.db.clone();
    let result = run_sync_inner(&db, &base, &token).await;
    match &result {
        Ok(sum) => {
            let _ = db.set_meta(META_LAST_SYNC, &db::now_iso());
            let _ = db.set_meta(META_LAST_ERROR, "");
            let _ = app.emit(
                "sync-done",
                json!({
                    "ok": true,
                    "pushed": sum.pushed,
                    "applied": sum.applied,
                    "message": sum.message,
                }),
            );
        }
        Err(e) => {
            let _ = db.set_meta(META_LAST_ERROR, e);
            let _ = app.emit("sync-done", json!({ "ok": false, "message": e }));
        }
    }
    result
}

fn sync_ready(s: &settings::AppSettings) -> bool {
    s.sync_enabled && !s.sync_url.trim().is_empty() && !s.sync_token.trim().is_empty()
}

/// 触发一次后台同步（已在同步则合并为下一轮，不阻塞调用方）。
/// 由设置中的「自动同步」开关控制：开启且已配置地址/令牌时，
/// 订阅源、分组、已读/收藏等同步项发生改变后会自动调用。
pub fn trigger(app: tauri::AppHandle) {
    {
        let state = app.state::<AppState>();
        if !sync_ready(&state.settings()) {
            return;
        }
    }
    SYNC_PENDING.store(true, Ordering::SeqCst);
    if SYNC_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        loop {
            if !SYNC_PENDING.swap(false, Ordering::SeqCst) {
                break;
            }
            let _ = run_once(&app).await;
            let enabled = {
                let state = app.state::<AppState>();
                sync_ready(&state.settings())
            };
            if !enabled {
                SYNC_PENDING.store(false, Ordering::SeqCst);
                break;
            }
        }
        SYNC_RUNNING.store(false, Ordering::SeqCst);
        // 防止在清运行标记的瞬间又有新触发被漏掉
        if SYNC_PENDING.swap(false, Ordering::SeqCst) {
            trigger(app);
        }
    });
}

/// 手动立即同步（设置页按钮），等待本轮结果返回。
pub async fn sync_now_manual(app: tauri::AppHandle) -> Result<SyncSummary, String> {
    let mut sum = run_once(&app).await?;
    sum.manual = true;
    Ok(sum)
}

/// 后台定时同步（每 60 秒检查一次，仅在启用同步时真正发请求）。
pub fn start_periodic(app: &tauri::AppHandle) {
    let app2 = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            trigger(app2.clone());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    /// 端到端同步测试（需外部同步服务，默认忽略）：
    /// 设置环境变量 RW_SYNC_TEST_URL / RW_SYNC_TEST_TOKEN 后
    /// `cargo test sync_end_to_end -- --ignored --nocapture` 运行。
    #[tokio::test]
    #[ignore = "需要外部同步服务（RW_SYNC_TEST_URL / RW_SYNC_TEST_TOKEN）"]
    async fn sync_end_to_end() {
        let url = std::env::var("RW_SYNC_TEST_URL").expect("缺少 RW_SYNC_TEST_URL");
        let token = std::env::var("RW_SYNC_TEST_TOKEN").expect("缺少 RW_SYNC_TEST_TOKEN");
        let root = std::env::temp_dir().join(format!("rw-sync-it-{}", std::process::id()));
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();

        // A：已有本机数据的设备
        std::env::set_var("READWORLD_DATA_DIR", &dir_a);
        let db_a = db::Db::open().unwrap();
        let gid = db_a.add_group("技术").unwrap();
        db_a.rename_group(gid, "技术频道").unwrap();
        let feed_id = db_a
            .add_feed(&db::Feed {
                id: 0,
                group_id: Some(gid),
                title: "Example Feed".into(),
                url: "https://example.com/feed.xml".into(),
                site_url: "https://example.com".into(),
                description: "desc".into(),
                last_updated: String::new(),
                notify: true,
                use_proxy: true,
            })
            .unwrap();
        db_a.upsert_articles(
            feed_id,
            &[(
                "g1".into(),
                "Title 1".into(),
                String::new(),
                "<p>x</p>".into(),
                String::new(),
                "https://example.com/1".into(),
                "2026-12-28T00:00:00.0000000Z".into(),
            )],
        )
        .unwrap();
        let art_id: i64 = {
            let page = db_a
                .get_articles(
                    &db::ArticleScope {
                        kind: "all".into(),
                        id: 0,
                    },
                    "",
                    false,
                    10,
                    0,
                )
                .unwrap();
            page.items[0].id
        };
        db_a.set_article_read(art_id, true).unwrap();
        db_a.set_article_starred(art_id, true).unwrap();

        let sum_a =
            run_sync_inner(&db_a, &url, &token).await.expect("A 首次同步失败");
        assert!(sum_a.pushed > 0, "A 应上传快照与本地变更");

        // B：全新设备（空库）
        std::env::set_var("READWORLD_DATA_DIR", &dir_b);
        let db_b = db::Db::open().unwrap();
        assert!(db_b.is_pristine().unwrap());
        let sum_b1 = run_sync_inner(&db_b, &url, &token)
            .await
            .expect("B 首次同步失败");
        assert!(sum_b1.applied > 0, "B 应拉取到 A 的分组/订阅源/状态");
        let groups_b = db_b.get_groups().unwrap();
        let g_b = groups_b
            .iter()
            .find(|g| g.name == "技术频道")
            .expect("分组应同步到 B");
        let feeds_b = db_b.get_feeds().unwrap();
        let f_b = feeds_b
            .iter()
            .find(|f| f.url == "https://example.com/feed.xml")
            .expect("订阅源应同步到 B");
        assert_eq!(f_b.title, "Example Feed");
        assert_eq!(f_b.group_id, Some(g_b.id));
        assert!(f_b.use_proxy);
        {
            let conn = db_b.conn.lock().unwrap();
            let (r, s): (i64, i64) = conn
                .query_row(
                    "SELECT is_read, is_starred FROM sync_states_mirror WHERE feed_url=?1 AND guid=?2",
                    params!["https://example.com/feed.xml", "g1"],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!((r, s), (1, 1), "B 应缓存尚未抓到的文章状态");
        }

        // B 之后才抓到 g1：入库时自动套用已读/收藏状态
        db_b
            .upsert_articles(
                f_b.id,
                &[(
                    "g1".into(),
                    "Title 1".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                )],
            )
            .unwrap();
        let page_b = db_b
            .get_articles(
                &db::ArticleScope {
                    kind: "all".into(),
                    id: 0,
                },
                "",
                false,
                10,
                0,
            )
            .unwrap();
        assert!(
            page_b.items[0].is_read && page_b.items[0].is_starred,
            "新设备抓取到文章后应套用已读/收藏状态"
        );

        // B 标另一篇 g2 为已读+收藏并推送，A 先缓存、抓到后套用
        db_b
            .upsert_articles(
                f_b.id,
                &[(
                    "g2".into(),
                    "Title 2".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                )],
            )
            .unwrap();
        let g2_id: i64 = {
            let conn = db_b.conn.lock().unwrap();
            conn.query_row(
                "SELECT id FROM articles WHERE guid='g2'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        db_b.set_article_read(g2_id, true).unwrap();
        db_b.set_article_starred(g2_id, true).unwrap();
        let sum_b2 = run_sync_inner(&db_b, &url, &token).await.unwrap();
        assert!(sum_b2.pushed > 0);

        let sum_a2 = run_sync_inner(&db_a, &url, &token).await.unwrap();
        assert!(sum_a2.applied > 0, "A 应拉取到 B 的状态变更");
        db_a
            .upsert_articles(
                feed_id,
                &[(
                    "g2".into(),
                    "Title 2".into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                )],
            )
            .unwrap();
        {
            let conn = db_a.conn.lock().unwrap();
            let (r, s): (i64, i64) = conn
                .query_row(
                    "SELECT is_read, is_starred FROM articles WHERE feed_id=?1 AND guid='g2'",
                    params![feed_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!((r, s), (1, 1), "A 抓到 g2 后应套用 B 的已读/收藏状态");
        }

        // A 取消订阅 -> 同步后 B 的订阅源也被删除
        db_a.delete_feed(feed_id).unwrap();
        run_sync_inner(&db_a, &url, &token).await.unwrap();
        run_sync_inner(&db_b, &url, &token).await.unwrap();
        assert!(
            db_b
                .get_feeds()
                .unwrap()
                .iter()
                .all(|f| f.url != "https://example.com/feed.xml"),
            "取消订阅应同步到 B"
        );
        assert!(
            db_b
                .get_articles(
                    &db::ArticleScope {
                        kind: "all".into(),
                        id: 0,
                    },
                    "",
                    false,
                    10,
                    0
                )
                .unwrap()
                .items
                .is_empty(),
            "B 上该订阅源的文章应级联删除"
        );

        std::env::remove_var("READWORLD_DATA_DIR");
        let _ = std::fs::remove_dir_all(&root);
    }
}

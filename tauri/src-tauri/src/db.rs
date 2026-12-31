use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

/// 数据层：使用 readworld.db 存储订阅与文章数据。
pub struct Db {
    pub conn: Mutex<Connection>,
}

/// 同步快照中的分组条目（用于首次启用同步时上传本地已有数据）。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GroupSnap {
    pub uuid: String,
    pub name: String,
    pub sort_order: i64,
    pub is_default: bool,
    pub pinned: bool,
    pub use_proxy: bool,
}

/// 同步快照中的订阅源条目。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FeedSnap {
    pub url: String,
    pub group_key: Option<String>,
    pub title: String,
    pub site_url: String,
    pub description: String,
    pub notify: bool,
    pub use_proxy: bool,
    pub sort_order: i64,
}

/// 同步快照中的已读/收藏状态（按 订阅源地址 + guid 定位）。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct StateSnap {
    pub feed_url: String,
    pub guid: String,
    pub is_read: bool,
    pub is_starred: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Snapshot {
    pub groups: Vec<GroupSnap>,
    pub feeds: Vec<FeedSnap>,
    pub states: Vec<StateSnap>,
}

/// 待推送的本地变更（payload 为将要发送给同步服务的完整 JSON 变更对象）。
#[derive(Serialize, Clone, Debug)]
pub struct OutboxItem {
    pub id: i64,
    pub kind: String,
    pub key: String,
    pub aux: String,
    pub payload: String,
}

fn outbox_insert(
    conn: &Connection,
    kind: &str,
    key: &str,
    aux: &str,
    payload: &str,
) -> Result<(), String> {
    // 同一实体/字段反复修改时只保留最新一条待推送变更
    conn.execute(
        "DELETE FROM sync_outbox WHERE kind=?1 AND key=?2 AND aux=?3",
        params![kind, key, aux],
    )
    .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO sync_outbox(kind, key, aux, payload) VALUES(?1,?2,?3,?4)",
        params![kind, key, aux, payload],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 把某个分组当前快照写入待推送队列。
fn enqueue_group(conn: &Connection, id: i64) -> Result<(), String> {
    let row = conn
        .query_row(
            "SELECT uuid, name, sort_order, is_default, pinned, use_proxy FROM groups WHERE id=?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get::<_, i64>(4)? != 0,
                    r.get::<_, i64>(5)? != 0,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some((uuid, name, sort_order, is_default, pinned, use_proxy)) = row {
        let payload = serde_json::json!({
            "kind": "group",
            "uuid": uuid,
            "name": name,
            "sort_order": sort_order,
            "is_default": is_default,
            "pinned": pinned,
            "use_proxy": use_proxy,
            "deleted": false,
        })
        .to_string();
        outbox_insert(conn, "group", &uuid, "", &payload)?;
    }
    Ok(())
}

/// 把某个订阅源当前快照写入待推送队列。
fn enqueue_feed(conn: &Connection, id: i64) -> Result<(), String> {
    let row = conn
        .query_row(
            "SELECT f.url, f.title, COALESCE(f.site_url,''), COALESCE(f.description,''),
                    f.notify, f.use_proxy, f.sort_order, g.uuid
             FROM feeds f LEFT JOIN groups g ON g.id=f.group_id WHERE f.id=?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)? != 0,
                    r.get::<_, i64>(5)? != 0,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some((url, title, site_url, description, notify, use_proxy, sort_order, group_key)) =
        row
    {
        let payload = serde_json::json!({
            "kind": "feed",
            "url": url,
            "group_key": group_key,
            "title": title,
            "site_url": site_url,
            "description": description,
            "notify": notify,
            "use_proxy": use_proxy,
            "sort_order": sort_order,
            "deleted": false,
        })
        .to_string();
        outbox_insert(conn, "feed", &url, "", &payload)?;
    }
    Ok(())
}

fn enqueue_group_delete(conn: &Connection, uuid: &str) -> Result<(), String> {
    let payload = serde_json::json!({"kind": "group", "uuid": uuid, "deleted": true}).to_string();
    outbox_insert(conn, "group_del", uuid, "", &payload)
}

fn enqueue_feed_delete(conn: &Connection, url: &str) -> Result<(), String> {
    let payload = serde_json::json!({"kind": "feed", "url": url, "deleted": true}).to_string();
    outbox_insert(conn, "feed_del", url, "", &payload)
}

/// 查看某实体/字段是否还有未推送的本地变更（用于拉取时避免覆盖本地新改动）。
fn has_pending(conn: &Connection, kinds: &[&str], key: &str, aux: Option<&str>) -> Result<bool, String> {
    for kind in kinds {
        let n: i64 = match aux {
            Some(a) => conn.query_row(
                "SELECT COUNT(1) FROM sync_outbox WHERE kind=?1 AND key=?2 AND aux=?3",
                params![kind, key, a],
                |r| r.get(0),
            ),
            None => conn.query_row(
                "SELECT COUNT(1) FROM sync_outbox WHERE kind=?1 AND key=?2",
                params![kind, key],
                |r| r.get(0),
            ),
        }
        .map_err(|e| e.to_string())?;
        if n > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 默认分组的稳定同步标识（各端一致，用于合并各端自带的默认分组）。
pub const DEFAULT_GROUP_UUID: &str = "default";

/// 生成同步用的随机标识（分组 uuid；不引入额外随机依赖）。
pub fn gen_uuid() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static CTR: AtomicU64 = AtomicU64::new(0);
    let nano = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let ctr = CTR.fetch_add(1, Ordering::Relaxed);
    let mut h1 = std::collections::hash_map::RandomState::new().build_hasher();
    h1.write_u128(nano);
    h1.write_u64(ctr);
    h1.write_u32(std::process::id());
    let a = h1.finish();
    let mut h2 = std::collections::hash_map::RandomState::new().build_hasher();
    h2.write_u64(a);
    h2.write_u64(nano as u64);
    h2.write_u64(ctr);
    h2.write_u32(std::process::id());
    let b = h2.finish();
    format!("{a:016x}{b:016x}")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Group {
    pub id: i64,
    pub uuid: String,
    pub name: String,
    pub sort_order: i64,
    pub is_default: bool,
    pub use_proxy: bool,
    pub pinned: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Feed {
    pub id: i64,
    pub group_id: Option<i64>,
    pub title: String,
    pub url: String,
    pub site_url: String,
    pub description: String,
    pub last_updated: String,
    pub notify: bool,
    pub use_proxy: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Article {
    pub id: i64,
    pub feed_id: i64,
    pub feed_title: String,
    #[serde(rename = "guid")]
    pub guid: String,
    pub title: String,
    pub summary: String,
    pub content: String,
    pub extracted_content: String,
    pub author: String,
    pub url: String,
    pub published_at: String,
    pub is_read: bool,
    pub is_starred: bool,
    /// 本机最近一次打开阅读的时间（UTC ISO，'' 表示未曾打开；不参与跨设备同步）
    pub read_at: String,
}

#[derive(Serialize, Clone)]
pub struct ArticlePage {
    pub items: Vec<Article>,
    /// 按当前筛选（含只看未读、搜索）匹配的总数。
    pub total: i64,
    /// 同 scope + 搜索，但不受「只看未读」限制的总数（用于空状态判断）。
    pub total_all: i64,
}

#[derive(Deserialize, Clone)]
pub struct ArticleScope {
    /// all | unread | starred | recent | feed | group
    pub kind: String,
    pub id: i64,
}

/// 数据目录：跟随程序所在目录；READWORLD_DATA_DIR 可覆盖。
pub fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("READWORLD_DATA_DIR") {
        if !v.trim().is_empty() {
            let _ = std::fs::create_dir_all(&v);
            return PathBuf::from(v);
        }
    }
    // macOS 应用包内不可写（且会破坏签名），按系统惯例存到 ~/Library/Application Support。
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = home
            .join("Library")
            .join("Application Support")
            .join("ReadWorld");
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        let dir = exe
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join("data");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

pub fn db_path() -> PathBuf {
    data_dir().join("readworld.db")
}

/// UTC 时间戳统一写 .NET "O" 等价格式（固定 7 位小数 + Z），保证时间字符串排序一致。
/// 注意：chrono 的 strftime 不支持 %.7f 精度语法（会 panic），必须用 to_rfc3339_opts 再截取。
pub fn iso7(d: chrono::DateTime<Utc>) -> String {
    // Nanos 固定输出 9 位小数（含尾零），如 2026-12-24T04:05:06.123456789Z
    let s = d.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
    match s.split_once('.') {
        Some((head, rest)) => {
            let digits: String = rest.chars().filter(|c| *c != 'Z').take(7).collect();
            format!("{}.{:0<7}Z", head, digits)
        }
        None => s.trim_end_matches('Z').to_string() + "Z",
    }
}

pub fn now_iso() -> String {
    iso7(Utc::now())
}

impl Db {
    pub fn open() -> Result<Self, String> {
        let path = db_path();
        let conn = Connection::open(&path).map_err(|e| e.to_string())?;
        Self::migrate(&conn)?;
        Ok(Db {
            conn: Mutex::new(conn),
        })
    }

    fn migrate(conn: &Connection) -> Result<(), String> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS groups(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0,
                use_proxy INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS feeds(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                group_id INTEGER,
                title TEXT NOT NULL,
                url TEXT NOT NULL UNIQUE,
                site_url TEXT DEFAULT '',
                description TEXT DEFAULT '',
                last_updated TEXT DEFAULT '',
                notify INTEGER NOT NULL DEFAULT 1,
                use_proxy INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY(group_id) REFERENCES groups(id) ON DELETE SET NULL);
             CREATE TABLE IF NOT EXISTS articles(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                feed_id INTEGER NOT NULL,
                guid TEXT NOT NULL,
                title TEXT DEFAULT '',
                summary TEXT DEFAULT '',
                content TEXT DEFAULT '',
                extracted_content TEXT DEFAULT '',
                author TEXT DEFAULT '',
                url TEXT DEFAULT '',
                published_at TEXT DEFAULT '',
                is_read INTEGER NOT NULL DEFAULT 0,
                is_starred INTEGER NOT NULL DEFAULT 0,
                read_at TEXT NOT NULL DEFAULT '',
                FOREIGN KEY(feed_id) REFERENCES feeds(id) ON DELETE CASCADE);
             CREATE UNIQUE INDEX IF NOT EXISTS idx_articles_guid ON articles(feed_id, guid);
             CREATE INDEX IF NOT EXISTS idx_articles_pub ON articles(published_at);",
        )
        .map_err(|e| e.to_string())?;

        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
        let _ = conn.pragma_update(None, "recursive_triggers", "ON");

        let column_exists = |table: &str, col: &str| -> Result<bool, String> {
            let n: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(1) FROM pragma_table_info('{table}') WHERE name=?1"),
                    params![col],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            Ok(n > 0)
        };

        if !column_exists("groups", "is_default")? {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        // 分组 / 订阅源级代理开关（全局代理关闭时生效）
        if !column_exists("groups", "use_proxy")? {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN use_proxy INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        if !column_exists("groups", "pinned")? {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        if !column_exists("feeds", "use_proxy")? {
            conn.execute(
                "ALTER TABLE feeds ADD COLUMN use_proxy INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        if !column_exists("feeds", "sort_order")? {
            conn.execute(
                "ALTER TABLE feeds ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
            // 首次新增排序字段：按原 id 顺序初始化
            conn.execute("UPDATE feeds SET sort_order=id", [])
                .map_err(|e| e.to_string())?;
        }
        if !column_exists("articles", "extracted_content")? {
            conn.execute(
                "ALTER TABLE articles ADD COLUMN extracted_content TEXT DEFAULT ''",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        // 最近阅读时间（仅本机记录，用于「最近阅读」筛选）
        if !column_exists("articles", "read_at")? {
            conn.execute(
                "ALTER TABLE articles ADD COLUMN read_at TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        // 分组稳定标识：跨设备同步时替代本地自增 id 关联分组与订阅源
        if !column_exists("groups", "uuid")? {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN uuid TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "UPDATE groups SET uuid='default' WHERE is_default=1 AND (uuid IS NULL OR uuid='')",
            [],
        )
        .map_err(|e| e.to_string())?;
        {
            let ids: Vec<i64> = {
                let mut stmt = conn
                    .prepare("SELECT id FROM groups WHERE uuid IS NULL OR uuid=''")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, i64>(0))
                    .map_err(|e| e.to_string())?;
                rows.filter_map(Result::ok).collect()
            };
            for id in ids {
                conn.execute(
                    "UPDATE groups SET uuid=?1 WHERE id=?2",
                    params![gen_uuid(), id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_groups_uuid ON groups(uuid)",
            [],
        )
        .map_err(|e| e.to_string())?;

        // 同步相关辅助表（仅本机使用，不参与跨端同步）
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS sync_meta(
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
             CREATE TABLE IF NOT EXISTS sync_outbox(
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                key TEXT NOT NULL,
                aux TEXT NOT NULL DEFAULT '',
                payload TEXT NOT NULL
            );
             CREATE TABLE IF NOT EXISTS sync_states_mirror(
                feed_url TEXT NOT NULL,
                guid TEXT NOT NULL,
                is_read INTEGER NOT NULL DEFAULT 0,
                is_starred INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(feed_url, guid)
            );",
        )
        .map_err(|e| e.to_string())?;

        // 列表/筛选/计数常用索引
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_articles_feed_pub ON articles(feed_id, published_at DESC);
             CREATE INDEX IF NOT EXISTS idx_articles_read ON articles(is_read);
             CREATE INDEX IF NOT EXISTS idx_articles_starred ON articles(is_starred);
             CREATE INDEX IF NOT EXISTS idx_articles_read_at ON articles(read_at DESC);",
        )
        .map_err(|e| e.to_string())?;

        // 清理历史遗留的孤儿文章（此前未启用外键，取消订阅可能残留文章）
        conn.execute(
            "DELETE FROM articles WHERE feed_id NOT IN (SELECT id FROM feeds)",
            [],
        )
        .map_err(|e| e.to_string())?;

        // 全文搜索（标题 / 摘要 / 正文 / 提取正文），trigram 分词适配中文子串检索
        let has_fts: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM sqlite_master WHERE type='table' AND name='articles_fts'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS articles_fts USING fts5(
                title, summary, content, extracted_content,
                content='articles', content_rowid='id', tokenize='trigram');
             CREATE TRIGGER IF NOT EXISTS articles_fts_ai AFTER INSERT ON articles BEGIN
                INSERT INTO articles_fts(rowid, title, summary, content, extracted_content)
                VALUES (new.id, new.title, new.summary, new.content, new.extracted_content);
             END;
             CREATE TRIGGER IF NOT EXISTS articles_fts_ad AFTER DELETE ON articles BEGIN
                INSERT INTO articles_fts(articles_fts, rowid, title, summary, content, extracted_content)
                VALUES ('delete', old.id, old.title, old.summary, old.content, old.extracted_content);
             END;
             CREATE TRIGGER IF NOT EXISTS articles_fts_au AFTER UPDATE OF title, summary, content, extracted_content ON articles BEGIN
                INSERT INTO articles_fts(articles_fts, rowid, title, summary, content, extracted_content)
                VALUES ('delete', old.id, old.title, old.summary, old.content, old.extracted_content);
                INSERT INTO articles_fts(rowid, title, summary, content, extracted_content)
                VALUES (new.id, new.title, new.summary, new.content, new.extracted_content);
             END;",
        )
        .map_err(|e| e.to_string())?;
        if has_fts == 0 {
            // 首次建表：为已有文章回填索引
            conn.execute("INSERT INTO articles_fts(articles_fts) VALUES('rebuild')", [])
                .map_err(|e| e.to_string())?;
        }

        conn.execute(
            "INSERT INTO groups(name, sort_order, is_default, uuid) SELECT '默认分组', -1, 1, 'default'
             WHERE NOT EXISTS(SELECT 1 FROM groups WHERE is_default=1)",
            [],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- groups ----------

    pub fn get_groups(&self) -> Result<Vec<Group>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id, uuid, name, sort_order, is_default, use_proxy, pinned FROM groups ORDER BY pinned DESC, sort_order, id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Group {
                    id: r.get(0)?,
                    uuid: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    name: r.get(2)?,
                    sort_order: r.get(3)?,
                    is_default: r.get::<_, i64>(4)? != 0,
                    use_proxy: r.get::<_, i64>(5)? != 0,
                    pinned: r.get::<_, i64>(6)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn add_group(&self, name: &str) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        let uuid = gen_uuid();
        conn.execute(
            "INSERT INTO groups(name, sort_order, uuid) VALUES(?1, (SELECT COALESCE(MAX(sort_order),0)+1 FROM groups), ?2)",
            params![name, uuid],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        enqueue_group(&conn, id)?;
        Ok(id)
    }

    pub fn rename_group(&self, id: i64, name: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("UPDATE groups SET name=?1 WHERE id=?2", params![name, id])
            .map_err(|e| e.to_string())?;
        enqueue_group(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_group_proxy(&self, id: i64, enabled: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE groups SET use_proxy=?1 WHERE id=?2",
            params![enabled as i64, id],
        )
        .map_err(|e| e.to_string())?;
        enqueue_group(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_group_pinned(&self, id: i64, pinned: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE groups SET pinned=?1 WHERE id=?2",
            params![pinned as i64, id],
        )
        .map_err(|e| e.to_string())?;
        enqueue_group(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reorder_groups(&self, ids: &[i64]) -> Result<(), String> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("UPDATE groups SET sort_order=?1 WHERE id=?2")
                .map_err(|e| e.to_string())?;
            for (i, id) in ids.iter().enumerate() {
                stmt.execute(params![i as i64, id])
                    .map_err(|e| e.to_string())?;
            }
        }
        for id in ids {
            enqueue_group(&tx, *id)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_group(&self, id: i64) -> Result<(), String> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        // 先收集组内订阅源，取消订阅需要同步给其他设备并清理其状态缓存
        let feeds: Vec<(i64, String)> = {
            let mut stmt = tx
                .prepare("SELECT id, url FROM feeds WHERE group_id=?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            rows.filter_map(Result::ok).collect()
        };
        for (_fid, url) in &feeds {
            enqueue_feed_delete(&tx, url)?;
            tx.execute("DELETE FROM sync_states_mirror WHERE feed_url=?1", params![url])
                .map_err(|e| e.to_string())?;
        }
        let uuid: Option<String> = tx
            .query_row(
                "SELECT uuid FROM groups WHERE id=?1",
                params![id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        // 删除分组时一并删除组内订阅源（文章由外键级联删除）
        tx.execute("DELETE FROM feeds WHERE group_id=?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM groups WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        if let Some(uuid) = uuid.filter(|u| !u.is_empty() && u != DEFAULT_GROUP_UUID) {
            enqueue_group_delete(&tx, &uuid)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- feeds ----------

    pub fn get_feeds(&self) -> Result<Vec<Feed>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, group_id, title, url, site_url, description, last_updated, notify, use_proxy FROM feeds ORDER BY sort_order, id",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Feed {
                    id: r.get(0)?,
                    group_id: r.get(1)?,
                    title: r.get(2)?,
                    url: r.get(3)?,
                    site_url: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    description: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    last_updated: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    notify: r.get::<_, i64>(7)? != 0,
                    use_proxy: r.get::<_, i64>(8)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn feed_url_exists(&self, url: &str) -> Result<bool, String> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(1) FROM feeds WHERE url=?1", params![url], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    pub fn add_feed(&self, f: &Feed) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO feeds(group_id, title, url, site_url, description, last_updated, notify, use_proxy, sort_order)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,(SELECT COALESCE(MAX(sort_order),0)+1 FROM feeds))",
            params![
                f.group_id,
                f.title,
                f.url,
                f.site_url,
                f.description,
                f.last_updated,
                f.notify as i64,
                f.use_proxy as i64
            ],
        )
        .map_err(|e| e.to_string())?;
        let id = conn.last_insert_rowid();
        enqueue_feed(&conn, id)?;
        Ok(id)
    }

    pub fn update_feed_meta(&self, f: &Feed) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        // 只有同步范围内的字段变化时才写入待推送队列（last_updated 每次刷新都变，不入队）
        let old: Option<(Option<i64>, String, String, String, i64)> = conn
            .query_row(
                "SELECT group_id, title, COALESCE(site_url,''), COALESCE(description,''), notify FROM feeds WHERE id=?1",
                params![f.id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE feeds SET group_id=?1, title=?2, site_url=?3, description=?4, last_updated=?5, notify=?6 WHERE id=?7",
            params![
                f.group_id,
                f.title,
                f.site_url,
                f.description,
                f.last_updated,
                f.notify as i64,
                f.id
            ],
        )
        .map_err(|e| e.to_string())?;
        if let Some((og, ot, os, od, on)) = old {
            if og != f.group_id
                || ot != f.title
                || os != f.site_url
                || od != f.description
                || (on != 0) != f.notify
            {
                enqueue_feed(&tx, f.id)?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn rename_feed(&self, id: i64, title: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("UPDATE feeds SET title=?1 WHERE id=?2", params![title, id])
            .map_err(|e| e.to_string())?;
        enqueue_feed(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_feed(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let url: Option<String> = tx
            .query_row(
                "SELECT url FROM feeds WHERE id=?1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(url) = &url {
            enqueue_feed_delete(&tx, url)?;
            tx.execute(
                "DELETE FROM sync_states_mirror WHERE feed_url=?1",
                params![url],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.execute("DELETE FROM feeds WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn move_feed(&self, id: i64, group_id: Option<i64>) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("UPDATE feeds SET group_id=?1 WHERE id=?2", params![group_id, id])
            .map_err(|e| e.to_string())?;
        enqueue_feed(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reorder_feeds(&self, ids: &[i64]) -> Result<(), String> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        {
            let mut stmt = tx
                .prepare("UPDATE feeds SET sort_order=?1 WHERE id=?2")
                .map_err(|e| e.to_string())?;
            for (i, id) in ids.iter().enumerate() {
                stmt.execute(params![i as i64, id])
                    .map_err(|e| e.to_string())?;
            }
        }
        for id in ids {
            enqueue_feed(&tx, *id)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_feed_proxy(&self, id: i64, enabled: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "UPDATE feeds SET use_proxy=?1 WHERE id=?2",
            params![enabled as i64, id],
        )
        .map_err(|e| e.to_string())?;
        enqueue_feed(&tx, id)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_feed(&self, id: i64) -> Result<Option<Feed>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, group_id, title, url, site_url, description, last_updated, notify, use_proxy FROM feeds WHERE id=?1",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_row(params![id], |r| {
            Ok(Feed {
                id: r.get(0)?,
                group_id: r.get(1)?,
                title: r.get(2)?,
                url: r.get(3)?,
                site_url: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                description: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                last_updated: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                notify: r.get::<_, i64>(7)? != 0,
                use_proxy: r.get::<_, i64>(8)? != 0,
            })
        })
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn get_feed_by_url(&self, url: &str) -> Result<Option<Feed>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT id, group_id, title, url, site_url, description, last_updated, notify, use_proxy FROM feeds WHERE url=?1 LIMIT 1",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_row(params![url], |r| {
            Ok(Feed {
                id: r.get(0)?,
                group_id: r.get(1)?,
                title: r.get(2)?,
                url: r.get(3)?,
                site_url: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                description: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                last_updated: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                notify: r.get::<_, i64>(7)? != 0,
                use_proxy: r.get::<_, i64>(8)? != 0,
            })
        })
        .optional()
        .map_err(|e| e.to_string())
    }

    // ---------- articles ----------

    /// 查询文章列表（不返回正文/提取正文，避免大字段随列表反复传输）。
    pub fn get_articles(
        &self,
        scope: &ArticleScope,
        search: &str,
        unread_only: bool,
        limit: i64,
        offset: i64,
    ) -> Result<ArticlePage, String> {
        let conn = self.conn.lock().unwrap();
        let mut base_clauses: Vec<String> = vec!["1=1".into()];
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        let recent = scope.kind == "recent";
        match scope.kind.as_str() {
            "feed" => base_clauses.push(format!("a.feed_id={}", scope.id)),
            "group" => base_clauses.push(format!(
                "a.feed_id IN (SELECT id FROM feeds WHERE group_id={})",
                scope.id
            )),
            "unread" => base_clauses.push("a.is_read=0".into()),
            "starred" => base_clauses.push("a.is_starred=1".into()),
            "recent" => base_clauses.push("a.read_at != ''".into()),
            _ => {}
        }
        let s = search.trim();
        if !s.is_empty() {
            if s.chars().count() >= 3 {
                args.push(Box::new(format!("\"{}\"", s.replace('"', "\"\""))));
                base_clauses.push(format!(
                    "a.id IN (SELECT rowid FROM articles_fts WHERE articles_fts MATCH ?{})",
                    args.len()
                ));
            } else {
                // trigram 分词要求至少 3 个字符；短查询回退 LIKE 全字段匹配
                let mut parts = Vec::new();
                for col in ["a.title", "a.summary", "a.content", "a.extracted_content"] {
                    args.push(Box::new(format!("%{s}%")));
                    parts.push(format!("{col} LIKE ?{}", args.len()));
                }
                base_clauses.push(format!("({})", parts.join(" OR ")));
            }
        }
        let base_where = base_clauses.join(" AND ");
        let count_sql = format!("SELECT COUNT(1) FROM articles a WHERE {base_where}");
        let params_ref: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let total_all: i64 = conn
            .query_row(&count_sql, params_ref.as_slice(), |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let unread_where = if unread_only {
            format!("{base_where} AND a.is_read=0")
        } else {
            base_where.clone()
        };
        let total_sql = format!("SELECT COUNT(1) FROM articles a WHERE {unread_where}");
        let total: i64 = conn
            .query_row(&total_sql, params_ref.as_slice(), |r| r.get(0))
            .map_err(|e| e.to_string())?;
        // 「最近阅读」最多展示 10 条，按本机阅读时间倒序
        let (total, total_all, limit) = if recent {
            (total.min(10), total_all.min(10), limit.min(10))
        } else {
            (total, total_all, limit)
        };
        let order_by = if recent { "a.read_at DESC" } else { "a.published_at DESC" };
        let sql = format!(
            "SELECT a.id, a.feed_id, COALESCE(f.title,''), a.guid, a.title, a.summary, '', '',
                    a.author, a.url, a.published_at, a.is_read, a.is_starred, a.read_at
             FROM articles a LEFT JOIN feeds f ON f.id=a.feed_id
             WHERE {unread_where}
             ORDER BY {order_by}, a.id DESC LIMIT {limit} OFFSET {offset}"
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params_ref.as_slice(), |r| {
                Ok(Article {
                    id: r.get(0)?,
                    feed_id: r.get(1)?,
                    feed_title: r.get(2)?,
                    guid: r.get(3)?,
                    title: r.get(4)?,
                    summary: r.get(5)?,
                    content: r.get(6)?,
                    extracted_content: r.get(7)?,
                    author: r.get(8)?,
                    url: r.get(9)?,
                    published_at: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
                    is_read: r.get::<_, i64>(11)? != 0,
                    is_starred: r.get::<_, i64>(12)? != 0,
                    read_at: r.get::<_, Option<String>>(13)?.unwrap_or_default(),
                })
            })
            .map_err(|e| e.to_string())?;
        let items = rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        Ok(ArticlePage {
            items,
            total,
            total_all,
        })
    }

    pub fn get_article(&self, id: i64) -> Result<Option<Article>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT a.id, a.feed_id, COALESCE(f.title,''), a.guid, a.title, a.summary, a.content, a.extracted_content,
                        a.author, a.url, a.published_at, a.is_read, a.is_starred, a.read_at
                 FROM articles a
                 LEFT JOIN feeds f ON f.id=a.feed_id
                 WHERE a.id=?1",
            )
            .map_err(|e| e.to_string())?;
        stmt.query_row(params![id], |r| {
            Ok(Article {
                id: r.get(0)?,
                feed_id: r.get(1)?,
                feed_title: r.get(2)?,
                guid: r.get(3)?,
                title: r.get(4)?,
                summary: r.get(5)?,
                content: r.get(6)?,
                extracted_content: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                author: r.get(8)?,
                url: r.get(9)?,
                published_at: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
                is_read: r.get::<_, i64>(11)? != 0,
                is_starred: r.get::<_, i64>(12)? != 0,
                read_at: r.get::<_, Option<String>>(13)?.unwrap_or_default(),
            })
        })
        .optional()
        .map_err(|e| e.to_string())
    }

    /// 记录文章最近一次被打开阅读的时间（仅本机，不触发同步）。
    pub fn touch_article_read(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE articles SET read_at=?1 WHERE id=?2",
            params![now_iso(), id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_article_extracted_content(&self, id: i64, content: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE articles SET extracted_content=?1 WHERE id=?2",
            params![content, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 写入文章，返回新增条数。
    pub fn upsert_articles(
        &self,
        feed_id: i64,
        items: &[(String, String, String, String, String, String, String)],
    ) -> Result<i64, String> {
        // items: (guid, title, summary, content, author, url, published)
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        let mut existing: HashSet<String> = {
            let mut stmt = tx
                .prepare("SELECT guid FROM articles WHERE feed_id=?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![feed_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            rows.filter_map(Result::ok).collect()
        };
        let mut added: i64 = 0;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO articles(feed_id, guid, title, summary, content, author, url, published_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                     ON CONFLICT(feed_id, guid) DO UPDATE SET
                        url     = CASE WHEN articles.url=''     AND excluded.url!=''     THEN excluded.url     ELSE articles.url END,
                        summary = CASE WHEN articles.summary='' AND excluded.summary!='' THEN excluded.summary ELSE articles.summary END,
                        content = CASE WHEN articles.content='' AND excluded.content!='' THEN excluded.content ELSE articles.content END",
                )
                .map_err(|e| e.to_string())?;
            for (guid, title, summary, content, author, link, published) in items {
                if existing.insert(guid.clone()) {
                    added += 1;
                }
                stmt.execute(params![feed_id, guid, title, summary, content, author, link, published])
                    .map_err(|e| e.to_string())?;
            }
        }
        // 新抓取到的文章套用已同步的已读/收藏状态（其他设备事先标过已读/收藏但本机还没抓到这篇文章）
        {
            let mirror: HashMap<String, (i64, i64)> = {
                let mut mstmt = tx
                    .prepare(
                        "SELECT m.guid, m.is_read, m.is_starred FROM sync_states_mirror m
                         JOIN feeds f ON f.url=m.feed_url WHERE f.id=?1",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = mstmt
                    .query_map(params![feed_id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    })
                    .map_err(|e| e.to_string())?;
                let mut m = HashMap::new();
                for row in rows {
                    if let Ok((guid, r, s)) = row {
                        m.insert(guid, (r, s));
                    }
                }
                m
            };
            if !mirror.is_empty() {
                for (guid, _, _, _, _, _, _) in items {
                    if let Some((r, s)) = mirror.get(guid) {
                        tx.execute(
                            "UPDATE articles SET is_read=?1, is_starred=?2 WHERE feed_id=?3 AND guid=?4",
                            params![*r, *s, feed_id, guid],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    pub fn set_article_read(&self, id: i64, read: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let row: Option<(i64, i64, String, String)> = tx
            .query_row(
                "SELECT a.is_read, a.is_starred, f.url, a.guid
                 FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((old_read, old_star, feed_url, guid)) = row {
            if (old_read != 0) != read {
                tx.execute(
                    "UPDATE articles SET is_read=?1 WHERE id=?2",
                    params![read as i64, id],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT INTO sync_states_mirror(feed_url, guid, is_read, is_starred)
                     VALUES(?1, ?2, ?3, ?4)
                     ON CONFLICT(feed_url, guid) DO UPDATE SET is_read=excluded.is_read",
                    params![feed_url, guid, read as i64, old_star],
                )
                .map_err(|e| e.to_string())?;
                let payload = serde_json::json!({
                    "kind": "read",
                    "feed_url": feed_url,
                    "guid": guid,
                    "value": if read { 1 } else { 0 },
                })
                .to_string();
                outbox_insert(&tx, "read", &feed_url, &guid, &payload)?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_article_starred(&self, id: i64, starred: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let row: Option<(i64, i64, String, String)> = tx
            .query_row(
                "SELECT a.is_read, a.is_starred, f.url, a.guid
                 FROM articles a JOIN feeds f ON f.id=a.feed_id WHERE a.id=?1",
                params![id],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((old_read, old_star, feed_url, guid)) = row {
            if (old_star != 0) != starred {
                tx.execute(
                    "UPDATE articles SET is_starred=?1 WHERE id=?2",
                    params![starred as i64, id],
                )
                .map_err(|e| e.to_string())?;
                tx.execute(
                    "INSERT INTO sync_states_mirror(feed_url, guid, is_read, is_starred)
                     VALUES(?1, ?2, ?3, ?4)
                     ON CONFLICT(feed_url, guid) DO UPDATE SET is_starred=excluded.is_starred",
                    params![feed_url, guid, old_read, starred as i64],
                )
                .map_err(|e| e.to_string())?;
                let payload = serde_json::json!({
                    "kind": "star",
                    "feed_url": feed_url,
                    "guid": guid,
                    "value": if starred { 1 } else { 0 },
                })
                .to_string();
                outbox_insert(&tx, "star", &feed_url, &guid, &payload)?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_all_read(&self, scope: &ArticleScope, _unread_only: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let mut extra = String::new();
        match scope.kind.as_str() {
            "feed" => extra = format!("a.feed_id={} AND ", scope.id),
            "group" => {
                extra = format!(
                    "a.feed_id IN (SELECT id FROM feeds WHERE group_id={}) AND ",
                    scope.id
                );
            }
            _ => {}
        }
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let rows: Vec<(i64, i64, String, String)> = {
            let sql = format!(
                "SELECT a.id, a.is_starred, f.url, a.guid FROM articles a
                 JOIN feeds f ON f.id=a.feed_id
                 WHERE {extra}a.is_read=0"
            );
            let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let mapped = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            mapped.filter_map(Result::ok).collect()
        };
        for (id, star, feed_url, guid) in rows {
            tx.execute(
                "UPDATE articles SET is_read=1 WHERE id=?1",
                params![id],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO sync_states_mirror(feed_url, guid, is_read, is_starred)
                 VALUES(?1, ?2, 1, ?3)
                 ON CONFLICT(feed_url, guid) DO UPDATE SET is_read=excluded.is_read",
                params![feed_url, guid, star],
            )
            .map_err(|e| e.to_string())?;
            let payload = serde_json::json!({
                "kind": "read",
                "feed_url": feed_url,
                "guid": guid,
                "value": 1,
            })
            .to_string();
            outbox_insert(&tx, "read", &feed_url, &guid, &payload)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_read_articles(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM articles WHERE is_read=1 AND is_starred=0", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---------- 未读计数 ----------

    pub fn unread_by_feed(&self) -> Result<HashMap<i64, i64>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT feed_id, COUNT(1) FROM articles WHERE is_read=0 GROUP BY feed_id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut map = HashMap::new();
        for row in rows {
            let (k, v): (i64, i64) = row.map_err(|e| e.to_string())?;
            map.insert(k, v);
        }
        Ok(map)
    }

    pub fn total_unread(&self) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(1) FROM articles WHERE is_read=0", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok(n)
    }

    pub fn starred_count(&self) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(1) FROM articles WHERE is_starred=1", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        Ok(n)
    }

    // ---------- 跨设备同步辅助 ----------

    pub fn pending_outbox(&self, limit: i64) -> Result<Vec<OutboxItem>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id, kind, key, aux, payload FROM sync_outbox ORDER BY id LIMIT ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit.max(1)], |r| {
                Ok(OutboxItem {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    key: r.get(2)?,
                    aux: r.get(3)?,
                    payload: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn delete_outbox_ids(&self, ids: &[i64]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for id in ids {
            tx.execute("DELETE FROM sync_outbox WHERE id=?1", params![id])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn outbox_count(&self) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(1) FROM sync_outbox", [], |r| r.get(0))
            .map_err(|e| e.to_string())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT value FROM sync_meta WHERE key=?1",
            params![key],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO sync_meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn reset_sync_mirror(&self) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM sync_states_mirror", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// 本地是否处于"刚装好、没有任何用户数据"的干净状态（决定首次同步是否需要先上传本地快照）。
    pub fn is_pristine(&self) -> Result<bool, String> {
        let conn = self.conn.lock().unwrap();
        let feeds: i64 = conn
            .query_row("SELECT COUNT(1) FROM feeds", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if feeds > 0 {
            return Ok(false);
        }
        let (gcount, gname): (i64, String) = conn
            .query_row(
                "SELECT COUNT(1), COALESCE(MIN(name), '') FROM groups",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        if gcount != 1 || gname != "默认分组" {
            return Ok(false);
        }
        let marked: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM articles WHERE is_read=1 OR is_starred=1",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(marked == 0)
    }

    /// 导出本地快照（分组 / 订阅源 / 已读收藏状态），用于首次启用同步时上传已有数据。
    pub fn export_snapshot(&self) -> Result<Snapshot, String> {
        let conn = self.conn.lock().unwrap();
        let mut groups = Vec::new();
        {
            let mut stmt = conn
                .prepare("SELECT uuid, name, sort_order, is_default, pinned, use_proxy FROM groups ORDER BY sort_order, id")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(GroupSnap {
                        uuid: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        name: r.get(1)?,
                        sort_order: r.get(2)?,
                        is_default: r.get::<_, i64>(3)? != 0,
                        pinned: r.get::<_, i64>(4)? != 0,
                        use_proxy: r.get::<_, i64>(5)? != 0,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                groups.push(row.map_err(|e| e.to_string())?);
            }
        }
        let mut feeds = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT f.url, g.uuid, f.title, COALESCE(f.site_url,''), COALESCE(f.description,''),
                            f.notify, f.use_proxy, f.sort_order
                     FROM feeds f LEFT JOIN groups g ON g.id=f.group_id ORDER BY f.sort_order, f.id",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(FeedSnap {
                        url: r.get(0)?,
                        group_key: r.get::<_, Option<String>>(1)?,
                        title: r.get(2)?,
                        site_url: r.get(3)?,
                        description: r.get(4)?,
                        notify: r.get::<_, i64>(5)? != 0,
                        use_proxy: r.get::<_, i64>(6)? != 0,
                        sort_order: r.get(7)?,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                feeds.push(row.map_err(|e| e.to_string())?);
            }
        }
        let mut states = Vec::new();
        {
            let mut stmt = conn
                .prepare(
                    "SELECT f.url, a.guid, a.is_read, a.is_starred FROM articles a
                     JOIN feeds f ON f.id=a.feed_id WHERE a.is_read=1 OR a.is_starred=1",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(StateSnap {
                        feed_url: r.get(0)?,
                        guid: r.get(1)?,
                        is_read: r.get::<_, i64>(2)? != 0,
                        is_starred: r.get::<_, i64>(3)? != 0,
                    })
                })
                .map_err(|e| e.to_string())?;
            for row in rows {
                states.push(row.map_err(|e| e.to_string())?);
            }
        }
        Ok(Snapshot {
            groups,
            feeds,
            states,
        })
    }

    /// 应用服务端下发的分组快照/删除；返回是否真正改变了本地数据。
    pub fn apply_remote_group(
        &self,
        uuid: &str,
        name: &str,
        sort_order: i64,
        _is_default: bool,
        pinned: bool,
        use_proxy: bool,
        deleted: bool,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().unwrap();
        if has_pending(&conn, &["group", "group_del"], uuid, None)? {
            return Ok(false);
        }
        if deleted {
            if uuid == DEFAULT_GROUP_UUID {
                return Ok(false);
            }
            let id: Option<i64> = conn
                .query_row(
                    "SELECT id FROM groups WHERE uuid=?1",
                    params![uuid],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some(id) = id else {
                return Ok(false);
            };
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            let urls: Vec<String> = {
                let mut stmt = tx
                    .prepare("SELECT url FROM feeds WHERE group_id=?1")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![id], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                rows.filter_map(Result::ok).collect()
            };
            for url in &urls {
                tx.execute(
                    "DELETE FROM sync_states_mirror WHERE feed_url=?1",
                    params![url],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.execute("DELETE FROM feeds WHERE group_id=?1", params![id])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM groups WHERE id=?1", params![id])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(true);
        }
        let is_default = uuid == DEFAULT_GROUP_UUID;
        let existing: Option<(i64, String, i64, i64, i64, i64)> = conn
            .query_row(
                "SELECT id, name, sort_order, is_default, pinned, use_proxy FROM groups WHERE uuid=?1",
                params![uuid],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((id, oname, osort, odef, opin, oproxy)) = existing {
            if oname == name
                && osort == sort_order
                && (odef != 0) == is_default
                && (opin != 0) == pinned
                && (oproxy != 0) == use_proxy
            {
                return Ok(false);
            }
            conn.execute(
                "UPDATE groups SET name=?1, sort_order=?2, is_default=?3, pinned=?4, use_proxy=?5 WHERE id=?6",
                params![
                    name,
                    sort_order,
                    is_default as i64,
                    pinned as i64,
                    use_proxy as i64,
                    id
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(true)
        } else {
            conn.execute(
                "INSERT INTO groups(name, sort_order, is_default, use_proxy, pinned, uuid)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    name,
                    sort_order,
                    is_default as i64,
                    use_proxy as i64,
                    pinned as i64,
                    uuid
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(true)
        }
    }

    /// 应用服务端下发的订阅源快照/删除；返回是否真正改变了本地数据。
    pub fn apply_remote_feed(
        &self,
        url: &str,
        group_key: Option<&str>,
        title: &str,
        site_url: &str,
        description: &str,
        notify: bool,
        use_proxy: bool,
        sort_order: i64,
        deleted: bool,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().unwrap();
        if has_pending(&conn, &["feed", "feed_del"], url, None)? {
            return Ok(false);
        }
        if deleted {
            let id: Option<i64> = conn
                .query_row(
                    "SELECT id FROM feeds WHERE url=?1",
                    params![url],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            let Some(id) = id else {
                return Ok(false);
            };
            let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM sync_states_mirror WHERE feed_url=?1",
                params![url],
            )
            .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM feeds WHERE id=?1", params![id])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            return Ok(true);
        }
        let group_id: Option<i64> = match group_key.filter(|k| !k.is_empty()) {
            Some(gk) => {
                let found: Option<i64> = conn
                    .query_row(
                        "SELECT id FROM groups WHERE uuid=?1",
                        params![gk],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?;
                Some(match found {
                    Some(id) => id,
                    None => {
                        // 占位分组：正常情况下分组变更先于订阅源到达，收到后续分组快照会补齐名称
                        conn.execute(
                            "INSERT INTO groups(name, sort_order, is_default, use_proxy, pinned, uuid)
                             VALUES('未命名分组', (SELECT COALESCE(MAX(sort_order),0)+1 FROM groups), 0, 0, 0, ?1)",
                            params![gk],
                        )
                        .map_err(|e| e.to_string())?;
                        conn.last_insert_rowid()
                    }
                })
            }
            None => None,
        };
        let existing: Option<(i64, Option<i64>, String, String, String, i64, i64, i64)> = conn
            .query_row(
                "SELECT id, group_id, title, COALESCE(site_url,''), COALESCE(description,''),
                        notify, use_proxy, sort_order FROM feeds WHERE url=?1",
                params![url],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((id, og, ot, os, od, onotify, oproxy, osort)) = existing {
            if og == group_id
                && ot == title
                && os == site_url
                && od == description
                && (onotify != 0) == notify
                && (oproxy != 0) == use_proxy
                && osort == sort_order
            {
                return Ok(false);
            }
            conn.execute(
                "UPDATE feeds SET group_id=?1, title=?2, site_url=?3, description=?4,
                        notify=?5, use_proxy=?6, sort_order=?7 WHERE id=?8",
                params![
                    group_id,
                    title,
                    site_url,
                    description,
                    notify as i64,
                    use_proxy as i64,
                    sort_order,
                    id
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(true)
        } else {
            conn.execute(
                "INSERT INTO feeds(group_id, title, url, site_url, description, last_updated, notify, use_proxy, sort_order)
                 VALUES(?1, ?2, ?3, ?4, ?5, '', ?6, ?7, ?8)",
                params![
                    group_id,
                    title,
                    url,
                    site_url,
                    description,
                    notify as i64,
                    use_proxy as i64,
                    sort_order
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(true)
        }
    }

    /// 应用服务端下发的某篇文章的已读/收藏字段（kind = "read" | "star"）；返回是否真正改变了本地数据。
    pub fn apply_remote_state(
        &self,
        kind: &str,
        feed_url: &str,
        guid: &str,
        value: bool,
    ) -> Result<bool, String> {
        let conn = self.conn.lock().unwrap();
        if has_pending(&conn, &[kind], feed_url, Some(guid))? {
            return Ok(false);
        }
        let new_val = value as i64;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let mirror: Option<(i64, i64)> = tx
            .query_row(
                "SELECT is_read, is_starred FROM sync_states_mirror WHERE feed_url=?1 AND guid=?2",
                params![feed_url, guid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let article: Option<(i64, i64)> = tx
            .query_row(
                "SELECT a.is_read, a.is_starred FROM articles a JOIN feeds f ON f.id=a.feed_id
                 WHERE f.url=?1 AND a.guid=?2 LIMIT 1",
                params![feed_url, guid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let mut changed = false;
        // 镜像表：记录服务端已知状态，供尚未抓到的文章在之后入库时套用
        let (base_read, base_star) = match mirror {
            Some(v) => v,
            None => article.unwrap_or((0, 0)),
        };
        let mirror_diff = match mirror {
            None => true,
            Some(v) => {
                if kind == "read" {
                    v.0 != new_val
                } else {
                    v.1 != new_val
                }
            }
        };
        if mirror_diff {
            let (mr, ms) = if kind == "read" {
                (new_val, base_star)
            } else {
                (base_read, new_val)
            };
            tx.execute(
                "INSERT INTO sync_states_mirror(feed_url, guid, is_read, is_starred)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(feed_url, guid) DO UPDATE SET
                    is_read=excluded.is_read, is_starred=excluded.is_starred",
                params![feed_url, guid, mr, ms],
            )
            .map_err(|e| e.to_string())?;
            changed = true;
        }
        if let Some((ar, ast)) = article {
            let cur = if kind == "read" { ar } else { ast };
            if cur != new_val {
                let sql = if kind == "read" {
                    "UPDATE articles SET is_read=?1 WHERE guid=?2 AND feed_id=(SELECT id FROM feeds WHERE url=?3)"
                } else {
                    "UPDATE articles SET is_starred=?1 WHERE guid=?2 AND feed_id=(SELECT id FROM feeds WHERE url=?3)"
                };
                tx.execute(sql, params![new_val, guid, feed_url])
                    .map_err(|e| e.to_string())?;
                changed = true;
            }
        }
        if changed {
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(changed)
    }
}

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

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Group {
    pub id: i64,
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
    /// 阅读滚动进度（0~1，仅单篇详情查询返回真实值，列表为 0）。
    pub reading_progress: f64,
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
    /// all | unread | starred | feed | group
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
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let dir = exe
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("data");
    let _ = std::fs::create_dir_all(&dir);
    dir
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

        // 列表/筛选/计数常用索引
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_articles_feed_pub ON articles(feed_id, published_at DESC);
             CREATE INDEX IF NOT EXISTS idx_articles_read ON articles(is_read);
             CREATE INDEX IF NOT EXISTS idx_articles_starred ON articles(is_starred);
             CREATE TABLE IF NOT EXISTS reading_progress(
                article_id INTEGER PRIMARY KEY,
                scroll_ratio REAL NOT NULL DEFAULT 0,
                updated_at TEXT DEFAULT '',
                FOREIGN KEY(article_id) REFERENCES articles(id) ON DELETE CASCADE);",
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
            "INSERT INTO groups(name, sort_order, is_default) SELECT '默认分组', -1, 1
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
            .prepare("SELECT id, name, sort_order, is_default, use_proxy, pinned FROM groups ORDER BY pinned DESC, sort_order, id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Group {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    sort_order: r.get(2)?,
                    is_default: r.get::<_, i64>(3)? != 0,
                    use_proxy: r.get::<_, i64>(4)? != 0,
                    pinned: r.get::<_, i64>(5)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn add_group(&self, name: &str) -> Result<i64, String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO groups(name, sort_order) VALUES(?1, (SELECT COALESCE(MAX(sort_order),0)+1 FROM groups))",
            params![name],
        )
        .map_err(|e| e.to_string())?;
        Ok(conn.last_insert_rowid())
    }

    pub fn rename_group(&self, id: i64, name: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE groups SET name=?1 WHERE id=?2", params![name, id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_group_proxy(&self, id: i64, enabled: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE groups SET use_proxy=?1 WHERE id=?2",
            params![enabled as i64, id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_group_pinned(&self, id: i64, pinned: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE groups SET pinned=?1 WHERE id=?2",
            params![pinned as i64, id],
        )
        .map_err(|e| e.to_string())?;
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
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_group(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(&format!(
            "UPDATE feeds SET group_id=NULL WHERE group_id={id}; DELETE FROM groups WHERE id={id};"
        ))
        .map_err(|e| e.to_string())?;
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
        Ok(conn.last_insert_rowid())
    }

    pub fn update_feed_meta(&self, f: &Feed) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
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
        Ok(())
    }

    pub fn rename_feed(&self, id: i64, title: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE feeds SET title=?1 WHERE id=?2", params![title, id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_feed(&self, id: i64) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM feeds WHERE id=?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn move_feed(&self, id: i64, group_id: Option<i64>) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE feeds SET group_id=?1 WHERE id=?2", params![group_id, id])
            .map_err(|e| e.to_string())?;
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
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_feed_proxy(&self, id: i64, enabled: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE feeds SET use_proxy=?1 WHERE id=?2",
            params![enabled as i64, id],
        )
        .map_err(|e| e.to_string())?;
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

    // ---------- articles ----------

    /// 查询文章列表（不返回正文/提取正文，避免大字段随列表反复传输）。
    pub fn get_articles(
        &self,
        scope: &ArticleScope,
        search: &str,
        unread_only: bool,
        sort: &str,
        limit: i64,
        offset: i64,
    ) -> Result<ArticlePage, String> {
        let conn = self.conn.lock().unwrap();
        let mut base_clauses: Vec<String> = vec!["1=1".into()];
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        match scope.kind.as_str() {
            "feed" => base_clauses.push(format!("a.feed_id={}", scope.id)),
            "group" => base_clauses.push(format!(
                "a.feed_id IN (SELECT id FROM feeds WHERE group_id={})",
                scope.id
            )),
            "unread" => base_clauses.push("a.is_read=0".into()),
            "starred" => base_clauses.push("a.is_starred=1".into()),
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
        let dir = if sort.eq_ignore_ascii_case("asc") { "ASC" } else { "DESC" };
        let sql = format!(
            "SELECT a.id, a.feed_id, COALESCE(f.title,''), a.guid, a.title, a.summary, '', '',
                    a.author, a.url, a.published_at, a.is_read, a.is_starred, COALESCE(p.scroll_ratio, 0)
             FROM articles a
             LEFT JOIN feeds f ON f.id=a.feed_id
             LEFT JOIN reading_progress p ON p.article_id=a.id
             WHERE {unread_where}
             ORDER BY a.published_at {dir}, a.id {dir} LIMIT {limit} OFFSET {offset}"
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
                    reading_progress: r.get::<_, Option<f64>>(13)?.unwrap_or(0.0),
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
                        a.author, a.url, a.published_at, a.is_read, a.is_starred, COALESCE(p.scroll_ratio, 0)
                 FROM articles a
                 LEFT JOIN feeds f ON f.id=a.feed_id
                 LEFT JOIN reading_progress p ON p.article_id=a.id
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
                reading_progress: r.get::<_, Option<f64>>(13)?.unwrap_or(0.0),
            })
        })
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn set_reading_progress(&self, article_id: i64, ratio: f64) -> Result<(), String> {
        let ratio = ratio.clamp(0.0, 1.0);
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO reading_progress(article_id, scroll_ratio, updated_at) VALUES(?1,?2,?3)
             ON CONFLICT(article_id) DO UPDATE SET scroll_ratio=excluded.scroll_ratio, updated_at=excluded.updated_at",
            params![article_id, ratio, now_iso()],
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
        tx.commit().map_err(|e| e.to_string())?;
        Ok(added)
    }

    pub fn set_article_read(&self, id: i64, read: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE articles SET is_read=?1 WHERE id=?2", params![read as i64, id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_article_starred(&self, id: i64, starred: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("UPDATE articles SET is_starred=?1 WHERE id=?2", params![starred as i64, id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn mark_all_read(&self, scope: &ArticleScope, unread_only: bool) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let mut extra = String::new();
        match scope.kind.as_str() {
            "feed" => extra = format!("feed_id={} AND ", scope.id),
            "group" => {
                extra = format!("feed_id IN (SELECT id FROM feeds WHERE group_id={}) AND ", scope.id);
            }
            _ => {}
        }
        let unread = if unread_only { "is_read=0 AND " } else { "" };
        let sql = format!("UPDATE articles SET is_read=1 WHERE {extra}{unread}1=1");
        conn.execute(&sql, []).map_err(|e| e.to_string())?;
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
}

use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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

        let has_default: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM pragma_table_info('groups') WHERE name='is_default'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if has_default == 0 {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        // 分组 / 订阅源级代理开关（全局代理关闭时生效）
        let has_group_proxy: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM pragma_table_info('groups') WHERE name='use_proxy'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if has_group_proxy == 0 {
            conn.execute(
                "ALTER TABLE groups ADD COLUMN use_proxy INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        let has_feed_proxy: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM pragma_table_info('feeds') WHERE name='use_proxy'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if has_feed_proxy == 0 {
            conn.execute(
                "ALTER TABLE feeds ADD COLUMN use_proxy INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .map_err(|e| e.to_string())?;
        }
        let has_extracted: i64 = conn
            .query_row(
                "SELECT COUNT(1) FROM pragma_table_info('articles') WHERE name='extracted_content'",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if has_extracted == 0 {
            conn.execute(
                "ALTER TABLE articles ADD COLUMN extracted_content TEXT DEFAULT ''",
                [],
            )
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
            .prepare("SELECT id, name, sort_order, is_default, use_proxy FROM groups ORDER BY sort_order, id")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Group {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    sort_order: r.get(2)?,
                    is_default: r.get::<_, i64>(3)? != 0,
                    use_proxy: r.get::<_, i64>(4)? != 0,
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
                "SELECT id, group_id, title, url, site_url, description, last_updated, notify, use_proxy FROM feeds ORDER BY id",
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
            "INSERT INTO feeds(group_id, title, url, site_url, description, last_updated, notify, use_proxy)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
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
        Ok(self.get_feeds()?.into_iter().find(|f| f.id == id))
    }

    // ---------- articles ----------

    pub fn get_articles(
        &self,
        scope: &ArticleScope,
        search: &str,
        limit: i64,
    ) -> Result<Vec<Article>, String> {
        let conn = self.conn.lock().unwrap();
        let mut where_clauses: Vec<String> = vec!["1=1".into()];
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        match scope.kind.as_str() {
            "feed" => {
                where_clauses.push(format!("a.feed_id={}", scope.id));
            }
            "group" => {
                where_clauses.push(format!(
                    "a.feed_id IN (SELECT id FROM feeds WHERE group_id={})",
                    scope.id
                ));
            }
            "unread" => where_clauses.push("a.is_read=0".into()),
            "starred" => where_clauses.push("a.is_starred=1".into()),
            _ => {}
        }
        let s = search.trim();
        if !s.is_empty() {
            let idx = args.len() + 1;
            where_clauses.push(format!("(a.title LIKE ?{idx} OR a.summary LIKE ?{idx})"));
            args.push(Box::new(format!("%{s}%")));
        }
        let sql = format!(
            "SELECT a.id, a.feed_id, COALESCE(f.title,''), a.guid, a.title, a.summary, a.content, a.extracted_content,
                    a.author, a.url, a.published_at, a.is_read, a.is_starred
             FROM articles a LEFT JOIN feeds f ON f.id=a.feed_id
             WHERE {}
             ORDER BY a.published_at DESC LIMIT {limit}",
            where_clauses.join(" AND ")
        );
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let params_ref: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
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
                    extracted_content: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    author: r.get(8)?,
                    url: r.get(9)?,
                    published_at: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
                    is_read: r.get::<_, i64>(11)? != 0,
                    is_starred: r.get::<_, i64>(12)? != 0,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn get_article(&self, id: i64) -> Result<Option<Article>, String> {
        let all = self.get_articles(&ArticleScope { kind: "all".into(), id: 0 }, "", 1_000_000)?;
        Ok(all.into_iter().find(|a| a.id == id))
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
                let before: i64 = tx
                    .query_row(
                        "SELECT COUNT(1) FROM articles WHERE feed_id=?1 AND guid=?2",
                        params![feed_id, guid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                stmt.execute(params![feed_id, guid, title, summary, content, author, link, published])
                    .map_err(|e| e.to_string())?;
                if before == 0 {
                    added += 1;
                }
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

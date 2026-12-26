use std::io::Cursor;
use std::time::Duration;

use regex::Regex;
use std::sync::OnceLock;
use scraper::{Html, Selector};

pub const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// 按设置创建 HTTP 客户端（代理开关与地址来自 settings）。
pub fn build_client(proxy_enabled: bool, proxy_address: &str) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .user_agent(CHROME_UA)
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10));
    let addr = proxy_address.trim();
    if proxy_enabled && !addr.is_empty() {
        let mut addr = addr.to_string();
        if !addr.contains("://") {
            addr = format!("http://{addr}");
        }
        let proxy = reqwest::Proxy::all(&addr).map_err(|e| e.to_string())?;
        b = b.proxy(proxy);
    }
    b.build().map_err(|e| e.to_string())
}

/// 字节解码：BOM 优先，其次 XML/HTML 声明的编码，最后 UTF-8 兜底。
pub fn decode_bytes(bytes: &[u8], content_type: &str) -> String {
    if bytes.len() >= 3 && bytes[0] == 0xEF && bytes[1] == 0xBB && bytes[2] == 0xBF {
        return String::from_utf8_lossy(&bytes[3..]).into_owned();
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let (s, _, _) = encoding_rs::UTF_16LE.decode(&bytes[2..]);
        return s.into_owned();
    }
    let ct = content_type.to_lowercase();
    let mut enc_name = String::new();
    if let Some(pos) = ct.find("charset=") {
        enc_name = ct[pos + 8..].trim_matches(|c| c == '"' || c == ';').to_string();
    }
    if enc_name.is_empty() {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_string();
        let head_lower = head.to_lowercase();
        for key in ["encoding=", "charset="] {
            if let Some(pos) = head_lower.find(key) {
                let rest = head[pos + key.len()..].trim_start();
                // 去掉开头引号，再读到闭合引号/空白/结束符
                let rest = rest
                    .strip_prefix('"')
                    .or_else(|| rest.strip_prefix('\''))
                    .unwrap_or(rest);
                let end = rest
                    .find(|c: char| {
                        c == '"' || c == '\'' || c == '>' || c == ' ' || c == '/'
                            || c == '?' || c == '\r' || c == '\n' || c == ';'
                    })
                    .unwrap_or(rest.len());
                let cand = rest[..end].trim().to_string();
                if !cand.is_empty() {
                    enc_name = cand;
                    break;
                }
            }
        }
    }
    if !enc_name.is_empty()
        && !enc_name.eq_ignore_ascii_case("utf-8")
        && !enc_name.eq_ignore_ascii_case("utf8")
    {
        if let Some(enc) = encoding_rs::Encoding::for_label(enc_name.as_bytes()) {
            let (s, _, _) = enc.decode(bytes);
            return s.into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn fmt_reqwest_error(e: reqwest::Error) -> String {
    let mut msg = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        let part = s.to_string();
        if !part.is_empty() && !msg.contains(&part) {
            msg.push_str(": ");
            msg.push_str(&part);
        }
        src = s.source();
    }
    msg
}

/// 抓取 URL 返回（解码文本，Content-Type，最终 URL）。
pub async fn get_text(
    client: &reqwest::Client,
    url: &str,
) -> Result<(String, String, String), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(fmt_reqwest_error)?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let final_url = resp.url().to_string();
    let bytes = resp.bytes().await.map_err(fmt_reqwest_error)?;
    Ok((decode_bytes(&bytes, &ct), ct, final_url))
}

pub struct ParsedFeedData {
    pub title: String,
    pub description: String,
    pub items: Vec<ParsedItemData>,
}

pub struct ParsedItemData {
    pub guid: String,
    pub title: String,
    pub link: String,
    pub summary: String,
    pub content: String,
    pub author: String,
    pub published: String, // UTC ISO，空串表示未知
}

/// 传入的文本已是 UTF-8；把 XML 声明里的 encoding 改成 utf-8，
/// 否则 feed-rs 会按原声明（如 gbk）再次解码 UTF-8 字节导致乱码或解析失败。
fn normalize_xml_decl_encoding(text: &str) -> String {
    let Some(pos) = text.find("<?xml") else {
        return text.to_string();
    };
    let Some(rel_end) = text[pos..].find("?>") else {
        return text.to_string();
    };
    let end = pos + rel_end;
    let decl = &text[pos..end];
    let re = xml_decl_enc_regex();
    if !re.is_match(decl) {
        return text.to_string();
    }
    let fixed = re.replace(decl, "encoding=\"utf-8\"");
    format!("{}{}{}", &text[..pos], fixed, &text[end..])
}

/// 解析 Feed 内容（RSS 2.0 / Atom / RDF，feed-rs 统一处理）。
pub fn parse_feed_bytes(text: &str) -> Result<ParsedFeedData, String> {
    let normalized = normalize_xml_decl_encoding(text);
    let cursor = Cursor::new(normalized.as_bytes());
    let feed = feed_rs::parser::parse(cursor).map_err(|e| format!("解析失败：{e}"))?;
    let title = feed
        .title
        .map(|t| t.content)
        .unwrap_or_default();
    let description = feed
        .description
        .map(|t| t.content)
        .unwrap_or_default();
    let mut items = Vec::new();
    for e in feed.entries {
        let link = e
            .links
            .iter()
            .find(|l| l.rel.is_none() || l.rel.as_deref() == Some("alternate"))
            .map(|l| l.href.clone())
            .or_else(|| e.links.first().map(|l| l.href.clone()))
            .unwrap_or_default();
        let published = e
            .published
            .or(e.updated)
            .map(|d| crate::db::iso7(d.to_utc()))
            .unwrap_or_default();
        let content = e
            .content
            .and_then(|c| c.body)
            .unwrap_or_default();
        let summary = e.summary.map(|s| s.content).unwrap_or_default();
        let author = e
            .authors
            .first()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        items.push(ParsedItemData {
            guid: if e.id.is_empty() { link.clone() } else { e.id },
            title: e.title.map(|t| t.content).unwrap_or_default(),
            link,
            summary,
            content,
            author,
            published,
        });
    }
    Ok(ParsedFeedData {
        title,
        description,
        items,
    })
}

fn looks_like_feed(content_type: &str, content: &str) -> bool {
    let ct = content_type.to_lowercase();
    if ct.contains("rss") || ct.contains("atom") || ct.contains("xml") {
        return true;
    }
    let head: String = content.chars().take(500).collect();
    let head_lower = head.to_lowercase();
    head_lower.contains("<rss") || head_lower.contains("<feed") || head_lower.contains("<rdf:rdf")
}

fn resolve_url(base: &str, href: &str) -> String {
    if let Ok(abs) = url::Url::parse(href) {
        return abs.to_string();
    }
    if let Ok(base) = url::Url::parse(base) {
        if let Ok(joined) = base.join(href) {
            return joined.to_string();
        }
    }
    href.to_string()
}

/// 网页里的订阅源自动发现（link[type=rss|atom]），失败时猜 feed/ 与 rss.xml。
pub fn discover_feed_links(html: &str, base_url: &str) -> Vec<String> {
    let mut result = Vec::new();
    let doc = Html::parse_document(html);
    if let Ok(sel) = Selector::parse("link").as_ref().map(|s| s.clone()) {
        for el in doc.select(&sel) {
            let t = el.value().attr("type").unwrap_or("").to_lowercase();
            if !t.contains("rss") && !t.contains("atom") {
                continue;
            }
            if let Some(href) = el.value().attr("href") {
                if href.is_empty() {
                    continue;
                }
                let resolved = resolve_url(base_url, href);
                if !result.contains(&resolved) {
                    result.push(resolved);
                }
            }
        }
    }
    if result.is_empty() {
        for guess in ["feed/", "rss.xml"] {
            let resolved = resolve_url(base_url, guess);
            if !result.contains(&resolved) {
                result.push(resolved);
            }
        }
    }
    result.truncate(8);
    result
}

fn ws_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

fn xml_decl_enc_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)encoding\s*=\s*["'][^"']*["']"#).unwrap())
}

fn html_title(html: &str) -> String {
    let doc = Html::parse_document(html);
    if let Ok(sel) = Selector::parse("meta[property='og:site_name'],meta[name='application-name']") {
        for el in doc.select(&sel) {
            if let Some(c) = el.value().attr("content") {
                let t = c.trim();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
    }
    if let Ok(sel) = Selector::parse("title") {
        if let Some(el) = doc.select(&sel).next() {
            let t = el.text().collect::<String>();
            return ws_regex().replace_all(&t, " ").trim().to_string();
        }
    }
    String::new()
}

/// 抓取网页并发现其下的订阅源候选（按发现顺序去重）。
/// 返回（站点名, [(源标题, 源 URL, 站点 URL)]）。
/// 网页里声明了 `<link rel="alternate">` 时直接返回这些候选（不再逐个预抓，弹框显示更快）；
/// 没有声明链接时才并发验证 `/feed/`、`rss.xml` 兜底地址。
/// 输入本身是直接 RSS/Atom 链接时只返回一个候选且站点名为空。
pub async fn discover_feed_candidates(
    client: &reqwest::Client,
    raw_url: &str,
) -> Result<(String, Vec<(String, String, String)>), String> {
    let mut url = raw_url.trim().to_string();
    if !url.to_lowercase().starts_with("http://") && !url.to_lowercase().starts_with("https://") {
        url = format!("https://{url}");
    }
    let (content, ct, final_url) = get_text(client, &url).await?;
    if let Ok(parsed) = parse_feed_bytes(&content) {
        if looks_like_feed(&ct, &content) {
            let title = if parsed.title.trim().is_empty() {
                final_url.clone()
            } else {
                parsed.title.trim().to_string()
            };
            return Ok((String::new(), vec![(title, final_url.clone(), final_url)]));
        }
    }
    let page_title = html_title(&content);
    // 先直接读取页面声明的订阅链接（title 属性作为候选名称）
    let mut declared: Vec<(String, String)> = Vec::new();
    {
        let doc = Html::parse_document(&content);
        if let Ok(sel) = Selector::parse("link") {
            for el in doc.select(&sel) {
                let t = el.value().attr("type").unwrap_or("").to_lowercase();
                if !t.contains("rss") && !t.contains("atom") {
                    continue;
                }
                let Some(href) = el.value().attr("href") else {
                    continue;
                };
                if href.trim().is_empty() {
                    continue;
                }
                let resolved = resolve_url(&final_url, href);
                if declared.iter().any(|(_, u)| u == &resolved) {
                    continue;
                }
                let title = el
                    .value()
                    .attr("title")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| resolved.clone());
                declared.push((title, resolved));
                if declared.len() >= 8 {
                    break;
                }
            }
        }
    }
    if !declared.is_empty() {
        return Ok((
            page_title,
            declared
                .into_iter()
                .map(|(title, u)| (title, u, final_url.clone()))
                .collect(),
        ));
    }
    // 没有声明链接：并发尝试验证兜底候选（/feed/、rss.xml）
    let links = discover_feed_links(&content, &final_url);
    let n = links.len();
    let mut js: tokio::task::JoinSet<(usize, Option<(String, String)>)> =
        tokio::task::JoinSet::new();
    for (idx, link) in links.into_iter().enumerate() {
        let client = client.clone();
        js.spawn(async move {
            let resp = match client
                .get(&link)
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
            {
                Ok(r) => r,
                Err(_) => return (idx, None),
            };
            if !resp.status().is_success() {
                return (idx, None);
            }
            let ct = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let final_feed_url = resp.url().to_string();
            let bytes = match resp.bytes().await {
                Ok(b) => b,
                Err(_) => return (idx, None),
            };
            let text = decode_bytes(&bytes, &ct);
            if !looks_like_feed(&ct, &text) {
                return (idx, None);
            }
            match parse_feed_bytes(&text) {
                Ok(parsed) => {
                    let title = if parsed.title.trim().is_empty() {
                        final_feed_url.clone()
                    } else {
                        parsed.title.trim().to_string()
                    };
                    (idx, Some((title, final_feed_url)))
                }
                Err(_) => (idx, None),
            }
        });
    }
    let mut ordered: Vec<Option<(String, String)>> = (0..n).map(|_| None).collect();
    while let Some(res) = js.join_next().await {
        if let Ok((idx, Some(item))) = res {
            if idx < ordered.len() {
                ordered[idx] = Some(item);
            }
        }
    }
    let mut out: Vec<(String, String, String)> = Vec::new();
    for (title, feed_url) in ordered.into_iter().flatten() {
        if !out.iter().any(|(_, u, _)| u == &feed_url) {
            out.push((title, feed_url, final_url.clone()));
        }
    }
    if out.is_empty() {
        return Err("该地址不是有效的 RSS/Atom 订阅源，也未能在页面中发现订阅链接。".into());
    }
    Ok((page_title, out))
}

/// 抓取并解析。URL 是网页时自动发现订阅源。返回（Feed 数据, 实际 Feed URL, 站点 URL）。
pub async fn fetch_feed(
    client: &reqwest::Client,
    raw_url: &str,
) -> Result<(ParsedFeedData, String, String), String> {
    let mut url = raw_url.trim().to_string();
    if !url.to_lowercase().starts_with("http://") && !url.to_lowercase().starts_with("https://") {
        url = format!("https://{url}");
    }
    let (content, ct, final_url) = get_text(client, &url).await?;

    if let Ok(parsed) = parse_feed_bytes(&content) {
        if looks_like_feed(&ct, &content) {
            return Ok((parsed, final_url.clone(), final_url));
        }
    }
    for link in discover_feed_links(&content, &final_url) {
        if let Ok((c2, ct2, u2)) = get_text(client, &link).await {
            if let Ok(p2) = parse_feed_bytes(&c2) {
                if looks_like_feed(&ct2, &c2) {
                    return Ok((p2, u2, final_url));
                }
            }
        }
    }
    Err("该地址不是有效的 RSS/Atom 订阅源，也未能在页面中发现订阅链接。".into())
}

fn url_host(url: &str) -> Option<String> {
    let u = if url.to_lowercase().starts_with("http") {
        url.to_string()
    } else {
        format!("https://{url}")
    };
    url::Url::parse(&u).ok().map(|p| p.host_str().map(|h| h.to_string())).flatten()
}

fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return "image/png";
    }
    if bytes.starts_with(b"GIF8") {
        return "image/gif";
    }
    if bytes.len() > 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return "image/jpeg";
    }
    if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") {
        return "image/svg+xml";
    }
    "image/x-icon"
}

/// favicon：磁盘缓存 data/icons/<host>.ico；候选：站点 favicon.ico → DuckDuckGo → Google s2。
/// 返回 data URL 字符串（前端 <img> 直接用）。
pub async fn get_favicon_data_url(
    client: &reqwest::Client,
    site_url: &str,
    feed_url: &str,
) -> Option<String> {
    let host = url_host(site_url).or_else(|| url_host(feed_url))?;
    let icon_dir = crate::db::data_dir().join("icons");
    let _ = std::fs::create_dir_all(&icon_dir);
    let file = icon_dir.join(format!("{}.ico", host.replace(':', "_")));
    let bytes = if let Ok(b) = std::fs::read(&file) {
        b
    } else {
        let scheme = if feed_url.to_lowercase().starts_with("http://") { "http" } else { "https" };
        let candidates = [
            format!("{scheme}://{host}/favicon.ico"),
            format!("https://icons.duckduckgo.com/ip3/{host}.ico"),
            format!("https://www.google.com/s2/favicons?domain={host}&sz=64"),
        ];
        let mut found: Option<Vec<u8>> = None;
        for c in candidates {
            if let Ok(resp) = client.get(&c).send().await {
                if resp.status().is_success() {
                    if let Ok(b) = resp.bytes().await {
                        if b.len() > 100 {
                            let _ = std::fs::write(&file, &b);
                            found = Some(b.to_vec());
                            break;
                        }
                    }
                }
            }
        }
        found?
    };
    if bytes.is_empty() {
        return None;
    }
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{};base64,{}", sniff_mime(&bytes), b64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fetch_domestic_feed() -> Result<(), String> {
        let client = build_client(false, "").unwrap();
        let (p, url, _) = fetch_feed(&client, "https://www.ruanyifeng.com/blog/atom.xml")
            .await
            .map_err(|e| format!("抓取失败: {e}"))?;
        assert!(!p.title.is_empty(), "标题为空, url={url}");
        assert!(!p.items.is_empty(), "文章列表为空");
        Ok(())
    }

    #[test]
    fn decode_gbk_and_parse_feed() {
        let xml = r#"<?xml version="1.0" encoding="gbk"?><rss version="2.0"><channel><title>中文标题</title><link>https://example.com</link><description>描述</description><item><title>文章一</title><guid>g1</guid><link>https://example.com/1</link><description>内容</description></item></channel></rss>"#;
        let (bytes, _, _) = encoding_rs::GBK.encode(xml);
        let text = decode_bytes(&bytes, "text/xml");
        assert!(text.contains("中文标题"), "decoded={text}");
        let parsed = parse_feed_bytes(&text).unwrap();
        assert_eq!(parsed.title, "中文标题");
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].title, "文章一");
    }
}

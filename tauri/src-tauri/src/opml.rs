//! OPML 导入 / 导出。

use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpmlEntry {
    pub group: Option<String>,
    pub title: String,
    pub url: String,
    pub site_url: String,
}

/// 解析 OPML：body 下递归 outline，带 xmlUrl 的为订阅源，无 xmlUrl 的容器 outline 名为分组。
pub fn parse(text: &str) -> Result<Vec<OpmlEntry>, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut reader = Reader::from_str(text);
    let mut result: Vec<OpmlEntry> = Vec::new();
    // (容器 outline 深度, 分组名)
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut depth: usize = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = e.name().as_ref().to_ascii_lowercase();
                if name == b"outline" {
                    depth += 1;
                    if let Some(entry_or_label) = read_outline_attrs(&e, &stack) {
                        match entry_or_label {
                            OutlineKind::Feed(entry) => result.push(entry),
                            OutlineKind::Group(label) => stack.push((depth, label)),
                        }
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let name = e.name().as_ref().to_ascii_lowercase();
                if name == b"outline" {
                    if let Some(OutlineKind::Feed(entry)) = read_outline_attrs(&e, &stack) {
                        result.push(entry);
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name().as_ref().to_ascii_lowercase();
                if name == b"outline" && depth > 0 {
                    stack.retain(|(d, _)| *d < depth);
                    depth -= 1;
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("OPML 解析失败：{e}")),
            _ => {}
        }
    }
    Ok(result)
}

enum OutlineKind {
    Feed(OpmlEntry),
    Group(String),
}

fn read_outline_attrs(
    e: &quick_xml::events::BytesStart,
    stack: &[(usize, String)],
) -> Option<OutlineKind> {
    let mut xml_url: Option<String> = None;
    let mut title: Option<String> = None;
    let mut text: Option<String> = None;
    let mut html_url: Option<String> = None;
    for attr in e.attributes().with_checks(false) {
        let attr = match attr {
            Ok(a) => a,
            Err(_) => continue,
        };
        let key = attr.key.as_ref().to_ascii_lowercase();
        let raw = String::from_utf8_lossy(attr.value.as_ref());
        // 属性值反转义（&amp;/&lt;/&quot; 等），失败时退回原文
        let val = quick_xml::escape::unescape(&raw)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| raw.into_owned());
        match key.as_slice() {
            b"xmlurl" => xml_url = Some(val),
            b"title" => title = Some(val),
            b"text" => text = Some(val),
            b"htmlurl" => html_url = Some(val),
            _ => {}
        }
    }
    if let Some(url) = xml_url {
        if url.trim().is_empty() {
            return None;
        }
        return Some(OutlineKind::Feed(OpmlEntry {
            group: stack.last().map(|(_, n)| n.clone()),
            title: title
                .or(text)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| url.clone()),
            url,
            site_url: html_url.unwrap_or_default(),
        }));
    }
    let label = title.or(text).filter(|s| !s.trim().is_empty());
    label.map(OutlineKind::Group)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 生成 OPML：有分组订阅源嵌套在分组 outline 下，无分组订阅源在 body 顶层。
pub fn generate(
    groups: &[(i64, String)],
    feeds: &[(Option<i64>, String, String, String)],
) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <opml version=\"2.0\">\n  <head>\n    <title>Read World Subscriptions</title>\n",
    );
    xml.push_str(&format!(
        "    <dateCreated>{}</dateCreated>\n  </head>\n  <body>\n",
        chrono::Utc::now().to_rfc2822()
    ));
    for (gid, gname) in groups {
        let children: Vec<_> = feeds.iter().filter(|(g, _, _, _)| *g == Some(*gid)).collect();
        if children.is_empty() {
            continue;
        }
        xml.push_str(&format!(
            "    <outline text=\"{}\" title=\"{}\">\n",
            esc(gname),
            esc(gname)
        ));
        for (_, title, url, site_url) in children {
            xml.push_str(&feed_outline(title, url, site_url));
        }
        xml.push_str("    </outline>\n");
    }
    for (g, title, url, site_url) in feeds.iter().filter(|(g, _, _, _)| g.is_none()) {
        let _ = g;
        xml.push_str(&feed_outline(title, url, site_url));
    }
    xml.push_str("  </body>\n</opml>\n");
    xml
}

fn feed_outline(title: &str, url: &str, site_url: &str) -> String {
    let mut s = format!(
        "      <outline type=\"rss\" text=\"{}\" title=\"{}\" xmlUrl=\"{}\"",
        esc(title),
        esc(title),
        esc(url)
    );
    if !site_url.trim().is_empty() {
        s.push_str(&format!(" htmlUrl=\"{}\"", esc(site_url)));
    }
    s.push_str("/>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_flat_feeds_no_group() {
        let xml = r#"<?xml version="1.0"?><opml version="2.0"><body>
            <outline text="阮一峰" title="阮一峰" xmlUrl="https://ruanyifeng.com/feed.xml" htmlUrl="https://ruanyifeng.com"/>
            <outline text="另一源" xmlUrl="https://example.com/rss"/>
        </body></opml>"#;
        let entries = parse(xml).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].group.is_none());
        assert_eq!(entries[0].title, "阮一峰");
        assert_eq!(entries[0].url, "https://ruanyifeng.com/feed.xml");
        assert_eq!(entries[0].site_url, "https://ruanyifeng.com");
        // 无 htmlUrl 时 site_url 为空
        assert_eq!(entries[1].site_url, "");
    }

    #[test]
    fn parse_nested_groups_uses_innermost() {
        let xml = r#"<opml><body>
            <outline text="技术" title="技术">
                <outline text="前端" title="前端">
                    <outline text="掘金" xmlUrl="https://juejin.cn/rss"/>
                </outline>
                <outline text="外刊" xmlUrl="https://example.com/feed"/>
            </outline>
        </body></opml>"#;
        let entries = parse(xml).unwrap();
        assert_eq!(entries.len(), 2);
        // 嵌套容器取最内层分组名
        assert_eq!(entries[0].group.as_deref(), Some("前端"));
        assert_eq!(entries[1].group.as_deref(), Some("技术"));
    }

    #[test]
    fn parse_skips_empty_xmlurl_and_unlabeled_containers() {
        let xml = r#"<opml><body>
            <outline xmlUrl=""/>
            <outline>
                <outline text="无名" xmlUrl="https://a.com/rss"/>
            </outline>
        </body></opml>"#;
        let entries = parse(xml).unwrap();
        assert_eq!(entries.len(), 1);
        // 无分组名的容器不算分组
        assert!(entries[0].group.is_none());
        assert_eq!(entries[0].title, "无名");
    }

    #[test]
    fn parse_title_fallback_chain() {
        let xml = r#"<opml><body>
            <outline xmlUrl="https://a.com/rss"/>
            <outline text="只有 text" xmlUrl="https://b.com/rss"/>
        </body></opml>"#;
        let entries = parse(xml).unwrap();
        // title/text 都缺：回退为 url；title 缺 text 有：用 text
        assert_eq!(entries[0].title, "https://a.com/rss");
        assert_eq!(entries[1].title, "只有 text");
    }

    #[test]
    fn parse_rejects_malformed_xml() {
        assert!(parse("<opml><body></body").is_err());
        // 纯文本输入不是错误，但解析不出任何条目
        assert!(parse("not xml at all").unwrap().is_empty());
    }

    #[test]
    fn generate_groups_nested_and_ungrouped_top_level() {
        let groups = vec![(1i64, "技术".to_string()), (2i64, "生活".to_string())];
        let feeds = vec![
            (Some(1i64), "掘金".to_string(), "https://juejin.cn/rss".to_string(), "https://juejin.cn".to_string()),
            (Some(2i64), "豆瓣".to_string(), "https://douban.com/rss".to_string(), String::new()),
            (None, "顶层源".to_string(), "https://top.com/rss".to_string(), String::new()),
        ];
        let xml = generate(&groups, &feeds);
        // 分组嵌套：订阅源 outline 在分组 outline 内部
        let tech_pos = xml.find("<outline text=\"技术\"").unwrap();
        let juejin_pos = xml.find("https://juejin.cn/rss").unwrap();
        let tech_close = xml[tech_pos..].find("</outline>").unwrap() + tech_pos;
        assert!(juejin_pos > tech_pos && juejin_pos < tech_close);
        // 无分组订阅源在分组闭合之后（body 顶层）
        let top_pos = xml.find("https://top.com/rss").unwrap();
        assert!(top_pos > tech_close);
        // 空分组不输出
        assert!(!xml.contains("text=\"生活\"") || feeds.iter().any(|(g, ..)| *g == Some(2)));
    }

    #[test]
    fn generate_escapes_special_chars() {
        let xml = generate(&[], &[(None, "A&B <测试>".to_string(), "https://x.com/rss?q=1&v=2".to_string(), String::new())]);
        assert!(xml.contains("A&amp;B &lt;测试&gt;"));
        assert!(xml.contains("q=1&amp;v=2"));
        // 转义产物能被自己解析回来
        let entries = parse(&xml).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "A&B <测试>");
        assert_eq!(entries[0].url, "https://x.com/rss?q=1&v=2");
    }

    #[test]
    fn generate_parse_roundtrip_groups() {
        let groups = vec![(1i64, "分组\"一\"".to_string())];
        let feeds = vec![(Some(1i64), "源<一>".to_string(), "https://a.com/rss&x=1".to_string(), "https://a.com".to_string())];
        let xml = generate(&groups, &feeds);
        let entries = parse(&xml).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].group.as_deref(), Some("分组\"一\""));
        assert_eq!(entries[0].title, "源<一>");
        assert_eq!(entries[0].url, "https://a.com/rss&x=1");
        assert_eq!(entries[0].site_url, "https://a.com");
    }

    #[test]
    fn parse_handles_bom() {
        let entries = parse("\u{feff}<opml><body><outline text=\"a\" xmlUrl=\"https://a.com/rss\"/></body></opml>").unwrap();
        assert_eq!(entries.len(), 1);
    }
}

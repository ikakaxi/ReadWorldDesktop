use regex::Regex;
use scraper::{Html, Selector};

const DROP_TAGS: &str = "script,style,noscript,iframe,form,nav,header,footer,aside,svg,button";

/// 从网页 HTML 提取正文。
pub fn extract(html: &str, fallback_text: &str, _base_url: &str) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    // 1) 移除干扰标签（含内容）
    let cleaned = match lol_html::rewrite_str(
        html,
        lol_html::Settings {
            element_content_handlers: vec![lol_html::element!(DROP_TAGS, |el| {
                el.remove();
                Ok(())
            })],
            ..Default::default()
        },
    ) {
        Ok(s) => s,
        Err(_) => html.to_string(),
    };

    // 2) 选正文根节点：article → main → [role=main] → id/class 评分 → body
    let doc = Html::parse_document(&cleaned);
    let root_html = pick_root(&doc);

    // 3) 清理 style 属性、无 src 的 img
    let final_html = lol_html::rewrite_str(
        &root_html,
        lol_html::Settings {
            element_content_handlers: vec![
                lol_html::element!("*", |el| {
                    let _ = el.remove_attribute("style");
                    if el.tag_name() == "img" {
                        let has_src = el.get_attribute("src").map(|s| !s.trim().is_empty()).unwrap_or(false);
                        if !has_src {
                            el.remove();
                        }
                    }
                    Ok(())
                }),
            ],
            ..Default::default()
        },
    )
    .unwrap_or(root_html);

    let text_len = to_plain_text(&final_html, usize::MAX).len();
    if text_len < 100 && !fallback_text.trim().is_empty() {
        return format!("<p>{}</p>", html_escape(fallback_text));
    }
    if text_len < 100 {
        return String::new();
    }
    final_html
}

fn pick_root(doc: &Html) -> String {
    for sel in ["article", "main", "[role='main']"] {
        if let Ok(s) = Selector::parse(sel) {
            if let Some(el) = doc.select(&s).next() {
                let html = el.inner_html();
                if text_len_of(&html) >= 200 {
                    return html;
                }
            }
        }
    }
    // id/class 评分：content/main/article/post/entry/main/story/articleBody 加分，comment/sidebar/widget/footer 减分
    if let Ok(s) = Selector::parse("[id],[class]") {
        let mut best: Option<(usize, String)> = None;
        for el in doc.select(&s) {
            let id = el.value().attr("id").unwrap_or("");
            let cls = el.value().attr("class").unwrap_or("");
            let sig = format!("{id} {cls}").to_lowercase();
            let mut score = 0i32;
            for k in ["content", "main-content", "article", "post", "entry", "main", "story", "articlebody"] {
                if sig.contains(k) {
                    score += 10;
                }
            }
            for k in ["comment", "sidebar", "widget", "footer"] {
                if sig.contains(k) {
                    score -= 10;
                }
            }
            if score > 0 {
                let html = el.inner_html();
                let len = text_len_of(&html);
                if best.as_ref().map(|(l, _)| len > *l).unwrap_or(true) {
                    best = Some((len, html));
                }
            }
        }
        if let Some((_, html)) = best {
            return html;
        }
    }
    match Selector::parse("body") {
        Ok(s) => doc
            .select(&s)
            .next()
            .map(|el| el.inner_html())
            .unwrap_or_default(),
        Err(_) => String::new(),
    }
}

fn text_len_of(html: &str) -> usize {
    let re = Regex::new(r"<[^>]+>").unwrap();
    re.replace_all(html, "").trim().len()
}

/// 提取纯文本（去标签、压缩空白、按字符截断加省略号）。
pub fn to_plain_text(html: &str, max_len: usize) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    let doc = Html::parse_fragment(html);
    let text: String = doc
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ");
    let re = Regex::new(r"\s+").unwrap();
    let text = re.replace_all(&text, " ").trim().to_string();
    if text.chars().count() > max_len {
        let truncated: String = text.chars().take(max_len).collect();
        let truncated = truncated.trim_end().to_string();
        format!("{truncated}…")
    } else {
        text
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

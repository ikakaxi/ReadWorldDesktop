use std::sync::OnceLock;

use regex::Regex;
use scraper::{Html, Selector};

fn ws_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").unwrap())
}

/// 把相对链接/图片地址按页面最终 URL 补全；锚点、data/javascript/mailto 等保持原样。
fn resolve_url(base: &str, val: &str) -> String {
    let v = val.trim();
    if v.is_empty() {
        return String::new();
    }
    let lower = v.to_ascii_lowercase();
    if v.starts_with('#')
        || lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
    {
        return v.to_string();
    }
    if base.trim().is_empty() {
        return v.to_string();
    }
    match url::Url::parse(base).and_then(|b| b.join(v)) {
        Ok(u) => u.to_string(),
        Err(_) => v.to_string(),
    }
}

const DROP_TAGS: &str =
    "script,style,noscript,iframe,form,nav,header,footer,aside,svg,button,select,input,textarea,canvas,dialog";

const POSITIVE_HINTS: &[&str] = &[
    "article",
    "articlebody",
    "article-body",
    "content",
    "entry",
    "post",
    "story",
    "main",
    "detail",
    "markdown",
    "rich_media",
    "text",
    "zw",
];

const NEGATIVE_HINTS: &[&str] = &[
    "comment",
    "sidebar",
    "widget",
    "footer",
    "header",
    "nav",
    "menu",
    "share",
    "related",
    "recommend",
    "advert",
    "sponsor",
    "popup",
    "modal",
    "toolbar",
    "breadcrumb",
    "pagination",
    "copyright",
];

/// 从网页 HTML 提取正文。
/// base_url 用于补全正文中的相对链接与图片地址。
pub fn extract(html: &str, fallback_text: &str, base_url: &str) -> String {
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

    // 2) 选正文根节点：语义标签 + 文本量/段落/标点/链接密度综合评分
    let doc = Html::parse_document(&cleaned);
    let root_html = pick_root(&doc);

    // 3) 清理样式/脚本残留、作者栏/分享/评论/推荐等正文外构件，补全懒加载图片并删除空 img
    let final_html = lol_html::rewrite_str(
        &root_html,
        lol_html::Settings {
            element_content_handlers: vec![
                lol_html::element!(
                    "h1, [class*='author'], [id*='author'], [class*='byline'], [class*='comment'], [class*='share'], [class*='related'], [class*='recommend'], [class*='subscribe'], [class*='toolbar'], [class*='breadcrumb'], [class*='pagination'], [class*='advert'], [class*='sponsor'], [class*='popup'], [class*='modal']",
                    |el| {
                        el.remove();
                        Ok(())
                    }
                ),
                lol_html::element!("*", |el| {
                    let _ = el.remove_attribute("style");
                    let tag = el.tag_name();
                    if tag == "img" {
                        let src = el.get_attribute("src").unwrap_or_default();
                        let mut chosen = src.trim().to_string();
                        if chosen.is_empty() {
                            for attr in ["data-src", "data-original", "data-lazy-src", "data-actualsrc"] {
                                if let Some(v) = el.get_attribute(attr) {
                                    if !v.trim().is_empty() {
                                        chosen = v.trim().to_string();
                                        break;
                                    }
                                }
                            }
                        }
                        if chosen.is_empty() {
                            el.remove();
                        } else {
                            let _ = el.set_attribute("src", &resolve_url(base_url, &chosen));
                        }
                    } else if tag == "a" {
                        if let Some(href) = el.get_attribute("href") {
                            let resolved = resolve_url(base_url, &href);
                            let _ = el.set_attribute("href", &resolved);
                        }
                    } else if tag == "source" || tag == "video" {
                        if let Some(src) = el.get_attribute("src") {
                            let resolved = resolve_url(base_url, &src);
                            let _ = el.set_attribute("src", &resolved);
                        }
                        if tag == "video" {
                            if let Some(poster) = el.get_attribute("poster") {
                                let resolved = resolve_url(base_url, &poster);
                                let _ = el.set_attribute("poster", &resolved);
                            }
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
    let candidate_sel = Selector::parse("article, main, [role='main'], div, section").ok();
    let p_sel = Selector::parse("p").ok();
    let a_sel = Selector::parse("a").ok();
    let mut best: Option<(f64, String)> = None;

    if let Some(sel) = candidate_sel.as_ref() {
        for el in doc.select(sel) {
            let id = el.value().attr("id").unwrap_or("");
            let cls = el.value().attr("class").unwrap_or("");
            let sig = format!("{id} {cls}").to_lowercase();
            if NEGATIVE_HINTS.iter().any(|k| sig.contains(k)) {
                continue;
            }
            let tag = el.value().name().to_ascii_lowercase();
            let is_semantic = matches!(tag.as_str(), "article" | "main")
                || el.value().attr("role") == Some("main");
            if !is_semantic && !POSITIVE_HINTS.iter().any(|k| sig.contains(k)) {
                // 跳过没有直接正文块的布局包裹层，减少嵌套容器的重复文本遍历
                let has_direct_block = el.children().any(|c| {
                    matches!(
                        c.value().as_element().map(|e| e.name()),
                        Some("p" | "pre" | "blockquote" | "figure" | "img" | "table" | "h2" | "h3" | "ul" | "ol")
                    )
                });
                if !has_direct_block {
                    continue;
                }
            }
            let raw_text: String = el.text().collect::<Vec<_>>().join(" ");
            let text = collapse_ws(&raw_text);
            let len = text.chars().count();
            if len < 60 {
                continue;
            }
            let link_len: usize = a_sel
                .as_ref()
                .map(|asel| {
                    el.select(asel)
                        .map(|a| collapse_ws(&a.text().collect::<Vec<_>>().join(" ")).chars().count())
                        .sum()
                })
                .unwrap_or(0);
            let link_density = link_len as f64 / len.max(1) as f64;
            if link_density > 0.45 {
                continue;
            }
            let p_count = p_sel
                .as_ref()
                .map(|psel| {
                    el.select(psel)
                        .filter(|p| {
                            collapse_ws(&p.text().collect::<Vec<_>>().join(" "))
                                .chars()
                                .count()
                                >= 15
                        })
                        .count()
                })
                .unwrap_or(0);
            let punct = text
                .chars()
                .filter(|c| {
                    c.is_ascii_punctuation()
                        || matches!(c, '，' | '。' | '！' | '？' | '；' | '：' | '、' | '“' | '”')
                })
                .count();
            let mut score = 0.0f64;
            match tag.as_str() {
                "article" => score += 80.0,
                "main" => score += 60.0,
                _ => {}
            }
            if el.value().attr("role") == Some("main") {
                score += 60.0;
            }
            score += (len as f64).min(3000.0) * 0.02; // 文本量，封顶避免外层大容器压过正文
            score += (p_count as f64).min(30.0) * 4.0; // 段落密度
            score += (punct as f64).min(120.0) * 0.5; // 标点密度（正文特征）
            score -= link_density * 120.0; // 链接密度高更像导航/列表页
            for k in POSITIVE_HINTS {
                if sig.contains(k) {
                    score += 20.0;
                }
            }
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, el.inner_html()));
            }
        }
    }
    if let Some((_, html)) = best {
        return html;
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

fn collapse_ws(text: &str) -> String {
    ws_regex().replace_all(text, " ").trim().to_string()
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
    let text = ws_regex().replace_all(&text, " ").trim().to_string();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_prefers_article_over_outer_wrappers() {
        let html = r##"<html><body>
            <div class="layout">
                <div class="sidebar"><a href="#">nav1</a><a href="#">nav2</a></div>
                <div class="article-content">
                    <h1>标题</h1>
                    <p>这是第一段正文内容，包含足够多的文字和标点，用来验证正文提取可以选中文章主体，而不是外层布局容器或侧栏导航。</p>
                    <p>这是第二段正文内容，同样包含足够多的文字和标点，确保提取结果稳定且不会把导航当成正文。</p>
                </div>
            </div>
        </body></html>"##;
        let out = extract(html, "fallback", "");
        assert!(out.contains("第一段正文"));
        assert!(out.contains("第二段正文"));
        assert!(!out.contains("nav1"));
    }

    #[test]
    fn extract_resolves_relative_links_and_images() {
        let html = r##"<html><body><article>
            <h1>标题</h1>
            <p>这是一段足够长的正文内容，用来测试相对链接与图片地址能否按页面最终地址正确补全。</p>
            <p>第二段正文，同样足够长并且包含标点符号，确保正文提取阈值可以通过并选中内容。</p>
            <p><a href="../about">关于</a><a href="#part">锚点</a></p>
            <img src="/img/cover.png" alt="cover"/>
        </article></body></html>"##;
        let out = extract(html, "fallback", "https://example.com/posts/2026/hello.html");
        assert!(out.contains("href=\"https://example.com/posts/about\""), "out={out}");
        assert!(out.contains("href=\"#part\""));
        assert!(out.contains("src=\"https://example.com/img/cover.png\""), "out={out}");
    }
}

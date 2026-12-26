use regex::Regex;
use scraper::{Html, Selector};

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
                    if el.tag_name() == "img" {
                        let src = el.get_attribute("src").unwrap_or_default();
                        if src.trim().is_empty() {
                            for attr in ["data-src", "data-original", "data-lazy-src", "data-actualsrc"] {
                                if let Some(v) = el.get_attribute(attr) {
                                    if !v.trim().is_empty() {
                                        let _ = el.set_attribute("src", v.trim());
                                        break;
                                    }
                                }
                            }
                        }
                        let has_src = el
                            .get_attribute("src")
                            .map(|s| !s.trim().is_empty())
                            .unwrap_or(false);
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
    let candidate_sel = Selector::parse("article, main, [role='main'], div, section").ok();
    let p_sel = Selector::parse("p").ok();
    let a_sel = Selector::parse("a").ok();
    let mut best: Option<(f64, String)> = None;

    if let Some(sel) = candidate_sel.as_ref() {
        for el in doc.select(sel) {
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
            let id = el.value().attr("id").unwrap_or("");
            let cls = el.value().attr("class").unwrap_or("");
            let sig = format!("{id} {cls}").to_lowercase();
            if NEGATIVE_HINTS.iter().any(|k| sig.contains(k)) {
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
            let tag = el.value().name().to_ascii_lowercase();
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
    let re = Regex::new(r"\s+").unwrap();
    re.replace_all(text, " ").trim().to_string()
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
}

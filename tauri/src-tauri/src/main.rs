#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod commands;
mod db;
mod extract;
mod net;
mod opml;
mod settings;

use std::sync::Mutex;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 显示并激活主窗口（托盘点击 / 第二次启动唤起共用）。
fn show_main<R: tauri::Runtime>(app: &impl Manager<R>) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// 规范化网页视图使用的代理地址（与 net::build_client 一致：缺省 http://）。
/// 地址为空或格式/协议不受 WebView2 支持时返回 None（走直连）。
fn article_proxy_spec(saved: &settings::AppSettings) -> Option<String> {
    let addr = saved.proxy_address.trim();
    if addr.is_empty() {
        return None;
    }
    let spec = if addr.contains("://") {
        addr.to_string()
    } else {
        format!("http://{addr}")
    };
    match spec.parse::<tauri::Url>() {
        Ok(u)
            if matches!(u.scheme(), "http" | "socks5")
                && u.host_str().is_some()
                && u.port().is_some() =>
        {
            Some(spec)
        }
        _ => None,
    }
}

/// 当前“网页视图”的代理配置（None=直连）。
static ARTICLE_PROXY_SPEC: Mutex<Option<String>> = Mutex::new(None);
/// 串行化网页视图创建/重建。
static ARTICLE_VIEW_LOCK: Mutex<()> = Mutex::new(());

/// 确保网页子 webview 存在且与当前代理设置一致。
/// use_proxy 由调用方按“全局代理 / 订阅源与所属分组配置”计算后传入。
/// WebView2 的代理参数只能在环境创建时指定，代理开关/地址变化时关闭旧子视图按新参数重建；
/// 新环境使用与代理配置绑定的独立数据目录，避免同一 user data folder 不同参数冲突。
pub fn ensure_article_webview(app: &tauri::AppHandle, use_proxy: bool) -> Result<(), String> {
    let _guard = ARTICLE_VIEW_LOCK.lock().unwrap();
    let saved = {
        let st = app.state::<commands::AppState>();
        let s = st.settings.lock().unwrap().clone();
        s
    };
    let desired = if use_proxy { article_proxy_spec(&saved) } else { None };
    let existing = app.get_webview(commands::WEB_LABEL);
    let current = ARTICLE_PROXY_SPEC.lock().unwrap().clone();
    if existing.is_some() && current == desired {
        return Ok(());
    }
    if let Some(old) = existing {
        let _ = old.close();
    }
    commands::reset_web_state_for_recreate();
    build_article_webview(app, &saved, desired.as_deref())?;
    *ARTICLE_PROXY_SPEC.lock().unwrap() = desired;
    Ok(())
}

/// 网页视图页面钩子：点击 http/https 链接/中键/新窗口一律交给系统浏览器打开；
/// 同时向宿主回报滚动进度（供阅读进度记忆）。
const PAGE_HOOK_JS: &str = r##"(function(){
  try {
    if (window.__rwPageHook) return;
    window.__rwPageHook = true;
    function post(obj) {
      try { if (window.chrome && window.chrome.webview) window.chrome.webview.postMessage(JSON.stringify(obj)); } catch (e) {}
    }
    function absUrl(a) {
      try { return new URL(a.href, location.href).href; } catch (e) { return ''; }
    }
    function isHttp(u) { return /^https?:\/\//i.test(u); }
    function openExternal(u) {
      if (!u || !isHttp(u)) return false;
      post({ type: 'rw-open-external', url: u });
      return true;
    }
    document.addEventListener('click', function(e) {
      var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
      if (!a) return;
      var href = (a.getAttribute('href') || '').trim();
      if (href === '' || href.charAt(0) === '#') return;
      if (/^javascript:/i.test(href)) { e.preventDefault(); return; }
      if (/^(mailto|tel):/i.test(href)) return;
      if (openExternal(absUrl(a))) { e.preventDefault(); e.stopPropagation(); }
    }, true);
    document.addEventListener('auxclick', function(e) {
      if (e.button !== 1) return;
      var a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
      if (!a) return;
      if (openExternal(absUrl(a))) { e.preventDefault(); e.stopPropagation(); }
    }, true);
    try {
      window.open = function(url) {
        try {
          var u = new URL(String(url), location.href).href;
          if (isHttp(u)) post({ type: 'rw-open-external', url: u });
        } catch (e) {}
        return null;
      };
    } catch (e) {}
    var armed = false;
    setTimeout(function() { armed = true; }, 400);
    var lastPost = 0;
    function sendScroll() {
      lastPost = Date.now();
      try {
        if (!/^https?:/i.test(location.protocol)) return;
        var h = Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
        var ratio = h > 0 ? Math.min(1, Math.max(0, (window.scrollY || 0) / h)) : 0;
        post({ type: 'rw-scroll', ratio: ratio });
      } catch (e) {}
    }
    var scrollTimer = null;
    function onScroll() {
      // 页面刚打开时忽略布局抖动产生的滚动事件，避免把待恢复的进度覆盖成 0
      if (!armed) return;
      var wait = 180 - (Date.now() - lastPost);
      if (wait <= 0) {
        if (scrollTimer) { clearTimeout(scrollTimer); scrollTimer = null; }
        sendScroll();
      } else if (!scrollTimer) {
        // 尾部补偿：停止滚动后仍会上报最终位置
        scrollTimer = setTimeout(function() { scrollTimer = null; sendScroll(); }, wait);
      }
    }
    window.addEventListener('scroll', onScroll, { passive: true });
    document.addEventListener('DOMContentLoaded', function() {
      try {
        if (/^https?:/i.test(location.protocol)) post({ type: 'rw-ready' });
      } catch (e) {}
    });
  } catch (e) {}
})();"##;

/// 网页深色模式：应用深色主题开启时注入（简化反色方案，媒体/背景图二次反色还原）。
const DARK_WEB_JS: &str = r##"(function(){
  function apply() {
    try {
      if (document.getElementById('rw-dark-mode')) return true;
      var root = document.head || document.documentElement;
      if (!root) return false;
      var s = document.createElement('style');
      s.id = 'rw-dark-mode';
      s.textContent = 'html{filter:invert(1) hue-rotate(180deg) !important;background:#121212 !important;}'
        + 'img,video,picture,canvas,iframe,svg,[style*="background-image"]{filter:invert(1) hue-rotate(180deg) !important;}';
      root.appendChild(s);
      return true;
    } catch (e) { return true; }
  }
  if (!apply()) {
    document.addEventListener('DOMContentLoaded', apply);
    setTimeout(apply, 200);
    setTimeout(apply, 800);
  }
})();"##;

/// 隐藏网页浮框（登录/评论弹窗、悬浮工具条等）的注入脚本。
/// 标记 position: fixed / sticky 的小型浮框，排除细长顶栏/底栏导航、窄侧栏、多链接导航栏、
/// 含正文的整页容器，以及订阅墙/需用户处理的提示弹层（保留提示，避免误以为页面故障）；
/// 用户可在文章顶部按钮关闭并刷新。
const HIDE_FLOATS_JS: &str = r##"(function(){
  if (window.__rwHideFloat) return;
  window.__rwHideFloat = true;
  var STYLE_ID = 'rw-hide-float-style';
  var MARK = 'data-rw-hide-float';
  var KEEP = 'data-rw-keep-float';
  function ensureStyle() {
    if (document.getElementById(STYLE_ID)) return;
    var s = document.createElement('style');
    s.id = STYLE_ID;
    s.textContent = '[' + MARK + '="1"]{display:none!important;}';
    (document.head || document.documentElement).appendChild(s);
  }
  function isAdLike(el) {
    var s = ((el.id || '') + ' ' + (typeof el.className === 'string' ? el.className : '')).toLowerCase();
    return /basead|adplaceholder|leaderboardad|fullwidthad|(^|[^a-z])(ad|ads|advert|advertisement|sponsor)([^a-z]|$)/.test(s);
  }
  function isNavLike(el) {
    var s = ((el.id || '') + ' ' + (typeof el.className === 'string' ? el.className : '')).toLowerCase();
    if (/(^|[^a-z])(nav|navbar|navigation|menu|menubar|tabbar|tabs|footer|header|breadcrumb)([^a-z]|$)/.test(s)) return true;
    try {
      if (el.tagName === 'NAV' || el.tagName === 'HEADER' || el.tagName === 'FOOTER') return true;
      if (el.querySelector('nav')) return true;
      if (el.querySelectorAll('a[href]').length >= 3) return true;
      if (el.querySelector('[role="navigation"],[role="menu"],[role="menubar"],[role="tablist"]')) return true;
    } catch (e) {}
    return false;
  }
  function scan() {
    ensureStyle();
    var root = document.body || document.documentElement;
    if (!root) return;
    var all = root.querySelectorAll('[class],[id],[style],nav,header,footer,aside,iframe');
    var vw = Math.max(document.documentElement.clientWidth || 0, window.innerWidth || 0);
    var vh = Math.max(document.documentElement.clientHeight || 0, window.innerHeight || 0);
    for (var i = 0; i < all.length; i++) {
      var el = all[i];
      if (el.hasAttribute(MARK)) continue;
      if (el.closest('[' + KEEP + ']')) continue;
      var tag = el.tagName;
      if (tag === 'HTML' || tag === 'BODY' || tag === 'SCRIPT' || tag === 'STYLE' || tag === 'LINK' || tag === 'META' || tag === 'HEAD') continue;
      if (tag === 'NAV' || tag === 'HEADER' || tag === 'FOOTER' || tag === 'ASIDE') continue;
      var role = el.getAttribute('role') || '';
      if (role === 'navigation' || role === 'banner' || role === 'contentinfo' || role === 'complementary') continue;
      var cs;
      try { cs = window.getComputedStyle(el); } catch (e) { continue; }
      var pos = cs.position;
      if (pos !== 'fixed' && pos !== 'sticky') continue;
      if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) continue;
      var r = el.getBoundingClientRect();
      if (r.width <= 0 || r.height <= 0) continue;
      if (vw > 0 && vh > 0) {
        // 细长的顶栏/底栏导航（仅导航类，不误伤底部评论/操作浮条）
        if (r.width >= vw * 0.5 && r.height <= Math.max(96, vh * 0.18) && isNavLike(el)) continue;
        // 窄而满高的侧栏导航
        if (r.width <= Math.max(180, vw * 0.2) && r.height >= vh * 0.65 && isNavLike(el)) continue;
        // sticky 的小元素通常是吸顶标题/表头，不是浮框
        if (pos === 'sticky' && r.height < vh * 0.25) continue;
        // 大面积弹层（订阅墙/付费提示/需用户确认的模态框）保留，让用户能看到提示原因；
        // 空的全屏遮罩（无文字且无 iframe）继续隐藏，避免只剩透明层挡住页面。
        var isLarge = (r.width >= vw * 0.35 && r.height >= vh * 0.3) || (r.width * r.height >= vw * vh * 0.25);
        if (isLarge && !isAdLike(el)) {
          var txt = '';
          try { txt = (el.innerText || '').trim(); } catch (e) {}
          var hasFrame = false;
          try { hasFrame = !!el.querySelector('iframe'); } catch (e) {}
          if (el.querySelector('article,main') || txt.length > 30 || hasFrame) {
            el.setAttribute(KEEP, '1');
            continue;
          }
        }
      }
      el.setAttribute(MARK, '1');
    }
  }
  var timer = null;
  function schedule() {
    if (timer) return;
    timer = setTimeout(function(){ timer = null; try { scan(); } catch (e) {} }, 150);
  }
  var booted = false;
  function boot() {
    if (booted) return;
    booted = true;
    try { ensureStyle(); scan(); } catch (e) {}
    try {
      var mo = new MutationObserver(schedule);
      mo.observe(document.documentElement || document, { childList: true, subtree: true, attributes: true, attributeFilter: ['style', 'class'] });
      setTimeout(function(){ try { mo.disconnect(); } catch (e) {} }, 8000);
    } catch (e) {}
  }
  if (document.documentElement) boot();
  document.addEventListener('DOMContentLoaded', function(){ boot(); schedule(); });
  window.addEventListener('load', schedule);
  setTimeout(schedule, 300);
  setTimeout(schedule, 1200);
  setTimeout(schedule, 3000);
})();"##;

/// 创建网页子 webview（挂在主窗口下，初始隐藏在窗口外）。
fn build_article_webview(
    app: &tauri::AppHandle,
    saved: &settings::AppSettings,
    proxy_spec: Option<&str>,
) -> Result<(), String> {
    let main_win = app
        .get_window("main")
        .ok_or_else(|| "主窗口不存在".to_string())?;
    let app_handle = app.clone();
    let app_handle2 = app_handle.clone();
    // 底色跟随主题：清屏空白帧按主题底色显示，暗色不白闪
    let dark = saved.theme == "深色";
    let mut web_builder = tauri::webview::WebviewBuilder::new(
        commands::WEB_LABEL,
        WebviewUrl::External("about:blank".parse().unwrap()),
    )
    .background_color(if dark {
        tauri::webview::Color(43, 43, 43, 255)
    } else {
        tauri::webview::Color(255, 255, 255, 255)
    })
    // 每个新文档创建时回到顶部并关闭历史滚动恢复：修复连续切换文章时残留上一个网页滚动位置；
    // 内容先隐藏，CSS 就绪（DOM 解析完 + 所有样式表加载完）即揭示，不等全部图片——
    // 提速；无样式闪烁与广告位跳动分别由隐藏与 ContentLoading 注入的样式避免。
    // 兜底：DOMContentLoaded 后 1.5 秒 / 6 秒硬上限仍未就绪时强制揭示，
    // 并把仍卡住的样式表移出渲染阻塞集（media='not all'，加载完自动恢复）——
    // Chromium 会对未加载完的 <head> 样式表封锁首帧绘制，被墙字体
    //（fonts.googleapis.com 等）永远不返回，页面就一直白屏无法滚动；6 秒硬上限
    .initialization_script("try{history.scrollRestoration='manual';window.scrollTo(0,0);}catch(e){}try{var __d=document.documentElement;__d.style.visibility='hidden';var __ok=function(){if(document.readyState==='loading')return false;var ls=document.querySelectorAll('link[rel=stylesheet]');for(var i=0;i<ls.length;i++){if(!ls[i].sheet)return false;}return true;};var __r=function(){clearInterval(__p);__d.style.visibility='';};var __p=setInterval(function(){if(__ok())__r();},60);var __fix=function(){var ls=document.querySelectorAll('link[rel=stylesheet]');for(var i=0;i<ls.length;i++){if(!ls[i].sheet&&!ls[i].__rwF){ls[i].__rwF=1;ls[i].media='not all';ls[i].addEventListener('load',function(){this.media='all';});}}};document.addEventListener('DOMContentLoaded',function(){setTimeout(function(){__fix();__r();},1500);});setTimeout(function(){__fix();__r();},6000);}catch(e){}")
    .initialization_script(PAGE_HOOK_JS)
    // 注：Tauri 的 on_web_resource_request 只对应用自身资源（自定义协议）生效，
    // 外部网站请求不经过它，广告拦截/挂死资源处理在下方 WebView2 COM 全量过滤器里做
    .on_page_load(move |wv, payload| {
        if payload.event() == tauri::webview::PageLoadEvent::Started {
            // 文档刚创建（ContentLoading）：尽早注入广告元素隐藏样式，
            // 揭示前样式已就位，避免广告位先出现后被隐藏的跳动
            let host = payload
                .url()
                .host_str()
                .map(|s| s.to_string())
                .unwrap_or_default();
            if let Some(js) = adblock::cosmetic_js(&host) {
                let _ = wv.eval(&js);
            }
            let (hide_floaters, dark_mode) = app_handle2
                .state::<commands::AppState>()
                .settings
                .lock()
                .map(|s| (s.hide_floaters, s.theme == "深色" && s.web_dark_mode))
                .unwrap_or((true, false));
            if hide_floaters {
                let _ = wv.eval(HIDE_FLOATS_JS);
            }
            if dark_mode {
                let _ = wv.eval(DARK_WEB_JS);
            }
        } else if payload.event() == tauri::webview::PageLoadEvent::Finished {
            // 页面加载完成（含失败）。
            // 只处理归属最新的加载完成事件：被新导航打断的旧导航也会发出 Finished
            // 否则废弃事件会提前消费待导航目标、误触延时收起——表现为切换文章后页面空白
            let expected = commands::LAST_NAV.lock().unwrap().clone();
            if expected.as_deref() != Some(payload.url().as_str()) {
                return;
            }
            // 两段式导航：刚加载完的是 about:blank 清屏帧 → 接着导航真正目标
            if let Some(target) = commands::take_pending_nav() {
                commands::BLANK_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
                let _ = commands::nav(&wv, &app_handle2, &target);
            } else if payload.url().as_str() == "about:blank" {
                commands::BLANK_IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
                // 清屏空白帧加载完成（web_exit 流程）：延时收起，。
                // 启动初始空白页（WEB_HIDDEN=true）在任务守卫里被拦下
                commands::spawn_delayed_hide(wv.clone());
            } else {
                // 正式目标页加载完成：收起顶部加载条。
                // 内容揭示由初始化脚本在 CSS 就绪时完成（不必等全部图片加载完），提速
                let _ = app_handle2.emit("web-loaded", ());
            }
        }
    });

    // 开启代理时让网页视图也走代理（WebView2 环境参数 --proxy-server）。
    // 代理模式使用绑定代理地址哈希的独立数据目录，避免不同环境参数共用 user data folder 冲突。
    if let Some(spec) = proxy_spec {
        let proxy_url: tauri::Url = spec.parse().map_err(|e| format!("代理地址无效：{e}"))?;
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        spec.hash(&mut hasher);
        web_builder = web_builder
            .data_directory(db::data_dir().join(format!("WebView2Article-{:x}", hasher.finish())))
            .proxy_url(proxy_url);
    }

    let web_wv = main_win
        .add_child(
            web_builder,
            tauri::LogicalPosition::new(-32000.0, -32000.0),
            tauri::LogicalSize::new(100.0, 100.0),
        )
        .map_err(|e| format!("创建网页视图失败：{e}"))?;
    let _ = web_wv.hide();
    // 重建子视图时恢复最近一次布局位置，避免新视图停在窗口外导致页面空白
    if let Some((x, y, w, h)) = commands::saved_web_bounds() {
        let rect = tauri::Rect {
            position: tauri::LogicalPosition::new(x, y).into(),
            size: tauri::LogicalSize::new(w, h).into(),
        };
        let _ = web_wv.set_bounds(rect);
    }

    // 全量请求拦截：
    // 直接挂到 WebView2 COM 接口上，外部网站的所有 http/https 请求都会进入回调——
    // ① EasyList 广告拦截（此前挂在 Tauri 回调上从未对外部页面生效）
    // ② 被墙字体资源（fonts.googleapis.com 等）快速失败：挂死的样式表请求会让 Chromium
    //    一直封锁首帧绘制、load 事件永不到达（实测 appinn 的两个 Google Sans 样式表），
    //    页面白屏滚不动，快速失败让其降级到系统字体
    let app_h = app_handle.clone();
    let _ = web_wv.with_webview(move |pwv| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::*;
        use webview2_com::{
            take_pwstr, WebMessageReceivedEventHandler, WebResourceRequestedEventHandler,
        };
        use windows_core::HSTRING;

        let core = pwv.controller().CoreWebView2().expect("CoreWebView2");
        let _ = core.AddWebResourceRequestedFilter(
            &HSTRING::from("https://*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        );
        let _ = core.AddWebResourceRequestedFilter(
            &HSTRING::from("http://*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
        );
        let env = pwv.environment();
        let mut token: i64 = 0;
        let app_h_msg = app_h.clone();
        let _ = core.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let req = args.Request()?;
                let mut u = windows_core::PWSTR::null();
                req.Uri(&mut u)?;
                let uri = take_pwstr(u);
                let is_gfw_font = uri.contains("fonts.googleapis.com")
                    || uri.contains("fonts.gstatic.com");
                let ad_hit = !is_gfw_font
                    && match uri.parse::<tauri::http::Uri>() {
                        Ok(parsed) => adblock::should_block(&parsed),
                        Err(_) => false,
                    };
                if is_gfw_font || ad_hit {
                    if ad_hit {
                        adblock::record_blocked(uri.clone());
                        let _ = app_h.emit("adblock-blocked", uri);
                    }
                    let resp = env.CreateWebResourceResponse(
                        None,
                        403,
                        &HSTRING::from("Blocked"),
                        &HSTRING::from(""),
                    )?;
                    args.SetResponse(&resp)?;
                }
                Ok(())
            })),
            &mut token,
        );
        // 接收页面钩子消息：外链交系统浏览器打开 / 回报滚动进度
        let _ = core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = windows_core::PWSTR::null();
                if args.TryGetWebMessageAsString(&mut p).is_ok() {
                    let msg = take_pwstr(p);
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&msg) {
                        match v.get("type").and_then(|x| x.as_str()) {
                            Some("rw-open-external") => {
                                if let Some(u) = v.get("url").and_then(|x| x.as_str()) {
                                    if u.starts_with("http://") || u.starts_with("https://") {
                                        let _ = open::that_detached(u);
                                    }
                                }
                            }
                            Some("rw-ready") => {
                                let _ = app_h_msg.emit("web-ready", ());
                            }
                            Some("rw-scroll") => {
                                if let Some(r) = v.get("ratio").and_then(|x| x.as_f64()) {
                                    let ratio = r.clamp(0.0, 1.0);
                                    let aid = commands::WEB_ARTICLE_ID
                                        .load(std::sync::atomic::Ordering::SeqCst);
                                    if aid > 0 {
                                        if let Some(st) =
                                            app_h_msg.try_state::<commands::AppState>()
                                        {
                                            let _ = st.db.set_reading_progress(aid, ratio);
                                        }
                                    }
                                    let _ = app_h_msg.emit("web-scroll-progress", ratio);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Ok(())
            })),
            &mut token,
        );
    });

    Ok(())
}

fn main() {
    let state = match commands::AppState::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("初始化失败：{e}");
            return;
        }
    };
    let saved = state.settings.lock().unwrap().clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .setup(move |app| {
            // 主窗口：恢复上次位置/大小（首次启动系统默认）
            let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Read World")
                // 无边框窗口：窗口控制按钮由前端工具栏行末尾提供
                .decorations(false)
                // 关闭 Tauri 内置文件拖放拦截，否则 Windows WebView2 上 HTML5 拖拽排序不触发
                .disable_drag_drop_handler()
                .min_inner_size(760.0, 520.0)
                .data_directory(db::data_dir().join("WebView2"));
            builder = match (saved.window_left, saved.window_top) {
                (Some(x), Some(y)) => builder.position(x, y),
                _ => builder.center(),
            };
            builder = builder
                .inner_size(saved.window_width, saved.window_height)
                .maximized(saved.window_maximized)
                // 先隐藏窗口、页面加载完成后再显示，避免启动时白屏闪烁
                .visible(false)
                .on_page_load(|win, payload| {
                    if payload.event() == tauri::webview::PageLoadEvent::Finished {
                        let _ = win.show();
                        let _ = win.set_focus();
                    }
                })
                // 原生菜单（盾牌下拉）选择结果转发给前端处理
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    if id == "rw-shield-toggle" {
                        let _ = app.emit("shield-toggle", ());
                    } else if let Some(idx) = id.strip_prefix("rw-shield-url:") {
                        if let Ok(i) = idx.parse::<usize>() {
                            let urls = commands::SHIELD_URLS.lock().unwrap();
                            if let Some(u) = urls.get(i) {
                                let _ = app.emit("shield-copy", u.clone());
                            }
                        }
                    }
                });
            builder.build()?;

            // 网页视图：原生子 webview（独立 WebView2 环境，可与主窗口代理设置隔离），
            // 替代 iframe——解决滚轮滚动、站点拒绝内嵌问题，并做广告过滤。
            // 开启代理时网页视图也走代理；代理配置变化时在 web_show 中按需重建（见 ensure_article_webview）。
            ensure_article_webview(app.handle(), saved.proxy_enabled)?;
            // 后台自动刷新调度（间隔变更由 save_settings 重建）
            commands::start_auto_refresh(app.handle());

            // 广告过滤：按设置加载规则表（缺省/过期时后台下载，失败静默）
            adblock::set_enabled(saved.block_ads);
            if saved.block_ads {
                tauri::async_runtime::spawn(adblock::init(saved.proxy_enabled, saved.proxy_address.clone()));
            }

            // 托盘图标：左键双击显示窗口，右键菜单（打开 / 退出）
            let open = MenuItem::with_id(app, "open", "打开 Read World", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            let icon = app.default_window_icon().cloned();
            let mut tray = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("Read World")
                .on_menu_event(|app, ev| match ev.id.as_ref() {
                    "open" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::DoubleClick { .. } = ev {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = icon {
                tray = tray.icon(icon);
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // 关闭窗口：记忆位置/大小；开启「最小化到托盘」时隐藏而非退出
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    let maximized = window.is_maximized().unwrap_or(false);
                    if let (Ok(pos), Ok(scale), Ok(size)) = (
                        window.outer_position(),
                        window.scale_factor(),
                        window.inner_size(),
                    ) {
                        let lp = pos.to_logical::<f64>(scale);
                        let ls = size.to_logical::<f64>(scale);
                        let app = window.app_handle();
                        let st = app.state::<commands::AppState>();
                        let mut s = st.settings.lock().unwrap();
                        // 仅常规状态记位置/大小；最大化只记标志
                        if !maximized {
                            s.window_left = Some(lp.x);
                            s.window_top = Some(lp.y);
                            s.window_width = ls.width;
                            s.window_height = ls.height;
                        }
                        s.window_maximized = maximized;
                        let minimize = s.minimize_to_tray;
                        drop(s);
                        let _ = settings::save(&st.settings.lock().unwrap().clone());
                        if minimize {
                            api.prevent_close();
                            let _ = window.hide();
                        }
                    }
                }
            }
        })
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::get_tree,
            commands::get_articles,
            commands::get_article,
            commands::set_reading_progress,
            commands::set_article_read,
            commands::set_article_starred,
            commands::mark_all_read,
            commands::delete_read_articles,
            commands::discover_feeds,
            commands::add_selected_feeds,
            commands::add_group,
            commands::rename_feed,
            commands::rename_group,
            commands::delete_feed,
            commands::delete_group,
            commands::move_feed,
            commands::set_feed_proxy,
            commands::set_group_proxy,
            commands::set_group_pinned,
            commands::reorder_groups,
            commands::reorder_feeds,
            commands::refresh_feed,
            commands::refresh_group,
            commands::refresh_all,
            commands::cancel_refresh,
            commands::fetch_article_full_text,
            commands::get_icon,
            commands::open_external,
            commands::get_settings,
            commands::save_settings,
            commands::pick_opml_file,
            commands::import_opml,
            commands::export_opml,
            commands::cancel_import,
            commands::set_title,
            commands::web_show,
            commands::web_hide,
            commands::web_exit,
            commands::web_bounds,
            commands::web_scroll,
            commands::web_scroll_restore,
            commands::web_reload,
            commands::adblock_pause,
            commands::shield_popup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

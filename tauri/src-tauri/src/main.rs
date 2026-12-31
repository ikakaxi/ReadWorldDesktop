#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod commands;
mod db;
mod extract;
mod net;
mod opml;
mod settings;
mod sync;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// 显示并激活主窗口（托盘点击 / 第二次启动唤起共用）。
/// 注意：主窗口挂载了文章子 webview 后，get_webview_window 会找不到它，需用 get_window。
fn show_main<R: tauri::Runtime>(app: &impl Manager<R>) {
    if let Some(win) = app.get_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

/// 托盘左键最近一次打开时间（避免单击/双击事件连续触发时重复激活）。
static LAST_TRAY_OPEN: Mutex<Option<Instant>> = Mutex::new(None);

/// 从托盘打开主窗口；短时间内的重复调用只执行一次。
fn open_main_from_tray<R: tauri::Runtime>(app: &impl Manager<R>) {
    let now = Instant::now();
    {
        let mut last = LAST_TRAY_OPEN.lock().unwrap();
        if last
            .map(|t| now.saturating_duration_since(t) < Duration::from_millis(350))
            .unwrap_or(false)
        {
            return;
        }
        *last = Some(now);
    }
    show_main(app);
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

/// 网页视图页面钩子：点击 http/https 链接/中键/新窗口一律交给系统浏览器打开。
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
      if (el.getAttribute('role') === 'navigation') return true;
      if (el.querySelector('nav')) return true;
      if (el.querySelectorAll('a[href]').length >= 3) return true;
      if (el.querySelector('[role="navigation"],[role="menu"],[role="menubar"],[role="tablist"]')) return true;
    } catch (e) {}
    return false;
  }
  var SCAN_SEL = '[class],[id],[style],div,section,nav,header,footer,aside,iframe,form,dialog,ins,ul,ol';
  var pendingFixed = [];
  var watchRaf = 0;
  var watchFrames = 0;
  function startWatch() {
    if (watchRaf || !pendingFixed.length || !window.requestAnimationFrame) return;
    watchFrames = 120;
    watchRaf = window.requestAnimationFrame(watchTick);
  }
  function queuePending(el) {
    if (pendingFixed.length < 40 && pendingFixed.indexOf(el) < 0) pendingFixed.push(el);
    if (watchRaf && watchFrames < 30) watchFrames = 120;
    startWatch();
  }
  // 浮框初始可能是 opacity:0 / display:none，由过渡动画/延时脚本显示（不产生 DOM 变化）；
  // 逐帧观察这些候选，一旦变为可见立即在绘制前隐藏
  function watchTick() {
    watchRaf = 0;
    var vp = viewportSize();
    if (vp.vw <= 0 || vp.vh <= 0) { pendingFixed = []; return; }
    var remain = [];
    for (var i = 0; i < pendingFixed.length; i++) {
      var el = pendingFixed[i];
      if (!el || !el.isConnected) continue;
      if (el.hasAttribute(MARK)) continue;
      try {
        if (el.closest('[' + KEEP + ']')) continue;
        var cs = window.getComputedStyle(el);
        if (cs.position !== 'fixed' && cs.position !== 'sticky') continue;
        if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) {
          remain.push(el);
          continue;
        }
        processEl(el, vp.vw, vp.vh, true);
      } catch (e) {}
    }
    pendingFixed = remain;
    watchFrames--;
    if (pendingFixed.length && watchFrames > 0) watchRaf = window.requestAnimationFrame(watchTick);
  }
  function processEl(el, vw, vh, noQueue) {
    if (el.hasAttribute(MARK)) return;
    if (el.closest('[' + KEEP + ']')) return;
    var tag = el.tagName;
    if (tag === 'HTML' || tag === 'BODY' || tag === 'SCRIPT' || tag === 'STYLE' || tag === 'LINK' || tag === 'META' || tag === 'HEAD') return;
    var role = el.getAttribute('role') || '';
    var cs;
    try { cs = window.getComputedStyle(el); } catch (e) { return; }
    var pos = cs.position;
    if (pos !== 'fixed' && pos !== 'sticky') return;
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) {
      if (!noQueue) queuePending(el);
      return;
    }
    var r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) return;
    var rightSideFloat = r.left >= vw * 0.6 && r.width <= Math.max(240, vw * 0.35);
    if (vw > 0 && vh > 0) {
      // 细长的顶栏/底栏导航（仅导航类，不误伤底部评论/操作浮条）
      if (r.width >= vw * 0.5 && r.height <= Math.max(96, vh * 0.18) && isNavLike(el)) return;
      // 窄而满高的侧栏导航
      if (r.width <= Math.max(180, vw * 0.2) && r.height >= vh * 0.65 && isNavLike(el)) return;
      // sticky 小元素多为吸顶标题/表头；右侧窄浮条（分享/上下页等）保留可隐藏
      if (pos === 'sticky' && r.height < vh * 0.25 && !rightSideFloat) return;
      // NAV/ASIDE/导航角色默认跳过，但右侧窄的浮动分享/翻页工具条属于浮框
      if (tag === 'NAV' || tag === 'ASIDE' || tag === 'HEADER' || tag === 'FOOTER' ||
          role === 'navigation' || role === 'complementary' || role === 'banner' || role === 'contentinfo') {
        if (!rightSideFloat) return;
      }
      // 大面积弹层（订阅墙/付费提示/需用户确认的模态框）保留，让用户能看到提示原因；
      // 空的全屏遮罩（无文字且无 iframe）继续隐藏，避免只剩透明层挡住页面。
      var isLarge = (r.width >= vw * 0.35 && r.height >= vh * 0.3) || (r.width * r.height >= vw * vh * 0.25);
      if (isLarge && !isAdLike(el)) {
        var txt = '';
        try { txt = (el.innerText || '').trim(); } catch (e) {}
        var hasFrame = false;
        try { hasFrame = !!el.querySelector('iframe'); } catch (e) {}
        var linkCount = 0;
        try { linkCount = el.querySelectorAll('a[href]').length; } catch (e) {}
        // 导航角色的少量链接浮卡（如“上一篇/下一篇”）不属于订阅墙/模态框，继续隐藏；
        // 链接较多的大菜单保留，避免破坏交互
        var isNavCard = role === 'navigation' && linkCount < 4;
        if (!isNavCard && (el.querySelector('article,main') || txt.length > 30 || hasFrame)) {
          el.setAttribute(KEEP, '1');
          return;
        }
      }
    }
    el.setAttribute(MARK, '1');
  }
  function viewportSize() {
    return {
      vw: document.documentElement.clientWidth || window.innerWidth || 0,
      vh: document.documentElement.clientHeight || window.innerHeight || 0
    };
  }
  function scan() {
    ensureStyle();
    var root = document.body || document.documentElement;
    if (!root) return;
    var all = root.querySelectorAll(SCAN_SEL);
    var vp = viewportSize();
    if (vp.vw <= 0 || vp.vh <= 0) return;
    for (var i = 0; i < all.length; i++) {
      try { processEl(all[i], vp.vw, vp.vh); } catch (e) {}
    }
  }
  // 只检查新增/样式变化的节点：在 MutationObserver 微任务里直接隐藏，赶在下一帧绘制前
  function scanNodes(nodes) {
    ensureStyle();
    if (!nodes || !nodes.length) return;
    var vp = viewportSize();
    if (vp.vw <= 0 || vp.vh <= 0) return;
    for (var i = 0; i < nodes.length; i++) {
      var node = nodes[i];
      if (!node || node.nodeType !== 1) continue;
      try {
        // 新增子节点可能让已有父容器从 0 尺寸变为可见浮框，向上检查祖先链
        var p = node;
        while (p && p.nodeType === 1 && p !== document.body && p !== document.documentElement) {
          processEl(p, vp.vw, vp.vh);
          p = p.parentElement;
        }
        if (node.matches && node.matches(SCAN_SEL)) processEl(node, vp.vw, vp.vh);
        if (node.querySelectorAll) {
          var sub = node.querySelectorAll(SCAN_SEL);
          for (var j = 0; j < sub.length; j++) processEl(sub[j], vp.vw, vp.vh);
        }
      } catch (e) {}
    }
  }
  function isSheetNode(node) {
    if (!node || node.nodeType !== 1) return false;
    var t = node.tagName;
    if (t === 'STYLE') return true;
    if (t === 'LINK') {
      var rel = (node.getAttribute('rel') || '').toLowerCase();
      return rel.indexOf('stylesheet') >= 0;
    }
    return false;
  }
  function onMutations(records) {
    var cands = [];
    var needFull = false;
    for (var i = 0; i < records.length; i++) {
      var rec = records[i];
      if (rec.type === 'attributes') {
        var t = rec.target;
        if (!t || t.nodeType !== 1) continue;
        if (t.tagName === 'STYLE' || t.tagName === 'LINK') { needFull = true; continue; }
        cands.push(t);
      } else if (rec.addedNodes) {
        for (var j = 0; j < rec.addedNodes.length; j++) {
          var n = rec.addedNodes[j];
          if (n.nodeType !== 1) continue;
          if (isSheetNode(n)) { needFull = true; continue; }
          try {
            if (n.querySelector && n.querySelector('style,link[rel="stylesheet"]')) needFull = true;
          } catch (e) {}
          cands.push(n);
        }
      }
    }
    if (needFull) { try { scan(); } catch (e) {} }
    if (cands.length) scanNodes(cands);
  }
  var scheduled = false;
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    // 下一帧绘制前扫描，不依赖固定毫秒延迟
    if (window.requestAnimationFrame) {
      window.requestAnimationFrame(function(){
        scheduled = false;
        try { scan(); } catch (e) {}
      });
    } else {
      scheduled = false;
      try { scan(); } catch (e) {}
    }
  }
  var booted = false;
  function boot() {
    if (booted) return;
    booted = true;
    try { ensureStyle(); scan(); } catch (e) {}
    try {
      var mo = new MutationObserver(onMutations);
      mo.observe(document.documentElement || document, { childList: true, subtree: true, attributes: true, attributeFilter: ['style', 'class', 'media', 'disabled', 'href'] });
    } catch (e) {}
  }
  // 页面显示前的同步扫描入口：和右侧栏脚本一样在首帧揭示前隐藏浮框，避免闪一下
  try { window.__rwScanFloat = function(){ try { ensureStyle(); scan(); } catch (e) {} }; } catch (e) {}
  if (document.documentElement) boot();
  document.addEventListener('DOMContentLoaded', function(){ boot(); schedule(); });
  // 动态注入/异步加载的样式表会改变现有节点的 fixed 状态，加载完成后立即重扫
  document.addEventListener('load', function(e){
    var t = e.target;
    if (t && (t.tagName === 'LINK' || t.tagName === 'STYLE')) schedule();
  }, true);
  window.addEventListener('load', schedule);
  // 滚动/缩放时页面可能动态把浮动导航卡片等设为 fixed 并显示，需重新扫描
  window.addEventListener('scroll', schedule, { passive: true });
  window.addEventListener('resize', schedule, { passive: true });
})();"##;

/// 隐藏网页右侧推荐/侧栏并加宽正文的注入脚本。
/// 思路：按段落文本量找出正文主容器；沿主容器祖先链检查并排的右侧兄弟列（另补充
/// aside / role=complementary / sidebar 语义节点），只隐藏位于正文右侧、宽度较窄、
/// 不含正文内容的侧栏；再把正文所在列及其内部限宽容器标记为占满原栏位（含被隐藏
/// 侧栏腾出的空间），实现隐藏右栏后正文变宽。用户可在文章顶部按钮关闭并刷新。
const HIDE_SIDEBARS_JS: &str = r##"(function(){
  if (window.__rwHideSidebar) return;
  window.__rwHideSidebar = true;
  var STYLE_ID = 'rw-hide-side-style';
  var HIDE_ATTR = 'data-rw-hide-side';
  var WIDE_ATTR = 'data-rw-widen';
  var FIT_ATTR = 'data-rw-fit';
  var GUTTER_ATTR = 'data-rw-gutter';
  var WRAP_ATTR = 'data-rw-wrap';
  function ensureStyle() {
    if (document.getElementById(STYLE_ID)) return;
    var root = document.head || document.documentElement;
    if (!root) return;
    var s = document.createElement('style');
    s.id = STYLE_ID;
    s.textContent =
      'html,body{min-width:0!important;overflow-x:clip!important;}' +
      '[' + HIDE_ATTR + '="1"]{display:none!important;}' +
      '[' + WIDE_ATTR + '="1"]{width:100%!important;max-width:100%!important;min-width:0!important;flex:1 1 auto!important;box-sizing:border-box!important;overflow-wrap:break-word!important;}' +
      '[' + WIDE_ATTR + '="1"] p,[' + WIDE_ATTR + '="1"] li,[' + WIDE_ATTR + '="1"] blockquote,[' + WIDE_ATTR + '="1"] h1,[' + WIDE_ATTR + '="1"] h2,[' + WIDE_ATTR + '="1"] h3,[' + WIDE_ATTR + '="1"] h4,[' + WIDE_ATTR + '="1"] a,[' + WIDE_ATTR + '="1"] span{overflow-wrap:break-word!important;word-break:break-word!important;}' +
      '[' + WIDE_ATTR + '="1"] img,[' + WIDE_ATTR + '="1"] video,[' + WIDE_ATTR + '="1"] iframe,[' + WIDE_ATTR + '="1"] table{max-width:100%!important;}' +
      '[' + WIDE_ATTR + '="1"] pre{max-width:100%!important;overflow-x:auto!important;}' +
      '[' + FIT_ATTR + '="1"]{width:auto!important;max-width:100%!important;min-width:0!important;box-sizing:border-box!important;}' +
      '[' + GUTTER_ATTR + '="1"]{max-width:calc(100% - 32px)!important;margin-left:auto!important;margin-right:auto!important;}' +
      '[' + WRAP_ATTR + '="1"]{display:-webkit-box!important;-webkit-box-orient:vertical!important;-webkit-line-clamp:2!important;white-space:normal!important;overflow:hidden!important;text-overflow:clip!important;max-height:3.2em!important;word-break:break-word!important;overflow-wrap:break-word!important;}';
    root.appendChild(s);
  }
  function visible(el) {
    try {
      if (!el || !el.isConnected) return false;
      var cs = window.getComputedStyle(el);
      if (!cs || cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) return false;
      var r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    } catch (e) { return false; }
  }
  function skipTextContext(el) {
    try {
      if (el.closest && el.closest('nav,aside,header,footer,form,[role="navigation"],[role="complementary"],[role="banner"],[role="contentinfo"]')) return true;
      // 推荐/侧栏模块常用 div/class 而非语义标签，按类名排除其文本，避免短文正文被侧栏段落稀释
      var n = el;
      var guard = 0;
      while (n && n.nodeType === 1 && n !== document.body && guard++ < 30) {
        var key = ((n.id || '') + ' ' + (typeof n.className === 'string' ? n.className : '')).toLowerCase();
        // 排除侧栏/推荐以及页头页脚、评论、分享等站点框架文本，避免稀释正文段落占比
        if (/sidebar|side-bar|recommend|related|popular|widget|hot-article|hot-list|(^|[^a-z])(right|footer|header|nav|navbar|menu|breadcrumb|copyright|comment|share|toolbar|banner)([^a-z]|$)/.test(key)) return true;
        n = n.parentElement;
      }
      return false;
    } catch (e) { return false; }
  }
  // 找正文主容器：统计各段落文本量并累加到祖先，取覆盖最多正文段落的最深祖先。
  function findMain(root) {
    var ps = root.querySelectorAll('p,blockquote,pre');
    var scores = new Map();
    var total = 0;
    for (var i = 0; i < ps.length; i++) {
      var p = ps[i];
      if (skipTextContext(p)) continue;
      var t = (p.innerText || p.textContent || '').trim();
      if (t.length < 20) continue;
      if (!p.getClientRects || p.getClientRects().length === 0) continue;
      var len = t.length;
      total += len;
      var n = p.parentElement;
      while (n && n.nodeType === 1 && n !== document.documentElement) {
        scores.set(n, (scores.get(n) || 0) + len);
        n = n.parentElement;
      }
    }
    if (total === 0) {
      var sem = root.querySelectorAll('article,[role="main"],[itemprop="articleBody"],main');
      var best = null, bestLen = 0;
      for (var j = 0; j < sem.length; j++) {
        if (!visible(sem[j])) continue;
        var l = (sem[j].innerText || '').trim().length;
        if (l > bestLen) { bestLen = l; best = sem[j]; }
      }
      if (best) return { el: best, textLen: bestLen };
      return null;
    }
    var maxScore = 0;
    scores.forEach(function(v){ if (v > maxScore) maxScore = v; });
    if (maxScore === 0) return null;
    var bestEl = null, bestDepth = -1, bestArea = Infinity, bestScore = 0;
    scores.forEach(function(v, el) {
      if (v < maxScore * 0.6) return;
      if (el === document.body || el === document.documentElement) return;
      if (!visible(el)) return;
      var r = el.getBoundingClientRect();
      var depth = 0, x = el;
      while (x) { depth++; x = x.parentElement; }
      var area = r.width * r.height;
      if (depth > bestDepth || (depth === bestDepth && area < bestArea)) {
        bestEl = el; bestDepth = depth; bestArea = area; bestScore = v;
      }
    });
    if (!bestEl) {
      // 兜底：正文段落被站点其他文本稀释时，取非 body 的得分最高且最深节点
      var fbScore = 0;
      scores.forEach(function(v, el) {
        if (el === document.body || el === document.documentElement) return;
        if (v < fbScore || !visible(el)) return;
        var r = el.getBoundingClientRect();
        var depth = 0, x = el;
        while (x) { depth++; x = x.parentElement; }
        var area = r.width * r.height;
        if (v > fbScore || depth > bestDepth || (depth === bestDepth && area < bestArea)) {
          bestEl = el; bestDepth = depth; bestArea = area; bestScore = v; fbScore = v;
        }
      });
    }
    if (!bestEl) return null;
    return { el: bestEl, textLen: bestScore };
  }
  function isNavLikeEl(el) {
    try {
      var tag = el.tagName;
      if (tag === 'NAV' || tag === 'HEADER' || tag === 'FOOTER' || tag === 'MAIN' || tag === 'HTML' || tag === 'BODY') return true;
      var role = el.getAttribute('role') || '';
      if (role === 'navigation' || role === 'banner' || role === 'contentinfo' || role === 'main') return true;
    } catch (e) {}
    return false;
  }
  function hasContentRoot(el) {
    try { return !!(el.querySelector && el.querySelector('main,article,[role="main"]')); } catch (e) { return false; }
  }
  function looksLikeBody(el) {
    try {
      if (el.querySelector && el.querySelector('article,main,[role="main"]')) return true;
      var ps = el.querySelectorAll('p');
      var n = 0;
      for (var i = 0; i < ps.length; i++) {
        if (skipTextContext(ps[i])) continue;
        n += (ps[i].innerText || ps[i].textContent || '').trim().length;
        if (n > 500) return true;
      }
    } catch (e) {}
    return false;
  }
  function sidebarRectOk(el, mainRect, layoutW) {
    if (!visible(el)) return null;
    var r = el.getBoundingClientRect();
    if (r.width < 90 || r.width > Math.min(560, layoutW * 0.45)) return null;
    if (r.height < 80) return null;
    if (r.left < mainRect.left + mainRect.width * 0.5) return null;
    if (r.left < layoutW * 0.4) return null;
    return r;
  }
  function collectSidebars(mainCol, mainRect, root, vw) {
    var layoutW = Math.max(vw, root.scrollWidth || 0, (document.documentElement && document.documentElement.scrollWidth) || 0);
    var cands = [];
    function add(el) { if (el && cands.indexOf(el) < 0) cands.push(el); }
    // 沿主容器祖先链找与正文列并排的右侧兄弟列
    var n = mainCol;
    var depthGuard = 0;
    while (n && n.parentElement && n !== document.body && depthGuard++ < 30) {
      var parent = n.parentElement;
      if (parent === document.documentElement) break;
      var branchRect = n.getBoundingClientRect();
      var kids = parent.children;
      for (var i = 0; i < kids.length; i++) {
        var k = kids[i];
        if (k === n || k.nodeType !== 1) continue;
        if (isNavLikeEl(k) || hasContentRoot(k)) continue;
        var tag = k.tagName;
        if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'LINK' || tag === 'NOSCRIPT' || tag === 'IFRAME') continue;
        var r = sidebarRectOk(k, mainRect, layoutW);
        if (!r) continue;
        if (r.left < branchRect.right - Math.max(16, branchRect.width * 0.06)) continue;
        if (r.width > branchRect.width * 0.85) continue;
        if (looksLikeBody(k)) continue;
        add(k);
      }
      n = parent;
    }
    // 补充语义上的侧栏节点（aside / complementary / sidebar）
    var sems = root.querySelectorAll('aside,[role="complementary"],[class*="sidebar" i],[id*="sidebar" i],[class*="side-bar" i]');
    for (var j = 0; j < sems.length; j++) {
      var el = sems[j];
      if (el === mainCol || (el.contains && el.contains(mainCol)) || (mainCol && mainCol.contains(el))) continue;
      if (isNavLikeEl(el) || hasContentRoot(el)) continue;
      if (!sidebarRectOk(el, mainRect, layoutW)) {
        // 窄屏响应式布局可能把侧栏移到正文下方：语义明确的侧栏也隐藏
        var role2 = el.getAttribute('role') || '';
        var cls2 = ((el.id || '') + ' ' + (typeof el.className === 'string' ? el.className : '')).toLowerCase();
        var explicit = el.tagName === 'ASIDE' || role2 === 'complementary' || /sidebar|side-bar/.test(cls2);
        if (!explicit) continue;
        var er = el.getBoundingClientRect();
        if (er.width < 160 || er.height < 80) continue;
        if (er.top < mainRect.bottom - 80) continue;
        try { if (el.closest && el.closest('footer,header,nav')) continue; } catch (e) {}
      }
      if (looksLikeBody(el)) continue;
      add(el);
    }
    // 只保留最外层候选，避免嵌套子侧栏残留占位
    var out = [];
    for (var a = 0; a < cands.length; a++) {
      var el2 = cands[a], nested = false;
      for (var b = 0; b < cands.length; b++) {
        if (a === b) continue;
        if (cands[b].contains && cands[b].contains(el2)) { nested = true; break; }
      }
      if (!nested) out.push(el2);
    }
    return out;
  }
  function directChildContaining(parent, child) {
    var n = child;
    while (n && n.parentElement && n.parentElement !== parent) n = n.parentElement;
    return n && n.parentElement === parent ? n : null;
  }
  // 把正文所在列及其内部限宽容器标记为占满；侧栏隐藏后其原栏位归正文；
  // 阅读窗较窄时把仍超出视口的固定宽度外层容器限制到视口宽度，保证文本自动换行
  var wideRoots = [];
  var fitGutterEl = null;
  // 根据当前视口重算左右留白容器：每次扫描先移除旧标记再测真实布局，
  // 避免按加载中临时宽度误选到站点根节点，也支持窗口缩放后重新判断
  function refreshGutter(vw) {
    if (fitGutterEl) {
      try { fitGutterEl.removeAttribute(GUTTER_ATTR); } catch (e) {}
      fitGutterEl = null;
    }
    var target = null;
    for (var i = 0; i < wideRoots.length; i++) {
      var u = wideRoots[i];
      var guard = 0;
      while (u && u !== document.body && u !== document.documentElement && guard++ < 30) {
        if (u.nodeType === 1) {
          if (u.getAttribute(FIT_ATTR) === '1') {
            target = u;
          } else {
            var r = u.getBoundingClientRect();
            if (r.width > vw + 1 || r.right > vw + 1) {
              u.setAttribute(FIT_ATTR, '1');
              target = u;
            } else {
              if (r.width >= vw - 1) break;
              if (r.width >= vw * 0.6 && r.left < 16 && (vw - r.right) < 16) target = u;
            }
          }
        }
        u = u.parentElement;
      }
    }
    if (target) {
      fitGutterEl = target;
      target.setAttribute(GUTTER_ATTR, '1');
    }
  }
  function widen(mainCol, sidebars) {
    for (var i = 0; i < sidebars.length; i++) {
      var s = sidebars[i];
      var p = s.parentElement;
      var branch = null;
      while (p && p !== document.documentElement) {
        var contains = false;
        try { contains = p.contains(mainCol); } catch (e) {}
        if (contains) { branch = directChildContaining(p, mainCol); break; }
        p = p.parentElement;
      }
      if (!p || !branch) continue;
      if (branch === document.body || branch === document.documentElement) continue;
      if (branch === s || (branch.contains && branch.contains(s))) continue;
      var n = mainCol;
      var guard = 0;
      while (n && guard++ < 40) {
        if (n.nodeType === 1 && n !== document.body && n !== document.documentElement) {
          if (n.getAttribute(WIDE_ATTR) !== '1') n.setAttribute(WIDE_ATTR, '1');
        }
        if (n === branch) break;
        n = n.parentElement;
      }
      if (wideRoots.indexOf(branch) < 0) wideRoots.push(branch);
    }
  }
  // 正文列内仍有固定宽度的子容器（如视频/图片包裹层）宽于视口时，一并限制到容器宽度，
  // 避免子元素把左右留白撑掉
  function fitOverflowBlocks(rootEl, vw) {
    if (!rootEl || !rootEl.querySelectorAll) return;
    function check(el) {
      if (!el || el.nodeType !== 1) return;
      if (el.getAttribute(FIT_ATTR) === '1') return;
      if (el.closest && el.closest('[' + HIDE_ATTR + ']')) return;
      var r;
      try { r = el.getBoundingClientRect(); } catch (e) { return; }
      if (r.width <= 0 || r.height <= 0) return;
      if (r.width < vw * 0.5) return;
      if (r.right > vw + 1 || r.width > vw + 1) el.setAttribute(FIT_ATTR, '1');
    }
    check(rootEl);
    var els = rootEl.querySelectorAll('div,section,article,figure,video,img,iframe,table,pre');
    for (var i = 0; i < els.length; i++) check(els[i]);
  }
  // 长文本被强制单行（nowrap + 省略号）时，限制为最多两行，避免撑出横向滚动
  function wrapNowrap(rootEl) {
    if (!rootEl || !rootEl.querySelectorAll) return;
    var els = rootEl.querySelectorAll('span,div,p,a,strong,em,b,small,figcaption,h1,h2,h3,h4,li');
    for (var i = 0; i < els.length; i++) {
      var el = els[i];
      if (el.getAttribute(WRAP_ATTR) === '1') continue;
      if (el.childElementCount > 0) continue;
      if (!el.getClientRects || el.getClientRects().length === 0) continue;
      var txt = (el.textContent || '').trim();
      if (txt.length < 40) continue;
      try {
        if (el.closest && el.closest('button,input,textarea,select,code,pre,script,style')) continue;
        var cs = window.getComputedStyle(el);
        if (!cs || cs.whiteSpace !== 'nowrap') continue;
        if (el.scrollWidth <= el.clientWidth + 8) continue;
      } catch (e) { continue; }
      el.setAttribute(WRAP_ATTR, '1');
    }
  }
  var revealed = false;
  function stylesReady() {
    var links = document.querySelectorAll('link[rel="stylesheet"]');
    for (var i = 0; i < links.length; i++) {
      if (!links[i].sheet && links[i].media !== 'not all') return false;
    }
    return true;
  }
  function scan(force) {
    try {
      ensureStyle();
      if (force) revealed = true;
      // 页面显示前（首次 reveal 同步扫描）之前不做布局判断，避免按未套样式的临时宽度误判
      if (!revealed) {
        if (document.readyState === 'loading') return;
        if (!stylesReady()) return;
      }
      var root = document.body;
      if (!root) return;
      var info = findMain(root);
      if (!info) return;
      var mainCol = info.el;
      var mainRect = mainCol.getBoundingClientRect();
      if (mainRect.width <= 0 || mainRect.height <= 0) return;
      var vw = document.documentElement.clientWidth || window.innerWidth || 0;
      if (vw <= 0) return;
      var sidebars = collectSidebars(mainCol, mainRect, root, vw);
      if (sidebars.length) {
        widen(mainCol, sidebars);
        for (var i = 0; i < sidebars.length; i++) sidebars[i].setAttribute(HIDE_ATTR, '1');
      } else if (!wideRoots.length) {
        // 没有侧栏的页面（如政府网站）也需要限制固定宽度容器、自动换行并保留留白
        wideRoots.push(mainCol);
      }
      if (wideRoots.length) refreshGutter(vw);
      for (var j = 0; j < wideRoots.length; j++) {
        wrapNowrap(wideRoots[j]);
        fitOverflowBlocks(wideRoots[j], vw);
      }
    } catch (e) {}
  }
  var scheduled = false;
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    // 下一帧绘制前完成扫描，动态插入的推荐栏不会先闪现再隐藏
    if (window.requestAnimationFrame) {
      window.requestAnimationFrame(function(){ scheduled = false; scan(); });
    } else {
      scheduled = false;
      scan();
    }
  }
  var booted = false;
  function boot() {
    if (booted) return;
    booted = true;
    ensureStyle();
    scan();
    try {
      var mo = new MutationObserver(schedule);
      mo.observe(document.documentElement || document, { childList: true, subtree: true });
      setTimeout(function(){ try { mo.disconnect(); } catch (e) {} }, 8000);
    } catch (e) {}
  }
  try { window.__rwScanSide = function(){ scan(true); }; } catch (e) {}
  if (document.documentElement) boot();
  document.addEventListener('DOMContentLoaded', function(){ boot(); scan(); schedule(); });
  window.addEventListener('load', schedule);
  window.addEventListener('resize', schedule, { passive: true });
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
    .initialization_script("try{history.scrollRestoration='manual';window.scrollTo(0,0);}catch(e){}try{var __d=document.documentElement;__d.style.visibility='hidden';var __ok=function(){if(document.readyState==='loading')return false;var ls=document.querySelectorAll('link[rel=stylesheet]');for(var i=0;i<ls.length;i++){if(!ls[i].sheet)return false;}return true;};var __r=function(){clearInterval(__p);try{if(window.__rwScanSide)window.__rwScanSide();}catch(e){}try{if(window.__rwScanFloat)window.__rwScanFloat();}catch(e){}__d.style.visibility='';};var __p=setInterval(function(){if(__ok())__r();},60);var __fix=function(){var ls=document.querySelectorAll('link[rel=stylesheet]');for(var i=0;i<ls.length;i++){if(!ls[i].sheet&&!ls[i].__rwF){ls[i].__rwF=1;ls[i].media='not all';ls[i].addEventListener('load',function(){this.media='all';});}}};document.addEventListener('DOMContentLoaded',function(){setTimeout(function(){__fix();__r();},1500);});setTimeout(function(){__fix();__r();},6000);}catch(e){}")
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
            let (optimize_page, dark_mode) = app_handle2
                .state::<commands::AppState>()
                .settings
                .lock()
                .map(|s| {
                    (
                        s.optimize_page,
                        s.theme == "深色" && s.web_dark_mode,
                    )
                })
                .unwrap_or((true, false));
            if optimize_page {
                let _ = wv.eval(HIDE_FLOATS_JS);
                let _ = wv.eval(HIDE_SIDEBARS_JS);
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
    #[cfg(windows)]
    {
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
        // 接收页面钩子消息：外链交系统浏览器打开
        let _ = core.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut p = windows_core::PWSTR::null();
                if args.TryGetWebMessageAsString(&mut p).is_ok() {
                    let msg = take_pwstr(p);
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&msg) {
                        if v.get("type").and_then(|x| x.as_str()) == Some("rw-open-external") {
                            if let Some(u) = v.get("url").and_then(|x| x.as_str()) {
                                if u.starts_with("http://") || u.starts_with("https://") {
                                    let _ = open::that_detached(u);
                                }
                            }
                        }
                    }
                }
                Ok(())
            })),
            &mut token,
        );
    });
    } // #[cfg(windows)]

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
                    } else if id == "rw-opml-import" {
                        let _ = app.emit("opml-menu", "import");
                    } else if id == "rw-opml-export" {
                        let _ = app.emit("opml-menu", "export");
                    }
                });
            builder.build()?;

            // 网页视图：原生子 webview（独立 WebView2 环境，可与主窗口代理设置隔离），
            // 替代 iframe——解决滚轮滚动、站点拒绝内嵌问题，并做广告过滤。
            // 开启代理时网页视图也走代理；代理配置变化时在 web_show 中按需重建（见 ensure_article_webview）。
            ensure_article_webview(app.handle(), saved.proxy_enabled)?;
            // 后台自动刷新调度（间隔变更由 save_settings 重建）
            commands::start_auto_refresh(app.handle());
            // 跨设备同步：定时检查（未启用或未配置时自动跳过）；
            // 启动后的首次同步由前端在事件监听就绪后触发，避免首次同步的刷新事件早于监听注册
            sync::start_periodic(app.handle());

            // 广告过滤：按设置加载规则表（缺省/过期时后台下载，失败静默）
            adblock::set_enabled(saved.block_ads);
            if saved.block_ads {
                tauri::async_runtime::spawn(adblock::init(saved.proxy_enabled, saved.proxy_address.clone()));
            }

            // 托盘图标：左键单击显示窗口，右键菜单（打开 / 退出）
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
                .on_tray_icon_event(|tray, ev| match ev {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } => open_main_from_tray(tray.app_handle()),
                    // 连续点击时系统还会派发 DoubleClick，交给去重逻辑忽略
                    TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    } => open_main_from_tray(tray.app_handle()),
                    _ => {}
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
            commands::touch_article_read,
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
            commands::fetch_article_full_text,
            commands::get_icon,
            commands::open_external,
            commands::get_settings,
            commands::save_settings,
            commands::get_sync_status,
            commands::sync_now,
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
            commands::web_reload,
            commands::adblock_pause,
            commands::shield_popup,
            commands::opml_popup,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/* Read World - Tauri 前端 */
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

// ---------- 全局错误显示（状态栏可见，便于诊断） ----------
window.addEventListener("error", (e) => setStatus("脚本错误：" + e.message + " @" + (e.lineno || "?")));
window.addEventListener("unhandledrejection", (e) => setStatus("异步错误：" + (e.reason && e.reason.message ? e.reason.message : e.reason)));

// ---------- 图标（内联 SVG，跨平台字体无关） ----------
const ICONS = {
  star: '<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>',
  search: '<circle cx="11" cy="11" r="7"/><line x1="21" y1="21" x2="16.65" y2="16.65"/>',
  plus: '<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>',
  chevron: '<polyline points="9 18 15 12 9 6"/>',
  globe: '<circle cx="12" cy="12" r="9"/><line x1="3" y1="12" x2="21" y2="12"/><path d="M12 3a15 15 0 0 1 0 18M12 3a15 15 0 0 0 0 18"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  layers: '<polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 12 12 17 22 12"/><polyline points="2 17 12 22 22 17"/>',
  unread: '<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="3.5" fill="currentColor" stroke="none"/>',
  bookmark: '<path d="M19 21l-7-5-7 5V5a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/>',
  history: '<circle cx="12" cy="12" r="9"/><polyline points="12 7 12 12 15 14"/>',
  inbox: '<polyline points="22 12 16 12 14 15 10 15 8 12 2 12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>',
  external: '<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>',
  eye: '<path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>',
  x: '<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>',
  link: '<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>',
  panel: '<rect x="3" y="3" width="18" height="18" rx="2"/><line x1="9" y1="3" x2="9" y2="21"/>',
};
// 刷新/盾牌等图标使用系统字体 Segoe Fluent Icons/MDL2 字形
const GLYPH_ICONS = { refresh: "\uE72C", refreshAll: "\uE72C", shield: "\uEA18" };
function icon(name, fill = false) {
  if (GLYPH_ICONS[name]) {
    return `<svg viewBox="0 0 24 24"><text x="12" y="12" text-anchor="middle" dominant-baseline="central" font-family="'Segoe Fluent Icons','Segoe MDL2 Assets'" font-size="22" fill="currentColor" stroke="none">${GLYPH_ICONS[name]}</text></svg>`;
  }
  const f = fill ? 'fill="currentColor" stroke="none"' : 'fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"';
  return `<svg viewBox="0 0 24 24" ${f}>${ICONS[name] || ""}</svg>`;
}

// 应用图标（橙色 RSS，与 exe 图标一致，用于弹窗标题栏）
const APP_ICON_SVG = '<svg viewBox="0 0 32 32"><rect width="32" height="32" rx="6" fill="#F28C28"/><circle cx="10.5" cy="22.5" r="3.5" fill="#FFF"/><path d="M7 15.5c6.9 0 12.5 5.6 12.5 12.5h-4.6c0-4.4-3.5-7.9-7.9-7.9z" fill="#FFF"/><path d="M7 7c11.6 0 21 9.4 21 21h-4.6c0-9.1-7.3-16.4-16.4-16.4z" fill="#FFF"/></svg>';

// ---------- 强调色 ----------
const ACCENTS = {
  light: [
    ["#0B57D0", "#1A63D8", "#0847A8", "#0B57D0", "#D6E3FA"],
    ["#3F51B5", "#4E5EC4", "#303F9A", "#3F51B5", "#D8DDF7"],
    ["#0F7B4F", "#188B5C", "#0A633E", "#0F7B4F", "#D3E8DB"],
    ["#B26A00", "#C4770A", "#8F5500", "#B26A00", "#F7E3C5"],
    ["#B3265F", "#C3366E", "#901C4A", "#B3265F", "#F8D8E7"],
    ["#6750A4", "#765EB4", "#533D86", "#6750A4", "#E5E0F6"],
  ],
  dark: [
    ["#8AB4F8", "#A0C3FB", "#7AA0E8", "#8AB4F8", "#2E4A75"],
    ["#9EA8F2", "#B0B9F8", "#8B94E0", "#9EA8F2", "#3A417A"],
    ["#6DD98C", "#81E49C", "#5AC278", "#6DD98C", "#1E4C35"],
    ["#F5C15C", "#F7CD76", "#E0B048", "#F5C15C", "#5C4514"],
    ["#F28BB2", "#F59FBF", "#DE769C", "#F28BB2", "#5C223C"],
    ["#C5B7F7", "#D1C5FA", "#B2A1E3", "#C5B7F7", "#3B2F66"],
  ],
};
const ACCENT_NAMES = ["默认蓝", "靛蓝", "翠绿", "琥珀", "玫红", "紫罗兰"];

// ---------- 状态 ----------
const state = {
  tree: null,
  selected: { kind: "all", id: 0, name: "全部文章" },
  articles: [],
  articleTotal: 0,
  articleTotalAll: 0,
  articlePageSize: 40,
  articleLoadSeq: 0,
  loadingArticles: false,
  search: "",
  current: null,
  settings: null,
  icons: {},          // feed_id -> dataURL
  refreshing: false,
  collapsed: new Set(),  // 收起的分组（默认展开、每组独立记忆）
  unreadOnly: new Set(), // 开启「只看未读」的节点（feed:id / group:id）
  webShowing: false,  // 子 webview（网页视图）当前是否可见
  webFull: false,     // 专注阅读：隐藏侧栏与文章列表，阅读区占满整行（仅会话内）
  webArticleId: null, // 子 webview 当前加载的文章 id（重复点击当前文章时不做任何动作）
  adblockCount: 0,    // 本次页面已拦截广告请求数
  adblockUrls: [],    // 去重后的已拦截 URL（盾牌点击展示）
  adblockPaused: false,
  dragInfo: null,
};

const $ = (id) => document.getElementById(id);

function setStatus(text) {
  $("status-text").textContent = text;
}

// ---------- 主题 ----------
function applyTheme() {
  const s = state.settings;
  const dark = s.theme === "深色";
  document.documentElement.dataset.theme = dark ? "dark" : "light";
  const set = (dark ? ACCENTS.dark : ACCENTS.light)[Math.min(s.accent_index, 5)];
  const root = document.documentElement.style;
  root.setProperty("--accent", set[0]);
  root.setProperty("--accent-hover", set[1]);
  root.setProperty("--accent-pressed", set[2]);
  root.setProperty("--accent-text", set[3]);
  root.setProperty("--accent-subtle", set[4]);
  root.setProperty("--accent-fg", dark ? "#1B1B1B" : "#FFFFFF");
  root.setProperty("--reader-font-size", s.reader_font_size + "px");
}

async function saveSettings() {
  await invoke("save_settings", { newSettings: state.settings }).catch((e) => setStatus("保存设置失败：" + e));
}

// 记录当前选中的侧栏节点与正在阅读的文章，供下次启动恢复
function saveSelectionState() {
  if (!state.settings) return;
  state.settings.last_selected_kind = state.selected.kind;
  state.settings.last_selected_id = state.selected.id;
  state.settings.last_article_id = state.current ? state.current.id : 0;
  saveSettings();
}

// ---------- 侧栏树 ----------
function computeTree() {
  const t = state.tree;
  const groups = t.groups.map((g) => ({ ...g, children: [] }));
  const topFeeds = [];
  for (const f of t.feeds) {
    const g = f.group_id != null ? groups.find((x) => x.id === f.group_id) : groups.find((x) => x.id === t.default_group_id);
    if (g) g.children.push(f);
    else topFeeds.push(f);
  }
  return { groups, topFeeds };
}

function unreadOf(kind, id) {
  const t = state.tree;
  if (kind === "all") return t.total_unread;
  if (kind === "unread") return t.total_unread;
  if (kind === "starred") return t.starred_count || 0;
  if (kind === "feed") return t.unread_by_feed[id] || 0;
  if (kind === "group") {
    const { groups } = computeTree();
    const g = groups.find((x) => x.id === id);
    return g ? g.children.reduce((s, f) => s + (t.unread_by_feed[f.id] || 0), 0) : 0;
  }
  return 0;
}

function proxyAddressConfigured() {
  return !!(state.settings && String(state.settings.proxy_address || "").trim());
}
function globalProxyEnabled() {
  return !!(state.settings && state.settings.proxy_enabled);
}
// 订阅源归属分组：group_id 为空时与侧栏一致归入默认分组
function groupOfFeed(f) {
  const t = state.tree;
  if (!t || !t.groups || !f) return null;
  const gid = f.group_id != null ? f.group_id : t.default_group_id;
  return t.groups.find((g) => g.id === gid) || null;
}
function feedUsesProxy(f) {
  if (!f || !proxyAddressConfigured()) return false;
  if (globalProxyEnabled()) return true;
  const g = groupOfFeed(f);
  return !!(f.use_proxy || (g && g.use_proxy));
}
// 全局代理开启时所有订阅源都走代理，不再逐项显示标记，避免侧栏过于拥挤
function showFeedProxyBadge(f) {
  return !!f && !globalProxyEnabled() && feedUsesProxy(f);
}
function showGroupProxyTag(g) {
  return !!g && !globalProxyEnabled() && proxyAddressConfigured() && !!g.use_proxy;
}

function nodeEl({ kind, id, name, iconHtml, chevron, unread, child }) {
  const div = document.createElement("div");
  div.className = "node" + (child ? " child" : "");
  div.dataset.kind = kind;
  div.dataset.id = id;
  div.dataset.name = name;
  const selected =
    (state.selected.kind === kind && state.selected.id === id) ||
    (kind === "feed" && state.selected.kind === "feed-sync" && state.selected.id === id);
  if (selected) div.classList.add("selected");

  const unreadNow = unreadOf(kind, id);
  const n = unread ?? unreadNow;
  const isRefreshing = refreshTarget() ? refreshTarget().kind === kind && refreshTarget().id === id : false;
  const showRefresh = kind === "feed" || kind === "group";
  const feed = kind === "feed" ? (state.tree.feeds || []).find((f) => f.id === id) : null;
  const group = kind === "group" ? (state.tree.groups || []).find((g) => g.id === id) : null;
  const proxyBadge = feed && showFeedProxyBadge(feed)
    ? `<span class="n-proxy-badge">Proxy</span>`
    : "";
  const proxyTag = group && showGroupProxyTag(group)
    ? `<span class="n-proxy-tag">代理</span>`
    : "";
  const pinTag = group && group.pinned
    ? `<span class="n-pin-tag">置顶</span>`
    : "";
  const unreadBadge = (kind === "feed" || kind === "group") && isScopeUnreadOnly(kind, id)
    ? `<span class="n-unread-badge">未读</span>`
    : "";

  div.innerHTML = `
    ${chevron !== undefined ? `<span class="n-icon chev ${chevron ? "open" : ""}">${icon("chevron")}</span>` : `<span class="n-icon"></span>`}
    ${iconHtml}
    ${kind === "feed" ? proxyBadge + unreadBadge : ""}
    <span class="n-name"><span class="n-name-text">${escapeHtml(name)}</span>${kind === "group" ? proxyTag + pinTag + unreadBadge : ""}</span>
    <span class="n-right">
      <span class="n-badge ${n > 0 ? "" : "hide"} ${showRefresh ? "hide-on-hover" : ""}"><span>${n > 999 ? "999+" : n}</span></span>
      ${showRefresh ? `<span class="n-refresh show ${isRefreshing ? "persistent" : ""}"><button class="icon-btn ${isRefreshing ? "spinning" : ""}" data-refresh="${kind}:${id}" title="刷新">${icon("refresh")}</button></span>` : ""}
    </span>`;

  div.addEventListener("click", (e) => {
    if (e.target.closest("[data-refresh]")) return;
    // 分组：点击文本左侧（箭头 / 文件夹图标及其中间间距）只展开收缩；点击分组文本选中并显示该分组文章
    if (kind === "group" && chevron !== undefined) {
      const nameEl = div.querySelector(".n-name");
      const onTextOrRight = (nameEl && nameEl.contains(e.target)) || !!e.target.closest(".n-right");
      const nameLeft = nameEl ? nameEl.getBoundingClientRect().left : 0;
      if (!onTextOrRight && e.clientX < nameLeft) {
        const key = kind + ":" + id;
        if (state.collapsed.has(key)) state.collapsed.delete(key);
        else state.collapsed.add(key);
        renderTree();
        return;
      }
    }
    selectNode({ kind, id, name });
  });
  if (kind === "feed" || kind === "group") {
    div.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      showNodeMenu(kind, id, name, e.clientX, e.clientY);
    });
  }
  // 拖拽排序：分组、订阅源（订阅源限同一分组内）
  div.draggable = kind === "feed" || kind === "group";
  div.addEventListener("dragstart", (e) => {
    state.dragInfo = { kind, id };
    div.classList.add("dragging");
    try {
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", `${kind}:${id}`);
    } catch { }
  });
  div.addEventListener("dragend", () => {
    state.dragInfo = null;
    clearDragClasses();
  });
  const clearDropHints = (except) => {
    document.querySelectorAll(".node.drag-over-top,.node.drag-over-bottom,.node.drag-over-group").forEach((n) => {
      if (n !== except) n.classList.remove("drag-over-top", "drag-over-bottom", "drag-over-group");
    });
  };
  div.addEventListener("dragover", (e) => {
    const di = state.dragInfo;
    if (!di || (di.id === id && di.kind === kind)) return;
    const intoGroup = di.kind === "feed" && kind === "group";
    const reorder = di.kind === kind && (kind === "feed" || kind === "group");
    if (!intoGroup && !reorder) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    clearDropHints(div);
    if (intoGroup) {
      div.classList.remove("drag-over-top", "drag-over-bottom");
      div.classList.add("drag-over-group");
      return;
    }
    div.classList.remove("drag-over-group");
    const r = div.getBoundingClientRect();
    const before = e.clientY < r.top + r.height / 2;
    div.classList.toggle("drag-over-top", before);
    div.classList.toggle("drag-over-bottom", !before);
  });
  div.addEventListener("dragleave", (e) => {
    if (!div.contains(e.relatedTarget)) div.classList.remove("drag-over-top", "drag-over-bottom", "drag-over-group");
  });
  div.addEventListener("drop", (e) => {
    const di = state.dragInfo;
    if (!di) return;
    const intoGroup = di.kind === "feed" && kind === "group";
    const reorder = di.kind === kind && (kind === "feed" || kind === "group") && di.id !== id;
    if (!intoGroup && !reorder) return;
    e.preventDefault();
    e.stopPropagation();
    const before = div.classList.contains("drag-over-top");
    const dragId = di.id;
    state.dragInfo = null;
    clearDragClasses();
    if (intoGroup) reorderByDrop("feed", dragId, "group", id, true);
    else reorderByDrop(kind, dragId, kind, id, before);
  });
  return div;
}

function clearDragClasses() {
  document.querySelectorAll(".node.dragging,.node.drag-over-top,.node.drag-over-bottom,.node.drag-over-group").forEach((n) => {
    n.classList.remove("dragging", "drag-over-top", "drag-over-bottom", "drag-over-group");
  });
}

// 自由拖拽：分组任意排序；订阅源可跨分组拖到其他订阅源前后，或直接拖到分组上移入该分组末尾
async function reorderByDrop(dragKind, dragId, targetKind, targetId, before) {
  try {
    if (dragKind === "group" && targetKind === "group") {
      const ids = (state.tree.groups || []).map((g) => g.id).filter((id) => id !== dragId);
      const idx = ids.indexOf(targetId);
      if (idx < 0) return;
      ids.splice(before ? idx : idx + 1, 0, dragId);
      await invoke("reorder_groups", { ids });
      await loadTree();
      return;
    }
    if (dragKind !== "feed") return;
    const feeds = state.tree.feeds || [];
    const dragFeed = feeds.find((f) => f.id === dragId);
    if (!dragFeed) return;
    const defaultGid = state.tree.default_group_id;
    const effGroup = (f) => (f.group_id != null ? f.group_id : defaultGid);
    let targetGroupId;
    let targetFeedId = null;
    let append = false;
    if (targetKind === "group") {
      targetGroupId = targetId;
      append = true;
    } else {
      const tf = feeds.find((f) => f.id === targetId);
      if (!tf) return;
      targetGroupId = effGroup(tf);
      targetFeedId = targetId;
    }
    const { groups, topFeeds } = computeTree();
    const order = [];
    let placed = false;
    for (const g of groups) {
      const list = g.children.map((f) => f.id).filter((fid) => fid !== dragId);
      if (!placed && g.id === targetGroupId) {
        if (append) list.push(dragId);
        else {
          let idx = list.indexOf(targetFeedId);
          if (idx < 0) idx = list.length - 1;
          list.splice(before ? idx : idx + 1, 0, dragId);
        }
        placed = true;
      }
      order.push(...list);
    }
    for (const f of topFeeds) if (f.id !== dragId) order.push(f.id);
    if (!placed) order.push(dragId);
    if (effGroup(dragFeed) !== targetGroupId) {
      let newGroupDb;
      if (targetKind === "group") newGroupDb = targetGroupId;
      else {
        const tf = feeds.find((f) => f.id === targetFeedId);
        newGroupDb = tf ? tf.group_id : null;
      }
      await invoke("move_feed", { id: dragId, groupId: newGroupDb });
    }
    await invoke("reorder_feeds", { ids: order });
    await loadTree();
  } catch (e) {
    setStatus("调整顺序失败：" + e);
  }
}

let _refreshTarget = null;
function refreshTarget() { return _refreshTarget; }

function escapeHtml(s) {
  return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function renderTree() {
  const t = state.tree;
  const filters = $("filter-nodes");
  filters.innerHTML = "";
  filters.appendChild(nodeEl({ kind: "all", id: 0, name: "全部文章", iconHtml: `<span class="n-icon">${icon("layers")}</span>` }));
  filters.appendChild(nodeEl({ kind: "recent", id: 0, name: "最近阅读", iconHtml: `<span class="n-icon">${icon("history")}</span>` }));
  filters.appendChild(nodeEl({ kind: "unread", id: 0, name: "未读", iconHtml: `<span class="n-icon">${icon("unread")}</span>` }));
  filters.appendChild(nodeEl({ kind: "starred", id: 0, name: "收藏", iconHtml: `<span class="n-icon">${icon("bookmark")}</span>` }));

  const tree = $("feed-tree");
  tree.innerHTML = "";
  const { groups, topFeeds } = computeTree();
  for (const g of groups) {
    const key = "group:" + g.id;
    const expanded = !state.collapsed.has(key);
    const el = nodeEl({ kind: "group", id: g.id, name: g.name, iconHtml: `<span class="n-icon">${icon("folder")}</span>`, chevron: expanded });
    tree.appendChild(el);
    if (expanded) {
      for (const f of g.children) {
        tree.appendChild(nodeEl({ kind: "feed", id: f.id, name: f.title, iconHtml: feedIconHtml(f), child: true }));
      }
    }
  }
  for (const f of topFeeds) {
    tree.appendChild(nodeEl({ kind: "feed", id: f.id, name: f.title, iconHtml: feedIconHtml(f) }));
  }
}

function feedIconHtml(f) {
  const dataUrl = state.icons[f.id];
  if (dataUrl) return `<img class="n-icon-img" src="${dataUrl}" alt=""/>`;
  void loadIcon(f);
  return `<span class="n-icon">${icon("globe")}</span>`;
}

async function loadIcon(f) {
  if (state.icons[f.id] !== undefined) return;
  state.icons[f.id] = null;
  try {
    const dataUrl = await invoke("get_icon", { feedId: f.id, siteUrl: f.site_url || "", feedUrl: f.url });
    if (dataUrl) state.icons[f.id] = dataUrl;
  } catch { }
  if (state.icons[f.id]) {
    // 只替换对应订阅源节点的图标，避免整棵侧栏树重绘
    // （feed 节点前面有一个空的 .n-icon 占位，真正的 globe 图标在后面，需替换最后一个）
    document.querySelectorAll(`.node[data-kind="feed"][data-id="${f.id}"]`).forEach((node) => {
      const targets = [...node.querySelectorAll(".n-icon")].filter((el) => !el.classList.contains("chev"));
      const target = targets[targets.length - 1];
      if (target) target.outerHTML = `<img class="n-icon-img" src="${state.icons[f.id]}" alt=""/>`;
    });
  }
}

async function loadTree() {
  state.tree = await invoke("get_tree");
  // 确保当前选中节点仍存在
  if (state.selected.kind !== "all" && state.selected.kind !== "unread" && state.selected.kind !== "recent" && state.selected.kind !== "starred" && state.selected.kind !== "feed-sync") {
    const exists =
      state.tree.feeds.some((f) => state.selected.kind === "feed" && f.id === state.selected.id) ||
      state.tree.groups.some((g) => state.selected.kind === "group" && g.id === state.selected.id);
    if (!exists) selectNode({ kind: "all", id: 0, name: "全部文章" }, true);
  }
  renderTree();
  updateUnreadUI();
}

// 状态栏右侧未读总数 + 窗口标题（Read World (N)）
function updateUnreadUI() {
  const t = state.tree ? (state.tree.total_unread || 0) : 0;
  $("unread-total").textContent = `${t} 条未读`;
  invoke("set_title", { total: t }).catch(() => {});
}

// ---------- 文章列表 ----------
function scopeOf() {
  const s = state.selected;
  if (s.kind === "feed") return { kind: "feed", id: s.id };
  if (s.kind === "group") return { kind: "group", id: s.id };
  return { kind: s.kind, id: 0 };
}

function isScopeUnreadOnly(kind, id) {
  if (kind === "group") return state.unreadOnly.has(`group:${id}`);
  if (kind === "feed") {
    if (state.unreadOnly.has(`feed:${id}`)) return true;
    const f = (state.tree && state.tree.feeds || []).find((x) => x.id === id);
    const g = f ? groupOfFeed(f) : null;
    return !!(g && state.unreadOnly.has(`group:${g.id}`));
  }
  return false;
}

function updateEmptyState() {
  const t1 = $("empty-title");
  const t2 = $("empty-desc");
  if (!t1 || !t2) return;
  const s = state.selected;
  let title = "请选择文章";
  let desc = "从左侧文章列表中选择一篇文章开始阅读";
  if ((state.articles || []).length === 0) {
    if (s.kind === "feed" || s.kind === "group") {
      const unit = s.kind === "feed" ? "该订阅源" : "该分组";
      const unreadOnly = isScopeUnreadOnly(s.kind, s.id);
      const hasAny = (state.articleTotalAll || 0) > 0;
      if (unreadOnly && hasAny) {
        title = `${unit}没有未读文章`;
        desc = "可在右键菜单选择「查看全部」查看已读文章，或点击刷新获取新文章";
      } else {
        title = `${unit}暂无文章`;
        desc = "可以点击刷新按钮获取最新文章";
      }
    } else if (s.kind === "unread") {
      title = "暂无未读文章";
      desc = "所有文章都已读完";
    } else if (s.kind === "recent") {
      title = "暂无最近阅读";
      desc = "打开阅读过的文章会显示在这里（最多 10 条）";
    } else if (s.kind === "starred") {
      title = "暂无收藏文章";
      desc = "在文章顶部点击收藏按钮即可加入收藏";
    } else {
      title = "暂无文章";
      desc = '点击左侧「添加订阅源」订阅你喜欢的网站，或点击刷新获取文章';
    }
  }
  t1.textContent = title;
  t2.textContent = desc;
}

// 分页加载文章列表（每页 articlePageSize 条；触底或点「加载更多」继续加载）
async function loadArticles(reset = true) {
  const seq = ++state.articleLoadSeq;
  const scope = scopeOf();
  const unreadOnly = isScopeUnreadOnly(scope.kind, scope.id);
  const offset = reset ? 0 : state.articles.length;
  const list = $("article-list");
  const keepTop = reset ? 0 : list.scrollTop;
  state.loadingArticles = true;
  if (!reset) renderListMore();
  try {
    const page = await invoke("get_articles", {
      scope,
      search: state.search,
      unreadOnly,
      limit: state.articlePageSize,
      offset,
    });
    if (seq !== state.articleLoadSeq) return;
    state.articles = reset ? page.items : state.articles.concat(page.items);
    state.articleTotal = page.total;
    state.articleTotalAll = page.total_all;
    renderList();
    list.scrollTop = keepTop;
    updateEmptyState();
    if (reset && !state.current) setStatus(`${page.total} 篇文章`);
  } catch (e) {
    if (seq === state.articleLoadSeq) setStatus("加载文章失败：" + e);
  } finally {
    if (seq === state.articleLoadSeq) state.loadingArticles = false;
  }
}

function loadMoreArticles() {
  if (state.loadingArticles) return;
  if (state.articles.length >= state.articleTotal) return;
  loadArticles(false);
}

function renderListMore() {
  const list = $("article-list");
  const old = list.querySelector(".list-more");
  if (old) old.remove();
  if (state.articles.length < state.articleTotal) {
    const more = document.createElement("div");
    more.className = "list-more" + (state.loadingArticles ? " loading" : "");
    more.textContent = state.loadingArticles
      ? "正在加载…"
      : `已显示 ${state.articles.length} / ${state.articleTotal}，点击加载更多`;
    more.addEventListener("click", () => loadMoreArticles());
    list.appendChild(more);
  }
}

function renderList() {
  const list = $("article-list");
  list.innerHTML = "";
  for (const a of state.articles) {
    const row = document.createElement("div");
    row.className = "art-row" + (a.is_read ? " read" : "") + (state.current && state.current.id === a.id ? " selected" : "");
    row.dataset.id = a.id;
    const date = fmtDate(a.published_at);
    const meta = [a.feed_title, date].filter(Boolean).join("  ·  ");
    row.innerHTML = `
      ${a.is_starred ? `<span class="art-star">${icon("star", true)}</span>` : ""}
      <div class="art-title">${escapeHtml(a.title || "（无标题）")}</div>
      <div class="art-meta">${escapeHtml(meta)}</div>
      <div class="art-preview">${escapeHtml(a.summary || "")}</div>`;
    row.addEventListener("click", () => openArticle(a, row));
    list.appendChild(row);
  }
  renderListMore();
}

// 列表滚动触底自动加载下一页
$("article-list").addEventListener("scroll", () => {
  const el = $("article-list");
  if (state.loadingArticles || state.articles.length >= state.articleTotal) return;
  if (el.scrollTop + el.clientHeight >= el.scrollHeight - 120) loadMoreArticles();
});

function fmtDate(iso) {
  if (!iso) return "";
  const norm = iso.replace(/(\.\d{3})\d+/, "$1");
  const d = new Date(norm);
  if (isNaN(d.getTime())) return "";
  const p = (n) => String(n).padStart(2, "0");
  return `${p(d.getMonth() + 1)}/${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function updateListTitle() {
  const s = state.selected;
  const text = (state.search ? `搜索“${state.search}” · ` : "") + s.name;
  const badge = isScopeUnreadOnly(s.kind, s.id)
    ? `<span class="unread-only-badge" title="当前仅显示未读文章">只看未读</span>`
    : "";
  $("list-title").innerHTML = `<span class="list-title-text">${escapeHtml(text)}</span>${badge}`;
}

// ---------- 阅读窗格 ----------
function sanitizeHtml(html) {
  const div = document.createElement("div");
  div.innerHTML = html;
  div.querySelectorAll("script,style,noscript,iframe,object,embed,link,meta,form,button").forEach((n) => n.remove());
  div.querySelectorAll("*").forEach((n) => {
    for (const attr of [...n.attributes]) {
      const name = attr.name.toLowerCase();
      if (name.startsWith("on")) n.removeAttribute(attr.name);
      if ((name === "href" || name === "src") && attr.value.trim().toLowerCase().startsWith("javascript:")) {
        n.removeAttribute(attr.name);
      }
    }
  });
  // 相对链接补充 host 由后端提取时处理；这里仅拦截点击
  return div.innerHTML;
}

function recordArticleRead(a) {
  if (!a || !a.id) return;
  invoke("touch_article_read", { id: a.id })
    .then(() => {
      if (state.selected.kind === "recent") loadArticles();
    })
    .catch(() => {});
}

async function openArticle(a, row, opts = {}) {
  // 网页视图下重复点击当前文章：不做任何动作
  if (state.settings.reader_web_mode && a.url && state.webArticleId === a.id && state.webShowing) return;
  const record = opts.record !== false;
  state.current = a;
  saveSelectionState();
  document.querySelectorAll(".art-row.selected").forEach((n) => n.classList.remove("selected"));
  if (row) row.classList.add("selected");
  $("reader-header").style.display = "flex";
  $("reader-empty").style.display = "none";
  $("article-container").style.display = "block";
  $("reader-title").textContent = a.title || "（无标题）";
  const date = fmtDate(a.published_at);
  $("reader-meta").textContent = [a.feed_title, date].filter(Boolean).join("  ·  ");
  updateReaderButtons();
  applyReaderModeUI();

  // 网页视图：原生子 webview 直接加载原文（可滚轮滚动、不受站点拒绝内嵌限制）
  if (state.settings.reader_web_mode && a.url) {
    $("reader-body").style.display = "none";
    // 标题等头部信息立即更新，网页区域加载期间显示顶部加载条
    showLoadBar();
    syncWebBounds();
    state.webArticleId = a.id;
    invoke("web_show", { url: a.url, feedId: a.feed_id })
      .then(() => { state.webShowing = true; syncWebBounds(); })
      .catch((e) => { hideLoadBar(); setStatus("网页视图加载失败：" + e); state.webShowing = false; state.webArticleId = null; });
    if (record) recordArticleRead(a);
    if (!a.is_read && state.settings.mark_read_on_open) markArticleRead(a, true);
    if (state.settings.sync_feed_selection) syncSelectFeed(a.feed_id);
    return;
  }
  $("reader-body").style.display = "";
  $("reader-body").scrollTop = 0;
  $("article-content").scrollTop = 0;
  hideLoadBar();
  state.webArticleId = null;
  if (state.webShowing) {
    state.webShowing = false;
    invoke("web_exit").catch(() => {});
  }

  // 记录最近阅读时间 / 打开即标已读 / 同步选中侧栏订阅源
  if (record) recordArticleRead(a);
  if (!a.is_read && state.settings.mark_read_on_open) markArticleRead(a, true);
  if (state.settings.sync_feed_selection) syncSelectFeed(a.feed_id);

  // 列表接口不传正文，打开时才按 id 取完整文章（含正文/提取缓存/阅读进度）
  if (!a._detailLoaded) {
    $("reader-body").scrollTop = 0;
    $("article-content").innerHTML = '<p style="color:var(--text-secondary)">正在加载…</p>';
    try {
      const detail = await invoke("get_article", { id: a.id });
      if (detail) {
        Object.assign(a, detail);
        a._detailLoaded = true;
      }
    } catch (e) {
      setStatus("加载文章失败：" + e);
    }
    if (!state.current || state.current.id !== a.id) return;
  }

  const render = (html) => {
    hideLoadBar();
    $("article-content").innerHTML = sanitizeHtml(html) || "<p>（无正文，点击右上角按钮打开原文链接）</p>";
  };

  // 纯净模式优先显示已缓存的正文提取结果；没有则抓原文提取正文，
  // 提取失败再回退到 RSS 内容/摘要。
  const fallbackContent = a.content && a.content.trim() ? a.content : a.summary || "";
  if (a.extracted_content && a.extracted_content.trim()) {
    render(a.extracted_content);
    return;
  }
  if (!a.url) {
    render(fallbackContent);
    return;
  }
  showLoadBar();
  $("article-content").innerHTML = '<p style="color:var(--text-secondary)">正在提取正文…</p>';
  invoke("fetch_article_full_text", { articleId: a.id })
    .then((html) => {
      if (state.current && state.current.id === a.id) {
        a.extracted_content = html;
        render(html);
      }
    })
    .catch(() => {
      if (state.current && state.current.id === a.id) render(fallbackContent);
    });
}

// 纯净模式正文链接：一律阻止主界面跳转，http/https 交系统浏览器打开
$("article-content").addEventListener("click", (e) => {
  const link = e.target && e.target.closest ? e.target.closest("a[href]") : null;
  if (!link) return;
  const href = (link.getAttribute("href") || "").trim();
  if (!href || href.startsWith("#")) return;
  e.preventDefault();
  if (/^https?:\/\//i.test(href)) invoke("open_external", { url: href }).catch(() => {});
});
$("article-content").addEventListener("auxclick", (e) => {
  if (e.button !== 1) return;
  const link = e.target && e.target.closest ? e.target.closest("a[href]") : null;
  if (!link) return;
  const href = (link.getAttribute("href") || "").trim();
  if (!/^https?:\/\//i.test(href)) return;
  e.preventDefault();
  invoke("open_external", { url: href }).catch(() => {});
});

// ---------- 顶部加载条（叠在文章头部底边，网页导航/全文提取共用） ----------
let loadBarTimer = null;
function showLoadBar() {
  $("load-bar").classList.add("active");
  // 兜底：页面挂死导致 web-loaded 事件永不到达时，20 秒后自动收起加载条
  clearTimeout(loadBarTimer);
  loadBarTimer = setTimeout(hideLoadBar, 20000);
}
function hideLoadBar() {
  clearTimeout(loadBarTimer);
  loadBarTimer = null;
  $("load-bar").classList.remove("active");
}
// 子 webview 页面加载完成（含失败）时由 Rust 侧发出
listen("web-loaded", () => hideLoadBar());

// 滚轮输入兜底：主界面与原生子 webview 各是一个 HWND，部分系统把 WM_MOUSEWHEEL
// 投递给有焦点的主 webview 而非光标下的子 webview，网页区域会完全滚不动。
// 此时主界面能收到 wheel，按子 webview 的 bounds 把滚动量转发过去。
document.addEventListener("wheel", (e) => {
  if (!state.settings || !state.settings.reader_web_mode || !state.webShowing || !document.hasFocus()) return;
  const r = $("reader").getBoundingClientRect();
  const h = $("reader-header").getBoundingClientRect();
  if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top + h.height || e.clientY > r.bottom) return;
  e.preventDefault();
  const k = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? r.height - h.height : 1;
  invoke("web_scroll", { dy: e.deltaY * k, dx: e.deltaX * k }).catch(() => {});
}, { passive: false });

// ---------- 网页视图 bounds 同步 ----------
// 子 webview 是原生控件，需要把阅读器面板（头部以下区域）的 CSS 逻辑坐标同步给它
function syncWebBounds() {
  if (!state.settings) return;
  const r = $("reader").getBoundingClientRect();
  const h = $("reader-header").getBoundingClientRect();
  const height = r.height - h.height;
  // 启动恢复时窗口可能尚未显示、布局高度为 0；稍后重试，避免子视图停在初始窗口外位置
  if (height <= 0 || r.width <= 0) {
    const tries = (syncWebBounds._tries || 0) + 1;
    if (tries <= 50) {
      syncWebBounds._tries = tries;
      setTimeout(syncWebBounds, 100);
    }
    return;
  }
  syncWebBounds._tries = 0;
  invoke("web_bounds", { x: r.left, y: r.top + h.height, width: r.width, height }).catch(() => {});
}
new ResizeObserver(syncWebBounds).observe($("reader"));
new ResizeObserver(syncWebBounds).observe($("reader-header"));
window.addEventListener("resize", syncWebBounds);
window.addEventListener("focus", syncWebBounds);

function updateReaderButtons() {
  const a = state.current;
  $("btn-star").innerHTML = icon("star", a && a.is_starred);
  $("btn-star").classList.toggle("star-active", !!(a && a.is_starred));
  $("btn-read").innerHTML = icon("eye");
  $("btn-read").title = a && a.is_read ? "标记为未读" : "标记为已读";
  $("btn-open-web").innerHTML = icon("external");
  $("btn-copy").innerHTML = icon("link");
  $("btn-retry").innerHTML = icon("refresh");
  // 优化页面开关（默认开启）：隐藏浮框、隐藏右侧推荐栏并加宽正文
  const optimize = !state.settings || state.settings.optimize_page !== false;
  const optimizeBtn = $("btn-optimize");
  optimizeBtn.classList.toggle("on", optimize);
  optimizeBtn.title = optimize
    ? "优化页面：已开启（隐藏浮框与右侧推荐栏，并加宽正文；点击关闭并刷新当前页）"
    : "优化页面：已关闭（点击开启并刷新当前页）";
  const fullBtn = $("btn-web-full");
  fullBtn.classList.toggle("on", !!state.webFull);
  fullBtn.title = state.webFull
    ? "专注阅读：已开启（点击恢复侧栏与文章列表）"
    : "专注阅读：隐藏侧栏与文章列表，让阅读区占满窗口";
  // 广告拦截盾牌（开启广告过滤时显示，绿=生效中，灰=已暂停）
  const showShield = !!(state.settings && state.settings.block_ads);
  $("btn-adblock").style.display = showShield ? "" : "none";
  $("adblock-sep").style.display = showShield ? "" : "none";
  if (showShield) updateShieldUI();
}

function updateShieldUI() {
  const b = $("btn-adblock");
  // 徽标与下拉菜单一致，展示去重后的 URL 数（adblockCount 是含重复的真实请求数）
  const n = state.adblockUrls.length;
  b.innerHTML = `${icon("shield")}<span class="cnt${n > 0 ? "" : " zero"}">${n}</span>`;
  b.classList.toggle("paused", state.adblockPaused);
  b.title = state.adblockPaused
    ? "广告拦截已临时暂停，点击恢复"
    : "广告拦截（EasyList / EasyList China），点击查看已拦截请求";
}

// 拦截事件由 Rust 侧逐条推送（子 webview 请求被规则命中时）
listen("adblock-blocked", (e) => {
  if (typeof e.payload === "string") {
    state.adblockCount++;
    if (!state.adblockUrls.includes(e.payload)) state.adblockUrls.push(e.payload);
    updateShieldUI();
  }
});
// 换文章/重载网页时清零（Rust 侧 web_show 导航前发出）
listen("adblock-reset", () => {
  state.adblockCount = 0;
  state.adblockUrls = [];
  updateShieldUI();
});
listen("adblock-paused", (e) => {
  state.adblockPaused = !!e.payload;
  updateShieldUI();
});

// 点击盾牌：弹原生下拉菜单。
// 暂停/恢复固定第一项，下面是本次页面已拦截请求列表（点击 URL 复制），选择结果走事件回传。
$("btn-adblock").addEventListener("click", (e) => {
  if (!state.settings || !state.settings.block_ads) return;
  const r = e.currentTarget.getBoundingClientRect();
  invoke("shield_popup", {
    paused: state.adblockPaused,
    urls: state.adblockUrls,
    // 菜单里展示去重后的数量，与 URL 列表条目、盾牌徽标一致
    count: state.adblockUrls.length,
    // 锚点取按钮右缘（Rust 侧菜单右对齐向左展开，不会超出窗口）
    x: r.right,
    y: r.bottom + 4,
  }).catch((err) => setStatus("弹出菜单失败：" + err));
  e.stopPropagation();
});
listen("shield-toggle", () => toggleAdblockPause());
listen("shield-copy", (e) => {
  if (typeof e.payload === "string") copyText(e.payload);
});

async function toggleAdblockPause() {
  const next = !state.adblockPaused;
  try {
    await invoke("adblock_pause", { paused: next });
    state.adblockPaused = next;
    state.adblockCount = 0;
    state.adblockUrls = [];
    updateShieldUI();
    setStatus(next ? "广告拦截已临时暂停（重启程序后恢复）" : "广告拦截已恢复");
    // 网页视图下立即重载当前页面，状态马上生效
    if (state.settings.reader_web_mode && state.webShowing && state.current && state.current.url) {
      invoke("web_reload").catch(() => {});
    }
  } catch (err) {
    setStatus("切换广告拦截失败：" + err);
  }
}

async function copyToClipboard(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand("copy"); } catch { ok = false; }
    ta.remove();
    return ok;
  }
}

function copyText(text, okMsg) {
  copyToClipboard(text).then((ok) => setStatus(ok ? (okMsg || "链接已复制") : "复制失败"));
}

async function markArticleRead(a, read) {
  a.is_read = read;
  await invoke("set_article_read", { id: a.id, read });
  const row = document.querySelector(`.art-row[data-id="${a.id}"]`);
  if (row) row.classList.toggle("read", read);
  // 未读计数本地更新
  if (state.tree) {
    const prev = state.tree.unread_by_feed[a.feed_id] || 0;
    state.tree.unread_by_feed[a.feed_id] = Math.max(0, prev + (read ? -1 : 1));
    if (state.tree.total_unread !== undefined) {
      state.tree.total_unread = Math.max(0, state.tree.total_unread + (read ? -1 : 1));
    }
    renderTree();
  }
  updateUnreadUI();
}

async function toggleArticleStar(a) {
  a.is_starred = !a.is_starred;
  await invoke("set_article_starred", { id: a.id, starred: a.is_starred });
  if (state.tree) {
    state.tree.starred_count = Math.max(0, (state.tree.starred_count || 0) + (a.is_starred ? 1 : -1));
    renderTree();
  }
  if (state.current && state.current.id === a.id) updateReaderButtons();
  const row = document.querySelector(`.art-row[data-id="${a.id}"]`);
  if (row) {
    let star = row.querySelector(".art-star");
    if (a.is_starred && !star) {
      star = document.createElement("span");
      star.className = "art-star";
      star.innerHTML = icon("star", true);
      row.appendChild(star);
    } else if (!a.is_starred && star) star.remove();
  }
  if (state.selected.kind === "starred" && !a.is_starred) loadArticles();
}

$("btn-star").addEventListener("click", () => {
  const a = state.current;
  if (a) toggleArticleStar(a);
});

$("btn-read").addEventListener("click", () => {
  const a = state.current;
  if (a) markArticleRead(a, !a.is_read);
});

// 双击列表项在浏览器打开原文
$("article-list").addEventListener("dblclick", (e) => {
  const row = e.target.closest(".art-row");
  if (!row) return;
  const a = state.articles.find((x) => x.id === Number(row.dataset.id));
  if (a && a.url) invoke("open_external", { url: a.url });
});

// 文章列表右键：自定义菜单（替代 WebView 默认的返回/刷新/打印等浏览器菜单）
$("article-list").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  const row = e.target.closest(".art-row");
  if (!row) {
    hideMenu();
    return;
  }
  const a = state.articles.find((x) => x.id === Number(row.dataset.id));
  if (!a) return;
  const items = [
    { label: a.is_read ? "标为未读" : "标为已读", action: () => markArticleRead(a, !a.is_read) },
    { label: a.is_starred ? "取消收藏" : "收藏", action: () => toggleArticleStar(a) },
  ];
  if (a.url) {
    items.push({ sep: true });
    items.push({ label: "复制链接", action: () => copyText(a.url, "链接已复制") });
    items.push({ label: "在浏览器中打开原文", action: () => invoke("open_external", { url: a.url }) });
  }
  showMenu(e.clientX, e.clientY, items);
});

$("btn-open-web").addEventListener("click", () => {
  const a = state.current;
  if (a && a.url) invoke("open_external", { url: a.url });
});

$("btn-copy").addEventListener("click", async () => {
  const a = state.current;
  if (!a || !a.url) return;
  try {
    await navigator.clipboard.writeText(a.url);
    setStatus("链接已复制");
  } catch {
    const ta = document.createElement("textarea");
    ta.value = a.url;
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
    setStatus("链接已复制");
  }
});

$("btn-web-full").addEventListener("click", toggleWebFull);
$("btn-optimize").addEventListener("click", async () => {
  if (!state.settings) return;
  const currentlyOn = state.settings.optimize_page !== false;
  state.settings.optimize_page = !currentlyOn;
  updateReaderButtons();
  await saveSettings();
  const on = state.settings.optimize_page !== false;
  const a = state.current;
  if (state.settings.reader_web_mode && a && a.url) {
    showLoadBar();
    invoke("web_reload").catch(() => { hideLoadBar(); });
    setStatus(on ? "已开启优化页面，正在刷新页面…" : "已关闭优化页面，正在刷新页面…");
  } else {
    setStatus(on ? "已开启优化页面（网页视图生效）" : "已关闭优化页面（网页视图生效）");
  }
});

$("btn-retry").addEventListener("click", () => {
  const a = state.current;
  if (!a || !a.url) return;
  // 网页视图：重载当前页面
  if (state.settings.reader_web_mode) {
    showLoadBar();
    invoke("web_reload").catch(() => { hideLoadBar(); });
    return;
  }
  showLoadBar();
  invoke("fetch_article_full_text", { articleId: a.id })
    .then((html) => {
      if (state.current && state.current.id === a.id) {
        a.extracted_content = html;
        hideLoadBar();
        $("article-content").innerHTML = sanitizeHtml(html);
      }
    })
    .catch((e) => {
      hideLoadBar();
      setStatus("全文提取失败：" + e);
    });
});

function syncSelectFeed(feedId) {
  document.querySelectorAll(".node.selected.sync").forEach((n) => n.classList.remove("selected", "sync"));
  document.querySelectorAll('.node[data-kind="feed"]').forEach((n) => {
    if (Number(n.dataset.id) === feedId) {
      n.classList.add("selected", "sync");
      n.scrollIntoView({ block: "nearest" });
    }
  });
}

// ---------- 节点选择 ----------
function selectNode(node, silent) {
  if (state.webFull) {
    state.webFull = false;
    $("app").classList.remove("web-full");
    updateReaderButtons();
  }
  state.selected = { kind: node.kind, id: node.id, name: node.name };
  state.current = null;
  $("reader-header").style.display = "none";
  $("article-container").style.display = "none";
  $("reader-empty").style.display = "flex";
  $("article-content").innerHTML = "";
  if (state.webShowing) {
    state.webShowing = false;
    invoke("web_exit").catch(() => {});
  }
  state.webArticleId = null;
  $("reader-body").style.display = "";
  updateListTitle();
  updateEmptyState();
  renderTree();
  if (!silent) {
    saveSelectionState();
    state.articles = [];
    state.articleTotal = 0;
    state.articleTotalAll = 0;
    renderList();
    loadArticles(true);
  }
}

// ---------- 刷新 ----------
async function refreshNode(kind, id, name, btn) {
  if (state.refreshing) return;
  state.refreshing = true;
  _refreshTarget = { kind, id };
  if (btn) btn.classList.add("spinning");
  const nodeElm = btn && btn.closest(".node");
  if (nodeElm) {
    nodeElm.classList.add("n-refreshing");
    nodeElm.querySelector(".n-refresh")?.classList.add("persistent");
  }
  try {
    if (kind === "feed") await invoke("refresh_feed", { feedId: id });
    else if (kind === "group") await invoke("refresh_group", { groupId: id });
    else await invoke("refresh_all");
  } catch (e) {
    setStatus("刷新失败：" + e);
  }
}

$("feed-tree").addEventListener("click", (e) => {
  const btn = e.target.closest("[data-refresh]");
  if (!btn) return;
  e.stopPropagation();
  const [kind, idStr] = btn.dataset.refresh.split(":");
  const node = btn.closest(".node");
  refreshNode(kind, Number(idStr), node.dataset.name, btn);
});

$("btn-refresh-all").addEventListener("click", () => refreshNode("all", 0, "全部", $("btn-refresh-all")));

listen("status", (e) => {
  if (typeof e.payload === "string") setStatus(e.payload);
});
listen("refresh-done", async () => {
  await loadTree();
  loadArticles(true);
});
listen("refresh-end", () => {
  state.refreshing = false;
  _refreshTarget = null;
  document.querySelectorAll(".node.n-refreshing").forEach((n) => n.classList.remove("n-refreshing"));
  document.querySelectorAll(".icon-btn.spinning").forEach((b) => b.classList.remove("spinning"));
  document.querySelectorAll(".n-refresh.persistent").forEach((n) => n.classList.remove("persistent"));
});
// 跨设备同步完成：只有远端变更真正改到本地数据时才刷新界面（本机操作回传不回刷）
listen("sync-done", async (e) => {
  const p = (e && e.payload) || {};
  if (!p.ok) return;
  if (!(p.applied > 0)) return;
  await loadTree();
  loadArticles(true);
  if (state.current) {
    try {
      const detail = await invoke("get_article", { id: state.current.id });
      if (detail && state.current && state.current.id === detail.id) {
        Object.assign(state.current, detail);
        updateReaderButtons();
      }
    } catch { }
  }
});

// ---------- 右键菜单 ----------
function showMenu(x, y, items) {
  const menu = $("ctx-menu");
  menu.innerHTML = "";
  for (const it of items) {
    if (it.sep) {
      const s = document.createElement("div");
      s.className = "sep";
      menu.appendChild(s);
      continue;
    }
    const d = document.createElement("div");
    d.className = "ctx-item" + (it.disabled ? " disabled" : "");
    d.textContent = it.label;
    if (it.checked) {
      const ck = document.createElement("span");
      ck.className = "ctx-check";
      ck.textContent = "✓";
      d.appendChild(ck);
    }
    if (it.title) d.title = it.title;
    if (it.disabled) {
      menu.appendChild(d);
      continue;
    }
    d.addEventListener("click", () => {
      hideMenu();
      it.action();
    });
    menu.appendChild(d);
  }
  menu.classList.add("show");
  $("ctx-menu-backdrop").classList.add("show");
  const rect = menu.getBoundingClientRect();
  let left = Math.max(4, Math.min(x, window.innerWidth - rect.width - 8));
  let top = Math.max(4, Math.min(y, window.innerHeight - rect.height - 8));
  // 原生子 webview 在阅读区盖住主界面 HTML，右键菜单若跨入该区域会被截断；
  // 有子 webview 显示时把菜单挪到其左侧/上方等不被遮挡的位置。
  if (state.webShowing && state.settings && state.settings.reader_web_mode) {
    const rr = $("reader").getBoundingClientRect();
    const hr = $("reader-header").getBoundingClientRect();
    const child = { left: rr.left, top: rr.top + hr.height, right: rr.right, bottom: rr.bottom };
    const overlaps = (l, t) => l < child.right && l + rect.width > child.left && t < child.bottom && t + rect.height > child.top;
    if (overlaps(left, top)) {
      const candidates = [
        { left, top: child.top - rect.height - 8 },
        { left, top: child.bottom + 8 },
        { left: child.left - rect.width - 8, top },
        { left: child.right + 8, top },
      ];
      // 优先选离原触发位置最近的不遮挡位置，避免右上角菜单被整体甩到最左侧
      let best = null;
      let bestDist = Infinity;
      for (const c of candidates) {
        if (c.left < 4 || c.top < 4 || c.left + rect.width > window.innerWidth - 4 || c.top + rect.height > window.innerHeight - 4) continue;
        if (overlaps(c.left, c.top)) continue;
        const dist = Math.abs(c.left - left) + Math.abs(c.top - top);
        if (dist < bestDist) { best = c; bestDist = dist; }
      }
      if (best) { left = best.left; top = best.top; }
    }
  }
  menu.style.left = left + "px";
  menu.style.top = top + "px";
  watchMenuFocus();
}
let _menuFocusTimer = null;
function stopMenuFocusWatch() {
  if (_menuFocusTimer) {
    clearInterval(_menuFocusTimer);
    _menuFocusTimer = null;
  }
}
function watchMenuFocus() {
  stopMenuFocusWatch();
  if (!document.hasFocus()) return;
  // 点击原生子 webview（网页内容）时主界面失焦，右键菜单应收起
  _menuFocusTimer = setInterval(() => {
    if (!$("ctx-menu").classList.contains("show")) { stopMenuFocusWatch(); return; }
    if (!document.hasFocus()) hideMenu();
  }, 120);
}
window.addEventListener("blur", () => {
  if ($("ctx-menu").classList.contains("show")) hideMenu();
});
function hideMenu() {
  stopMenuFocusWatch();
  $("ctx-menu").classList.remove("show");
  $("ctx-menu-backdrop").classList.remove("show");
}
$("ctx-menu-backdrop").addEventListener("click", (e) => {
  hideMenu();
  e.stopPropagation();
});
$("ctx-menu-backdrop").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  hideMenu();
});
document.addEventListener("click", hideMenu);
document.addEventListener("contextmenu", (e) => {
  const t = e.target;
  // 仅订阅源/分组节点和文章列表有自定义右键菜单；其余区域（筛选节点、侧栏空白、工具栏等）收起旧菜单
  if (!t.closest('.node[data-kind="feed"], .node[data-kind="group"], #article-list')) hideMenu();
  // 屏蔽主界面 WebView 默认右键菜单（返回/刷新/打印等）；输入框保留系统菜单以便复制粘贴
  const editable = !!t.closest("input, textarea, select") || t.isContentEditable;
  if (!editable) e.preventDefault();
});

function showNodeMenu(kind, id, name, x, y) {
  const markRead = () => {
    const scope = kind === "feed" ? { kind: "feed", id } : { kind: "group", id };
    invoke("mark_all_read", { scope, unreadOnly: false }).then(() => {
      loadTree();
      loadArticles(true);
    });
  };
  const groupInfo = () => (state.tree.groups || []).find((g) => g.id === id);
  // 订阅源复制订阅地址；分组复制组内所有订阅源地址（每行一个），方便分享订阅列表
  const copyFeedUrl = () => {
    const f = (state.tree.feeds || []).find((x) => x.id === id);
    if (!f || !f.url) { setStatus("没有可复制的订阅源链接"); return; }
    copyText(f.url, "订阅源链接已复制");
  };
  const feedInfo = () => (state.tree.feeds || []).find((x) => x.id === id);
  const copyGroupUrls = () => {
    const g = computeTree().groups.find((x) => x.id === id);
    const urls = g ? g.children.map((f) => f.url).filter(Boolean) : [];
    if (!urls.length) { setStatus("该分组下没有订阅源"); return; }
    copyText(urls.join("\n"), `已复制 ${urls.length} 个订阅源链接`);
  };
  const reloadCurrentIfFeed = (matchFeed) => {
    const cur = state.current;
    if (!cur || !cur.url || !state.settings || !state.settings.reader_web_mode) return;
    if (!matchFeed(cur.feed_id)) return;
    state.webArticleId = null;
    openArticle(cur, null, { record: false });
  };
  const toggleFeedProxy = () => {
    const f = feedInfo();
    if (!f) return;
    const next = !f.use_proxy;
    invoke("set_feed_proxy", { id, enabled: next }).then(async () => {
      await loadTree();
      setStatus(next ? `已为“${f.title}”开启代理` : `已关闭“${f.title}”的代理`);
      reloadCurrentIfFeed((fid) => fid === id);
    }).catch((e) => setStatus("设置代理失败：" + e));
  };
  const toggleGroupProxy = () => {
    const g = groupInfo();
    if (!g) return;
    const next = !g.use_proxy;
    invoke("set_group_proxy", { id, enabled: next }).then(async () => {
      await loadTree();
      setStatus(next ? `已为分组“${g.name}”开启代理` : `已关闭分组“${g.name}”的代理`);
      const group = computeTree().groups.find((x) => x.id === id);
      const feedIds = new Set(group ? group.children.map((f) => f.id) : []);
      reloadCurrentIfFeed((fid) => feedIds.has(fid));
    }).catch((e) => setStatus("设置代理失败：" + e));
  };
  const proxyConfigured = proxyAddressConfigured();
  const globalProxy = globalProxyEnabled();
  const proxyItem = (ownChecked, action, extraDisabled, extraTip) => {
    if (!proxyConfigured) {
      return { label: "使用代理", checked: ownChecked, disabled: true, title: "请配置代理地址", action };
    }
    if (extraDisabled) {
      return { label: "使用代理", checked: true, disabled: true, title: extraTip, action };
    }
    return { label: "使用代理", checked: ownChecked, action };
  };
  const ownUnread = state.unreadOnly.has(`${kind}:${id}`);
  const feedGroupUnread = kind === "feed" ? (() => {
    const f = feedInfo();
    const g = f ? groupOfFeed(f) : null;
    return !!(g && state.unreadOnly.has(`group:${g.id}`));
  })() : false;
  const toggleUnreadOnly = () => {
    const key = `${kind}:${id}`;
    const next = !ownUnread;
    if (next) state.unreadOnly.add(key);
    else state.unreadOnly.delete(key);
    renderTree();
    // 分组开关会影响组内当前选中的订阅源；切换后按新筛选重新分页查询
    const groupChildren = kind === "group"
      ? new Set((computeTree().groups.find((g) => g.id === id)?.children || []).map((f) => f.id))
      : null;
    const selectedAffected = (state.selected.kind === kind && state.selected.id === id)
      || (kind === "group" && state.selected.kind === "feed" && groupChildren.has(state.selected.id));
    if (selectedAffected) {
      updateListTitle();
      loadArticles(true);
    }
    setStatus(next
      ? `“${name}”只看未读文章`
      : `已显示“${name}”的全部文章`);
  };
  const unreadItem = feedGroupUnread
    ? { label: "查看全部", disabled: true, title: "所属分组已开启只看未读", action: toggleUnreadOnly }
    : { label: ownUnread ? "查看全部" : "只看未读", action: toggleUnreadOnly };
  const items = [];
  if (kind === "feed") {
    const f = feedInfo();
    const groupProxy = !!(f && groupOfFeed(f) && groupOfFeed(f).use_proxy);
    // 全局代理开启时所有订阅源都走代理，不再显示逐项代理开关；关闭时固定放第一位
    if (!globalProxy) {
      items.push(proxyItem(!!(f && f.use_proxy), toggleFeedProxy, groupProxy, "所属分组已开启代理"));
    }
    items.push(unreadItem);
    items.push({ label: "复制链接", action: copyFeedUrl });
    items.push({ label: "全部标为已读", action: markRead });
    items.push({ label: "清理已读文章", action: () => invoke("delete_read_articles").then(() => { loadTree(); loadArticles(); setStatus("已清理已读文章"); }) });
    items.push({ sep: true });
    items.push({ label: "重命名", action: () => promptModal("重命名订阅源", name, async (v) => { await invoke("rename_feed", { id, title: v }); loadTree(); }) });
    items.push({ label: "移动到分组", action: () => moveModal(id) });
    items.push({ sep: true });
    items.push({ label: "取消订阅", action: () => confirmModal(`确定取消订阅“${name}”吗？该订阅源的文章将一并删除。`, async () => { await invoke("delete_feed", { id }); await loadTree(); selectNode({ kind: "all", id: 0, name: "全部文章" }); }) });
  } else if (kind === "group") {
    const g = groupInfo();
    if (!globalProxy) {
      items.push(proxyItem(!!(g && g.use_proxy), toggleGroupProxy));
    }
    items.push(unreadItem);
    items.push({ label: "复制全部链接", action: copyGroupUrls });
    items.push({ label: "全部标为已读", action: markRead });
    if (g) {
      items.push({
        label: g.pinned ? "取消置顶" : "置顶分组",
        action: () => invoke("set_group_pinned", { id, pinned: !g.pinned })
          .then(() => {
            setStatus(g.pinned ? `已取消置顶“${name}”` : `已置顶“${name}”`);
            loadTree();
          })
          .catch((e) => setStatus("设置置顶失败：" + e)),
      });
    }
    // 默认分组不允许重命名/删除
    if (g && !g.is_default) {
      items.push({ sep: true });
      items.push({ label: "重命名", action: () => promptModal("重命名分组", name, async (v) => { await invoke("rename_group", { id, name: v }); loadTree(); }) });
      items.push({ label: "删除分组", action: () => deleteGroupModal(id, name) });
    }
  }
  showMenu(x, y, items);
}

/// 删除分组：组内有订阅源时先选择迁移目标（默认选中默认分组），空组直接确认删除。
function deleteGroupModal(id, name) {
  const finishDelete = async () => {
    await invoke("delete_group", { id });
    await loadTree();
    await loadArticles();
  };
  const g = (state.tree.groups || []).find((x) => x.id === id);
  const feeds = g ? g.children || [] : [];
  if (feeds.length === 0) {
    confirmModal(`确定删除分组“${name}”吗？`, finishDelete);
  } else {
    confirmModal(`确定删除分组“${name}”吗？组内的 ${feeds.length} 个订阅源及其文章将一并删除。`, finishDelete);
  }
}

// ---------- 弹窗 ----------
let _webShownBeforeModal = false;
// 弹窗被关闭（取消按钮 / Esc / 点遮罩）时的回调，供等待用户选择的异步弹窗感知取消
let _modalOnHide = null;
// 弹窗内异步任务进行中（如添加订阅）时锁定，禁止 Esc/点遮罩关闭
let _modalLocked = false;
function modal(html, cls) {
  const body = $("modal-body");
  const overlay = $("modal-overlay");
  _modalOnHide = null;
  // 子 webview 是原生控件，会盖住主界面内的弹层，弹窗期间临时隐藏
  if (!overlay.classList.contains("show") && state.webShowing) {
    _webShownBeforeModal = true;
    state.webShowing = false;
    invoke("web_hide").catch(() => {});
  }
  body.className = "modal" + (cls ? " " + cls : "");
  body.innerHTML = html;
  // 关闭 WebView 的输入历史/自动填充建议浮层，避免弹窗输入框下弹出历史值列表
  for (const el of body.querySelectorAll("input,textarea")) {
    if (!el.hasAttribute("autocomplete")) el.setAttribute("autocomplete", "off");
  }
  body.style.transform = "";
  overlay.classList.add("show");
  const first = body.querySelector("input,select");
  if (first) setTimeout(() => first.focus(), 30);
}
function closeModal() {
  if (_modalLocked) return;
  const was = $("modal-overlay").classList.contains("show");
  $("modal-overlay").classList.remove("show");
  if (was) {
    const hook = _modalOnHide;
    _modalOnHide = null;
    if (hook) hook();
  }
  if (was && _webShownBeforeModal && state.current && state.current.url && state.settings.reader_web_mode) {
    _webShownBeforeModal = false;
    state.webShowing = true;
    syncWebBounds();
    invoke("web_show", { url: state.current.url, feedId: state.current.feed_id }).catch(() => {});
  }
}

// 弹窗标题栏拖动（对齐独立窗口行为）：按住标题栏空白处移动整个弹窗
(() => {
  let dragging = false, sx = 0, sy = 0, bx = 0, by = 0;
  document.addEventListener("mousedown", (e) => {
    const tb = e.target.closest(".m-titlebar");
    if (!tb || e.target.closest("button")) return;
    const box = tb.closest(".modal");
    const m = /translate\(([-\d.]+)px,\s*([-\d.]+)px\)/.exec(box.style.transform || "");
    sx = e.clientX; sy = e.clientY;
    bx = m ? +m[1] : 0; by = m ? +m[2] : 0;
    dragging = true;
    e.preventDefault();
  });
  window.addEventListener("mousemove", (e) => {
    if (!dragging) return;
    const box = document.querySelector(".modal");
    if (box) box.style.transform = `translate(${bx + e.clientX - sx}px, ${by + e.clientY - sy}px)`;
  });
  window.addEventListener("mouseup", () => { dragging = false; });
})();
$("modal-overlay").addEventListener("mousedown", (e) => {
  if (e.target === $("modal-overlay")) closeModal();
});

function confirmModal(text, onOk) {
  modal(`<h3>确认</h3><div style="font-size:13.5px;line-height:1.6">${escapeHtml(text)}</div>
    <div class="m-actions"><button class="btn" id="m-cancel">取消</button><button class="btn primary" id="m-ok">确定</button></div>`);
  $("m-cancel").onclick = closeModal;
  $("m-ok").onclick = () => { closeModal(); onOk(); };
}

function promptModal(title, value, onOk) {
  modal(`<h3>${escapeHtml(title)}</h3><div class="m-row"><input type="text" id="m-input" value="${escapeHtml(value || "")}"/></div>
    <div class="m-actions"><button class="btn" id="m-cancel">取消</button><button class="btn primary" id="m-ok">确定</button></div>`);
  $("m-cancel").onclick = closeModal;
  const submit = () => { const v = $("m-input").value.trim(); if (v) { closeModal(); onOk(v); } };
  $("m-ok").onclick = submit;
  $("m-input").onkeydown = (e) => { if (e.key === "Enter") submit(); };
}

function addFeedModal() {
  const buildGroupOptions = (groups, selId) => groups
    .slice()
    .sort((a, b) => (b.is_default ? 1 : 0) - (a.is_default ? 1 : 0))
    .map((g) => `<option value="${g.id}" ${g.id === selId ? "selected" : ""}>${escapeHtml(g.name)}</option>`)
    .join("");
  // 分组下拉：真实分组列表（默认分组排最前并预选），不再放「默认分组」占位项——
  // 占位项与库里名为「默认分组」的真实分组会重复显示
  const groups0 = computeTree().groups;
  const defId = state.tree && state.tree.default_group_id != null ? state.tree.default_group_id : null;
  const opts = buildGroupOptions(groups0, defId);
  modal(`<h3>添加订阅</h3>
    <div class="m-row"><label>订阅地址（RSS / Atom 链接或网页；支持批量，用逗号、分号、空格分隔多个地址）：</label><textarea id="m-url" rows="3" autocomplete="off"></textarea></div>
    <div class="m-row"><label>分组（可留空选择上面的已有分组，或输入新分组名自动新建）：</label>
      <div class="m-group-line">
        <select id="m-group">${opts}</select>
        <input type="text" id="m-new-group" autocomplete="off" placeholder="或输入新分组名（会自动新建）"/>
      </div>
    </div>
    <div class="pick-loading" id="add-feed-status" style="display:none">
      <span class="pick-spinner" id="add-feed-spinner"></span>
      <span id="add-feed-status-text"></span>
    </div>
    <div class="m-actions"><button class="btn" id="m-cancel">取消</button><button class="btn primary" id="m-ok">添加</button></div>`);
  setTimeout(() => $("m-url").focus(), 30);
  const parseUrls = () => [...new Set(
    $("m-url").value.split(/[，,；; \u3000\t\r\n]+/).map((s) => s.trim()).filter(Boolean)
  )];
  const refreshAddGroupUI = () => {
    const groupSel = $("m-group");
    const newGroupInput = $("m-new-group");
    if (!groupSel || !newGroupInput) return;
    const hasNewGroup = !!newGroupInput.value.trim();
    groupSel.disabled = hasNewGroup;
    groupSel.title = hasNewGroup ? "已填写新分组名，将使用新分组" : "";
  };
  const showAddStatus = (text, loading) => {
    const box = $("add-feed-status");
    if (!box) return;
    $("add-feed-status-text").textContent = text || "";
    $("add-feed-spinner").style.display = loading ? "" : "none";
    box.style.display = text ? "flex" : "none";
  };
  const setAddBusy = (busy) => {
    for (const id of ["m-url", "m-new-group", "m-group", "m-ok", "m-cancel"]) {
      const el = $(id);
      if (el) el.disabled = busy;
    }
    _modalLocked = busy;
  };
  const onAddInput = () => {
    if ($("add-feed-status").style.display !== "none") showAddStatus("", false);
    refreshAddGroupUI();
  };
  $("m-url").addEventListener("input", onAddInput);
  $("m-new-group").addEventListener("input", onAddInput);
  refreshAddGroupUI();
  $("m-cancel").onclick = closeModal;
  $("m-ok").onclick = async () => {
    // 批量添加：按中英文逗号/分号/空格（含全角空格、换行、Tab）分隔
    const urls = parseUrls();
    if (urls.length === 0) {
      showAddStatus("请输入订阅地址。", false);
      $("m-url").focus();
      return;
    }
    const groupVal = $("m-group").value;
    // 下拉只列真实分组；异常兜底走 null（无分组订阅源归入默认分组展示）
    const selectedGroupId = groupVal === "" ? null : Number(groupVal);
    // 新分组名：单地址和批量都生效，自动新建/复用同名分组；留空则使用下拉选中的已有分组
    const customGroupName = $("m-new-group").value.trim() || null;
    // 第一步：并发发现每个地址下的订阅源候选，不直接入库；进度显示在当前弹窗内
    setAddBusy(true);
    showAddStatus(`正在发现订阅源（共 ${urls.length} 个地址）…`, true);
    const results = await Promise.all(urls.map(async (url) => {
      try {
        const res = await invoke("discover_feeds", { url, groupId: selectedGroupId });
        return { url, res };
      } catch (e) {
        return { url, error: String(e) };
      }
    }));
    const discovered = [];
    const discoverErrors = [];
    for (const r of results) {
      if (r.error) {
        discoverErrors.push(`${r.url}：${r.error}`);
      } else if (!r.res || !r.res.feeds || !r.res.feeds.length) {
        discoverErrors.push(`${r.url}：未发现订阅源`);
      } else {
        discovered.push({ url: r.url, site_name: r.res.site_name || "", feeds: r.res.feeds });
      }
    }
    if (!discovered.length) {
      setAddBusy(false);
      closeModal();
      setStatus("添加失败");
      infoModal("添加订阅", discoverErrors.length ? discoverErrors.join("\n") : "未发现可用的订阅源。");
      return;
    }
    // 第二步：勾选弹窗；多源地址像分组一样可展开/收起，单源直接作为同级条目
    setAddBusy(false);
    const picked = await pickDiscoveredFeedsModal(discovered);
    if (!picked) {
      setStatus("已取消添加");
      return;
    }
    const pickedSet = new Set(picked);
    // 记录每个地址勾选的子源（供添加与失败重试使用）
    const contexts = [];
    for (let di = 0; di < discovered.length; di++) {
      const d = discovered[di];
      const chosen = d.feeds.filter((_, fi) => pickedSet.has(`${di}:${fi}`));
      if (!chosen.length) continue;
      contexts.push({
        url: d.url,
        siteName: d.site_name || "",
        // 指定了新分组名时，所有子源都归入该分组，不再按站点单独建分组
        asGroup: !customGroupName && d.feeds.length > 1,
        feeds: chosen,
      });
    }
    let groupId = selectedGroupId;
    if (customGroupName) {
      try {
        const g = await invoke("add_group", { name: customGroupName });
        groupId = g.id;
      } catch (e) {
        _modalLocked = false;
        infoModal("添加订阅", "创建分组失败：" + e);
        return;
      }
    }
    let added = 0, moved = 0, skipped = 0;
    let failedTitles = [];
    let failedContexts = [];
    const setLoading = (text) => {
      const el = document.getElementById("pick-loading-text");
      if (el) el.textContent = text;
      setStatus(text);
    };
    // 第三步：只添加勾选的子源；弹框保持打开并显示加载提示，完成后关闭
    try {
      const res = await runAddSelected(contexts, groupId, setLoading);
      added = res.added;
      moved = res.moved;
      skipped = res.skipped;
      failedTitles = res.failedTitles;
      failedContexts = res.failedContexts;
    } finally {
      _modalLocked = false;
      closeModal();
    }
    await loadTree();
    await loadArticles();
    if (added === 0 && moved === 0 && skipped > 0 && failedTitles.length === 0 && failedContexts.length === 0 && discoverErrors.length === 0) {
      setStatus("所选订阅源均已存在");
      infoModal("添加订阅", "所选订阅源均已存在。");
      return;
    }
    const failedCount = failedTitles.length + discoverErrors.length;
    setStatus(`添加完成：新增 ${added} 个订阅源${moved ? `，移动 ${moved} 个已有订阅源` : ""}${skipped ? `，跳过 ${skipped} 个已存在` : ""}${failedCount ? `，失败 ${failedCount} 个` : ""}`);
    if (failedContexts.length || discoverErrors.length) {
      showAddFailedModal({ failedTitles, failedContexts, discoverErrors, groupId });
    }
  };
}

// 逐批调用 add_selected_feeds，返回汇总结果与可重试的失败上下文
async function runAddSelected(contexts, groupId, setProgress) {
  let added = 0, moved = 0, skipped = 0;
  const failedContexts = [];
  const failedTitles = [];
  for (let i = 0; i < contexts.length; i++) {
    const c = contexts[i];
    if (setProgress) setProgress(`正在添加订阅源（${i + 1}/${contexts.length}）：${c.siteName || c.url}…`);
    try {
      const res = await invoke("add_selected_feeds", {
        url: c.url,
        groupId,
        customName: null,
        siteName: c.siteName || null,
        asGroup: c.asGroup,
        feeds: c.feeds,
      });
      added += Number(res.added) || 0;
      moved += Number(res.moved) || 0;
      skipped += Number(res.skipped) || 0;
      const fl = res.failed || [];
      if (fl.length) {
        const failedUrls = new Set(fl.map((x) => x.url));
        const failedFeeds = c.feeds.filter((f) => failedUrls.has(f.url));
        failedContexts.push({ ...c, feeds: failedFeeds.length ? failedFeeds : c.feeds });
        for (const x of fl) {
          if (typeof x === "string") failedTitles.push(x);
          else failedTitles.push(x.reason ? `${x.title}：${x.reason}` : x.title);
        }
      }
    } catch (e) {
      if (String(e).includes("已存在")) {
        skipped += c.feeds.length;
      } else {
        failedTitles.push(`${c.siteName || c.url}：${e}`);
        failedContexts.push(c);
      }
    }
  }
  return { added, moved, skipped, failedContexts, failedTitles };
}

// 添加失败弹窗：显示失败明细并提供「重试」按钮（只重试失败的订阅源）
function showAddFailedModal({ failedTitles, failedContexts, discoverErrors, groupId }) {
  const lines = [];
  if (failedTitles.length) lines.push("以下订阅源添加失败：\n" + failedTitles.join("\n"));
  if (discoverErrors.length) lines.push("以下地址发现失败：\n" + discoverErrors.join("\n"));
  const canRetry = failedContexts.length > 0;
  modal(`<h3>添加订阅</h3>
    <div style="font-size:13.5px;line-height:1.6;white-space:pre-wrap">${escapeHtml(lines.join("\n\n"))}</div>
    <div class="pick-loading" id="add-retry-loading" style="display:none">
      <span class="pick-spinner"></span>
      <span id="add-retry-text"></span>
    </div>
    <div class="m-actions">
      <button class="btn" id="m-close">${canRetry ? "关闭" : "确定"}</button>
      ${canRetry ? `<button class="btn primary" id="m-retry">重试</button>` : ""}
    </div>`);
  $("m-close").onclick = closeModal;
  const retryBtn = $("m-retry");
  if (!retryBtn) return;
  retryBtn.onclick = async () => {
    if (_modalLocked) return;
    _modalLocked = true;
    retryBtn.disabled = true;
    $("m-close").disabled = true;
    $("add-retry-loading").style.display = "flex";
    const setText = (text) => {
      const el = $("add-retry-text");
      if (el) el.textContent = text.replace("正在添加", "正在重试");
      setStatus(text.replace("正在添加", "正在重试"));
    };
    let res = null;
    try {
      res = await runAddSelected(failedContexts, groupId, setText);
    } finally {
      _modalLocked = false;
    }
    await loadTree();
    await loadArticles();
    if (res.failedContexts.length || discoverErrors.length) {
      const remain = res.failedTitles.length + discoverErrors.length;
      setStatus(`重试完成：新增 ${res.added} 个订阅源${res.moved ? `，移动 ${res.moved} 个已有订阅源` : ""}${res.skipped ? `，跳过 ${res.skipped} 个` : ""}，仍失败 ${remain} 个`);
      showAddFailedModal({
        failedTitles: res.failedTitles,
        failedContexts: res.failedContexts,
        discoverErrors,
        groupId,
      });
    } else {
      closeModal();
      setStatus(`重试完成：新增 ${res.added} 个订阅源${res.moved ? `，移动 ${res.moved} 个已有订阅源` : ""}${res.skipped ? `，跳过 ${res.skipped} 个已存在` : ""}`);
      if (res.added === 0 && res.moved === 0 && res.skipped > 0) {
        infoModal("添加订阅", "所选订阅源均已存在。");
      }
    }
  };
}

// 添加订阅发现结果的勾选弹窗：
// 一个地址发现多个源时显示为可展开/收起的分组（带全选复选框），
// 只发现一个源的地址直接作为同级条目显示。
function pickDiscoveredFeedsModal(discovered) {
  const total = discovered.reduce((n, d) => n + d.feeds.length, 0);
  const hostOf = (u) => {
    try { return new URL(u).host || u; } catch { return u; }
  };
  return new Promise((resolve) => {
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      closeModal();
      resolve(result);
    };
    let listHtml = "";
    discovered.forEach((d, di) => {
      if (d.feeds.length > 1) {
        const children = d.feeds.map((f, fi) => {
          const tip = [f.title, f.url].filter(Boolean).join("\n");
          return `<label class="pick-item pick-child" title="${escapeHtml(tip)}">
            <input type="checkbox" class="pick-item-cb" value="${di}:${fi}" checked/>
            <span class="pick-item-main">
              <span class="pick-item-title">${escapeHtml(f.title || f.url)}</span>
              <span class="pick-item-sub">${escapeHtml(f.url)}</span>
            </span>
          </label>`;
        }).join("");
        const name = d.site_name || hostOf(d.url);
        listHtml += `<div class="pick-group-node">
          <div class="pick-group-row">
            <button class="pick-twisty" type="button" title="展开/收起">${icon("chevron")}</button>
            <input type="checkbox" class="pick-group-cb" checked title="选择/取消该组全部子源"/>
            <span class="pick-group-main">
              <span class="pick-group-name">${escapeHtml(name)}</span>
              <span class="pick-group-sub">${escapeHtml(d.url)}</span>
            </span>
            <span class="pick-group-count">${d.feeds.length}</span>
          </div>
          <div class="pick-group-children">${children}</div>
        </div>`;
      } else {
        const f = d.feeds[0];
        const tip = [f.title, f.url].filter(Boolean).join("\n");
        listHtml += `<label class="pick-item pick-standalone" title="${escapeHtml(tip)}">
          <span class="pick-standalone-indent"></span>
          <input type="checkbox" class="pick-item-cb" value="${di}:0" checked/>
          <span class="pick-item-main">
            <span class="pick-item-title">${escapeHtml(f.title || f.url)}</span>
            <span class="pick-item-sub">${escapeHtml(f.url)}</span>
          </span>
        </label>`;
      }
    });
    modal(`<h3>选择要添加的订阅源</h3>
      <div class="pick-head">
        <label class="pick-all"><input type="checkbox" id="pick-all" checked/><span>全选</span></label>
        <span class="pick-count" id="pick-count"></span>
      </div>
      <div class="pick-list" id="pick-list">${listHtml}</div>
      <div class="pick-loading" id="pick-loading" style="display:none">
        <span class="pick-spinner"></span>
        <span id="pick-loading-text">正在添加订阅源…</span>
      </div>
      <div class="m-actions">
        <button class="btn" id="m-cancel">取消</button>
        <button class="btn primary" id="m-ok">添加</button>
      </div>`);
    _modalOnHide = () => finish(null);
    const allCb = $("pick-all");
    const itemCbs = [...$("pick-list").querySelectorAll(".pick-item-cb")];
    const groupNodes = [...$("pick-list").querySelectorAll(".pick-group-node")];
    const okBtn = $("m-ok");
    const refresh = () => {
      const checked = itemCbs.filter((c) => c.checked);
      $("pick-count").textContent = `已选 ${checked.length} / ${total}`;
      allCb.checked = total > 0 && checked.length === total;
      allCb.indeterminate = checked.length > 0 && checked.length < total;
      for (const node of groupNodes) {
        const cbs = [...node.querySelectorAll(".pick-item-cb")];
        const on = cbs.filter((c) => c.checked).length;
        const gcb = node.querySelector(".pick-group-cb");
        gcb.checked = on === cbs.length;
        gcb.indeterminate = on > 0 && on < cbs.length;
      }
      okBtn.disabled = checked.length === 0;
    };
    allCb.onchange = () => {
      for (const c of itemCbs) c.checked = allCb.checked;
      refresh();
    };
    for (const c of itemCbs) c.onchange = refresh;
    for (const node of groupNodes) {
      const gcb = node.querySelector(".pick-group-cb");
      gcb.onchange = () => {
        for (const c of node.querySelectorAll(".pick-item-cb")) c.checked = gcb.checked;
        refresh();
      };
      const row = node.querySelector(".pick-group-row");
      row.addEventListener("click", (e) => {
        if (e.target && e.target.closest && e.target.closest("input")) return;
        node.classList.toggle("collapsed");
      });
    }
    refresh();
    $("m-cancel").onclick = () => {
      if (_modalLocked) return;
      finish(null);
    };
    okBtn.onclick = () => {
      if (_modalLocked) return;
      const values = itemCbs.filter((c) => c.checked).map((c) => c.value);
      if (!values.length) return;
      // 确认后保持弹框打开并显示加载中，等添加流程结束后再由外层关闭
      settled = true;
      _modalOnHide = null;
      _modalLocked = true;
      for (const el of document.querySelectorAll("#pick-list input[type=checkbox]")) el.disabled = true;
      allCb.disabled = true;
      $("m-cancel").disabled = true;
      okBtn.disabled = true;
      $("pick-loading-text").textContent = "正在添加订阅源…";
      $("pick-loading").style.display = "flex";
      resolve(values);
    };
  });
}

function infoModal(title, text) {
  modal(`<h3>${escapeHtml(title)}</h3><div style="font-size:13.5px;line-height:1.6;white-space:pre-wrap">${escapeHtml(text)}</div>
    <div class="m-actions"><button class="btn primary" id="m-ok">确定</button></div>`);
  $("m-ok").onclick = closeModal;
}

// 订阅源勾选弹窗（OPML 导入 / 导出共用）：默认全选，支持全选/取消全选与半选态。
// 返回勾选的 value 字符串数组；点取消 / Esc / 点遮罩返回 null。
function pickSourcesModal({ title, sections, okLabel }) {
  const total = sections.reduce((n, s) => n + s.items.length, 0);
  return new Promise((resolve) => {
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      closeModal();
      resolve(result);
    };
    const listHtml = sections.map((sec) => [
      sec.name ? `<div class="pick-group">${escapeHtml(sec.name)}</div>` : "",
      ...sec.items.map((it) => {
        const tip = [it.title, it.subtitle].filter(Boolean).join("\n");
        return `<label class="pick-item" title="${escapeHtml(tip)}">
          <input type="checkbox" class="pick-item-cb" value="${escapeHtml(String(it.value))}" checked/>
          <span class="pick-item-main">
            <span class="pick-item-title">${escapeHtml(it.title || "")}</span>
            ${it.subtitle ? `<span class="pick-item-sub">${escapeHtml(it.subtitle)}</span>` : ""}
          </span>
        </label>`;
      }),
    ].join("")).join("");
    modal(`<h3>${escapeHtml(title)}</h3>
      <div class="pick-head">
        <label class="pick-all"><input type="checkbox" id="pick-all" checked/><span>全选</span></label>
        <span class="pick-count" id="pick-count"></span>
      </div>
      <div class="pick-list" id="pick-list">${listHtml}</div>
      <div class="m-actions">
        <button class="btn" id="m-cancel">取消</button>
        <button class="btn primary" id="m-ok">${escapeHtml(okLabel)}</button>
      </div>`);
    _modalOnHide = () => finish(null);
    const allCb = $("pick-all");
    const itemCbs = [...$("pick-list").querySelectorAll(".pick-item-cb")];
    const okBtn = $("m-ok");
    const refresh = () => {
      const checked = itemCbs.filter((c) => c.checked);
      $("pick-count").textContent = `已选 ${checked.length} / ${total}`;
      allCb.checked = total > 0 && checked.length === total;
      allCb.indeterminate = checked.length > 0 && checked.length < total;
      okBtn.disabled = checked.length === 0;
    };
    allCb.onchange = () => {
      for (const c of itemCbs) c.checked = allCb.checked;
      refresh();
    };
    for (const c of itemCbs) c.onchange = refresh;
    refresh();
    $("m-cancel").onclick = () => finish(null);
    okBtn.onclick = () => {
      const values = itemCbs.filter((c) => c.checked).map((c) => c.value);
      if (values.length === 0) return;
      finish(values);
    };
  });
}

async function moveModal(feedId) {
  const t = state.tree;
  const opts = t.groups
    .slice()
    .sort((a, b) => (b.is_default ? 1 : 0) - (a.is_default ? 1 : 0))
    .map((g) => `<option value="${g.id}">${escapeHtml(g.name)}</option>`)
    .join("");
  modal(`<h3>移动到分组</h3>
    <div class="m-row"><label>目标分组</label><select id="m-group">${opts}</select></div>
    <div class="m-actions"><button class="btn" id="m-cancel">取消</button><button class="btn primary" id="m-ok">移动</button></div>`);
  $("m-cancel").onclick = closeModal;
  $("m-ok").onclick = async () => {
    await invoke("move_feed", { id: feedId, groupId: Number($("m-group").value) });
    closeModal();
    loadTree();
  };
}

$("add-btn").addEventListener("click", (e) => {
  const menu = $("ctx-menu");
  if (menu.classList.contains("show")) { hideMenu(); e.stopPropagation(); return; }
  const r = e.currentTarget.getBoundingClientRect();
  showMenu(r.left, r.bottom + 4, [
    { label: "添加分组", action: () => promptModal("新建分组", "", async (v) => { await invoke("add_group", { name: v }); loadTree(); }) },
    { label: "添加订阅", action: addFeedModal },
  ]);
  e.stopPropagation();
});

// ---------- 设置 ----------
function settingsModal() {
  const s = state.settings;
  const themeOpts = ["浅色", "深色"].map((t) => `<option value="${t}" ${s.theme === t ? "selected" : ""}>${t}</option>`).join("");
  const accentOpts = ACCENT_NAMES.map((n, i) => `<option value="${i}" ${i === s.accent_index ? "selected" : ""}>${n}</option>`).join("");
  const ivSel = [0, 10, 30, 60].includes(s.refresh_interval_minutes) ? s.refresh_interval_minutes : 30;
  const intervalOpts = [[0, "关闭"], [10, "10 分钟"], [30, "30 分钟"], [60, "60 分钟"]]
    .map(([v, t]) => `<option value="${v}" ${ivSel === v ? "selected" : ""}>${t}</option>`).join("");
  modal(`<div class="m-titlebar"><span class="m-appicon">${APP_ICON_SVG}</span><button class="m-tb-close" id="m-tb-close" title="关闭"></button></div>
    <h3>设置</h3>
    <div class="m-section">外观</div>
    <div class="m-grid"><span class="m-lbl">主题</span><select id="s-theme">${themeOpts}</select></div>
    <div class="m-grid"><span class="m-lbl">强调色</span><select id="s-accent">${accentOpts}</select></div>
    <div class="m-sep"></div>
    <div class="m-section">阅读</div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-markread" ${s.mark_read_on_open ? "checked" : ""}/> 打开文章时自动标为已读</label></div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-sync" ${s.sync_feed_selection ? "checked" : ""}/> 选中文章时同步选中侧栏订阅源</label></div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-webdark" ${s.web_dark_mode !== false ? "checked" : ""}/> 网页深色模式（跟随应用深色主题启用）</label></div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-optimize" ${s.optimize_page !== false ? "checked" : ""}/> 优化页面（隐藏浮框与右侧推荐栏，并加宽正文）</label></div>
    <div class="m-grid"><span class="m-lbl">自动刷新</span><select id="s-interval">${intervalOpts}</select></div>
    <div class="m-sep"></div>
    <div class="m-section">网络</div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-proxy-on" ${s.proxy_enabled ? "checked" : ""}/><span>全局代理</span></label></div>
    <div class="m-grid"><span class="m-lbl">代理地址</span><input type="text" id="m-proxy-addr" class="m-grow" placeholder="127.0.0.1:7890" value="${escapeHtml(s.proxy_address)}" title="支持 http:// 与 socks5://；全局代理关闭时，在分组/订阅源右键菜单中勾选「使用代理」即走此地址"/></div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-blockads" ${s.block_ads ? "checked" : ""}/><span>网页视图拦截广告<br/>(EasyList规则，每7天自动更新)</span></label></div>
    <div class="m-sep"></div>
    <div class="m-section">快捷键</div>
    <div class="m-grid"><span class="m-lbl">显示/隐藏侧栏</span><input type="text" id="s-hotkey" readonly title="点击此框后按下组合键完成录制（需带 Ctrl/Alt/Shift，或单独的 F1~F12）；Delete 或 Backspace 清除快捷键"/></div>
    <div class="m-grid"><span class="m-lbl">专注阅读</span><input type="text" id="s-web-full-hotkey" readonly title="点击此框后按下组合键完成录制（需带 Ctrl/Alt/Shift，或单独的 F1~F12）；Delete 或 Backspace 清除快捷键"/></div>
    <div class="m-grid"><span class="m-lbl">上一篇文章</span><input type="text" id="s-prev-hotkey" readonly title="点击此框后按下组合键完成录制（需带 Ctrl/Alt/Shift，或单独的 F1~F12）；Delete 或 Backspace 清除快捷键"/></div>
    <div class="m-grid"><span class="m-lbl">下一篇文章</span><input type="text" id="s-next-hotkey" readonly title="点击此框后按下组合键完成录制（需带 Ctrl/Alt/Shift，或单独的 F1~F12）；Delete 或 Backspace 清除快捷键"/></div>
    <div class="m-sep"></div>
    <div class="m-section">系统</div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-notify" ${s.new_article_notify ? "checked" : ""}/> 新文章时弹出托盘通知</label></div>
    <div class="m-row"><label class="m-check"><input type="checkbox" id="m-tray" ${s.minimize_to_tray ? "checked" : ""}/> 关闭窗口时最小化到托盘</label></div>
    <div class="m-sep"></div>
    <div class="m-section">跨设备同步（仅同步订阅源与已读/收藏状态，不同步本机设置）</div>
    <div class="m-row"><label class="m-check" title="开启后，订阅源、分组、已读/收藏等同步项发生改变时自动同步到服务器"><input type="checkbox" id="m-sync-enabled" ${s.sync_enabled ? "checked" : ""}/> 自动同步</label></div>
    <div class="m-grid"><span class="m-lbl">服务地址</span><input type="text" id="m-sync-url" class="m-grow" placeholder="http://192.168.100.104:8787" value="${escapeHtml(s.sync_url || "")}"></div>
    <div class="m-grid"><span class="m-lbl">同步令牌</span><input type="text" id="m-sync-token" class="m-grow" placeholder="NAS 上 data/token.txt 的内容" value="${escapeHtml(s.sync_token || "")}"></div>
    <div class="m-sync-row"><span class="m-sync-status" id="m-sync-status">读取同步状态…</span><button class="btn" id="m-sync-now" type="button">立即同步</button></div>
    <div class="m-actions"><button class="btn" id="m-cancel">取消</button><button class="btn primary" id="m-ok">保存</button></div>`, "m-narrow");

  // 标题栏关闭按钮
  $("m-tb-close").innerHTML = winGlyph("close");
  $("m-tb-close").addEventListener("click", closeModal);

  // 快捷键录制：按下组合键即显示，Delete/Backspace 清除
  const setupHotkeyInput = (box, initial) => {
    let value = initial || "";
    box.value = value;
    box.onkeydown = (e) => {
      e.preventDefault();
      if (e.key === "Delete" || e.key === "Backspace") {
        value = "";
        box.value = "";
        return;
      }
      if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) return;
      const isFn = /^F([1-9]|1[0-2])$/.test(e.key);
      const isNamed = /^(Arrow(Up|Down|Left|Right)|PageUp|PageDown|Home|End)$/.test(e.key);
      const parts = [];
      if (e.ctrlKey) parts.push("Ctrl");
      if (e.altKey) parts.push("Alt");
      if (e.shiftKey) parts.push("Shift");
      if (parts.length === 0 && !isFn) return; // 仅接受带修饰键的组合或单独的 F 键
      parts.push(isFn || isNamed ? e.key : e.key.length === 1 ? e.key.toUpperCase() : e.key);
      value = parts.join("+");
      box.value = value;
    };
    return () => value;
  };
  const getSidebarHotkey = setupHotkeyInput($("s-hotkey"), s.sidebar_hotkey ?? "Ctrl+B");
  const getWebFullHotkey = setupHotkeyInput($("s-web-full-hotkey"), s.web_full_hotkey ?? "Ctrl+L");
  const getPrevHotkey = setupHotkeyInput($("s-prev-hotkey"), s.prev_article_hotkey ?? "Alt+ArrowUp");
  const getNextHotkey = setupHotkeyInput($("s-next-hotkey"), s.next_article_hotkey ?? "Alt+ArrowDown");

  // 同步状态与「立即同步」
  const renderSyncStatus = (st) => {
    const el = $("m-sync-status");
    if (!el) return;
    if (!st) {
      el.textContent = "读取同步状态失败";
      return;
    }
    let txt = st.last_sync_at ? `上次同步：${fmtDate(st.last_sync_at)}` : "尚未同步";
    if (st.pending > 0) txt += `；待上传 ${st.pending} 条`;
    if (st.last_error) txt += `；上次失败：${st.last_error}`;
    el.textContent = txt;
  };
  invoke("get_sync_status").then(renderSyncStatus).catch(() => renderSyncStatus(null));
  $("m-sync-now").onclick = async () => {
    const url = $("m-sync-url").value.trim();
    const token = $("m-sync-token").value.trim();
    const enabled = $("m-sync-enabled").checked;
    s.sync_enabled = enabled;
    s.sync_url = url;
    s.sync_token = token;
    if (!url || !token) {
      $("m-sync-status").textContent = "请先填写服务地址和同步令牌";
      return;
    }
    const btn = $("m-sync-now");
    btn.disabled = true;
    $("m-sync-status").textContent = "正在同步…";
    try {
      const r = await invoke("sync_now", { url, token, enabled });
      const el = $("m-sync-status");
      if (el) el.textContent = r && r.message ? r.message : "同步完成";
      invoke("get_sync_status").then(renderSyncStatus).catch(() => {});
    } catch (e) {
      const el = $("m-sync-status");
      if (el) el.textContent = "同步失败：" + e;
    } finally {
      const b = $("m-sync-now");
      if (b) b.disabled = false;
    }
  };

  $("m-cancel").onclick = closeModal;
  $("m-ok").onclick = () => {
    const oldDark = s.theme === "深色" && s.web_dark_mode !== false;
    const oldOptimize = s.optimize_page !== false;
    s.theme = $("s-theme").value;
    s.accent_index = Number($("s-accent").value);
    s.mark_read_on_open = $("m-markread").checked;
    s.sync_feed_selection = $("m-sync").checked;
    s.web_dark_mode = $("m-webdark").checked;
    s.optimize_page = $("m-optimize").checked;
    s.refresh_interval_minutes = Number($("s-interval").value);
    s.proxy_enabled = $("m-proxy-on").checked;
    s.proxy_address = $("m-proxy-addr").value.trim();
    s.block_ads = $("m-blockads").checked;
    s.new_article_notify = $("m-notify").checked;
    s.minimize_to_tray = $("m-tray").checked;
    s.sidebar_hotkey = getSidebarHotkey();
    s.web_full_hotkey = getWebFullHotkey();
    s.prev_article_hotkey = getPrevHotkey();
    s.next_article_hotkey = getNextHotkey();
    s.sync_enabled = $("m-sync-enabled").checked;
    s.sync_url = $("m-sync-url").value.trim();
    s.sync_token = $("m-sync-token").value.trim();
    const newDark = s.theme === "深色" && s.web_dark_mode !== false;
    const newOptimize = s.optimize_page !== false;
    saveSettings().then(() => {
      applyTheme();
      applyReaderModeUI();
      updateReaderButtons();
      closeModal();
      loadTree();
      // 深浅色/网页深色模式/优化页面变化时重载当前网页视图使注入样式生效
      if ((oldDark !== newDark || oldOptimize !== newOptimize) && state.settings.reader_web_mode && state.webShowing) {
        showLoadBar();
        invoke("web_reload").catch(() => hideLoadBar());
      }
      setStatus("设置已保存");
    });
  };
}

$("btn-settings").addEventListener("click", settingsModal);

// ---------- 工具条：侧栏 / 专注阅读 / 网页纯净 chips / OPML ----------
function toggleSidebar() {
  if (state.webFull) {
    state.webFull = false;
    $("app").classList.remove("web-full");
    $("app").classList.remove("sidebar-hidden");
    state.settings.sidebar_visible = true;
    saveSettings();
    updateReaderButtons();
    syncWebBounds();
    return;
  }
  $("app").classList.toggle("sidebar-hidden");
  state.settings.sidebar_visible = !$("app").classList.contains("sidebar-hidden");
  saveSettings();
  syncWebBounds();
}
function toggleWebFull() {
  if (!state.current) {
    setStatus("请先打开一篇文章");
    return;
  }
  state.webFull = !state.webFull;
  $("app").classList.toggle("web-full", state.webFull);
  updateReaderButtons();
  syncWebBounds();
}
$("btn-sidebar").addEventListener("click", toggleSidebar);

// chip 显示实际生效的视图状态：当前文章无原文链接时网页视图锁回纯净视图
function effectiveWebMode() {
  const a = state.current;
  return !!state.settings.reader_web_mode && (!a || !!a.url);
}
function applyReaderModeUI() {
  const web = effectiveWebMode();
  $("chip-web").classList.toggle("sel", web);
  $("chip-text").classList.toggle("sel", !web);
}
async function setReaderMode(web) {
  if (!!state.settings.reader_web_mode === web) return;
  state.settings.reader_web_mode = web;
  applyReaderModeUI();
  await saveSettings();
  if (state.current) openArticle(state.current, null, { record: false });
}
$("chip-web").addEventListener("click", () => setReaderMode(true));
$("chip-text").addEventListener("click", () => setReaderMode(false));

// 原生对话框（文件选择/保存）关闭后 WebView 会补发一次合成点击，可能落在按钮/菜单项上。
// 不做全局吞点击（会连设置/窗口按钮一起挡掉），也不写死时间窗：对话框重入由状态拦截——
// 从点「导入/导出」到收到结果期间 _opmlBusy=true，期间 btn-opml 不开菜单、
// importOpml/exportOpml 直接忽略，Rust 侧闸门兜底（__busy__/__replay__），不可能再弹框。
let _opmlBusy = false;
// 仅导入进行中（导出是瞬间，不用取消按钮）
let _importing = false;

$("btn-opml").addEventListener("click", (e) => {
  // 导入中：按钮即「停止导入」，点击取消当前导入
  if (_importing) {
    invoke("cancel_import");
    setStatus("正在取消导入…");
    e.stopPropagation();
    return;
  }
  // 导入/导出进行中（含对话框刚关、结果未回）不开菜单，防合成点击重弹菜单/对话框
  if (_opmlBusy) { e.stopPropagation(); return; }
  const r = e.currentTarget.getBoundingClientRect();
  // 原生紧凑弹出菜单：位于文章子 WebView 之上，宽度贴合文字，固定锚定在按钮下方
  invoke("opml_popup", { x: r.right, y: r.bottom + 4 })
    .catch((err) => setStatus("打开菜单失败：" + err));
  e.stopPropagation();
});
listen("opml-menu", (e) => {
  if (e.payload === "import") importOpml();
  else if (e.payload === "export") exportOpml();
});

function setOpmlImporting(on) {
  const btn = $("btn-opml");
  if (on) {
    btn.textContent = "停止导入";
    btn.title = "停止当前导入";
    btn.classList.add("stopping");
  } else {
    btn.textContent = "导入 / 导出";
    btn.title = "导入 / 导出 OPML";
    btn.classList.remove("stopping");
  }
}

// 文件已选定并解析出订阅源、真正开始抓取时，按钮才变「停止导入」
listen("opml-import-start", () => {
  if (_opmlBusy) {
    _importing = true;
    setOpmlImporting(true);
  }
});

// 微软官方 WebView2 线程模型（重入性）明确：模态对话框不要在事件处理器内同步打开，
// 否则对话框关闭后会向 WebView 补发鼠标事件造成重入；官方建议把对话框推迟到
// 事件处理器结束后再打开。这里用 setTimeout 把 invoke 挪出 click 事件处理期。
// Rust 侧另有闸门：__busy__=导入/导出确实在跑，__replay__=对话框关闭后的合成点击
// 触发的重复请求（静默丢弃，不能当失败报）。
// 把 OPML 条目按分组整理成勾选弹窗区块（分组按文件中首次出现的顺序）
function opmlEntrySections(entries) {
  const order = [];
  const buckets = new Map();
  entries.forEach((e, idx) => {
    const key = (e.group || "").trim();
    if (!buckets.has(key)) {
      buckets.set(key, []);
      order.push(key);
    }
    buckets.get(key).push({ value: idx, title: e.title || e.url, subtitle: e.url });
  });
  const hasGroups = order.some((k) => k);
  return order.map((key) => ({
    name: key || (hasGroups ? "未分组" : ""),
    items: buckets.get(key),
  }));
}

// 把当前已有订阅源按分组整理成勾选弹窗区块（与侧栏分组一致，空分组不显示）
function exportFeedSections() {
  const { groups, topFeeds } = computeTree();
  const sections = [];
  for (const g of groups) {
    if (!g.children.length) continue;
    sections.push({
      name: g.name,
      items: g.children.map((f) => ({ value: f.id, title: f.title, subtitle: f.url })),
    });
  }
  if (topFeeds.length) {
    sections.push({
      name: "未分组",
      items: topFeeds.map((f) => ({ value: f.id, title: f.title, subtitle: f.url })),
    });
  }
  return sections;
}

function importOpml() {
  // 已在进行中则忽略：状态栏由正在跑的导入持续推进，不打假进度文案
  if (_opmlBusy || _importing) return;
  _opmlBusy = true;
  setStatus("正在导入 OPML…");
  // 按钮变「停止导入」推迟到真正开始抓取时（listen("opml-import-start")）：
  // 选文件/解析/勾选阶段不算导入中
  setTimeout(importOpmlRun, 0);
}

async function importOpmlRun() {
  try {
    // 先选文件并解析，再弹窗让用户勾选要导入的订阅源（默认全选）
    const entries = await invoke("pick_opml_file");
    const picked = await pickSourcesModal({
      title: "选择要导入的订阅源",
      sections: opmlEntrySections(entries),
      okLabel: "导入",
    });
    if (!picked) {
      setStatus("就绪");
      return;
    }
    const selected = picked.map(Number).map((i) => entries[i]).filter(Boolean);
    if (selected.length === 0) {
      setStatus("未选择任何订阅源");
      return;
    }
    setStatus(`正在导入 ${selected.length} 个订阅源…`);
    const msg = await invoke("import_opml", { entries: selected });
    await loadTree();
    loadArticles();
    setStatus(msg || "导入完成");
  } catch (e) {
    if (e === "__replay__" || e === "__busy__") { /* 重复请求/已有任务在跑：静默，状态栏由真实任务推进 */ }
    else if (e === "__cancelled__") setStatus("就绪");
    else setStatus("导入失败：" + e);
  } finally {
    _opmlBusy = false;
    _importing = false;
    setOpmlImporting(false);
  }
}

function exportOpml() {
  if (_opmlBusy) return;
  _opmlBusy = true;
  setTimeout(exportOpmlRun, 0);
}

async function exportOpmlRun() {
  try {
    const sections = exportFeedSections();
    if (!sections.length) {
      setStatus("还没有可导出的订阅源");
      return;
    }
    const picked = await pickSourcesModal({
      title: "选择要导出的订阅源",
      sections,
      okLabel: "导出",
    });
    if (!picked) return;
    const feedIds = picked.map(Number).filter((n) => Number.isFinite(n));
    if (!feedIds.length) return;
    const msg = await invoke("export_opml", { feedIds });
    setStatus(msg || "导出完成");
  } catch (e) {
    if (e === "__replay__" || e === "__busy__") { /* 重复请求/已有任务在跑：静默 */ }
    else if (e === "__cancelled__") { /* 用户取消，不打扰 */ }
    else setStatus("导出失败：" + e);
  } finally {
    _opmlBusy = false;
  }
}

// ---------- 搜索 ----------
let searchTimer = null;
function syncSearchClear() {
  $("search-clear").classList.toggle("show", $("search-input").value.length > 0);
}
$("search-input").addEventListener("input", (e) => {
  syncSearchClear();
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => {
    state.search = e.target.value.trim();
    updateListTitle();
    loadArticles();
  }, 250);
});
$("search-clear").addEventListener("click", (e) => {
  e.stopPropagation();
  clearTimeout(searchTimer);
  const input = $("search-input");
  input.value = "";
  state.search = "";
  syncSearchClear();
  updateListTitle();
  loadArticles();
  input.focus();
});

// ---------- 分隔条拖拽 ----------
function setupSplitter(id, cssVar, apply) {
  const el = $(id);
  let startX = 0, startW = 0, dragging = false;
  el.addEventListener("mousedown", (e) => {
    dragging = true;
    startX = e.clientX;
    startW = parseFloat(getComputedStyle(document.documentElement).getPropertyValue(cssVar)) || 260;
    document.body.style.cursor = "col-resize";
    e.preventDefault();
  });
  window.addEventListener("mousemove", (e) => {
    if (!dragging) return;
    const w = Math.max(180, startW + (e.clientX - startX));
    document.documentElement.style.setProperty(cssVar, w + "px");
    apply(w);
  });
  window.addEventListener("mouseup", () => {
    if (!dragging) return;
    dragging = false;
    document.body.style.cursor = "";
    saveSettings();
  });
}
setupSplitter("split-1", "--sidebar-w", (w) => (state.settings.sidebar_width = w));
setupSplitter("split-2", "--list-w", (w) => (state.settings.list_width = w));

// ---------- 快捷键 ----------
// 解析设置里的快捷键字符串（如 Ctrl+B、Alt+D、F2）
function hotkeyMatchesString(e, hk) {
  hk = (hk || "").trim();
  if (!hk) return false;
  const parts = hk.split("+").map((s) => s.trim().toLowerCase());
  const keyName = parts.pop();
  if (needMods(parts).ctrl !== e.ctrlKey || needMods(parts).alt !== e.altKey || needMods(parts).shift !== e.shiftKey) return false;
  return e.key.toLowerCase() === keyName;
}
function hotkeyMatches(e) {
  const hk = state.settings && state.settings.sidebar_hotkey != null ? state.settings.sidebar_hotkey : "Ctrl+B";
  return hotkeyMatchesString(e, hk);
}
function webFullHotkeyMatches(e) {
  const hk = state.settings && state.settings.web_full_hotkey != null ? state.settings.web_full_hotkey : "Ctrl+L";
  return hotkeyMatchesString(e, hk);
}
function prevArticleHotkeyMatches(e) {
  const hk = state.settings && state.settings.prev_article_hotkey != null ? state.settings.prev_article_hotkey : "Alt+ArrowUp";
  return hotkeyMatchesString(e, hk);
}
function nextArticleHotkeyMatches(e) {
  const hk = state.settings && state.settings.next_article_hotkey != null ? state.settings.next_article_hotkey : "Alt+ArrowDown";
  return hotkeyMatchesString(e, hk);
}
async function navigateArticle(delta) {
  if (!state.settings || $("modal-overlay").classList.contains("show")) return;
  if (!state.articles.length && state.articleTotal > 0) await loadArticles(true);
  if (!state.articles.length) return;
  let idx = state.current ? state.articles.findIndex((a) => a.id === state.current.id) : -1;
  let target = idx < 0
    ? (delta > 0 ? 0 : state.articles.length - 1)
    : idx + delta;
  if (target >= state.articles.length && delta > 0 && state.articles.length < state.articleTotal) {
    await loadArticles(false);
    idx = state.current ? state.articles.findIndex((a) => a.id === state.current.id) : -1;
    target = idx < 0 ? 0 : idx + delta;
  }
  if (target < 0 || target >= state.articles.length) {
    setStatus(delta > 0 ? "已是最后一篇文章" : "已是第一篇文章");
    return;
  }
  if (target === idx) return;
  const a = state.articles[target];
  const row = document.querySelector(`.art-row[data-id="${a.id}"]`);
  if (row) row.scrollIntoView({ block: "nearest" });
  openArticle(a, row);
}
function needMods(parts) {
  return {
    ctrl: parts.includes("ctrl"),
    alt: parts.includes("alt"),
    shift: parts.includes("shift"),
  };
}

document.addEventListener("keydown", (e) => {
  if (hotkeyMatches(e)) {
    e.preventDefault();
    toggleSidebar();
    return;
  }
  if (webFullHotkeyMatches(e)) {
    e.preventDefault();
    toggleWebFull();
    return;
  }
  if (prevArticleHotkeyMatches(e)) {
    e.preventDefault();
    navigateArticle(-1);
    return;
  }
  if (nextArticleHotkeyMatches(e)) {
    e.preventDefault();
    navigateArticle(1);
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
    e.preventDefault();
    $("search-input").focus();
    $("search-input").select();
    return;
  }
  if (e.key === "Escape") {
    hideMenu();
    closeModal();
    // 搜索框内按 Esc：清空搜索
    if (document.activeElement === $("search-input") && state.search) {
      $("search-input").value = "";
      state.search = "";
      syncSearchClear();
      updateListTitle();
      loadArticles();
    }
  }
});

// ---------- 无边框窗口控制按钮 ----------
const appWin = window.__TAURI__.window.getCurrentWindow();
function winGlyph(name) {
  const glyphs = {
    min: '<svg viewBox="0 0 10 10"><path d="M0 5.5h10" stroke="currentColor" stroke-width="1" fill="none"/></svg>',
    max: '<svg viewBox="0 0 10 10"><rect x="0.5" y="0.5" width="9" height="9" stroke="currentColor" stroke-width="1" fill="none"/></svg>',
    restore: '<svg viewBox="0 0 10 10"><rect x="0.5" y="2.5" width="7" height="7" stroke="currentColor" stroke-width="1" fill="none"/><path d="M2.5 2.5v-2h7v7h-2" stroke="currentColor" stroke-width="1" fill="none"/></svg>',
    close: '<svg viewBox="0 0 10 10"><path d="M0.5 0.5l9 9M9.5 0.5l-9 9" stroke="currentColor" stroke-width="1" fill="none"/></svg>',
  };
  return glyphs[name] || "";
}
function syncMaxGlyph() {
  appWin.isMaximized().then((m) => {
    $("btn-max").innerHTML = winGlyph(m ? "restore" : "max");
    $("btn-max").title = m ? "还原" : "最大化";
  });
}
$("btn-min").addEventListener("click", () => appWin.minimize());
$("btn-max").addEventListener("click", () => appWin.toggleMaximize());
$("btn-close").addEventListener("click", () => appWin.close());
appWin.onResized(syncMaxGlyph);

// ---------- 启动 ----------
async function init() {
  setStatus("初始化中…");
  // 图标
  $("search-icon").innerHTML = icon("search");
  $("search-clear").innerHTML = icon("x");
  syncSearchClear();
  $("add-btn").innerHTML = icon("plus");
  $("btn-refresh-all").innerHTML = icon("refreshAll");
  $("btn-settings").innerHTML = icon("settings");
  $("btn-sidebar").innerHTML = icon("panel");
  $("btn-min").innerHTML = winGlyph("min");
  $("btn-max").innerHTML = winGlyph("max");
  $("btn-close").innerHTML = winGlyph("close");
  syncMaxGlyph();
  $("empty-icon").innerHTML = icon("inbox");

  state.settings = await invoke("get_settings");
  applyTheme();
  applyReaderModeUI();
  document.documentElement.style.setProperty("--sidebar-w", state.settings.sidebar_width + "px");
  document.documentElement.style.setProperty("--list-w", state.settings.list_width + "px");
  if (!state.settings.sidebar_visible) $("app").classList.add("sidebar-hidden");

  await loadTree();

  // 恢复上次选中的侧栏节点与文章（节点不存在则回退到全部文章）
  const savedKind = state.settings.last_selected_kind || "all";
  const savedId = state.settings.last_selected_id || 0;
  let restored = { kind: "all", id: 0, name: "全部文章" };
  if (savedKind === "feed") {
    const f = state.tree.feeds.find((x) => x.id === savedId);
    if (f) restored = { kind: "feed", id: f.id, name: f.title };
  } else if (savedKind === "group") {
    const g = state.tree.groups.find((x) => x.id === savedId);
    if (g) restored = { kind: "group", id: g.id, name: g.name };
  } else if (savedKind === "unread") {
    restored = { kind: "unread", id: 0, name: "未读" };
  } else if (savedKind === "recent") {
    restored = { kind: "recent", id: 0, name: "最近阅读" };
  } else if (savedKind === "starred") {
    restored = { kind: "starred", id: 0, name: "收藏" };
  }
  selectNode(restored, true);
  await loadArticles(true);
  updateListTitle();
  const savedArticleId = state.settings.last_article_id || 0;
  let restoredArticle = savedArticleId
    ? state.articles.find((a) => a.id === savedArticleId)
    : null;
  if (!restoredArticle && savedArticleId) {
    // 文章可能不在第一页：按 id 取详情并校验是否仍属于当前选中范围
    try {
      const detail = await invoke("get_article", { id: savedArticleId });
      if (detail && articleInScope(detail, restored)) {
        detail._detailLoaded = true;
        restoredArticle = detail;
      }
    } catch { }
  }
  if (restoredArticle) {
    const row = document.querySelector(`.art-row[data-id="${restoredArticle.id}"]`);
    openArticle(restoredArticle, row, { record: false });
  } else if (savedArticleId) {
    state.settings.last_article_id = 0;
    saveSelectionState();
  }
  // 启动时窗口尚未展示完，布局稳定后再同步一次网页视图 bounds
  requestAnimationFrame(syncWebBounds);
  setTimeout(syncWebBounds, 120);
  setTimeout(syncWebBounds, 500);
  setStatus("就绪");
  document.title = `Read World - ${state.tree.total_unread} 条未读`;
  // 启动同步放到界面事件监听就绪之后触发，首次同步应用到远端变更时由 sync-done 事件刷新界面
  if (state.settings && state.settings.sync_enabled && state.settings.sync_url && state.settings.sync_token) {
    invoke("sync_now").catch(() => {});
  }
}

// 文章是否属于当前选中的侧栏范围（含只看未读）
function articleInScope(a, node) {
  const kind = node.kind, id = node.id;
  if (isScopeUnreadOnly(kind, id) && a.is_read) return false;
  if (kind === "all") return true;
  if (kind === "unread") return !a.is_read;
  if (kind === "recent") return !!a.read_at;
  if (kind === "starred") return !!a.is_starred;
  if (kind === "feed") return a.feed_id === id;
  if (kind === "group") {
    const f = (state.tree.feeds || []).find((x) => x.id === a.feed_id);
    if (!f) return false;
    const gid = f.group_id != null ? f.group_id : state.tree.default_group_id;
    return gid === id;
  }
  return true;
}

init();

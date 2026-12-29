# Read World Desktop

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue.svg)](LICENSE)

Windows 桌面 RSS 阅读器，Tauri 2（Rust + WebView2）实现，交互参考主流 RSS 阅读器并适配桌面操作习惯。

## 功能

- 订阅 RSS 2.0 / Atom / RSS 1.0(RDF) 源；输入普通网页地址自动发现订阅链接，并像 OPML 导入一样弹出勾选窗口选择要添加的订阅源
  - 网页中发现多个订阅源时，该网页地址对应一个站点分组（以站点名命名），勾选的子源作为其分组内容显示
- OPML 导入 / 导出（可勾选订阅源；导入支持取消与失败明细）
- 分组管理（新建 / 重命名 / 删除 / 置顶 / 自由拖拽排序；删除分组会一并删除组内订阅源及其文章）
- 订阅源管理（重命名 / 移动分组 / 自由拖拽排序，支持拖到其他订阅源前后或直接拖入分组；输入普通网页地址自动发现订阅源）
- 三栏布局：订阅树（未读/收藏计数）/ 文章列表 / 阅读窗格，栏宽可拖拽调整并记忆
- 文章列表：分页加载更多（最新文章始终在前）、只看未读、搜索、右键菜单（标已读/未读、收藏、复制链接、浏览器打开）
- 全文搜索（SQLite FTS5，覆盖标题、摘要、正文与提取正文；中文 trigram，短查询回退 LIKE）
- 已读 / 未读 / 收藏，全部标为已读，清理已读文章
- 两种阅读视图：
  - **网页**：原生子 WebView 直接加载原文（可滚轮滚动、不受站点拒绝内嵌限制），支持隐藏小浮框、网页深色模式（跟随应用深色主题）、外链交系统浏览器打开
  - **纯净**：正文提取（含图片/链接/代码等），自动补全相对地址并缓存提取结果；外链交系统浏览器打开
- 上一篇 / 下一篇文章快捷键（默认 `Alt+↑` / `Alt+↓`，可在设置中录制）
- 广告拦截（EasyList / EasyList China，Brave adblock 引擎）：规则编译缓存加速启动，盾牌菜单查看/复制已拦截请求、本页暂停恢复
- 自动刷新（Rust 后台定时任务，最小化到托盘时仍生效）+ 新文章托盘通知；刷新失败会在状态栏汇总提示
- 浅色 / 深色主题 + 强调色，阅读字号调节
- 专注阅读（隐藏侧栏与文章列表，阅读区占满窗口；快捷键默认 `Ctrl+L`）
- 关闭时最小化到托盘（可选）、窗口位置/大小记忆、单实例运行（再次启动唤起已有窗口）
- 启动自动恢复上次选中的侧栏节点（全部文章/未读/收藏/订阅源/分组）与上次打开的文章
- 代理支持：全局代理 + 分组/订阅源级代理开关（网页视图与订阅抓取均按配置走代理）
- 快捷键：`Ctrl+B` 显隐侧栏、`Ctrl+L` 专注阅读、`Alt+↑/↓` 上/下一篇文章（以上均可在设置中录制修改）、`Ctrl+F` 搜索、`Esc` 清空搜索 / 关闭弹窗

## 构建与运行

需要 Rust 工具链（stable，本机位于 `D:\Develop\rust`）与 WebView2 Runtime（Windows 11 自带）。

```shell
cd tauri\src-tauri
cargo build --release
# 运行
target\release\readworld.exe
```

### 界面示例

<img src="imgs/ReadWorld界面.png" alt="ReadWorld界面示例">

### GitHub Actions 打包

仓库已配置 `.github/workflows/build.yml`：推送到 `main` 或手动触发（Actions → Build Desktop → Run workflow）会自动构建：

- **Windows x64**：NSIS 安装包与单文件 `readworld.exe`
- **macOS Universal**：同时支持 Intel 与 Apple Silicon 的未签名 `.dmg`

构建产物在对应 workflow 运行的 Artifacts 中下载（保留 90 天）；推送 `v*` 标签时还会自动创建 GitHub Release 并附带 Windows / macOS 安装包。macOS 构建未做签名与公证，首次打开需右键 → 打开。

## 数据存储

Windows 下数据跟随程序目录存放（不占 C 盘 AppData）；macOS 下存放在 `~/Library/Application Support/ReadWorld/`。目录内容：

- 数据库：`data/readworld.db`（SQLite，启用 WAL 与 FTS5 全文索引）
- 设置：`data/settings.json`（原子写入）
- 订阅源图标缓存：`data/icons/`
- WebView2 用户数据：`data/WebView2/`
- 广告拦截规则与编译缓存：`data/adblock/`（规则每 7 天自动尝试更新；`engine.cache` 为规则编译缓存）

可用环境变量 `READWORLD_DATA_DIR` 指定数据目录；`data\` 已加入 `.gitignore`，不进仓库。

## 技术栈

| 依赖 | 用途 |
| --- | --- |
| Tauri 2 + wry（WebView2） | 窗口、原生子 webview 网页视图、托盘 |
| rusqlite（bundled） | 本地文章与订阅源存储、FTS5 全文搜索 |
| feed-rs | RSS / Atom / RDF 解析 |
| scraper / lol_html | 可读性正文提取与 HTML 清洗 |
| adblock（Brave） | EasyList / EasyList China 广告拦截 |
| Noto Sans SC（思源黑体） | 内置界面字体，SIL OFL 1.1（见 `tauri/ui/fonts/OFL.txt`） |

无第三方 UI 库，界面为手写 HTML/CSS（无边框窗口、自绘标题栏、内联 SVG 图标）。

## 目录结构

- `tauri/src-tauri/`：Rust 后端（窗口、数据库、网络、正文提取、广告拦截、OPML）
- `tauri/ui/`：前端（`index.html` / `style.css` / `app.js` 与字体）

## 支持作者

Read World Desktop 由个人业余维护，如果你觉得它好用，欢迎通过微信扫码赞赏支持我继续开发：

<img src="imgs/微信赞赏码.jpg" alt="微信赞赏码" width="360">

## 开源协议

本项目以 [GNU General Public License v3.0](LICENSE) 发布，Copyright (C) 2026 kakaxi。你可以自由使用、修改和分发；分发修改版或衍生作品时，须同样以 GPL-3.0 开源。

内置字体 Noto Sans SC（思源黑体）采用 SIL Open Font License 1.1，授权文本见 [`tauri/ui/fonts/OFL.txt`](tauri/ui/fonts/OFL.txt)。

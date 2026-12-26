# Read World Desktop

Windows 桌面 RSS 阅读器，Tauri 2（Rust + WebView2），交互参考主流移动端 RSS 阅读器，符合桌面端操作习惯。


## 功能

- 订阅 RSS 2.0 / Atom / RSS 1.0(RDF) 源；输入普通网页地址可自动发现订阅链接
- OPML 导入 / 导出
- 分组管理订阅源（新建 / 重命名 / 移动 / 删除）
- 三栏布局：订阅树（未读角标）/ 文章列表 / 阅读窗格，栏宽可拖拽调整并记忆
- 已读 / 未读 / 加星，全部标为已读，清理已读文章
- 全文解析（可读性优化正文提取）与摘要渲染
- 网页视图（原生子 webview）直接阅读原文，与内置文章视图可切换
- 广告拦截（EasyList / EasyList China，Brave adblock 引擎）：盾牌菜单查看/复制已拦截请求、本页暂停恢复
- 搜索文章标题 / 摘要
- 自动刷新（可设间隔）+ 新文章托盘气泡通知
- 浅色 / 深色主题 + 强调色，阅读字号调节
- 关闭时最小化到托盘（可选）、窗口位置 / 大小记忆、单实例运行（再次启动唤起已有窗口）
- 选中文章时自动选中对应订阅源（设置可开关）
- 快捷键：Ctrl+B 显隐侧栏（可在设置中自定义）、Ctrl+F 搜索、Esc 清空搜索

## 构建与运行

需要 Rust 工具链（stable，本机位于 `D:\Develop\rust`）与 WebView2 Runtime（Windows 11 自带）。

```shell
cd tauri\src-tauri
cargo build --release
# 运行
target\release\readworld.exe
```

## 数据存储

数据跟随程序目录存放（不写 C 盘 AppData）：

- 数据库：`<程序目录>\data\readworld.db`（SQLite）
- 设置：`<程序目录>\data\settings.json`
- 订阅源图标缓存：`<程序目录>\data\icons\`
- WebView2 用户数据：`<程序目录>\data\WebView2\`
- 广告拦截规则缓存：`<程序目录>\data\adblock\`（每 7 天自动更新）

可用环境变量 `READWORLD_DATA_DIR` 指定数据目录；`data\` 已加入 `.gitignore`，不进仓库。

## 技术栈

| 依赖 | 用途 |
| --- | --- |
| Tauri 2 + wry（WebView2） | 窗口、原生子 webview 网页视图、托盘 |
| rusqlite（bundled） | 本地文章与订阅源存储 |
| feed-rs | RSS / Atom / RDF 解析 |
| scraper / lol_html | 可读性正文提取与 HTML 清洗 |
| adblock（Brave） | EasyList / EasyList China 广告拦截 |

无第三方 UI 库，界面为手写 HTML/CSS（无边框窗口、自绘标题栏、Segoe 字体图标）。

## 目录结构

- `tauri/`：Tauri 版（Rust 后端 `src-tauri/`，前端 `ui/`）
- `tools/`：本机诊断工具（未提交）
- `backup/wpf/`：旧 版源码与配套工具（停止维护，仅存档）

# 页间 PDF Native Rust Universal MCP Server (`yejian-pdf-mcp` v2.9.0)

零 Node.js 运行时依赖的单二进制原生 Rust **页间 PDF（Yejian PDF）** 通用 MCP 服务与 PDF 工具箱（源码位于 [`crates/yejian-mcp/`](../crates/yejian-mcp) + [`crates/yejian-core/`](../crates/yejian-core)，MIT 开源）：

- **双引擎 PDF 渲染**。自动发现 PDFium，支持 CJK 字体回退、对象级图像框与加密 PDF。缺少 PDFium 时用纯 Rust Hayro 绘制。默认输出 **2× HiDPI 无损 PNG**，内嵌阅读器改用体积更小的无损 WebP，并缓存看过的页面。
- **多种文件格式**。除 PDF 外，还能读取 EPUB、FB2、Word（`.docx`）、Markdown、HTML、图片、SVG 与 CBZ，工具箱可以把它们合并成一份 PDF。TXT、CSV 和代码文件请直接用客户端读取。
- **360 种预设外观 + 智能保图**：完整支持 **24 种阅读背景**（素色/渐变/纹理/氛围，含真高斯虚化 0–16px 与暗度 0%–60%）× **15 种页面纸墨**（含线性光 4096 级 LUT 与 `preserve_images` 智能保图模式、对比度/伽马/锐化微调与页面旋转）。
- **嵌入式 HiDPI MCP App 阅读器**：编译期直接内嵌 [`mcp/ui/reader.html`](ui/reader.html)（`ui://yejian-pdf/reader.html`）与示例 [`mcp/assets/sample-yejian.pdf`](assets/sample-yejian.pdf)，从任意目录启动均可即开即用。
- **三种传输**。本地 `stdio`、Streamable HTTP（`/mcp`）和 Legacy SSE（`/sse` + `/messages`）。提供 17 种客户端配置模板。

---

## 2.8 的文件识别

远程文档可以通过下载响应中的附件名识别。没有扩展名时，页间会尝试使用明确的文档媒体类型。没有扩展名、只标记为 `text/html` 的网页不会自动当作文档导入。内嵌阅读器支持拖入书籍、文稿、图片和漫画，显示文件格式和缺字提示。导入失败时，调用方可以从结构化错误中区分空文档、缺少必要文件、图像尺寸过大等原因。

## 核心能力清单（23 个严格扁平 Schema Tools · 9 个 Resources · 3 个 Prompts）

### A. 9 个核心工具
1. `yejian_list_themes`：列出全部 24 种阅读背景与 15 种页面纸墨（360 种搭配）及场景推荐。
2. `yejian_get_product_info`：获取产品信息、快捷键、v1.1.0 下载链接与 SHA-256 校验值，支持校验本地文件 SHA-256。
3. `yejian_pdf_info`：本地解析 PDF，返回页数、当前活跃引擎（`pdfium`/`hayro-fallback`）、元数据、首页尺寸、目录数 `outlineCount`、书签目录及本机阅读记忆。
4. `yejian_read_pages`：提取指定页码范围文本，可选同步更新阅读进度记忆。
5. `yejian_search_pdf`：全文检索，升级支持 `case_sensitive` 大小写与 `regex` 正则匹配，返回上下文与页内高亮坐标。
6. `yejian_render_page`：默认输出 **2× HiDPI 无损 PNG**（无 2000px 限制），支持 `dpr`/`scale_factor`/`dpi`、`preserve_images`（默认 `true`）、`contrast`、`gamma`、`sharpen`、`rotation`（0/90/180/270）以及真实高斯虚化与暗度。
7. `yejian_render_thumbnails`：生成高清无损逐页缩略图网格（最多 16 页，支持 `dpr` 与 `preserve_images`）。
8. `yejian_reading_memory`：增删查改本机 `reading-memory.json`（完全兼容 v1.1.0 `fileName::fileSize` 格式）与默认偏好。
9. `yejian_export_reader_html`：导出零外链 2× Retina 无损 PNG 离线单文件交互 HTML5 阅读页（内置智能保图、24 背景、15 纸墨、目录、搜索与书签）。

### B. 4 个新增模型可见强力工具（v2.0 Rust 新增）
10. `yejian_get_outline`：提取 PDF 完整层次化目录树（TOC/Bookmarks）与扁平页码映射。
11. `yejian_bookmarks_notes`：管理本机 `annotations.json` 书签、6 色文本高亮与页面笔记，支持一键导出结构化 Markdown（`action`: `list|add_bookmark|remove_bookmark|add_highlight|add_note|delete_note|export_markdown`）。
12. `yejian_pdf_toolkit`：基于 `lopdf` 的原生高速 PDF 工具箱（`action`: `inspect|extract|split|merge|rotate`，支持目录白名单安全校验）。
13. `yejian_reading_stats`：本地阅读时长、阅读速度、最近书籍与会话记录统计（`action`: `summary|recent|book|record_session`）。

### C. MCP App 交互阅读器入口与 9 个 App-Only 工具
- **模型可见入口**：`yejian_open_reader`（绑定 `ui://yejian-pdf/reader.html`，注册 Antigravity `aux_pane` 与 `global` 侧边栏入口）。
- **App-Only 工具（`_meta.ui.visibility = ["app"]`）**：`yejian_app_bootstrap`、`yejian_app_open_pdf`（兼容别名 `yejian_app_open_document`）、`yejian_app_render_page`、`yejian_app_thumbnails`（兼容别名 `yejian_app_render_thumbnails`）、`yejian_app_search`、`yejian_app_save_state`（兼容别名 `yejian_app_save_memory`）、`yejian_app_get_outline`、`yejian_app_bookmarks_notes`、`yejian_app_read_pages`。

### D. 9 个 Resources & 3 个 Prompts
- **Resources**：`yejian://docs/readme`、`yejian://docs/features`、`yejian://docs/install`、`yejian://docs/video-script`、`yejian://releases/checksums`、`yejian://presets/backgrounds`、`yejian://presets/paper-inks`、`yejian://memory/state`、`ui://yejian-pdf/reader.html`（`text/html;profile=mcp-app`）。
- **Prompts**：`yejian_start_reading`、`yejian_recommend_appearance`、`yejian_verify_download`。

---

## 快速上手

### 1. 构建原生二进制（零 Node.js）

```bash
# 在仓库根目录构建（可选先执行 ./scripts/fetch-pdfium.sh 下载匹配平台的 libpdfium）
cargo build --locked --release -p yejian-mcp

# 运行全链路健康体检（检查 PDF 引擎、内置示例高清渲染、嵌入式 UI、存储目录与安全策略）
./target/release/yejian-pdf-mcp doctor
```

### 2. 打印 17 种客户端配置

```bash
yejian-pdf-mcp print-config antigravity
yejian-pdf-mcp print-config cursor
yejian-pdf-mcp print-config cherry-studio
yejian-pdf-mcp print-config dify
yejian-pdf-mcp print-config all
```

完整平台模板见：[平台适配指南 (中文)](configs/PLATFORMS.zh-CN.md) · [Platform Guide (EN)](configs/PLATFORMS.en.md)

### 3. 启动 `stdio` 或双协议 `Streamable HTTP + Legacy SSE`

```bash
# 本地 stdio（stdout 纯净 JSON-RPC，所有日志仅写 stderr）
yejian-pdf-mcp --transport stdio

# 远程双协议 HTTP 服务（同端口同时提供 /mcp 与 /sse）
yejian-pdf-mcp --transport http --host 127.0.0.1 --port 3333 --api-key YOUR_SECRET_TOKEN
```

支持 MCP Apps 的客户端可使用 `yejian_open_reader`。也可以把 `mcp/ui/reader.html` 用本地静态 HTTP 服务打开，并在阅读器的连接设置中输入 MCP 地址与该服务的 API key。`/reader` 不允许被其他网页嵌入。网址里的 `?mcp=` 指向别的来源时，需要手动点「连接」确认。浏览器默认允许环回地址来源，其他页面来源可通过 `YEJIAN_MCP_ALLOWED_ORIGINS` 加入。

### 4. 原生 CLI PDF 工具箱

```bash
yejian-pdf-mcp toolkit inspect paper.pdf
yejian-pdf-mcp toolkit extract paper.pdf -o excerpt.pdf -p "1-3,5"
yejian-pdf-mcp toolkit split paper.pdf --output-dir ./pages --mode single
yejian-pdf-mcp toolkit merge -o merged.pdf a.pdf b.pdf
yejian-pdf-mcp toolkit rotate paper.pdf -o rotated.pdf -d 90
yejian-pdf-mcp toolkit render paper.pdf -o page1.png --page 1 --dpr 2.0 --background starry_sky --paper-ink night
yejian-pdf-mcp toolkit search paper.pdf "Transformer|Attention" --regex
yejian-pdf-mcp toolkit verify-sha256 Yejian-PDF-1.1.0-mac-universal.dmg
```

### 5. Docker 一键部署

```bash
cd mcp
YEJIAN_MCP_API_KEY=your-secret docker compose up -d --build
# 可选启用 PDFium 引擎：INSTALL_PDFIUM=true YEJIAN_MCP_API_KEY=your-secret docker compose up -d --build
```

Compose 默认将端口映射到本机环回地址，需提供 API key。本地 PDF 放在 `mcp/pdfs/`，容器内路径为 `/data/pdfs/`。`server.json` 保存 Registry 元数据，镜像和远程 URL 可在正式分发时填写。

启用 `INSTALL_PDFIUM=true` 构建镜像时，`mcp/Dockerfile` 会使用内置的 SHA-256 校验值（`PDFIUM_SHA256_AMD64` / `PDFIUM_SHA256_ARM64`）验证默认版本 `PDFIUM_RELEASE=chromium/8193` 的归档后再解压 `libpdfium.so`。若通过 `--build-arg PDFIUM_RELEASE=...` 覆盖 PDFium 版本，必须同时传入对应架构的 `PDFIUM_SHA256_AMD64` 或 `PDFIUM_SHA256_ARM64` 构建参数，否则校验会中止构建。

---

## 安全与环境变量

| 变量名 | 默认值 | 说明 |
| --- | --- | --- |
| `YEJIAN_MCP_TRANSPORT` | `stdio` | `stdio` 或 `http` |
| `YEJIAN_MCP_HTTP_MODE` | `auto` | `auto` / `stateful` / `stateless` |
| `YEJIAN_MCP_HOST` | `127.0.0.1` | HTTP 监听地址 |
| `YEJIAN_MCP_PORT` | `3333` | HTTP 监听端口 |
| `YEJIAN_MCP_API_KEY` | 无 | 配置后恒定时间校验 `Bearer`、`X-API-Key` 或 `?api_key=` |
| `YEJIAN_MCP_ALLOWED_ORIGINS` | 无额外来源 | 逗号分隔的浏览器来源，如 `https://reader.example.com` |
| `YEJIAN_ALLOWED_DIRS` | 无 | 可选符号链接安全目录白名单（POSIX `:`/`,`，Windows `;`/`,`） |
| `YEJIAN_ALLOW_REMOTE_URL` | `true` | 是否允许拉取受支持的公开 `http/https` 文档（内置 IPv4/IPv6/DNS/5跳重定向 SSRF 拦截） |
| `YEJIAN_ALLOW_PRIVATE_URLS` | `false` | 仅在受信任内网设为 `true` |
| `YEJIAN_DATA_DIR` | 系统应用数据目录 | `reading-memory.json`、`annotations.json`、`reading-stats.json` 存储目录 |
| `YEJIAN_MAX_PDF_BYTES` | `52428800` (50 MiB) | 单份 PDF 允许读取的最大字节数 |
| `YEJIAN_PDFIUM_LIB_DIR` | 自动发现 | 可选指定 `libpdfium` 所在目录（缺失时自动无缝回退纯 Rust `hayro`） |
| `YEJIAN_APP_HTML` | 编译期内嵌 | 可选覆盖运行时 `ui://yejian-pdf/reader.html` 路径 |

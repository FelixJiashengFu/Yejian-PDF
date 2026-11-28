# 页间 PDF Universal MCP Server (`yejian-pdf-mcp`)

面向几乎所有主流中美 AI 客户端与云端 Agent 平台的 **页间 PDF（Yejian PDF）** 通用 MCP 服务：将页间 PDF 的核心阅读理念（本地 PDF.js 解析、24 种阅读背景 × 15 种纸墨 = 360 种预设搭配 + 自定义配色、逐页缩略图目录、本机阅读位置记忆、交互式离线预览与 v1.1.0 安装包校验）无缝接入 AI 对话与工作流。

> **关于协议与开源许可说明**：页间 PDF 桌面端（Windows / macOS 安装包）源码未在公开仓库提供；本 `mcp/` 目录下的 MCP 服务端为独立实现的协议适配层，依据 [MIT License](LICENSE) 开源。

## 核心能力与工具清单（9 个 Tools · 8 个 Resources · 3 个 Prompts）

### Tools
1. `yejian_list_themes`：列出全部 **24 种阅读背景**（素色/渐变/纹理/氛围四组）与 **15 种页面纸墨**（360 种预设搭配），并支持按场景推荐组合。
2. `yejian_get_product_info`：获取页间 PDF v1.1.0 产品特性、Windows/Mac 下载地址、精确文件大小、SHA-256 校验值、快捷键与功能边界，支持直接校验本地安装包 SHA-256。
3. `yejian_pdf_info`：本地通过 PDF.js 解析 PDF，返回页数、文档元数据、首页尺寸、书签目录及已保存的本机阅读记忆（支持 `file_path`、`pdf_url`、`pdf_base64` 或内置示例 `use_sample: true`；加密 PDF 提示输入密码，不绕过保护）。
4. `yejian_read_pages`：按行序提取指定页码范围文本，可选同步更新本机阅读页码记忆。
5. `yejian_search_pdf`：本地检索 PDF 关键词并返回命中页码与上下文片段。
6. `yejian_render_page`：使用任意页间阅读背景（或 `none`）+ 纸墨配色（支持英文 ID 或中文名如 `"星空"`、`"羊皮纸"`，也支持 `"custom"` 自定义十六进制颜色）、50%–250% 缩放、背景暗度（0%–60%）与虚化（0–16px）渲染单页为 PNG/JPEG/WebP。
7. `yejian_render_thumbnails`：生成类似页间 `T` 快捷键的逐页缩略图目录网格（单次最多 16 页）。
8. `yejian_reading_memory`：增删查改本机阅读记忆（按 `fileName::fileSize` 识别）与默认外观偏好。
9. `yejian_export_reader_html`：导出零外链、完全离线可交互的单文件 HTML 阅读预览（自带 `B` 外观面板、24 背景 & 15 纸墨实时切换、`F` 全屏与缩放控制）。

### Resources & Prompts
- **Resources**：`yejian://docs/readme`、`yejian://docs/features`、`yejian://docs/install`、`yejian://docs/video-script`、`yejian://releases/checksums`、`yejian://presets/backgrounds`、`yejian://presets/paper-inks`、`yejian://memory/state`
- **Prompts**：`yejian_start_reading`、`yejian_recommend_appearance`、`yejian_verify_download`

## 快速上手

### 1. 安装与构建（Node.js >= 20.19.0）

```bash
cd mcp
npm install
npm run generate:sample
npm run build
node dist/cli.js doctor
```

### 2. 生成你的平台配置

```bash
# 查看 Claude Desktop / Cursor / Cherry Studio / Trae / Dify / Coze 等现成配置
node dist/cli.js print-config cursor
node dist/cli.js print-config cherry-studio
node dist/cli.js print-config dify
```

完整中美平台接入说明见：[平台适配指南 (中文)](configs/PLATFORMS.zh-CN.md) · [Platform Guide (EN)](configs/PLATFORMS.en.md)

### 3. 启动本地 `stdio` 或远程 `Streamable HTTP + Legacy SSE`

```bash
# 本地 stdio（供桌面端与 IDE 拉起）
node dist/cli.js --transport stdio

# 远程双协议 HTTP 服务（同端口支持 /mcp 与 /sse）
node dist/cli.js --transport http --host 127.0.0.1 --port 3333 --api-key YOUR_SECRET_TOKEN
```

健康检查与发现端点：
- `GET /health`
- `GET /.well-known/mcp.json`
- `POST|GET|DELETE /mcp`（Streamable HTTP，自动兼容 `Accept: application/json` 与无状态调用）
- `GET /sse` & `POST /messages`（Legacy SSE）

### 4. Docker 一键部署

```bash
YEJIAN_MCP_API_KEY=your-secret docker compose up -d --build
```

## 安全与环境变量

| 变量名 | 默认值 | 说明 |
| --- | --- | --- |
| `YEJIAN_MCP_TRANSPORT` | `stdio` | `stdio` 或 `http` |
| `YEJIAN_MCP_HTTP_MODE` | `auto` | `auto` / `stateful` / `stateless` |
| `YEJIAN_MCP_HOST` | `127.0.0.1` | HTTP 监听地址 |
| `YEJIAN_MCP_PORT` | `3333` | HTTP 监听端口 |
| `YEJIAN_MCP_API_KEY` | 无 | 配置后校验 `Bearer`、`X-API-Key` 或 `?api_key=` |
| `YEJIAN_ALLOWED_DIRS` | 无 | 可选本地目录白名单（逗号或分号分隔），限制可读取/保存的本地路径 |
| `YEJIAN_ALLOW_REMOTE_URL` | `true` | 是否允许拉取公开 `http/https` PDF（默认内置 SSRF 私网/回环/元数据 IP 拦截） |
| `YEJIAN_ALLOW_PRIVATE_URLS` | `false` | 仅在内网信任环境设为 `true` |
| `YEJIAN_DATA_DIR` | 系统应用数据目录 | 本机阅读记忆 `reading-memory.json` 存储路径 |
| `YEJIAN_MAX_PDF_BYTES` | `52428800` (50 MiB) | 单个 PDF 允许读取的最大字节数 |

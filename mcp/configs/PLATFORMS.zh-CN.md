# 主流中美 AI 平台接入指南（Yejian PDF Native Rust MCP v2.0）

`yejian-pdf-mcp` 现已升级为**零 Node.js 依赖的单二进制原生 Rust MCP 服务**（自动加载 PDFium 主引擎 + 纯 Rust Hayro 回退引擎 + 嵌入式 HiDPI 交互阅读器 `ui://yejian-pdf/reader.html` + 内置示例 PDF），开箱即用兼容主流中美桌面端、AI IDE 与云端 Agent 平台：

- **本地桌面 / IDE**：标准 `stdio`（零端口占用、`stdout` 严格隔离为纯 JSON-RPC 2.0，日志全部输出至 `stderr`）
- **远程 / 云端 Agent**：同端口双协议 **Streamable HTTP**（`/mcp`，支持 `auto/stateful/stateless` 会话管理与 `Accept` 头自动补全）+ **Legacy SSE**（`/sse` + `/messages`）
- **模型 Schema 严格扁平化**：全部 23 个工具参数仅使用顶层基础类型（`string`/`number`/`integer`/`boolean`），无 `$ref` / `anyOf` / `oneOf` / `allOf` / `nullable` / 嵌套对象或数组，可作为支持 MCP 工具的客户端配置模板。

> 小提示：执行 `yejian-pdf-mcp print-config <平台名>` 或 `yejian-pdf-mcp print-config all` 可直接输出包含你本机绝对路径的现成配置！

## 一、美国 / 海外主流平台兼容矩阵

| 平台 / 客户端 | 接入协议 | 配置模板 | 说明 |
| --- | --- | --- | --- |
| Antigravity | `stdio` + MCP App UI | [antigravity.mcp.json](antigravity.mcp.json) | 支持侧边栏 `global` 与分屏 `aux_pane` 高清阅读器 |
| Claude Desktop | `stdio` | [claude-desktop.json](claude-desktop.json) | 写入 `claude_desktop_config.json` |
| Claude Code | `stdio` | [claude-code.sh](claude-code.sh) | 执行 `claude mcp add yejian-pdf -- /path/to/yejian-pdf-mcp` |
| Cursor | `stdio` / `HTTP` | [cursor.mcp.json](cursor.mcp.json) | 写入 `~/.cursor/mcp.json` 或项目 `.cursor/mcp.json` |
| VS Code (Copilot) | `stdio` | [vscode.mcp.json](vscode.mcp.json) | 写入工作区 `.vscode/mcp.json` |
| Windsurf | `stdio` | [windsurf.mcp.json](windsurf.mcp.json) | 写入 `~/.codeium/windsurf/mcp_config.json` |
| Cline / Roo Code | `stdio` | [cline-roo.json](cline-roo.json) | 粘贴到 MCP Settings JSON |
| Gemini CLI | `stdio` / `HTTP` | [gemini-cli.json](gemini-cli.json) | 使用扁平工具 JSON Schema |
| OpenAI Codex CLI | `stdio` | [codex.config.toml](codex.config.toml) | 写入 `~/.codex/config.toml` |
| ChatGPT / OpenAI API | `Streamable HTTP` | [chatgpt-openai-remote.md](chatgpt-openai-remote.md) | 需公网 HTTPS `/mcp` 端点 + Bearer Token |
| Zed | `stdio` | [zed.settings.json](zed.settings.json) | 写入 Zed `settings.json` 的 `context_servers` |

## 二、中国主流平台兼容矩阵

| 平台 / 客户端 | 接入协议 | 配置模板 | 说明 |
| --- | --- | --- | --- |
| Cherry Studio | `stdio` / `Streamable HTTP` / `SSE` | [cherry-studio.json](cherry-studio.json) | 支持导入 JSON 或图形界面填写 |
| Trae（字节跳动） | `stdio` / `SSE` | [trae.mcp.json](trae.mcp.json) | AI 面板 -> MCP -> 手动添加 |
| 通义灵码 / Qoder（阿里） | `stdio` / `SSE` | [lingma-qoder.json](lingma-qoder.json) | MCP 服务配置文件或客户端市场添加 |
| 文心快码 Comate（百度） | `stdio` / `SSE` | [comate-codebuddy.json](comate-codebuddy.json) | MCP 工具管理中导入 JSON |
| CodeBuddy（腾讯） | `stdio` / `SSE` | [comate-codebuddy.json](comate-codebuddy.json) | MCP 配置 JSON 导入 |
| LobeChat / Chatbox / 5ire | `stdio` / `HTTP` / `SSE` | [cherry-studio.json](cherry-studio.json) | 本地桌面版支持 `stdio`，网页版支持 `/mcp` 或 `/sse` |
| 扣子 Coze / 火山方舟（字节） | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 添加自定义 MCP 插件，支持 Bearer / X-API-Key |
| Dify / FastGPT | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 支持标准 `/mcp` 或传统 `/sse` |
| 阿里百炼 / 魔搭 ModelScope / 腾讯元器 / 百度千帆 | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 兼容无状态 JSON 响应与 `?api_key=` 鉴权 |

## 三、远程 HTTP / SSE 一键部署与反向代理注意事项

1. 启动服务：

```bash
yejian-pdf-mcp --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN
```

2. 若通过 Nginx 反代 `/sse` 与 `/mcp`，建议关闭响应缓冲以确保 SSE 实时推送：

```nginx
location / {
    proxy_pass http://127.0.0.1:3333;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_cache off;
    chunked_transfer_encoding on;
}
```

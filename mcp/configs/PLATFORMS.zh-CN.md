# 主流中美 AI 平台接入指南（Yejian PDF MCP）

`yejian-pdf-mcp` 为海外与国内主流桌面客户端、AI IDE 及云端智能体平台提供开箱即用的兼容支持：

- **本地桌面 / IDE**：标准 `stdio`（零端口占用、`stdout` 严格隔离为纯 JSON-RPC）
- **远程 / 云端 Agent**：同端口双协议 **Streamable HTTP**（`/mcp`，支持 `auto` 有状态/无状态自动降级与 `Accept` 头自动补全）+ **Legacy SSE**（`/sse` + `/messages`）
- **模型 Schema 严格扁平化**：所有 9 个工具的参数均使用顶层基础类型，无 `$ref` / `anyOf` / `oneOf` / `.nullable()`，兼容 Claude、GPT/Codex、Gemini、Qwen、DeepSeek、Doubao、GLM、Ernie、Hunyuan 等主流大模型函数调用校验。

> 小提示：在本地 `mcp/` 目录执行 `node dist/cli.js print-config <平台名>` 可直接打印包含你本机绝对路径的现成配置！

## 一、美国 / 海外主流平台兼容矩阵

| 平台 / 客户端 | 接入协议 | 配置模板 | 说明 |
| --- | --- | --- | --- |
| Claude Desktop | `stdio` | [claude-desktop.json](claude-desktop.json) | 写入 `claude_desktop_config.json` |
| Claude Code | `stdio` | [claude-code.sh](claude-code.sh) | 执行 `claude mcp add ...` |
| Cursor | `stdio` / `HTTP` | [cursor.mcp.json](cursor.mcp.json) | 写入 `~/.cursor/mcp.json` 或项目 `.cursor/mcp.json` |
| VS Code (Copilot) | `stdio` | [vscode.mcp.json](vscode.mcp.json) | 写入工作区 `.vscode/mcp.json` |
| Windsurf | `stdio` | [windsurf.mcp.json](windsurf.mcp.json) | 写入 `~/.codeium/windsurf/mcp_config.json` |
| Cline / Roo Code | `stdio` | [cline-roo.json](cline-roo.json) | 粘贴到 MCP Settings JSON |
| Gemini CLI / Antigravity | `stdio` / `HTTP` | [gemini-cli.json](gemini-cli.json) | 支持纯扁平 Gemini JSON Schema |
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
| 阿里百炼 / 魔搭 ModelScope | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 部署 Docker/Node 服务并配置公网 HTTPS 域名 |
| 扣子 Coze / 火山方舟（字节） | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 添加自定义 MCP 插件，支持 Bearer / X-API-Key |
| Dify / FastGPT | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 支持标准 `/mcp` 或传统 `/sse` |
| 腾讯元器 / 百度千帆 / 智谱 | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) | 兼容无状态 JSON 响应与 `?api_key=` 鉴权 |

## 三、远程 HTTP / SSE 一键部署与反向代理注意事项

1. 启动服务：

```bash
node dist/cli.js --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN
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

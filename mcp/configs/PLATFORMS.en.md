# Platform Integration Guide (US & Chinese AI Platforms) — Rust v2.0

`yejian-pdf-mcp` is a **single-binary native Rust MCP server** (zero Node.js required) supporting **stdio**, **Streamable HTTP** (`/mcp`, auto stateful/stateless + `Accept` normalization), and **Legacy SSE** (`/sse` + `/messages`) on the same port.

All 23 tool schemas strictly use flat top-level primitives (`string`, `number`, `integer`, `boolean` — zero `$ref`, `anyOf`, `oneOf`, `allOf`, `nullable`, arrays, or nested objects) so Claude, OpenAI/Codex, Gemini, Qwen, DeepSeek, Doubao, GLM, Ernie, and Hunyuan parse them cleanly.

Run `yejian-pdf-mcp print-config <platform>` (or `yejian-pdf-mcp print-config all`) to output ready-to-paste snippets with your local binary path.

## US / Global Platforms

| Platform | Transport | Template |
| --- | --- | --- |
| Antigravity | `stdio` + Embedded MCP App UI | [antigravity.mcp.json](antigravity.mcp.json) |
| Claude Desktop | `stdio` | [claude-desktop.json](claude-desktop.json) |
| Claude Code | `stdio` | [claude-code.sh](claude-code.sh) |
| Cursor | `stdio` / `HTTP` | [cursor.mcp.json](cursor.mcp.json) |
| VS Code (Copilot) | `stdio` | [vscode.mcp.json](vscode.mcp.json) |
| Windsurf | `stdio` | [windsurf.mcp.json](windsurf.mcp.json) |
| Cline / Roo Code | `stdio` | [cline-roo.json](cline-roo.json) |
| Gemini CLI | `stdio` / `HTTP` | [gemini-cli.json](gemini-cli.json) |
| OpenAI Codex CLI | `stdio` | [codex.config.toml](codex.config.toml) |
| ChatGPT / OpenAI API | `Streamable HTTP` | [chatgpt-openai-remote.md](chatgpt-openai-remote.md) |
| Zed | `stdio` | [zed.settings.json](zed.settings.json) |

## Chinese Platforms

| Platform | Transport | Template |
| --- | --- | --- |
| Cherry Studio | `stdio` / `HTTP` / `SSE` | [cherry-studio.json](cherry-studio.json) |
| Trae | `stdio` / `SSE` | [trae.mcp.json](trae.mcp.json) |
| Lingma / Qoder | `stdio` / `SSE` | [lingma-qoder.json](lingma-qoder.json) |
| Comate / CodeBuddy | `stdio` / `SSE` | [comate-codebuddy.json](comate-codebuddy.json) |
| Dify / Coze / FastGPT / Bailian / ModelScope / Yuanqi / Volcengine / Qianfan | `Streamable HTTP` / `SSE` | [chinese-cloud-platforms.md](chinese-cloud-platforms.md) |

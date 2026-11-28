# Platform Integration Guide (US & Chinese AI Platforms)

`yejian-pdf-mcp` supports **stdio** (local clients & IDEs), **Streamable HTTP** (`/mcp`, auto stateful/stateless + `Accept` header normalization), and **Legacy SSE** (`/sse` + `/messages`) on the same port.

All 9 tool schemas strictly use flat top-level primitives (no `$ref`, `anyOf`, `oneOf`, `allOf`, or `.nullable()`) so Gemini, Claude, OpenAI/Codex, Qwen, DeepSeek, Doubao, and GLM parse them cleanly.

Run `node dist/cli.js print-config <platform>` to output a ready-to-paste snippet with your local absolute path.

## US / Global Platforms

| Platform | Transport | Template |
| --- | --- | --- |
| Claude Desktop | `stdio` | [claude-desktop.json](claude-desktop.json) |
| Claude Code | `stdio` | [claude-code.sh](claude-code.sh) |
| Cursor | `stdio` / `HTTP` | [cursor.mcp.json](cursor.mcp.json) |
| VS Code (Copilot) | `stdio` | [vscode.mcp.json](vscode.mcp.json) |
| Windsurf | `stdio` | [windsurf.mcp.json](windsurf.mcp.json) |
| Cline / Roo Code | `stdio` | [cline-roo.json](cline-roo.json) |
| Gemini CLI / Antigravity | `stdio` / `HTTP` | [gemini-cli.json](gemini-cli.json) |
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

# 国内云端 Agent 平台统一接入说明（Dify / 扣子 Coze / FastGPT / 阿里百炼 / 魔搭 / 腾讯元器 / 火山方舟 / 百度千帆 / 智谱）

国内云端智能体平台通常要求**公网 HTTPS** 接入，并分别支持新版 **Streamable HTTP** 或传统 **SSE** 协议。原生 Rust 单二进制 `yejian-pdf-mcp`（零 Node.js 依赖）在同一端口同时提供双协议入口，且自动兼容只发送 `Accept: application/json` 或 `*/*` 的网关：

1. 启动服务：

```bash
yejian-pdf-mcp --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN
```

2. 通过反向代理（Nginx / Caddy / 宝塔 / 云负载均衡）暴露 HTTPS（注意为 `/sse` 关闭缓冲 `proxy_buffering off;`）：

- **Streamable HTTP 入口（推荐新版平台使用）**：`https://your-domain.example.com/mcp`
- **Legacy SSE 入口（兼容传统 SSE 平台）**：`https://your-domain.example.com/sse`（消息回调自动指向 `/messages?sessionId=...`）
- **鉴权方式（任选其一，恒定时间比对）**：
  - 请求头 `Authorization: Bearer YOUR_SECRET_TOKEN`
  - 请求头 `X-API-Key: YOUR_SECRET_TOKEN`
  - URL 查询参数 `?api_key=YOUR_SECRET_TOKEN`（适合不支持自定义 Header 的早期 SSE 表单）
- **探活与发现地址**：
  - `GET https://your-domain.example.com/health`
  - `GET https://your-domain.example.com/.well-known/mcp.json`

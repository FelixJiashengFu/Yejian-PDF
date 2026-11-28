# Connecting ChatGPT / OpenAI Responses API / Remote MCP Clients

1. Start the HTTP server on a public HTTPS endpoint (behind Nginx, Caddy, Cloudflare Tunnel, or Docker):

```bash
node dist/cli.js --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN
```

2. Use the Streamable HTTP endpoint:

- **Server URL**: `https://your-domain.example.com/mcp`
- **Authentication**: `Authorization: Bearer YOUR_SECRET_TOKEN` (or `X-API-Key: YOUR_SECRET_TOKEN`)
- **Health check**: `GET https://your-domain.example.com/health`

## OpenAI Responses API Example

```json
{
  "type": "mcp",
  "server_label": "yejian_pdf",
  "server_url": "https://your-domain.example.com/mcp",
  "headers": {
    "Authorization": "Bearer YOUR_SECRET_TOKEN"
  },
  "require_approval": "never"
}
```

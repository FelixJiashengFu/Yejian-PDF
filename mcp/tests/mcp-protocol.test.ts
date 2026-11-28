import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { SSEClientTransport } from '@modelcontextprotocol/sdk/client/sse.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import { afterEach, describe, expect, it } from 'vitest';
import { loadConfig } from '../src/config.js';
import { startHttpServer, type RunningHttpServer } from '../src/http-server.js';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const mcpRoot = path.resolve(__dirname, '..');
const cliDistPath = path.join(mcpRoot, 'dist', 'cli.js');

describe('End-to-end MCP transports (stdio, Streamable HTTP, Legacy SSE)', () => {
  const closers: Array<() => Promise<void>> = [];

  afterEach(async () => {
    while (closers.length > 0) {
      const fn = closers.pop()!;
      await fn().catch(() => undefined);
    }
  });

  it('works cleanly over stdio without stdout contamination', async () => {
    const tempDir = await fs.mkdtemp(path.join(os.tmpdir(), 'yejian-stdio-'));
    closers.push(() => fs.rm(tempDir, { recursive: true, force: true }));

    const transport = new StdioClientTransport({
      command: process.execPath,
      args: [cliDistPath, '--transport', 'stdio', '--data-dir', tempDir],
    });
    const client = new Client({ name: 'stdio-tester', version: '1.0.0' });
    await client.connect(transport);
    closers.push(() => client.close());

    const { tools } = await client.listTools();
    expect(tools).toHaveLength(16);

    const themesRes = await client.callTool({
      name: 'yejian_list_themes',
      arguments: { group: 'atmosphere' },
    });
    const themesText = (themesRes.content[0] as { text: string }).text;
    expect(JSON.parse(themesText).backgrounds).toHaveLength(6);

    const renderRes = await client.callTool({
      name: 'yejian_render_page',
      arguments: {
        use_sample: true,
        page: 1,
        zoom: 70,
        background: '星空',
        paper_ink: '羊皮纸',
        save_progress: true,
      },
    });
    expect(renderRes.content).toHaveLength(2);
    expect(renderRes.content[1].type).toBe('image');

    const memRes = await client.callTool({
      name: 'yejian_reading_memory',
      arguments: { action: 'list' },
    });
    const memJson = JSON.parse((memRes.content[0] as { text: string }).text);
    expect(memJson.documents).toHaveLength(1);
    expect(memJson.documents[0].paperInk).toBe('parchment');
  }, 25_000);

  it('serves Streamable HTTP (stateful, stateless, strict Accept normalization, CORS & Auth) and Legacy SSE', async () => {
    const tempDir = await fs.mkdtemp(path.join(os.tmpdir(), 'yejian-http-'));
    closers.push(() => fs.rm(tempDir, { recursive: true, force: true }));

    const config = {
      ...loadConfig(['--transport', 'http', '--host', '127.0.0.1', '--port', '0']),
      apiKey: 'test-secret-token',
      dataDir: tempDir,
    };

    const running: RunningHttpServer = await startHttpServer(config);
    closers.push(() => running.close());

    // 1. Health endpoint works without auth
    const healthResp = await fetch(`${running.url}/health`);
    expect(healthResp.status).toBe(200);
    const healthJson = (await healthResp.json()) as { status: string; transports: string[] };
    expect(healthJson.status).toBe('ok');
    expect(healthJson.transports).toEqual(['streamable-http', 'sse']);

    // 2. CORS preflight
    const corsResp = await fetch(`${running.url}/mcp`, { method: 'OPTIONS' });
    expect(corsResp.status).toBe(204);
    expect(corsResp.headers.get('access-control-expose-headers')).toContain('Mcp-Session-Id');

    // 3. Unauthorized check on /mcp
    const unauthResp = await fetch(`${running.url}/mcp`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} }),
    });
    expect(unauthResp.status).toBe(401);

    // 4. Raw proxy/Chinese platform simulation: POST /mcp with ONLY Accept: application/json (stateless, no sessionId)
    const rawToolsResp = await fetch(`${running.url}/mcp`, {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
        'X-API-Key': 'test-secret-token',
      },
      body: JSON.stringify({
        jsonrpc: '2.0',
        id: 42,
        method: 'tools/list',
        params: {},
      }),
    });
    expect(rawToolsResp.status).toBe(200);
    const rawToolsJson = (await rawToolsResp.json()) as {
      result: { tools: Array<{ name: string }> };
    };
    expect(rawToolsJson.result.tools).toHaveLength(16);

    // 5. Official StreamableHTTPClientTransport (stateful session)
    const streamClient = new Client({ name: 'streamable-tester', version: '1.0.0' });
    const streamTransport = new StreamableHTTPClientTransport(new URL(`${running.url}/mcp`), {
      requestInit: {
        headers: {
          Authorization: 'Bearer test-secret-token',
        },
      },
    });
    await streamClient.connect(streamTransport);
    closers.push(() => streamClient.close());

    const readRes = await streamClient.callTool({
      name: 'yejian_read_pages',
      arguments: { use_sample: true, start_page: 2, end_page: 2 },
    });
    expect((readRes.content[0] as { text: string }).text).toContain('Keyboard Shortcuts');

    // 6. Official Legacy SSEClientTransport (/sse + /messages with ?api_key= query-param-only auth)
    const sseClient = new Client({ name: 'sse-tester', version: '1.0.0' });
    const sseTransport = new SSEClientTransport(
      new URL(`${running.url}/sse?api_key=test-secret-token`)
    );
    await sseClient.connect(sseTransport);
    closers.push(() => sseClient.close());

    const productRes = await sseClient.callTool({
      name: 'yejian_get_product_info',
      arguments: { section: 'downloads' },
    });
    const productJson = JSON.parse((productRes.content[0] as { text: string }).text);
    expect(productJson.version).toBe('1.1.0');
    expect(productJson.downloads).toHaveLength(5);
  }, 25_000);
});

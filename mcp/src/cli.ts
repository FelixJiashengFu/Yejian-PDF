#!/usr/bin/env node
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { loadConfig } from './config.js';
import { YEJIAN_VERSION } from './data/product-info.js';
import { startHttpServer } from './http-server.js';
import { getPdfInfo } from './pdf/engine.js';
import { loadPdfSource } from './pdf/loader.js';
import { renderPdfPage } from './pdf/renderer.js';
import { createYejianMcpServer } from './server.js';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const cliEntryPath = path.resolve(__dirname, 'cli.js');

function redirectStdoutLogsToStderr(): void {
  const toStderr = (...args: unknown[]) => {
    process.stderr.write(
      args.map((a) => (typeof a === 'string' ? a : JSON.stringify(a))).join(' ') + '\n'
    );
  };
  console.log = toStderr;
  console.info = toStderr;
  console.debug = toStderr;
  console.warn = toStderr;
}

function printHelp(): void {
  process.stdout.write(`Yejian PDF Universal MCP Server (yejian-pdf-mcp v${YEJIAN_VERSION})

Usage:
  yejian-pdf-mcp [options]
  yejian-pdf-mcp print-config <platform>
  yejian-pdf-mcp doctor

Options:
  --transport <stdio|http>        Transport mode (default: stdio)
  --stdio                         Shortcut for --transport stdio
  --http                          Shortcut for --transport http
  --http-mode <auto|stateful|stateless>  Streamable HTTP session mode (default: auto)
  --host <ip>                     HTTP bind host (default: 127.0.0.1)
  --port <port>                   HTTP listen port (default: 3333)
  --api-key <token>               Optional API key for HTTP/SSE endpoints
  --json-response                 Prefer application/json over SSE on POST /mcp
  --allowed-dirs <d1,d2>          Restrict local file access to specific directories
  --data-dir <dir>                Override local reading memory storage directory
  -v, --version                   Show version
  -h, --help                      Show this help

Supported print-config platforms:
  claude-desktop, claude-code, cursor, vscode, windsurf, cline, gemini-cli,
  codex, zed, cherry-studio, trae, lingma, qoder, comate, codebuddy,
  dify, coze, fastgpt, bailian, modelscope, yuanqi, volcengine, qianfan,
  chatgpt, lobechat
`);
}

function buildConfigSnippet(platform: string): string {
  const key = platform.trim().toLowerCase();
  const baseCommand = {
    command: 'node',
    args: [cliEntryPath],
  };

  switch (key) {
    case 'claude-desktop':
    case 'cursor':
    case 'windsurf':
    case 'cline':
    case 'roo':
    case 'trae':
    case 'lingma':
    case 'qoder':
    case 'comate':
    case 'codebuddy':
    case 'gemini-cli':
      return JSON.stringify(
        {
          mcpServers: {
            'yejian-pdf': baseCommand,
          },
        },
        null,
        2
      );

    case 'vscode':
      return JSON.stringify(
        {
          servers: {
            'yejian-pdf': {
              type: 'stdio',
              ...baseCommand,
            },
          },
        },
        null,
        2
      );

    case 'zed':
      return JSON.stringify(
        {
          context_servers: {
            'yejian-pdf': {
              command: {
                path: 'node',
                args: [cliEntryPath],
              },
              settings: {},
            },
          },
        },
        null,
        2
      );

    case 'codex':
      return [
        '[mcp_servers.yejian-pdf]',
        'command = "node"',
        `args = [${JSON.stringify(cliEntryPath)}]`,
      ].join('\n');

    case 'claude-code':
      return `claude mcp add yejian-pdf -- node ${JSON.stringify(cliEntryPath)}`;

    case 'cherry-studio':
    case 'lobechat':
      return JSON.stringify(
        {
          mcpServers: {
            'yejian-pdf-stdio': {
              name: '页间 PDF (Local stdio)',
              type: 'stdio',
              ...baseCommand,
            },
            'yejian-pdf-http': {
              name: '页间 PDF (Streamable HTTP)',
              type: 'streamableHttp',
              url: 'http://127.0.0.1:3333/mcp',
            },
            'yejian-pdf-sse': {
              name: '页间 PDF (Legacy SSE)',
              type: 'sse',
              url: 'http://127.0.0.1:3333/sse',
            },
          },
        },
        null,
        2
      );

    case 'dify':
    case 'coze':
    case 'fastgpt':
    case 'bailian':
    case 'modelscope':
    case 'yuanqi':
    case 'volcengine':
    case 'qianfan':
    case 'chatgpt':
      return JSON.stringify(
        {
          platform: key,
          startServerCommand: `node ${cliEntryPath} --transport http --host 0.0.0.0 --port 3333 --api-key YOUR_SECRET_TOKEN`,
          streamableHttpUrl: 'https://your-domain.example.com/mcp',
          legacySseUrl: 'https://your-domain.example.com/sse',
          authHeader: 'Authorization: Bearer YOUR_SECRET_TOKEN',
          alternativeAuthHeader: 'X-API-Key: YOUR_SECRET_TOKEN',
          healthCheckUrl: 'https://your-domain.example.com/health',
        },
        null,
        2
      );

    default:
      throw new Error(
        `Unknown platform "${platform}". Run "yejian-pdf-mcp --help" to see supported platform names.`
      );
  }
}

async function runDoctor(): Promise<void> {
  const config = loadConfig([]);
  const checks: Array<{ check: string; ok: boolean; detail: string }> = [];

  const nodeMajor = Number.parseInt(process.versions.node.split('.')[0], 10);
  checks.push({
    check: 'Node.js runtime (>=20)',
    ok: nodeMajor >= 20,
    detail: `v${process.versions.node}`,
  });

  try {
    const source = await loadPdfSource({ use_sample: true }, config);
    const info = await getPdfInfo(source, undefined, false);
    const rendered = await renderPdfPage(source, {
      page: 1,
      zoom: 75,
      background: 'starry_sky',
      paperInk: 'night',
    });
    checks.push({
      check: 'PDF.js + CMap + @napi-rs/canvas rendering',
      ok: info.pageCount === 3 && rendered.buffer.byteLength > 1000,
      detail: `sample-yejian.pdf pages=${info.pageCount}, rendered=${rendered.width}x${rendered.height} (${rendered.buffer.byteLength} bytes)`,
    });
  } catch (err) {
    checks.push({
      check: 'PDF.js + CMap + @napi-rs/canvas rendering',
      ok: false,
      detail: err instanceof Error ? err.message : String(err),
    });
  }

  try {
    await fs.mkdir(config.dataDir, { recursive: true });
    const probe = path.join(config.dataDir, '.doctor-probe');
    await fs.writeFile(probe, 'ok', 'utf8');
    await fs.unlink(probe);
    checks.push({
      check: 'Reading memory dataDir writable',
      ok: true,
      detail: config.dataDir,
    });
  } catch (err) {
    checks.push({
      check: 'Reading memory dataDir writable',
      ok: false,
      detail: err instanceof Error ? err.message : String(err),
    });
  }

  let allOk = true;
  for (const c of checks) {
    if (!c.ok) allOk = false;
    process.stdout.write(`[${c.ok ? 'OK' : 'FAIL'}] ${c.check}: ${c.detail}\n`);
  }
  if (!allOk) {
    process.exitCode = 1;
  }
}

async function main(): Promise<void> {
  const argv = process.argv.slice(2);

  if (argv.includes('--help') || argv.includes('-h')) {
    printHelp();
    return;
  }
  if (argv.includes('--version') || argv.includes('-v')) {
    process.stdout.write(`${YEJIAN_VERSION}\n`);
    return;
  }

  if (argv[0] === 'print-config') {
    const platform = argv[1];
    if (!platform) {
      throw new Error('Usage: yejian-pdf-mcp print-config <platform>');
    }
    process.stdout.write(buildConfigSnippet(platform) + '\n');
    return;
  }

  if (argv[0] === 'doctor') {
    await runDoctor();
    return;
  }

  const config = loadConfig(argv);

  if (config.transport === 'http') {
    const running = await startHttpServer(config);
    process.stderr.write(
      [
        `Yejian PDF MCP Server v${YEJIAN_VERSION} listening on ${running.url}`,
        `  Streamable HTTP : ${running.url}/mcp (mode=${config.httpMode})`,
        `  Legacy SSE      : ${running.url}/sse`,
        `  Health check    : ${running.url}/health`,
        `  Discovery card  : ${running.url}/.well-known/mcp.json`,
        `  Auth            : ${config.apiKey ? 'Enabled (Bearer / X-API-Key / ?api_key=)' : 'Disabled (local dev)'}`,
      ].join('\n') + '\n'
    );

    const shutdown = async () => {
      await running.close();
      process.exit(0);
    };
    process.on('SIGINT', shutdown);
    process.on('SIGTERM', shutdown);
    return;
  }

  // stdio mode: keep stdout strictly reserved for JSON-RPC frames
  redirectStdoutLogsToStderr();
  const mcpServer = createYejianMcpServer(config);
  const transport = new StdioServerTransport();
  await mcpServer.connect(transport);
}

main().catch((err) => {
  process.stderr.write(`Fatal error: ${err instanceof Error ? err.stack || err.message : String(err)}\n`);
  process.exit(1);
});

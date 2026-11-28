import { randomUUID } from 'node:crypto';
import http, { type IncomingMessage, type ServerResponse } from 'node:http';
import type { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { SSEServerTransport } from '@modelcontextprotocol/sdk/server/sse.js';
import { StreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/streamableHttp.js';
import { isInitializeRequest } from '@modelcontextprotocol/sdk/types.js';
import type { ServerConfig } from './config.js';
import { YEJIAN_VERSION } from './data/product-info.js';
import { createYejianMcpServer } from './server.js';
import { timingSafeEqualStrings } from './utils/security.js';

interface StatefulStreamableSession {
  server: McpServer;
  transport: StreamableHTTPServerTransport;
  lastActiveAt: number;
}

interface LegacySseSession {
  server: McpServer;
  transport: SSEServerTransport;
  lastActiveAt: number;
}

export interface RunningHttpServer {
  server: http.Server;
  url: string;
  port: number;
  close: () => Promise<void>;
}

const MAX_BODY_BYTES = 60 * 1024 * 1024;
const SESSION_IDLE_TTL_MS = 30 * 60 * 1000;

function setCorsHeaders(res: ServerResponse): void {
  res.setHeader('Access-Control-Allow-Origin', '*');
  res.setHeader('Access-Control-Allow-Methods', 'GET, POST, DELETE, OPTIONS');
  res.setHeader(
    'Access-Control-Allow-Headers',
    'Content-Type, Authorization, X-API-Key, Mcp-Session-Id, MCP-Protocol-Version, Last-Event-ID'
  );
  res.setHeader(
    'Access-Control-Expose-Headers',
    'Mcp-Session-Id, MCP-Protocol-Version'
  );
}

function sendJson(res: ServerResponse, statusCode: number, body: unknown): void {
  if (res.headersSent) return;
  const payload = JSON.stringify(body);
  res.writeHead(statusCode, {
    'Content-Type': 'application/json; charset=utf-8',
    'Content-Length': Buffer.byteLength(payload),
  });
  res.end(payload);
}

function extractApiKey(req: IncomingMessage, url: URL): string | null {
  const auth = req.headers.authorization;
  if (typeof auth === 'string') {
    const match = /^Bearer\s+(.+)$/i.exec(auth.trim());
    if (match) return match[1].trim();
  }
  const xApiKey = req.headers['x-api-key'];
  if (typeof xApiKey === 'string' && xApiKey.trim()) {
    return xApiKey.trim();
  }
  const queryKey = url.searchParams.get('api_key');
  if (queryKey && queryKey.trim()) {
    return queryKey.trim();
  }
  return null;
}

async function readJsonBody(req: IncomingMessage): Promise<unknown> {
  const chunks: Buffer[] = [];
  let total = 0;
  for await (const chunk of req) {
    const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk);
    total += buf.byteLength;
    if (total > MAX_BODY_BYTES) {
      throw new Error('Request body too large');
    }
    chunks.push(buf);
  }
  const text = Buffer.concat(chunks).toString('utf8').trim();
  if (!text) return undefined;
  return JSON.parse(text);
}

/**
 * Many Chinese platforms & HTTP proxies send `Accept: application/json` or `Accept: *\/*`
 * without `text/event-stream`, causing SDK 406 rejections. Normalize Accept transparently.
 */
function normalizeAcceptHeaderForStreamable(req: IncomingMessage): {
  clientPrefersSse: boolean;
} {
  const rawAccept = typeof req.headers.accept === 'string' ? req.headers.accept : '';
  const lower = rawAccept.toLowerCase();
  const hasJson = lower.includes('application/json');
  const hasSse = lower.includes('text/event-stream');

  if (!hasJson || !hasSse) {
    const tokens = rawAccept
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    if (!hasJson) tokens.push('application/json');
    if (!hasSse) tokens.push('text/event-stream');
    req.headers.accept = tokens.join(', ');
  }

  return { clientPrefersSse: hasSse };
}

function containsInitializeRequest(body: unknown): boolean {
  if (Array.isArray(body)) {
    return body.some((item) => isInitializeRequest(item));
  }
  return isInitializeRequest(body);
}

export async function startHttpServer(config: ServerConfig): Promise<RunningHttpServer> {
  const statefulSessions = new Map<string, StatefulStreamableSession>();
  const sseSessions = new Map<string, LegacySseSession>();

  const cleanupTimer = setInterval(() => {
    const now = Date.now();
    for (const [sid, session] of statefulSessions.entries()) {
      if (now - session.lastActiveAt > SESSION_IDLE_TTL_MS) {
        statefulSessions.delete(sid);
        void session.transport.close().catch(() => undefined);
        void session.server.close().catch(() => undefined);
      }
    }
    for (const [sid, session] of sseSessions.entries()) {
      if (now - session.lastActiveAt > SESSION_IDLE_TTL_MS) {
        sseSessions.delete(sid);
        void session.transport.close().catch(() => undefined);
        void session.server.close().catch(() => undefined);
      }
    }
  }, 60_000);
  cleanupTimer.unref();

  const server = http.createServer(async (req, res) => {
    setCorsHeaders(res);

    if (req.method === 'OPTIONS') {
      res.writeHead(204);
      res.end();
      return;
    }

    const hostHeader = req.headers.host || `${config.host}:${config.port}`;
    const url = new URL(req.url || '/', `http://${hostHeader}`);
    const pathname = url.pathname;

    if (pathname === '/health' && req.method === 'GET') {
      sendJson(res, 200, {
        status: 'ok',
        name: 'yejian-pdf-mcp',
        version: YEJIAN_VERSION,
        httpMode: config.httpMode,
        transports: ['streamable-http', 'sse'],
        endpoints: {
          mcp: '/mcp',
          sse: '/sse',
          messages: '/messages',
          discovery: '/.well-known/mcp.json',
        },
        authRequired: Boolean(config.apiKey),
        activeSessions: {
          streamable: statefulSessions.size,
          sse: sseSessions.size,
        },
      });
      return;
    }

    if (pathname === '/.well-known/mcp.json' && req.method === 'GET') {
      sendJson(res, 200, {
        name: 'yejian-pdf-mcp',
        displayName: 'Yejian PDF (页间 PDF) MCP Server',
        version: YEJIAN_VERSION,
        description:
          'Universal MCP server for Yejian PDF: local PDF.js parsing, 24 backgrounds, 15 paper-ink themes, thumbnail grid, reading memory, and release verification.',
        transports: {
          streamableHttp: '/mcp',
          sse: '/sse',
          messages: '/messages',
        },
        auth: config.apiKey ? { type: 'bearer_or_api_key' } : { type: 'none' },
      });
      return;
    }

    // API Key check for all MCP endpoints when configured
    if (config.apiKey) {
      const provided = extractApiKey(req, url);
      if (!provided || !timingSafeEqualStrings(provided, config.apiKey)) {
        sendJson(res, 401, {
          jsonrpc: '2.0',
          error: {
            code: -32001,
            message: 'Unauthorized: valid Bearer token, X-API-Key, or ?api_key= is required',
          },
          id: null,
        });
        return;
      }
    }

    // -------------------------------------------------------------------------
    // Legacy SSE transport: GET /sse & POST /messages
    // -------------------------------------------------------------------------
    if (pathname === '/sse' && req.method === 'GET') {
      const queryApiKey = url.searchParams.get('api_key')?.trim();
      const messagesEndpoint = queryApiKey
        ? `/messages?api_key=${encodeURIComponent(queryApiKey)}`
        : '/messages';
      const sseTransport = new SSEServerTransport(messagesEndpoint, res);
      const mcpServer = createYejianMcpServer(config);
      const sessionId = sseTransport.sessionId;
      let closing = false;
      const cleanupSseSession = () => {
        if (closing) return;
        closing = true;
        sseSessions.delete(sessionId);
        sseTransport.onclose = undefined;
        void mcpServer.close().catch(() => undefined);
      };

      sseSessions.set(sessionId, {
        server: mcpServer,
        transport: sseTransport,
        lastActiveAt: Date.now(),
      });

      sseTransport.onclose = cleanupSseSession;
      res.on('close', cleanupSseSession);

      try {
        await mcpServer.connect(sseTransport);
      } catch (err) {
        cleanupSseSession();
        if (!res.headersSent) {
          sendJson(res, 500, {
            error: err instanceof Error ? err.message : 'Failed to establish SSE stream',
          });
        }
      }
      return;
    }

    if (pathname === '/messages' && req.method === 'POST') {
      const sessionId = url.searchParams.get('sessionId');
      if (!sessionId) {
        sendJson(res, 400, { error: 'Missing sessionId query parameter' });
        return;
      }
      const session = sseSessions.get(sessionId);
      if (!session) {
        sendJson(res, 404, { error: `SSE session not found: ${sessionId}` });
        return;
      }
      session.lastActiveAt = Date.now();
      try {
        const parsedBody = await readJsonBody(req);
        await session.transport.handlePostMessage(req, res, parsedBody);
      } catch (err) {
        if (!res.headersSent) {
          sendJson(res, 400, {
            error: err instanceof Error ? err.message : 'Invalid SSE message',
          });
        }
      }
      return;
    }

    // -------------------------------------------------------------------------
    // Streamable HTTP transport: POST / GET / DELETE /mcp
    // -------------------------------------------------------------------------
    if (pathname === '/mcp') {
      const sessionIdHeader = req.headers['mcp-session-id'];
      const sessionId =
        typeof sessionIdHeader === 'string' ? sessionIdHeader.trim() : undefined;

      if (req.method === 'GET' || req.method === 'DELETE') {
        if (!sessionId) {
          sendJson(res, 400, {
            jsonrpc: '2.0',
            error: { code: -32000, message: 'Mcp-Session-Id header is required' },
            id: null,
          });
          return;
        }
        const session = statefulSessions.get(sessionId);
        if (!session) {
          sendJson(res, 404, {
            jsonrpc: '2.0',
            error: { code: -32001, message: 'Session not found' },
            id: null,
          });
          return;
        }
        session.lastActiveAt = Date.now();
        normalizeAcceptHeaderForStreamable(req);
        await session.transport.handleRequest(req, res);
        return;
      }

      if (req.method === 'POST') {
        let parsedBody: unknown;
        try {
          parsedBody = await readJsonBody(req);
        } catch {
          sendJson(res, 400, {
            jsonrpc: '2.0',
            error: { code: -32700, message: 'Parse error: Invalid JSON' },
            id: null,
          });
          return;
        }

        const { clientPrefersSse } = normalizeAcceptHeaderForStreamable(req);

        // Existing session lookup
        if (sessionId) {
          const session = statefulSessions.get(sessionId);
          if (!session) {
            sendJson(res, 404, {
              jsonrpc: '2.0',
              error: { code: -32001, message: 'Session not found' },
              id: null,
            });
            return;
          }
          session.lastActiveAt = Date.now();
          await session.transport.handleRequest(req, res, parsedBody);
          return;
        }

        const isInit = containsInitializeRequest(parsedBody);

        // Stateful initialization when mode is auto or stateful
        if (isInit && config.httpMode !== 'stateless') {
          const mcpServer = createYejianMcpServer(config);
          let assignedId: string | undefined;
          let closing = false;
          const transport = new StreamableHTTPServerTransport({
            sessionIdGenerator: () => randomUUID(),
            enableJsonResponse: config.jsonResponseOnly || !clientPrefersSse,
            onsessioninitialized: (newSid) => {
              assignedId = newSid;
              statefulSessions.set(newSid, {
                server: mcpServer,
                transport,
                lastActiveAt: Date.now(),
              });
            },
          });

          transport.onclose = () => {
            if (closing) return;
            closing = true;
            if (assignedId) {
              statefulSessions.delete(assignedId);
            }
            transport.onclose = undefined;
            void mcpServer.close().catch(() => undefined);
          };

          await mcpServer.connect(transport);
          await transport.handleRequest(req, res, parsedBody);
          return;
        }

        // Reject non-init without sessionId if strictly stateful
        if (!isInit && config.httpMode === 'stateful') {
          sendJson(res, 400, {
            jsonrpc: '2.0',
            error: {
              code: -32000,
              message: 'Bad Request: Mcp-Session-Id is required in stateful mode',
            },
            id: null,
          });
          return;
        }

        // Stateless one-shot Streamable HTTP request (supports direct calls & stateless clouds)
        const statelessServer = createYejianMcpServer(config);
        const statelessTransport = new StreamableHTTPServerTransport({
          sessionIdGenerator: undefined,
          enableJsonResponse: true,
        });

        res.on('close', () => {
          void statelessTransport.close().catch(() => undefined);
          void statelessServer.close().catch(() => undefined);
        });

        await statelessServer.connect(statelessTransport);
        await statelessTransport.handleRequest(req, res, parsedBody);
        return;
      }

      sendJson(res, 405, {
        jsonrpc: '2.0',
        error: { code: -32000, message: 'Method not allowed' },
        id: null,
      });
      return;
    }

    sendJson(res, 404, {
      error: 'Not Found',
      endpoints: ['/mcp', '/sse', '/messages', '/health', '/.well-known/mcp.json'],
    });
  });

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(config.port, config.host, () => {
      server.removeListener('error', reject);
      resolve();
    });
  });

  const addr = server.address();
  const actualPort = typeof addr === 'object' && addr ? addr.port : config.port;
  const displayHost = config.host === '0.0.0.0' ? '127.0.0.1' : config.host;
  const url = `http://${displayHost}:${actualPort}`;

  const close = async () => {
    clearInterval(cleanupTimer);
    for (const session of statefulSessions.values()) {
      session.transport.onclose = undefined;
      await session.server.close().catch(() => undefined);
    }
    statefulSessions.clear();
    for (const session of sseSessions.values()) {
      session.transport.onclose = undefined;
      await session.server.close().catch(() => undefined);
    }
    sseSessions.clear();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  };

  return { server, url, port: actualPort, close };
}

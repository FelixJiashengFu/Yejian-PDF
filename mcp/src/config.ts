import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export type TransportMode = 'stdio' | 'http';
export type HttpMode = 'auto' | 'stateful' | 'stateless';

export interface ServerConfig {
  transport: TransportMode;
  httpMode: HttpMode;
  host: string;
  port: number;
  apiKey?: string;
  jsonResponseOnly: boolean;
  allowedDirs: string[];
  allowRemoteUrl: boolean;
  allowPrivateUrls: boolean;
  dataDir: string;
  maxPdfBytes: number;
  packageRoot: string;
  repoRoot: string | null;
  samplePdfPath: string;
}

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

function resolvePackageRoot(): string {
  // Works from both src/ and dist/
  return path.resolve(__dirname, '..');
}

function resolveRepoRoot(packageRoot: string): string | null {
  const candidate = path.resolve(packageRoot, '..');
  if (fs.existsSync(path.join(candidate, 'SHA256SUMS.txt'))) {
    return candidate;
  }
  return null;
}

export function getDefaultDataDir(): string {
  const platform = process.platform;
  if (platform === 'win32') {
    const base = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
    return path.join(base, 'Yejian-PDF-MCP');
  }
  if (platform === 'darwin') {
    return path.join(os.homedir(), 'Library', 'Application Support', 'Yejian-PDF-MCP');
  }
  const xdg = process.env.XDG_DATA_HOME || path.join(os.homedir(), '.local', 'share');
  return path.join(xdg, 'yejian-pdf-mcp');
}

function parseBoolEnv(val: string | undefined, defaultVal: boolean): boolean {
  if (val === undefined || val === '') return defaultVal;
  const normalized = val.trim().toLowerCase();
  if (['1', 'true', 'yes', 'on'].includes(normalized)) return true;
  if (['0', 'false', 'no', 'off'].includes(normalized)) return false;
  return defaultVal;
}

function parseAllowedDirs(raw: string | undefined): string[] {
  if (!raw) return [];
  const sep = process.platform === 'win32' ? /[;,]/ : /[,:]/;
  return raw
    .split(sep)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((dir) => path.resolve(dir));
}

export function loadConfig(argv: string[] = process.argv.slice(2)): ServerConfig {
  const packageRoot = resolvePackageRoot();
  const repoRoot = resolveRepoRoot(packageRoot);
  const samplePdfPath = path.join(packageRoot, 'assets', 'sample-yejian.pdf');

  let transport: TransportMode =
    (process.env.YEJIAN_MCP_TRANSPORT?.trim().toLowerCase() as TransportMode) === 'http'
      ? 'http'
      : 'stdio';
  let httpMode: HttpMode =
    (['auto', 'stateful', 'stateless'].includes(
      process.env.YEJIAN_MCP_HTTP_MODE?.trim().toLowerCase() ?? ''
    )
      ? (process.env.YEJIAN_MCP_HTTP_MODE?.trim().toLowerCase() as HttpMode)
      : 'auto');
  let host = process.env.YEJIAN_MCP_HOST?.trim() || '127.0.0.1';
  let port = Number.parseInt(process.env.YEJIAN_MCP_PORT || '3333', 10);
  if (!Number.isFinite(port) || port < 0 || port > 65535) port = 3333;

  let apiKey = process.env.YEJIAN_MCP_API_KEY?.trim() || undefined;
  let jsonResponseOnly = parseBoolEnv(process.env.YEJIAN_JSON_RESPONSE, false);
  let allowedDirs = parseAllowedDirs(process.env.YEJIAN_ALLOWED_DIRS);
  const allowRemoteUrl = parseBoolEnv(process.env.YEJIAN_ALLOW_REMOTE_URL, true);
  const allowPrivateUrls = parseBoolEnv(process.env.YEJIAN_ALLOW_PRIVATE_URLS, false);
  let dataDir = process.env.YEJIAN_DATA_DIR?.trim()
    ? path.resolve(process.env.YEJIAN_DATA_DIR.trim())
    : getDefaultDataDir();

  let maxPdfBytes = Number.parseInt(process.env.YEJIAN_MAX_PDF_BYTES || '52428800', 10);
  if (!Number.isFinite(maxPdfBytes) || maxPdfBytes < 1024 * 1024) {
    maxPdfBytes = 52428800;
  }

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = argv[i + 1];
    if (arg === '--transport' && next) {
      transport = next.toLowerCase() === 'http' ? 'http' : 'stdio';
      i++;
    } else if (arg === '--http') {
      transport = 'http';
    } else if (arg === '--stdio') {
      transport = 'stdio';
    } else if (arg === '--http-mode' && next) {
      const m = next.toLowerCase();
      if (m === 'auto' || m === 'stateful' || m === 'stateless') {
        httpMode = m;
      }
      i++;
    } else if (arg === '--host' && next) {
      host = next;
      i++;
    } else if (arg === '--port' && next) {
      const parsed = Number.parseInt(next, 10);
      if (Number.isFinite(parsed) && parsed >= 0 && parsed <= 65535) {
        port = parsed;
      }
      i++;
    } else if (arg === '--api-key' && next) {
      apiKey = next;
      i++;
    } else if (arg === '--json-response') {
      jsonResponseOnly = true;
    } else if (arg === '--allowed-dirs' && next) {
      allowedDirs = parseAllowedDirs(next);
      i++;
    } else if (arg === '--data-dir' && next) {
      dataDir = path.resolve(next);
      i++;
    }
  }

  return {
    transport,
    httpMode,
    host,
    port,
    apiKey,
    jsonResponseOnly,
    allowedDirs,
    allowRemoteUrl,
    allowPrivateUrls,
    dataDir,
    maxPdfBytes,
    packageRoot,
    repoRoot,
    samplePdfPath,
  };
}

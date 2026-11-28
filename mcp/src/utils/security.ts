import crypto from 'node:crypto';
import dns from 'node:dns/promises';
import fs from 'node:fs/promises';
import net from 'node:net';
import path from 'node:path';

export interface RgbColor {
  r: number;
  g: number;
  b: number;
}

export interface NormalizedColor {
  hex: string;
  rgb: RgbColor;
}

function normalizePathForCompare(p: string): string {
  const resolved = path.resolve(p);
  return process.platform === 'win32' ? resolved.toLowerCase() : resolved;
}

function isPathInsideDir(targetPath: string, baseDir: string): boolean {
  const rel = path.relative(normalizePathForCompare(baseDir), normalizePathForCompare(targetPath));
  return rel === '' || (!rel.startsWith('..') && !path.isAbsolute(rel));
}

export async function resolveSafeLocalPath(
  inputPath: string,
  allowedDirs: string[]
): Promise<string> {
  if (!inputPath || typeof inputPath !== 'string') {
    throw new Error('Local file path is required / 需要提供本地文件路径');
  }
  const resolved = path.resolve(inputPath.trim());
  let realOrResolved = resolved;
  try {
    realOrResolved = await fs.realpath(resolved);
  } catch {
    // If file does not exist yet or cannot be realpath'd, check resolved parent if possible
    const parent = path.dirname(resolved);
    try {
      const realParent = await fs.realpath(parent);
      realOrResolved = path.join(realParent, path.basename(resolved));
    } catch {
      realOrResolved = resolved;
    }
  }

  if (allowedDirs.length > 0) {
    const resolvedAllowedDirs = await Promise.all(
      allowedDirs.map(async (d) => {
        try {
          return await fs.realpath(d);
        } catch {
          return path.resolve(d);
        }
      })
    );
    const permitted = resolvedAllowedDirs.some((dir) => isPathInsideDir(realOrResolved, dir));
    if (!permitted) {
      throw new Error(
        `Access denied: "${inputPath}" is outside YEJIAN_ALLOWED_DIRS / 访问被拒绝：路径不在允许目录范围内`
      );
    }
  }

  return realOrResolved;
}

function ipv4ToInt(ip: string): number {
  const parts = ip.split('.').map((n) => Number.parseInt(n, 10));
  return (((parts[0] << 24) >>> 0) | (parts[1] << 16) | (parts[2] << 8) | parts[3]) >>> 0;
}

function isPrivateIpv4(ip: string): boolean {
  const num = ipv4ToInt(ip);
  const ranges: Array<[number, number]> = [
    [ipv4ToInt('0.0.0.0'), ipv4ToInt('0.255.255.255')],       // 0.0.0.0/8
    [ipv4ToInt('10.0.0.0'), ipv4ToInt('10.255.255.255')],     // 10.0.0.0/8
    [ipv4ToInt('100.64.0.0'), ipv4ToInt('100.127.255.255')],  // 100.64.0.0/10 CGNAT
    [ipv4ToInt('127.0.0.0'), ipv4ToInt('127.255.255.255')],   // 127.0.0.0/8 loopback
    [ipv4ToInt('169.254.0.0'), ipv4ToInt('169.254.255.255')], // 169.254.0.0/16 link-local / metadata
    [ipv4ToInt('172.16.0.0'), ipv4ToInt('172.31.255.255')],   // 172.16.0.0/12
    [ipv4ToInt('192.0.0.0'), ipv4ToInt('192.0.0.255')],       // 192.0.0.0/24
    [ipv4ToInt('192.168.0.0'), ipv4ToInt('192.168.255.255')], // 192.168.0.0/16
    [ipv4ToInt('198.18.0.0'), ipv4ToInt('198.19.255.255')],   // 198.18.0.0/15
    [ipv4ToInt('224.0.0.0'), ipv4ToInt('255.255.255.255')],   // multicast / reserved
  ];
  return ranges.some(([start, end]) => num >= start && num <= end);
}

export function isPrivateOrReservedIp(ip: string): boolean {
  const cleaned = ip.split('%')[0].toLowerCase();
  const ipVer = net.isIP(cleaned);
  if (ipVer === 4) {
    return isPrivateIpv4(cleaned);
  }
  if (ipVer === 6) {
    if (cleaned === '::' || cleaned === '::1') return true;
    // IPv4-mapped IPv6 e.g. ::ffff:127.0.0.1
    if (cleaned.startsWith('::ffff:')) {
      const v4 = cleaned.slice('::ffff:'.length);
      if (net.isIP(v4) === 4) {
        return isPrivateIpv4(v4);
      }
      // Hex form ::ffff:7f00:1
      const hexParts = v4.split(':');
      if (hexParts.length === 2) {
        const hi = Number.parseInt(hexParts[0], 16);
        const lo = Number.parseInt(hexParts[1], 16);
        if (Number.isFinite(hi) && Number.isFinite(lo)) {
          const dotted = `${(hi >> 8) & 0xff}.${hi & 0xff}.${(lo >> 8) & 0xff}.${lo & 0xff}`;
          return isPrivateIpv4(dotted);
        }
      }
    }
    // Unique local fc00::/7 (fc.. or fd..)
    if (cleaned.startsWith('fc') || cleaned.startsWith('fd')) return true;
    // Link-local fe80::/10 (fe80..febf)
    if (/^fe[89ab][0-9a-f]:/.test(cleaned)) return true;
    // Multicast ff00::/8
    if (cleaned.startsWith('ff')) return true;
    return false;
  }
  return true;
}

export async function validateRemotePdfUrl(
  rawUrl: string,
  allowPrivateUrls = false
): Promise<URL> {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl.trim());
  } catch {
    throw new Error(`Invalid URL: "${rawUrl}" / 无效的 URL`);
  }

  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new Error(
      `Unsupported URL protocol "${parsed.protocol}". Only http:// and https:// are allowed / 仅支持 http:// 与 https:// 链接`
    );
  }

  if (parsed.username || parsed.password) {
    throw new Error('URLs with embedded credentials are not allowed / 不允许在 URL 中包含用户名或密码');
  }

  if (!allowPrivateUrls) {
    const hostname = parsed.hostname.replace(/^\[|\]$/g, '');
    if (hostname.toLowerCase() === 'localhost' || hostname.toLowerCase().endsWith('.localhost')) {
      throw new Error(
        `Blocked private/loopback host "${hostname}" / 出于安全限制，已拦截本地回环或内网地址`
      );
    }

    if (net.isIP(hostname) !== 0) {
      if (isPrivateOrReservedIp(hostname)) {
        throw new Error(
          `Blocked private/reserved IP "${hostname}" / 出于安全限制，已拦截私网或保留 IP`
        );
      }
    } else {
      const addresses = await dns.lookup(hostname, { all: true });
      if (!addresses.length) {
        throw new Error(`Unable to resolve host "${hostname}" / 无法解析域名`);
      }
      for (const addr of addresses) {
        if (isPrivateOrReservedIp(addr.address)) {
          throw new Error(
            `Blocked URL resolving to private/reserved IP (${addr.address}) / 目标域名解析到了内网或保留 IP，已拦截`
          );
        }
      }
    }
  }

  return parsed;
}

export function normalizeHexColor(input: string): NormalizedColor {
  const cleaned = input.trim();
  const match = /^#?([0-9a-fA-F]{3}|[0-9a-fA-F]{6})$/.exec(cleaned);
  if (!match) {
    throw new Error(
      `Invalid hex color "${input}". Expected #RGB or #RRGGBB / 无效的颜色值，请使用 #RGB 或 #RRGGBB`
    );
  }
  let raw = match[1];
  if (raw.length === 3) {
    raw = raw
      .split('')
      .map((c) => c + c)
      .join('');
  }
  const upper = raw.toUpperCase();
  const r = Number.parseInt(upper.slice(0, 2), 16);
  const g = Number.parseInt(upper.slice(2, 4), 16);
  const b = Number.parseInt(upper.slice(4, 6), 16);
  return {
    hex: `#${upper}`,
    rgb: { r, g, b },
  };
}

export async function atomicWriteFile(filePath: string, data: string | Uint8Array): Promise<void> {
  const dir = path.dirname(filePath);
  await fs.mkdir(dir, { recursive: true });
  const tmpName = `.${path.basename(filePath)}.tmp-${process.pid}-${crypto.randomBytes(4).toString('hex')}`;
  const tmpPath = path.join(dir, tmpName);
  await fs.writeFile(tmpPath, data);
  await fs.rename(tmpPath, filePath);
}

export function timingSafeEqualStrings(a: string, b: string): boolean {
  const bufA = Buffer.from(a, 'utf8');
  const bufB = Buffer.from(b, 'utf8');
  if (bufA.length !== bufB.length) {
    // Compare against dummy buffer to keep constant-time shape
    crypto.timingSafeEqual(bufA, bufA);
    return false;
  }
  return crypto.timingSafeEqual(bufA, bufB);
}

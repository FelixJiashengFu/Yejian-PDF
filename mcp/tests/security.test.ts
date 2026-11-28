import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  isPrivateOrReservedIp,
  normalizeHexColor,
  resolveSafeLocalPath,
  validateRemotePdfUrl,
} from '../src/utils/security.js';

describe('Security guards', () => {
  it('enforces allowedDirs when configured', async () => {
    const tmp = os.tmpdir();
    const inside = path.join(tmp, 'sample.pdf');
    const resolved = await resolveSafeLocalPath(inside, [tmp]);
    expect(resolved.toLowerCase()).toContain('sample.pdf');

    const outside = path.resolve(tmp, '..', 'outside-secret.pdf');
    await expect(resolveSafeLocalPath(outside, [tmp])).rejects.toThrow(/Access denied/);
  });

  it('blocks non-http protocols, credentials, loopback, RFC1918, and cloud metadata IPs', async () => {
    expect(isPrivateOrReservedIp('127.0.0.1')).toBe(true);
    expect(isPrivateOrReservedIp('169.254.169.254')).toBe(true);
    expect(isPrivateOrReservedIp('10.0.0.5')).toBe(true);
    expect(isPrivateOrReservedIp('192.168.1.20')).toBe(true);
    expect(isPrivateOrReservedIp('::1')).toBe(true);
    expect(isPrivateOrReservedIp('::ffff:127.0.0.1')).toBe(true);
    expect(isPrivateOrReservedIp('93.184.216.34')).toBe(false);

    await expect(validateRemotePdfUrl('file:///etc/passwd')).rejects.toThrow();
    await expect(validateRemotePdfUrl('https://user:pass@example.com/a.pdf')).rejects.toThrow();
    await expect(validateRemotePdfUrl('http://127.0.0.1:8080/a.pdf')).rejects.toThrow();
    await expect(validateRemotePdfUrl('http://169.254.169.254/latest/meta-data')).rejects.toThrow();
    await expect(validateRemotePdfUrl('http://10.1.2.3/doc.pdf')).rejects.toThrow();
    await expect(validateRemotePdfUrl('http://[::1]/doc.pdf')).rejects.toThrow();

    const allowedPrivate = await validateRemotePdfUrl('http://127.0.0.1:3333/a.pdf', true);
    expect(allowedPrivate.hostname).toBe('127.0.0.1');
  });

  it('normalizes 3-digit and 6-digit hex colors', () => {
    expect(normalizeHexColor('#abc')).toEqual({
      hex: '#AABBCC',
      rgb: { r: 170, g: 187, b: 204 },
    });
    expect(normalizeHexColor('1b1d22').hex).toBe('#1B1D22');
    expect(() => normalizeHexColor('red')).toThrow();
  });
});

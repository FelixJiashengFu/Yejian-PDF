import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  BACKGROUNDS,
  PAPER_INKS,
  recommendThemes,
  resolveBackground,
  resolvePaperInk,
} from '../src/data/presets.js';
import {
  KEYBOARD_SHORTCUTS,
  RELEASE_ASSETS,
  readProductDoc,
  verifyFileSha256,
} from '../src/data/product-info.js';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..', '..');

describe('Yejian presets & v1.1.0 product info', () => {
  it('defines exactly 24 backgrounds across 4 groups and 15 paper-inks (360 pairs)', () => {
    expect(BACKGROUNDS).toHaveLength(24);
    expect(PAPER_INKS).toHaveLength(15);
    expect(BACKGROUNDS.length * PAPER_INKS.length).toBe(360);

    const groups = new Set(BACKGROUNDS.map((b) => b.group));
    expect(groups).toEqual(new Set(['solid', 'gradient', 'texture', 'atmosphere']));
    for (const g of groups) {
      expect(BACKGROUNDS.filter((b) => b.group === g)).toHaveLength(6);
    }
  });

  it('resolves both English IDs and Chinese names accurately', () => {
    expect(resolveBackground('starry_sky')?.nameZh).toBe('星空');
    expect(resolveBackground('星空')?.id).toBe('starry_sky');
    expect(resolveBackground('Rice Paper')?.id).toBe('rice_paper');
    expect(resolveBackground('none')).toBeNull();

    expect(resolvePaperInk('parchment').nameZh).toBe('羊皮纸');
    expect(resolvePaperInk('羊皮纸').id).toBe('parchment');
    expect(resolvePaperInk('夜间彩色').mode).toBe('night_color');

    const custom = resolvePaperInk('custom', '#FAF3E0', '#2B2118');
    expect(custom.isCustom).toBe(true);
    expect(custom.paper.hex).toBe('#FAF3E0');
    expect(custom.ink.hex).toBe('#2B2118');
  });

  it('recommends valid pairings and matches repository SHA256SUMS.txt', async () => {
    const recs = recommendThemes('night');
    expect(recs.length).toBeGreaterThan(0);

    expect(KEYBOARD_SHORTCUTS).toHaveLength(9);
    expect(RELEASE_ASSETS).toHaveLength(5);

    const shaDoc = await readProductDoc('checksums', repoRoot);
    expect(shaDoc.source).toBe('repository');
    for (const asset of RELEASE_ASSETS) {
      expect(shaDoc.content).toContain(`${asset.sha256}  ${asset.fileName}`);
    }

    const srtPath = path.join(repoRoot, 'media', 'Yejian-PDF-1.1.0-introduction-zh-CN.srt');
    const verified = await verifyFileSha256(srtPath);
    expect(verified.verified).toBe(true);
    expect(verified.matchedAsset?.fileName).toBe('Yejian-PDF-1.1.0-introduction-zh-CN.srt');
  });
});

import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { ReadingMemoryStore } from '../src/storage/reading-memory.js';

describe('ReadingMemoryStore persistence', () => {
  const tempDirs: string[] = [];

  afterEach(async () => {
    while (tempDirs.length > 0) {
      const dir = tempDirs.pop()!;
      await fs.rm(dir, { recursive: true, force: true });
    }
  });

  it('saves, reads, lists, deletes document progress and persists preferences', async () => {
    const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'yejian-mem-'));
    tempDirs.push(dir);

    const store = new ReadingMemoryStore(dir);
    const saved = await store.saveDocument('thesis.pdf::1048576', {
      lastPage: 12,
      totalPages: 48,
      scrollRatio: 0.45,
      zoom: 125,
      background: 'starry_sky',
      paperInk: 'night',
      note: 'Chapter 3 methodology',
    });
    expect(saved.lastPage).toBe(12);
    expect(saved.fileName).toBe('thesis.pdf');
    expect(saved.fileSizeBytes).toBe(1048576);

    // Reload from a fresh instance
    const reloaded = new ReadingMemoryStore(dir);
    const loadedDoc = await reloaded.getDocument('thesis.pdf::1048576');
    expect(loadedDoc?.lastPage).toBe(12);
    expect(loadedDoc?.background).toBe('starry_sky');

    const prefs = await reloaded.savePreferences({
      background: 'rice_paper',
      paperInk: 'eye_care',
      zoom: 115,
      dimPercent: 15,
      blurPx: 4,
    });
    expect(prefs.zoom).toBe(115);
    expect(prefs.dimPercent).toBe(15);

    const list = await reloaded.listDocuments();
    expect(list).toHaveLength(1);

    const removed = await reloaded.deleteDocument('thesis.pdf::1048576');
    expect(removed).toBe(true);
    expect(await reloaded.getDocument('thesis.pdf::1048576')).toBeNull();
  });
});

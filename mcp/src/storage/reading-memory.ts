import fs from 'node:fs/promises';
import path from 'node:path';
import { atomicWriteFile } from '../utils/security.js';

export interface DocumentMemory {
  docKey: string;
  fileName: string;
  fileSizeBytes: number;
  lastPage: number;
  totalPages?: number;
  scrollRatio?: number;
  zoom?: number;
  background?: string;
  paperInk?: string;
  customPaperColor?: string;
  customInkColor?: string;
  note?: string;
  updatedAt: string;
}

export interface GlobalPreferences {
  background: string;
  paperInk: string;
  zoom: number;
  dimPercent: number;
  blurPx: number;
  customPaperColor?: string;
  customInkColor?: string;
  updatedAt: string;
}

export interface ReadingMemoryState {
  version: 1;
  preferences: GlobalPreferences;
  documents: Record<string, DocumentMemory>;
}

const DEFAULT_PREFERENCES: GlobalPreferences = {
  background: 'rice_paper',
  paperInk: 'original',
  zoom: 100,
  dimPercent: 0,
  blurPx: 0,
  updatedAt: new Date(0).toISOString(),
};

export class ReadingMemoryStore {
  private readonly filePath: string;

  constructor(dataDir: string) {
    this.filePath = path.join(dataDir, 'reading-memory.json');
  }

  get storagePath(): string {
    return this.filePath;
  }

  async loadState(): Promise<ReadingMemoryState> {
    try {
      const raw = await fs.readFile(this.filePath, 'utf8');
      const parsed = JSON.parse(raw) as Partial<ReadingMemoryState>;
      return {
        version: 1,
        preferences: {
          ...DEFAULT_PREFERENCES,
          ...(parsed.preferences ?? {}),
        },
        documents: parsed.documents && typeof parsed.documents === 'object' ? parsed.documents : {},
      };
    } catch {
      return {
        version: 1,
        preferences: { ...DEFAULT_PREFERENCES },
        documents: {},
      };
    }
  }

  private async saveState(state: ReadingMemoryState): Promise<void> {
    await atomicWriteFile(this.filePath, JSON.stringify(state, null, 2) + '\n');
  }

  async getDocument(docKey: string): Promise<DocumentMemory | null> {
    const state = await this.loadState();
    return state.documents[docKey] ?? null;
  }

  async saveDocument(
    docKey: string,
    patch: Partial<Omit<DocumentMemory, 'docKey' | 'updatedAt'>> & {
      fileName?: string;
      fileSizeBytes?: number;
    }
  ): Promise<DocumentMemory> {
    const state = await this.loadState();
    const existing = state.documents[docKey];
    const [parsedName, parsedSize] = docKey.split('::');
    const fileName = patch.fileName ?? existing?.fileName ?? parsedName ?? docKey;
    const fileSizeBytes =
      patch.fileSizeBytes ??
      existing?.fileSizeBytes ??
      (Number.isFinite(Number(parsedSize)) ? Number(parsedSize) : 0);

    const updated: DocumentMemory = {
      docKey,
      fileName,
      fileSizeBytes,
      lastPage: Math.max(1, patch.lastPage ?? existing?.lastPage ?? 1),
      totalPages: patch.totalPages ?? existing?.totalPages,
      scrollRatio:
        patch.scrollRatio !== undefined
          ? Math.max(0, Math.min(1, patch.scrollRatio))
          : existing?.scrollRatio,
      zoom:
        patch.zoom !== undefined
          ? Math.max(50, Math.min(250, patch.zoom))
          : existing?.zoom,
      background: patch.background ?? existing?.background,
      paperInk: patch.paperInk ?? existing?.paperInk,
      customPaperColor: patch.customPaperColor ?? existing?.customPaperColor,
      customInkColor: patch.customInkColor ?? existing?.customInkColor,
      note: patch.note ?? existing?.note,
      updatedAt: new Date().toISOString(),
    };

    state.documents[docKey] = updated;
    await this.saveState(state);
    return updated;
  }

  async listDocuments(): Promise<DocumentMemory[]> {
    const state = await this.loadState();
    return Object.values(state.documents).sort((a, b) =>
      b.updatedAt.localeCompare(a.updatedAt)
    );
  }

  async deleteDocument(docKey: string): Promise<boolean> {
    const state = await this.loadState();
    if (!(docKey in state.documents)) {
      return false;
    }
    delete state.documents[docKey];
    await this.saveState(state);
    return true;
  }

  async getPreferences(): Promise<GlobalPreferences> {
    const state = await this.loadState();
    return state.preferences;
  }

  async savePreferences(
    patch: Partial<Omit<GlobalPreferences, 'updatedAt'>>
  ): Promise<GlobalPreferences> {
    const state = await this.loadState();
    state.preferences = {
      ...state.preferences,
      ...patch,
      zoom:
        patch.zoom !== undefined
          ? Math.max(50, Math.min(250, patch.zoom))
          : state.preferences.zoom,
      dimPercent:
        patch.dimPercent !== undefined
          ? Math.max(0, Math.min(60, patch.dimPercent))
          : state.preferences.dimPercent,
      blurPx:
        patch.blurPx !== undefined
          ? Math.max(0, Math.min(16, patch.blurPx))
          : state.preferences.blurPx,
      updatedAt: new Date().toISOString(),
    };
    await this.saveState(state);
    return state.preferences;
  }
}

export { loadConfig, getDefaultDataDir } from './config.js';
export type { ServerConfig, TransportMode, HttpMode } from './config.js';

export { createYejianMcpServer } from './server.js';
export { startHttpServer } from './http-server.js';
export type { RunningHttpServer } from './http-server.js';

export {
  BACKGROUNDS,
  PAPER_INKS,
  BACKGROUND_IDS,
  PAPER_INK_IDS,
  resolveBackground,
  resolvePaperInk,
  recommendThemes,
} from './data/presets.js';
export type {
  BackgroundPreset,
  BackgroundGroup,
  PaperInkPreset,
  PaperInkMode,
  ResolvedPaperInk,
  ThemeRecommendation,
} from './data/presets.js';

export {
  YEJIAN_VERSION,
  YEJIAN_REPO_URL,
  YEJIAN_RELEASE_TAG_URL,
  RELEASE_ASSETS,
  KEYBOARD_SHORTCUTS,
  PRODUCT_SCOPE_LIMITATIONS,
  readProductDoc,
  verifyFileSha256,
} from './data/product-info.js';

export { ReadingMemoryStore } from './storage/reading-memory.js';
export type { DocumentMemory, GlobalPreferences, ReadingMemoryState } from './storage/reading-memory.js';

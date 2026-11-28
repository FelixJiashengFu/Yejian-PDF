import crypto from 'node:crypto';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';

export interface ReleaseAssetInfo {
  fileName: string;
  platform: string;
  sizeBytes: number;
  sizeMib: string;
  sha256: string;
  downloadUrl: string;
  notesZh: string;
  notesEn: string;
}

export interface KeyboardShortcutInfo {
  shortcut: string;
  actionZh: string;
  actionEn: string;
}

export const YEJIAN_VERSION = '1.1.0';
export const YEJIAN_REPO_URL = 'https://github.com/FelixJiashengFu/Yejian-PDF';
export const YEJIAN_RELEASE_TAG_URL = `${YEJIAN_REPO_URL}/releases/tag/v1.1.0`;

export const RELEASE_ASSETS: readonly ReleaseAssetInfo[] = [
  {
    fileName: 'Yejian-PDF-1.1.0-win-x64.exe',
    platform: 'Windows x64',
    sizeBytes: 123_178_711,
    sizeMib: '117.47 MiB',
    sha256: 'cfb274eff896809e6ea36e5c4220ff1edfdc857d5b9600d6bd89221f30d02f74',
    downloadUrl: `${YEJIAN_REPO_URL}/releases/download/v1.1.0/Yejian-PDF-1.1.0-win-x64.exe`,
    notesZh: '64 位 Intel / AMD Windows 安装包（未含 Authenticode 数字签名，请核对 SHA-256）。',
    notesEn: '64-bit Intel/AMD Windows installer (unsigned EXE; verify SHA-256).',
  },
  {
    fileName: 'Yejian-PDF-1.1.0-mac-universal.dmg',
    platform: 'macOS Universal',
    sizeBytes: 227_246_463,
    sizeMib: '216.72 MiB',
    sha256: 'c52eb557ed163938ba976731db411008604e18c97345403331b70e10a1c6a5f6',
    downloadUrl: `${YEJIAN_REPO_URL}/releases/download/v1.1.0/Yejian-PDF-1.1.0-mac-universal.dmg`,
    notesZh: 'Mac 通用命名 DMG 安装包；具体最低系统要求、签名与公证状态请以安装提示与官方说明为准。',
    notesEn: 'macOS Universal DMG package; check macOS Gatekeeper & release notes.',
  },
  {
    fileName: 'Yejian-PDF-1.1.0-introduction-zh-CN.mp4',
    platform: 'Video (zh-CN)',
    sizeBytes: 0,
    sizeMib: 'N/A',
    sha256: '10d692999601ec9f6cdc5a80b599e2022da61861ee2c65e3a4b67cb30e840c23',
    downloadUrl: `${YEJIAN_REPO_URL}/releases/download/v1.1.0/Yejian-PDF-1.1.0-introduction-zh-CN.mp4`,
    notesZh: '1920x1080 24fps 无声产品介绍视频（2 分 23 秒）。',
    notesEn: '1920x1080 24fps silent product introduction video (2m23s).',
  },
  {
    fileName: 'Yejian-PDF-1.1.0-introduction-zh-CN.srt',
    platform: 'Subtitles (zh-CN)',
    sizeBytes: 2_377,
    sizeMib: '0.00 MiB',
    sha256: 'b507110275a65b6b1075769eb6bb556c2d238a0545dcce8ac3b6cd1abdc150ee',
    downloadUrl: `${YEJIAN_REPO_URL}/releases/download/v1.1.0/Yejian-PDF-1.1.0-introduction-zh-CN.srt`,
    notesZh: '产品介绍视频中文字幕文件。',
    notesEn: 'Chinese SRT subtitle file for the introduction video.',
  },
  {
    fileName: 'Yejian-PDF-1.1.0-product-kit.zip',
    platform: 'Product Kit',
    sizeBytes: 0,
    sizeMib: 'N/A',
    sha256: '0374f5c6c0c3c267ce8113c9a531a073216de4bab25db8920578df9e39a89a91',
    downloadUrl: `${YEJIAN_REPO_URL}/releases/download/v1.1.0/Yejian-PDF-1.1.0-product-kit.zip`,
    notesZh: '发布配套资料包。',
    notesEn: 'Release product kit archive.',
  },
] as const;

export const KEYBOARD_SHORTCUTS: readonly KeyboardShortcutInfo[] = [
  { shortcut: 'Ctrl + O / Cmd + O', actionZh: '选择并打开 PDF', actionEn: 'Open PDF file' },
  { shortcut: 'B', actionZh: '打开或关闭外观面板', actionEn: 'Toggle appearance panel' },
  { shortcut: 'T', actionZh: '打开或关闭页面缩略图目录', actionEn: 'Toggle thumbnail directory' },
  { shortcut: 'F', actionZh: '切换全屏', actionEn: 'Toggle fullscreen' },
  { shortcut: '← / →', actionZh: '上一页 / 下一页', actionEn: 'Previous / Next page' },
  { shortcut: '+ / -', actionZh: '放大 / 缩小（每次 10%）', actionEn: 'Zoom in / out (10% step)' },
  { shortcut: '0', actionZh: '恢复适应宽度', actionEn: 'Reset to fit width' },
  { shortcut: 'Ctrl / Cmd + 滚轮', actionZh: '连续缩放（50%–250%）', actionEn: 'Continuous zoom (50%-250%)' },
  { shortcut: 'Esc', actionZh: '关闭当前弹层、面板，或退出全屏', actionEn: 'Close panel or exit fullscreen' },
] as const;

export const PRODUCT_SCOPE_LIMITATIONS = {
  includedZh: [
    '简约安静阅读空间与全屏模式',
    '24 种阅读背景 × 15 种页面纸墨 = 360 种预设搭配，支持自定义图片背景（暗度 0%–60%、虚化 0–16px）与自定义纸张/文字配色',
    '内置 PDF.js 本地解析，无需上传文件或登录账户；支持密码框输入打开受保护 PDF',
    '连续滚动、左右键翻页、页码跳转、逐页缩略图目录（非章节书签）、50%–250% 缩放与适应宽度',
    '本机记住阅读页码、相对位置、外观与缩放偏好（按文件名与文件大小识别）',
  ],
  notIncludedInDesktop110Zh: [
    '桌面客户端 1.1.0 未包含：OCR、全文搜索、文字选择高亮、批注编辑、PDF 合并/转换、云同步（注：本 MCP 服务为 AI 对话额外补充了文本提取与搜索能力）',
    '桌面端安装包源码未在公开仓库提供（公开下载不等同于授予开源许可），而 mcp/ 子项目以 MIT 协议开源。',
  ],
} as const;

const EMBEDDED_FALLBACK_DOCS: Record<string, string> = {
  readme: `# 页间 PDF (Yejian PDF) ${YEJIAN_VERSION}

我做页间 PDF，就是为了让自己拥有纯粹、安静、专注的阅读体验。
- 24 种阅读背景 × 15 种页面纸墨 = 360 种预设搭配，支持自定义背景与自定义纸墨
- 本地 PDF.js 解析，不上传文件，不强制登录
- 连续滚动、50%–250% 缩放、适应宽度、逐页缩略图、本机阅读位置记忆
- 下载发布页: ${YEJIAN_RELEASE_TAG_URL}
`,
  features: `# 页间 PDF ${YEJIAN_VERSION} · 功能概览

- 阅读背景（24 种，4 组）：素色（宣纸、雪白、青雾、米沙、墨夜、松烟）、渐变（晨曦、暮云、远山、海盐、夜航、极光）、纹理（亚麻、纸纹、大理石、木桌、水磨石、炭黑）、氛围（星空、烛光、雨窗、苔原、落日、留白）
- 页面纸墨（15 种）：原色、夜间、纯黑、墨灰、夜间彩色、护眼、羊皮纸、灰阶、森林、海夜、玫瑰、黑金、青瓷、琥珀、夜紫
- 自定义：本地背景图片（暗度 0%–60%，虚化 0–16 像素）、界面文字深浅、自定义纸张与文字颜色
- 快捷键：Ctrl/Cmd+O 打开、B 外观、T 目录、F 全屏、←/→ 翻页、+/- 缩放、0 适宽、Esc 关闭/退出
`,
  install: `# 页间 PDF ${YEJIAN_VERSION} · 下载与安装

发布页：${YEJIAN_RELEASE_TAG_URL}
- Windows x64: Yejian-PDF-1.1.0-win-x64.exe (123,178,711 bytes / 117.47 MiB)
  SHA-256: cfb274eff896809e6ea36e5c4220ff1edfdc857d5b9600d6bd89221f30d02f74
- macOS Universal: Yejian-PDF-1.1.0-mac-universal.dmg (227,246,463 bytes / 216.72 MiB)
  SHA-256: c52eb557ed163938ba976731db411008604e18c97345403331b70e10a1c6a5f6
`,
  'video-script': `# 页间 PDF ${YEJIAN_VERSION} · 产品视频文字稿摘要

时长 2 分 23 秒，1920x1080 24fps 无声，中文动效字幕。主题涵盖：创作初衷、简约界面、24 种背景、15 种纸墨、360 种搭配、本地解析、导航缩放、阅读记忆与双平台下载。
`,
  checksums: RELEASE_ASSETS.map((a) => `${a.sha256}  ${a.fileName}`).join('\n') + '\n',
};

export type DocKey = 'readme' | 'features' | 'install' | 'video-script' | 'checksums';

export async function readProductDoc(
  docKey: DocKey,
  repoRoot: string | null
): Promise<{ content: string; source: 'repository' | 'embedded' }> {
  const relMap: Record<DocKey, string> = {
    readme: 'README.md',
    features: path.join('docs', 'FEATURES.zh-CN.md'),
    install: path.join('docs', 'INSTALL.zh-CN.md'),
    'video-script': path.join('docs', 'VIDEO-SCRIPT.zh-CN.md'),
    checksums: 'SHA256SUMS.txt',
  };

  if (repoRoot) {
    const target = path.join(repoRoot, relMap[docKey]);
    if (fs.existsSync(target)) {
      const content = await fsp.readFile(target, 'utf8');
      return { content, source: 'repository' };
    }
  }

  return {
    content: EMBEDDED_FALLBACK_DOCS[docKey],
    source: 'embedded',
  };
}

export async function verifyFileSha256(filePath: string): Promise<{
  filePath: string;
  fileName: string;
  sizeBytes: number;
  actualSha256: string;
  matchedAsset: ReleaseAssetInfo | null;
  verified: boolean;
}> {
  const stat = await fsp.stat(filePath);
  if (!stat.isFile()) {
    throw new Error(`Not a regular file: ${filePath}`);
  }
  const hash = crypto.createHash('sha256');
  await new Promise<void>((resolve, reject) => {
    const stream = fs.createReadStream(filePath);
    stream.on('data', (chunk) => hash.update(chunk));
    stream.on('end', () => resolve());
    stream.on('error', reject);
  });
  const actualSha256 = hash.digest('hex').toLowerCase();
  const matchedAsset = RELEASE_ASSETS.find((a) => a.sha256 === actualSha256) ?? null;

  return {
    filePath,
    fileName: path.basename(filePath),
    sizeBytes: stat.size,
    actualSha256,
    matchedAsset,
    verified: matchedAsset !== null,
  };
}

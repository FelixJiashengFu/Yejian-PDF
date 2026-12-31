//! Yejian PDF product metadata (v2.0 Rust Edition + v1.1.0 release checksums &
//! compatibility), keyboard shortcuts table, documentation loader, and platform info.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;

/// Current Rust edition version.
pub const YEJIAN_RUST_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Historical v1.1.0 release version preserved for release asset verification compatibility.
pub const YEJIAN_LEGACY_RELEASE_VERSION: &str = "1.1.0";

pub const YEJIAN_REPO_URL: &str = "https://github.com/FelixJiashengFu/Yejian-PDF";
pub const YEJIAN_RELEASE_TAG_URL: &str =
    "https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v1.1.0";

/// Official v1.1.0 release asset record with SHA-256 digest.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAssetInfo {
    pub file_name: &'static str,
    pub platform: &'static str,
    pub size_bytes: u64,
    pub size_mib: &'static str,
    pub sha256: &'static str,
    pub download_url: &'static str,
    pub notes_zh: &'static str,
    pub notes_en: &'static str,
}

/// Owned version of [`ReleaseAssetInfo`] for serialized verification responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAssetMatch {
    pub file_name: String,
    pub platform: String,
    pub size_bytes: u64,
    pub size_mib: String,
    pub sha256: String,
    pub download_url: String,
    pub notes_zh: String,
    pub notes_en: String,
}

impl From<&ReleaseAssetInfo> for ReleaseAssetMatch {
    fn from(a: &ReleaseAssetInfo) -> Self {
        Self {
            file_name: a.file_name.to_string(),
            platform: a.platform.to_string(),
            size_bytes: a.size_bytes,
            size_mib: a.size_mib.to_string(),
            sha256: a.sha256.to_string(),
            download_url: a.download_url.to_string(),
            notes_zh: a.notes_zh.to_string(),
            notes_en: a.notes_en.to_string(),
        }
    }
}

/// Official v1.1.0 release assets (exact SHA-256 digests preserved).
pub const RELEASE_ASSETS: &[ReleaseAssetInfo] = &[
    ReleaseAssetInfo {
        file_name: "Yejian-PDF-1.1.0-win-x64.exe",
        platform: "Windows x64",
        size_bytes: 123_178_711,
        size_mib: "117.47 MiB",
        sha256: "cfb274eff896809e6ea36e5c4220ff1edfdc857d5b9600d6bd89221f30d02f74",
        download_url: "https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v1.1.0/Yejian-PDF-1.1.0-win-x64.exe",
        notes_zh: "64 位 Intel / AMD Windows 安装包（未含 Authenticode 数字签名，请核对 SHA-256）。",
        notes_en: "64-bit Intel/AMD Windows installer (unsigned EXE; verify SHA-256).",
    },
    ReleaseAssetInfo {
        file_name: "Yejian-PDF-1.1.0-mac-universal.dmg",
        platform: "macOS Universal",
        size_bytes: 227_246_463,
        size_mib: "216.72 MiB",
        sha256: "c52eb557ed163938ba976731db411008604e18c97345403331b70e10a1c6a5f6",
        download_url: "https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v1.1.0/Yejian-PDF-1.1.0-mac-universal.dmg",
        notes_zh: "Mac 通用命名 DMG 安装包；具体最低系统要求、签名与公证状态请以安装提示与官方说明为准。",
        notes_en: "macOS Universal DMG package; check macOS Gatekeeper & release notes.",
    },
    ReleaseAssetInfo {
        file_name: "Yejian-PDF-1.1.0-introduction-zh-CN.mp4",
        platform: "Video (zh-CN)",
        size_bytes: 0,
        size_mib: "N/A",
        sha256: "10d692999601ec9f6cdc5a80b599e2022da61861ee2c65e3a4b67cb30e840c23",
        download_url: "https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v1.1.0/Yejian-PDF-1.1.0-introduction-zh-CN.mp4",
        notes_zh: "1920x1080 24fps 无声产品介绍视频（2 分 23 秒）。",
        notes_en: "1920x1080 24fps silent product introduction video (2m23s).",
    },
    ReleaseAssetInfo {
        file_name: "Yejian-PDF-1.1.0-introduction-zh-CN.srt",
        platform: "Subtitles (zh-CN)",
        size_bytes: 2_377,
        size_mib: "0.00 MiB",
        sha256: "b507110275a65b6b1075769eb6bb556c2d238a0545dcce8ac3b6cd1abdc150ee",
        download_url: "https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v1.1.0/Yejian-PDF-1.1.0-introduction-zh-CN.srt",
        notes_zh: "产品介绍视频中文字幕文件。",
        notes_en: "Chinese SRT subtitle file for the introduction video.",
    },
    ReleaseAssetInfo {
        file_name: "Yejian-PDF-1.1.0-product-kit.zip",
        platform: "Product Kit",
        size_bytes: 0,
        size_mib: "N/A",
        sha256: "0374f5c6c0c3c267ce8113c9a531a073216de4bab25db8920578df9e39a89a91",
        download_url: "https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v1.1.0/Yejian-PDF-1.1.0-product-kit.zip",
        notes_zh: "发布配套资料包。",
        notes_en: "Release product kit archive.",
    },
];

/// Keyboard shortcut entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardShortcutInfo {
    pub shortcut: &'static str,
    pub action_zh: &'static str,
    pub action_en: &'static str,
}

/// Complete desktop keyboard shortcuts (all v1.1.0 parity shortcuts + v2.0 Rust Edition extensions).
pub const KEYBOARD_SHORTCUTS: &[KeyboardShortcutInfo] = &[
    KeyboardShortcutInfo {
        shortcut: "Ctrl + O / Cmd + O",
        action_zh: "选择并打开 PDF",
        action_en: "Open PDF file",
    },
    KeyboardShortcutInfo {
        shortcut: "B",
        action_zh: "打开或关闭外观面板",
        action_en: "Toggle appearance panel",
    },
    KeyboardShortcutInfo {
        shortcut: "T",
        action_zh: "打开或关闭页面缩略图与目录抽屉",
        action_en: "Toggle thumbnail & TOC drawer",
    },
    KeyboardShortcutInfo {
        shortcut: "F",
        action_zh: "切换全屏",
        action_en: "Toggle fullscreen",
    },
    KeyboardShortcutInfo {
        shortcut: "← / →",
        action_zh: "上一页 / 下一页",
        action_en: "Previous / Next page",
    },
    KeyboardShortcutInfo {
        shortcut: "+ / -",
        action_zh: "放大 / 缩小（每次 10%）",
        action_en: "Zoom in / out (10% step)",
    },
    KeyboardShortcutInfo {
        shortcut: "0",
        action_zh: "恢复适应宽度",
        action_en: "Reset to fit width",
    },
    KeyboardShortcutInfo {
        shortcut: "Ctrl / Cmd + 滚轮",
        action_zh: "连续缩放（50%–500% 高分瓦片直出）",
        action_en: "Continuous zoom (50%-500% HiDPI tiled)",
    },
    KeyboardShortcutInfo {
        shortcut: "Esc",
        action_zh: "关闭当前弹层、面板，或退出全屏",
        action_en: "Close active modal/panel or exit fullscreen",
    },
    KeyboardShortcutInfo {
        shortcut: "Ctrl + F / Cmd + F",
        action_zh: "打开全文搜索（支持正则与页内高亮）",
        action_en: "Open full-text search (literal/regex + highlights)",
    },
    KeyboardShortcutInfo {
        shortcut: "Ctrl + P / Cmd + P",
        action_zh: "打开打印对话框（支持实时预览、范围、色彩与批注）",
        action_en: "Open print dialog (live preview, range, color & annotations)",
    },
    KeyboardShortcutInfo {
        shortcut: "D",
        action_zh: "切换单页 / 双页对开模式",
        action_en: "Toggle single / dual-page spread mode",
    },
    KeyboardShortcutInfo {
        shortcut: "R",
        action_zh: "切换专注阅读标尺",
        action_en: "Toggle focus reading ruler",
    },
    KeyboardShortcutInfo {
        shortcut: "Shift + R",
        action_zh: "顺时针旋转页面 90°",
        action_en: "Rotate page 90° clockwise",
    },
    KeyboardShortcutInfo {
        shortcut: "P",
        action_zh: "切换手写批注模式",
        action_en: "Toggle handwriting annotations",
    },
    KeyboardShortcutInfo {
        shortcut: "G",
        action_zh: "打开或关闭专注飞行（登机牌 / 航线 / 护照）",
        action_en: "Toggle Focus Flight (boarding pass / route / passport)",
    },
];

/// Feature scope and historical compatibility notes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductScopeInfo {
    pub edition: &'static str,
    pub rust_version: &'static str,
    pub legacy_release_version: &'static str,
    pub included_zh: &'static [&'static str],
    pub new_in_v2_rust_zh: &'static [&'static str],
    pub legacy_v110_limitations_zh: &'static [&'static str],
}

pub const PRODUCT_SCOPE: ProductScopeInfo = ProductScopeInfo {
    edition: "Yejian PDF v2.0 Rust Edition (MIT Open Source)",
    rust_version: YEJIAN_RUST_VERSION,
    legacy_release_version: YEJIAN_LEGACY_RELEASE_VERSION,
    included_zh: &[
        "简约安静阅读空间与全屏模式",
        "24 种阅读背景 × 15 种页面纸墨 = 360 种预设搭配，支持自定义图片背景（暗度 0%–60%、真高斯虚化 0–16px）与自定义纸张/文字配色",
        "本地 PDFium + 纯 Rust Hayro 双引擎解析，无需上传文件或登录账户；支持密码框输入打开受保护 PDF",
        "连续滚动、双页对开、左右键翻页、页码跳转、逐页缩略图与目录大纲、25%–500% 缩放与适应宽度",
        "本机记住阅读页码、相对位置、外观与缩放偏好（100% 兼容 v1.1.0 reading-memory.json）",
    ],
    new_in_v2_rust_zh: &[
        "按 Retina/HiDPI 物理像素渲染，高分辨率页面按可见区域分块绘制",
        "智能保图（Smart Image Preservation）与线性光 4096 级 LUT 纸墨引擎，深色/护眼模式下图表与照片依旧鲜艳清晰",
        "全文检索（含正则与精确页内字符高亮框）、文字框选复制、书签/多色高亮/批注与 Markdown 笔记导出",
        "内置 PDF 工具箱（拆分、合并、页面提取、旋转与字体/元数据检查）及阅读时长统计",
        "单二进制原生 Rust MCP 服务器（stdio + Streamable HTTP + Legacy SSE + HiDPI 交互式阅读器）",
    ],
    legacy_v110_limitations_zh: &[
        "v2.0 新增全文搜索、文字框选、高亮、批注和 PDF 合并/拆分。OCR 与云同步暂未提供",
        "历史 v1.1.0 安装包源码未公开；v2.0 Rust 全栈（桌面端 + 核心库 + MCP 服务器）均以 MIT 协议开源",
    ],
};

/// Runtime platform & build information.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformInfo {
    pub os: String,
    pub arch: String,
    pub rust_version: String,
    pub app_version: String,
    pub legacy_compat_version: String,
    pub default_data_dir: String,
}

impl PlatformInfo {
    pub fn current() -> Self {
        Self {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            rust_version: option_env!("YEJIAN_RUSTC_VERSION")
                .unwrap_or("rustc")
                .to_string(),
            app_version: YEJIAN_RUST_VERSION.to_string(),
            legacy_compat_version: YEJIAN_LEGACY_RELEASE_VERSION.to_string(),
            default_data_dir: crate::storage::default_data_dir().display().to_string(),
        }
    }
}

/// Product documentation resource keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocKey {
    Readme,
    Features,
    Install,
    VideoScript,
    Checksums,
}

impl DocKey {
    pub const fn relative_path(self) -> &'static str {
        match self {
            Self::Readme => "README.md",
            Self::Features => "docs/FEATURES.zh-CN.md",
            Self::Install => "docs/INSTALL.zh-CN.md",
            Self::VideoScript => "docs/VIDEO-SCRIPT.zh-CN.md",
            Self::Checksums => "SHA256SUMS.txt",
        }
    }

    pub fn embedded_fallback(self) -> String {
        match self {
            Self::Readme => include_str!("../../../README.md"),
            Self::Features => include_str!("../../../docs/FEATURES.zh-CN.md"),
            Self::Install => include_str!("../../../docs/INSTALL.zh-CN.md"),
            Self::VideoScript => include_str!("../../../docs/VIDEO-SCRIPT.zh-CN.md"),
            Self::Checksums => include_str!("../../../SHA256SUMS.txt"),
        }
        .to_owned()
    }
}

/// Document content loaded from repository or embedded fallback.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedProductDoc {
    pub content: String,
    pub source: &'static str,
}

/// Read a product markdown/checksum doc from `repo_root` if available, else return embedded fallback.
pub fn read_product_doc(doc_key: DocKey, repo_root: Option<&Path>) -> LoadedProductDoc {
    if let Some(root) = repo_root {
        let target = root.join(doc_key.relative_path());
        if let Ok(content) = fs::read_to_string(&target) {
            return LoadedProductDoc {
                content,
                source: "repository",
            };
        }
    }
    LoadedProductDoc {
        content: doc_key.embedded_fallback(),
        source: "embedded",
    }
}

/// Result of verifying a local file against official v1.1.0 SHA-256 digests.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseVerificationResult {
    pub file_path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub actual_sha256: String,
    pub matched_asset: Option<ReleaseAssetMatch>,
    pub verified: bool,
}

/// Compute SHA-256 for `file_path` and check if it matches any official v1.1.0 release asset.
pub fn verify_release_asset(file_path: &Path) -> Result<ReleaseVerificationResult> {
    let info = crate::toolkit::compute_file_sha256(file_path)?;

    let matched = RELEASE_ASSETS
        .iter()
        .find(|a| a.sha256.eq_ignore_ascii_case(&info.sha256))
        .map(ReleaseAssetMatch::from);

    Ok(ReleaseVerificationResult {
        file_path: info.file_path,
        file_name: info.file_name,
        size_bytes: info.size_bytes,
        actual_sha256: info.sha256,
        verified: matched.is_some(),
        matched_asset: matched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::YejianError;
    use tempfile::TempDir;

    #[test]
    fn verify_release_asset_rejects_directory_with_invalid_path() {
        let tmp = TempDir::new().unwrap();
        let err = verify_release_asset(tmp.path()).unwrap_err();
        match err {
            YejianError::InvalidPath(msg) => {
                assert_eq!(msg, format!("Not a regular file: {}", tmp.path().display()));
            }
            other => panic!("expected YejianError::InvalidPath, got {other:?}"),
        }
    }

    #[test]
    fn verify_release_asset_maps_checksum_fields_for_regular_file() {
        let tmp = TempDir::new().unwrap();
        let file_path = tmp.path().join("sample-asset.bin");
        fs::write(&file_path, b"yejian release asset test payload").unwrap();

        let expected = crate::toolkit::compute_file_sha256(&file_path).unwrap();
        let res = verify_release_asset(&file_path).unwrap();

        assert_eq!(res.file_path, expected.file_path);
        assert_eq!(res.file_name, expected.file_name);
        assert_eq!(res.size_bytes, expected.size_bytes);
        assert_eq!(res.actual_sha256, expected.sha256);
        assert!(!res.verified);
        assert!(res.matched_asset.is_none());
    }
}

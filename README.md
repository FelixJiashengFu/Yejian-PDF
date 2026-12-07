# 页间 PDF

**我做页间 PDF，就是为了让自己拥有纯粹、安静、专注的阅读体验。**

页间 PDF 2.0 是用 Rust 重写的原生桌面阅读器和 MCP 服务。它在本机打开 PDF，让读者独立调节背景与纸墨，并在 Retina 等高分屏上按屏幕像素重绘页面。阅读长论文时，可以用章节目录、全文搜索和双页对开在正文与图表之间切换。

![页间 PDF 2.0 的 macOS 双页阅读、章节目录与护眼纸墨](media/v2-rust-dual-sidebar.png)

[下载 Windows x64](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.0.0/Yejian-PDF-2.0.0-win-x64.zip) · [下载 macOS Apple Silicon](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.0.0/Yejian-PDF-2.0.0-mac-arm64.zip)

[安装与构建](docs/INSTALL.zh-CN.md) · [阅读功能与快捷键](docs/FEATURES.zh-CN.md) · [MCP 接入](mcp/README.md)

## 2.0 的阅读体验

- **高分屏阅读**。桌面端依据视口和屏幕像素密度渲染 PDF，单页尺寸超过 3,072 物理像素时改用 1,024 像素分块。支持 25%–500% 缩放、适宽和适页。
- **24 种背景与 15 种纸墨**。背景可选本地图片并调整暗度和虚化。智能保图在纸墨换色时保留图像的色彩层次，查看要求颜色准确的图表时可切回「原色」。
- **定位和整理**。支持文档标签、真实 PDF 目录、缩略图、全文及正则搜索、框选文字、书签、高亮、页内笔记和 Markdown 导出。
- **阅读与 PDF 工具**。可用标尺、番茄钟和本地阅读统计，工具箱支持提取、拆分、合并、旋转及高分辨率图片导出。

![页间 PDF 2.0 的夜间纸墨、智能保图与外观面板](media/v2-rust-dark-appearance.png)

## 从源码运行

在仓库根目录执行以下命令。Windows 的 PDFium 获取脚本及平台说明见 [安装与构建](docs/INSTALL.zh-CN.md)。

```bash
./scripts/fetch-pdfium.sh
cargo build --workspace --release --locked
./target/release/yejian-pdf --sample
./target/release/yejian-pdf-mcp doctor
```

桌面阅读和本地 MCP 调用在设备上处理文件。PDFium 提供完整的文本、目录和加密文档支持。纯 Rust Hayro 可在缺少 PDFium 的情况下绘制兼容文档。 [引擎与功能说明](docs/FEATURES.zh-CN.md)

## 用 MCP 阅读 PDF

`yejian-pdf-mcp` 支持本地 stdio、Streamable HTTP 和 Legacy SSE。服务提供 23 个工具、9 个资源和 3 个提示词，包含内嵌的 HiDPI 交互阅读器。`print-config` 提供 17 种配置模板，包括 Antigravity、Codex、Claude Code、Cursor、VS Code、Gemini CLI 和 Cherry Studio。各宿主支持的界面与接入方式见客户端配置说明。 [MCP 使用说明](mcp/README.md) · [平台接入指南](mcp/configs/PLATFORMS.zh-CN.md)

## 源码与历史发行版

| 路径 | 内容 |
| --- | --- |
| [`crates/yejian-core`](crates/yejian-core) | PDF 引擎、纸墨与渲染、搜索、工具箱、存储 |
| [`crates/yejian-desktop`](crates/yejian-desktop) | 原生桌面应用 `yejian-pdf` |
| [`crates/yejian-mcp`](crates/yejian-mcp) | MCP 服务与命令行 `yejian-pdf-mcp` |
| [`mcp`](mcp) | 交互阅读器、客户端模板、Docker 配置和内置示例 |

Rust 工作区源码采用 MIT 许可。历史 v1.1.0 桌面安装包与介绍素材沿用原有发布与权利声明。 [源码许可证](LICENSE)

v1.1.0 Windows x64 和 macOS Universal 安装包、介绍视频及原版截图仍可在旧版发布页找到。 [历史发布页](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v1.1.0) · [旧版校验值](SHA256SUMS.txt) · [旧版视频文稿](docs/VIDEO-SCRIPT.zh-CN.md)

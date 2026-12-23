# 页间 PDF 2.7.1 · 安装与构建

桌面入口是 `yejian-pdf`，MCP 与 CLI 工具箱入口是 `yejian-pdf-mcp`。两个 ZIP 都包含 PDFium 与 MCP 命令行。 [v2.7.1 发布与校验值](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.7.1)

- **Windows x64**。完整解压 ZIP 后双击 `yejian-pdf.exe`。请把 `pdfium.dll` 与 EXE 留在同一目录。Windows 可执行文件未签名。 [下载 Windows x64](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.7.1/Yejian-PDF-2.7.1-win-x64.zip)
- **macOS Apple Silicon**。退出旧版本，将解压后的「页间 PDF.app」移入「应用程序」，再打开一次。独立的 MCP 程序位于同级 `MCP/`。应用使用临时签名，未经 Apple 公证。 [下载 macOS Apple Silicon](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.7.1/Yejian-PDF-2.7.1-mac-arm64.zip)

## 在访达中打开 PDF

从 2.4.1 起，在访达中选中一份或多份 PDF，右键选择「打开方式 → 页间 PDF」。应用未运行时会启动并打开文件，运行时会在现有窗口中添加标签页。再次打开同一路径会切回原标签页。2.7.0 起，EPUB、Word、Markdown、图片、CBZ 等文件的「打开方式」里也有页间。

要让所有 PDF 默认用页间打开，选中一份 PDF，按 **⌘I** 打开「显示简介」，展开「打开方式」，选择「页间 PDF」，点「全部更改…」并确认。安装或升级本身会保留系统原来的默认阅读器。

## 从源码构建

本次构建使用 Rust 1.100.0。首次构建需要下载 Cargo 依赖。获取 PDFium 后再运行工作区测试，便于覆盖双引擎和加密 PDF。

**macOS / Linux**

```bash
./scripts/fetch-pdfium.sh
YEJIAN_PDFIUM_LIB_DIR="$PWD/vendor/pdfium" cargo test --workspace --locked
cargo build --workspace --release --locked
YEJIAN_PDFIUM_LIB_DIR="$PWD/vendor/pdfium" ./target/release/yejian-pdf --sample
YEJIAN_PDFIUM_LIB_DIR="$PWD/vendor/pdfium" ./target/release/yejian-pdf-mcp doctor
```

**Windows PowerShell**

```powershell
.\scripts\fetch-pdfium.ps1
$env:YEJIAN_PDFIUM_LIB_DIR = "$PWD\vendor\pdfium"
cargo test --workspace --locked
cargo build --workspace --release --locked
.\target\release\yejian-pdf.exe --sample
.\target\release\yejian-pdf-mcp.exe doctor
```

取库脚本按架构下载 PDFium `chromium/8193` 到 `vendor/pdfium`。出于安全考虑，程序不会自动从当前工作目录加载动态库；从源码运行测试或分发二进制时，可以把对应平台的 `libpdfium.dylib`、`libpdfium.so` 或 `pdfium.dll` 放在二进制旁边，或使用 `YEJIAN_PDFIUM_LIB_DIR` 指定目录。 [PDFium 发布页](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F8193)

只运行本地 MCP 服务时，可以用 `cargo build --locked --release -p yejian-mcp` 单独构建，无需构建桌面端。 [MCP 配置](../mcp/README.md)

## 学习与验收

桌面端可用 `--sample` 打开仓库内三页样例。样例包含可搜索文字、目录、内部链接、矢量图与嵌入位图。2× 屏幕上可以使用以下命令重新检查 320% 分块渲染。

```bash
./target/release/yejian-pdf --sample --zoom 320 --qa-screenshot /tmp/yejian-retina.png
```

内置示例的生成器位于 `mcp/scripts/generate-sample-pdf.mjs`。修改示例时可在 `mcp/` 中用 `npm install --no-save --no-package-lock pdf-lib@1.17.1` 安装生成依赖，再运行 `node scripts/generate-sample-pdf.mjs`。日常构建和运行读取已经入库的样例。

## 阅读数据

桌面端与本地 MCP 默认共享同一目录。可用 `YEJIAN_DATA_DIR` 指向独立位置，方便验证或迁移。

| 系统 | 默认目录 |
| --- | --- |
| macOS | `~/Library/Application Support/Yejian-PDF-MCP` |
| Windows | `%LOCALAPPDATA%\Yejian-PDF-MCP` |
| Linux | `$XDG_DATA_HOME/yejian-pdf-mcp` 或 `~/.local/share/yejian-pdf-mcp` |

迁移时在程序退出后复制 `reading-memory.json`、`annotations.json` 和 `reading-stats.json`。如需保留宠物与陪读位置，请同时复制 `pet.json`。飞行记录保存在 `flight-log.json`。原有 MCP `reading-memory.json` 可以继续读取，文件名与字节数仍是标识。

## 历史 v1.1.0 安装包

旧版 Releases 提供 Windows x64 EXE（117.47 MiB）与 macOS Universal DMG（216.72 MiB）。 [v1.1.0 下载](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v1.1.0) · [SHA-256 校验值](../SHA256SUMS.txt)

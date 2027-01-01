<div align="center">

<img src="crates/yejian-desktop/assets/icon.png" width="80" alt="页间 PDF 图标">

# 页间 PDF

**简体中文** · [English](README.en.md)

<p align="center"><a href="https://github.com/FelixJiashengFu/Yejian-PDF#start-of-content" title="打开仓库后，点击右上角的 Star"><img src=".github/star-zh.svg" width="182" height="36" alt="在 GitHub 点星 · Yejian-PDF"></a></p>

**把时间还给文字。**

在电脑或 iPad 上读书、查论文、做批注。PDF、EPUB、Word 和 Markdown 在本机打开。

[**下载 Windows x64**](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.9.0/Yejian-PDF-2.9.0-win-x64.zip) &nbsp; · &nbsp; [**下载 macOS Apple Silicon**](https://github.com/FelixJiashengFu/Yejian-PDF/releases/download/v2.9.0/Yejian-PDF-2.9.0-mac-arm64.zip) &nbsp; · &nbsp; [**打开网页版**](https://felixjiashengfu.github.io/Yejian-PDF/)

[安装与构建](docs/INSTALL.zh-CN.md) · [功能与快捷键](docs/FEATURES.zh-CN.md) · [MCP 接入](mcp/README.md) · [发布说明与校验值](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.9.0)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/v2.8/night.webp">
  <img src="media/v2.8/search.webp" width="100%" alt="页间 PDF 在《呐喊》中逐条定位搜索结果，当前命中与其他匹配分别高亮">
</picture>

## 2.9.0 · 跨平台文档打印

桌面版（Windows 原生打印对话框、macOS `PDFKit` 打印面板、Linux CUPS）、网页 / iPad 版（AirPrint）以及 MCP 阅读器均已支持直接打印。按 `Ctrl+P` / `⌘P` 或点击顶栏打印图标，即可在实时预览中调整页码范围、原色 / 黑白 / 当前阅读主题、缩放与自动匹配方向，选择是否包含高亮与手写批注，并支持直接另存为可打印的 PDF（未修改的原版 PDF 自动无损保留矢量页）。

### 读长文，找原句

| 想做什么 | 从这里开始 |
| --- | --- |
| 回到某句话 | 按 `⌘F` 或 `Ctrl+F`，输入关键词后按回车。同页多次命中各有自己的上下文，跨行的一次匹配只跳一次。桌面端会滚到对应行。 |
| 看清小字和图表 | 在「外观」中独立调整界面大小、对比度、伽马与锐化。核对原图颜色时可切回「原色」并重置清晰度。 |
| 连续读厚书 | 桌面版按图像大小管理缓存。网页版打开时建立页面索引，缩放后保持指尖附近的阅读位置。 |
| 装扮陪读伙伴 | 先在 3D 舞台上试戴或摆放，确认购买才扣露珠。普通滚轮用来翻阅，按住 `⌘` 或 `Ctrl` 滚动可缩放伙伴。 |

<p>
  <img src="media/v2.8/appearance.webp" width="49%" alt="界面大小与外观控制">
  <img src="media/v2.8/preview.webp" width="49%" alt="宠物花园的试戴预览，确认购买前可查看余额">
</p>

<details>
<summary>往期更新与访达打开方式</summary>

**[2.8.1](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.8.1)** · 桌面版的「智能保图」按图片裁剪范围与透明度保留颜色，纯黑或夜间纸墨下图片旁文字保持正常对比度，放大分块渲染时保留已填写的 PDF 表单文字。

**[2.7.1](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.7.1)** · 修复首次打开宠物花园时书本反复闪现、叶片抖动的问题。拖动转身时伙伴会保持朝向，「接露珠」在画面边缘也能准确接住露珠。

**[2.7.0](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v2.7.0)** · 除 PDF 外，还能打开 EPUB、Word、Markdown、图片、漫画和代码，文字以矢量排版。重做左上角的印章与品牌条。宠物花园新增四季与昼夜、装饰、两款小游戏、每日愿望和 16 枚徽章。网页版新增目录、全文搜索、书签和旋转。

**2.6.0** · 新增离线 3D 宠物花园。五款伙伴可以自由拖动，按住 Ctrl / ⌘ 滚动或双指缩放，重新打开时记住位置和大小。

**2.5.0** · 桌面端顶栏整合为三组液态玻璃胶囊并新增「界面」标签页，支持单标签页独立外观与防抖持久化；Web 与桌面端补齐按页手写撤销/重做、清空确认、渲染重试与密码弹窗（Web 笔迹改存 IndexedDB 并支持 JSON 备份）；MCP 内嵌阅读器支持 `/reader` 直开、即时预览滤镜、中英双语切换与结构化错误码，同时加固本地路径/URI 安全与无障碍体验。

**macOS 2.4.1+** · 在访达中右键点选一份或多份 PDF，选择「打开方式 → 页间 PDF」。已打开的文件会切回原标签页。[设为默认阅读器](docs/INSTALL.zh-CN.md#在访达中打开-pdf)

</details>

## 支持的文件格式

把文件拖进窗口，或按 `⌘O` / `Ctrl+O` 选取，页间会在本机把它排成页面，再用同一套引擎显示。桌面端可使用目录、搜索、双页、纸墨、手写和书签，原文件不会改动。

| 类型 | 格式 |
| --- | --- |
| 电子书 | EPUB、FB2、TXT |
| 文稿 | Word（`.docx`）、Markdown、HTML、CSV、TSV |
| 图片与漫画 | PNG、JPEG、WebP、GIF、BMP、TIFF、SVG、CBZ |
| 代码与配置 | Rust、Python、JavaScript、C/C++、Java、Go、JSON、YAML 等，用等宽字体排版 |

文字、公式、表格和 SVG 都是矢量，放大到 500% 依旧清楚。JPEG 原样嵌入，其他图片无损保存。

![页间打开 EPUB 版《呐喊》，双页对开，左上角是新的印章与品牌条](media/v2.7/epub.webp)

![Markdown 笔记以 230% 显示，文字与公式边缘清晰](media/v2.7/sharp.webp)

[各格式的显示方式与限制](docs/FEATURES.zh-CN.md#支持的文件格式)

## 宠物花园

从书架或顶栏「…」打开「宠物花园」，在四种苞苞和星环里选一只陪你读书。网页版阅读时从「外观 → 界面」进入。

- **会动的伙伴**　伙伴会呼吸、张望、打盹、抱着书看，也会跟着指针转头。阅读时它就在页边，按住可以拖动，按住 `Ctrl` / `⌘` 滚动或双指捏合可调整大小。
- **读书攒露珠**　每读一页、读完一份文档、完成一次番茄钟或专注飞行，都会得到露珠。露珠可以换围巾、耳机等配饰，也可以换石灯笼、池塘、风车和彩虹来布置花园。
- **四季与昼夜**　花园跟随日期和时间变化。冬天飘雪，池塘结冰，入夜后石灯笼和篝火会亮起来。
- **两款小游戏**　「接露珠」限时三十秒，「元素翻牌」要给八种元素的符号和名称配对。
- **愿望与徽章**　每天三个小愿望，另有 16 枚徽章记录阅读、专注和陪伴。

[养成规则与存档位置](docs/FEATURES.zh-CN.md#宠物花园) · [MolAstria 原项目](https://github.com/FelixJiashengFu/chem-research-molastria/tree/48ffd60fc936205a5b9149eb16a9a0036085fb49/public/pet) · [素材使用说明](crates/yejian-desktop/assets/pet/TRADEMARKS.md)

<p>
  <img src="media/v2.7/garden.webp" width="49%" alt="冬日花园里系着围巾的苞苞，旁边是照料页与今天的小愿望">
  <img src="media/v2.7/night.webp" width="49%" alt="夜晚的花园，星环戴着耳机，旁边是装饰商店">
</p>
<p>
  <img src="media/v2.7/catch.webp" width="49%" alt="接露珠小游戏">
  <img src="media/v2.7/memory.webp" width="49%" alt="元素翻牌小游戏">
</p>

## 专注飞行

打开一本书，按 **G**。选好出发地、目的地和时长，点登机牌就能选座。想把终点留作惊喜，可以选「盲盒航线」。

![页间航空登机牌，上海飞东京，25 分钟阅读，座位 3A](media/v2.4/boarding.webp)

起飞后，点倒计时旁的「航图」，可以跟着客机看航线，也可以切到「舷窗视角」看云海。白天是晨光，深色界面下是极光。收起航图，拖动飞行卡片到书页外，或点减号只留倒计时。完成航程后，护照会盖上目的地印章。

![夜航地图，客机沿上海到东京的大圆航线飞行](media/v2.4/flight.webp)

声音默认关闭。在「专注飞行 → 声音」里可以试听、调节音量，单独选择机舱环境声与翻页声。桌面端另有书签和番茄钟提示。全部声音在设备上合成，航图也可离线使用。[试听 17 秒混音](https://raw.githubusercontent.com/FelixJiashengFu/Yejian-PDF/main/media/v2.4/sounds.m4a)

<img src="media/novel/daynight.png" width="100%" alt="同一跨页的夜读与昼读：左半夜航背景配黑金纸墨，右半海盐背景配原色纸墨">

<p align="center"><sub>鲁迅《故乡》，页间 PDF 实机截图。左半是夜读，右半是昼读，取自同一跨页的两张截图。</sub></p>

## 夜读 · 幽邃

关掉顶灯以后，屏幕不该是一块发亮的白板。夜航背景压住四周，黑金纸墨把页面沉进暗处，只留字迹泛着暖光。星空、墨夜、松烟、夜紫这些深色组合都是为夜里读长文准备的。

![夜航背景配黑金纸墨，双页对开阅读《故乡》开篇](media/novel/dark.png)

## 昼读 · 明亮

白天读书要的是通透。海盐背景是一层很淡的天青，原色纸墨保留纯白页面和墨黑字迹，像在窗边摊开一本新印的书。宣纸、雪白、晨曦、青瓷适合不同的光线。

![海盐背景配原色纸墨，双页对开阅读《社戏》结尾](media/novel/light.png)

## 360 种搭配

背景控制页面之外的环境，纸墨控制页面本身。两者独立选择，24 种背景乘 15 种纸墨，共 360 种搭配，可以按屏幕、光线和心情慢慢调。

<table>
<tr>
<td width="50%"><img src="media/novel/appearance.png" alt="外观面板：15 种纸墨与自定义纸墨"></td>
<td width="50%"><img src="media/novel/toc.png" alt="真实 PDF 目录与羊皮纸纸墨"></td>
</tr>
<tr>
<td><sub><b>外观面板</b>：背景、纸墨、清晰度分开调。图为星空背景与夜间纸墨。</sub></td>
<td><sub><b>章节目录</b>：读取 PDF 自带书签，长篇按章节跳转。图为宣纸背景与羊皮纸纸墨。</sub></td>
</tr>
</table>

## 液态玻璃

工具条、侧栏、外观面板和页码胶囊都是浮在背景上的玻璃。夜里是深色玻璃，只透出背景的冷蓝；白天换成白玻璃，跟着纸页一起明亮。背景是深是浅，界面自动跟随，也可以在外观面板里手动指定。

![深浅两种玻璃的工具条与页码胶囊特写](media/glass/detail.png)

光学做法参照 [Liquid Glass UI](https://github.com/bilalgursen/liquid-glass)（MIT），在 egui 里用网格重新实现：

- **磨砂与折射**：玻璃下面是背景的模糊、提饱和副本，靠近边缘时采样被拉向中心，形成一圈轻微的折射。
- **光**：边缘一圈菲涅尔亮带和顶部反光；轮廓线从左上方受光，背光一侧保留 0.6 的亮度。
- **手感**：按钮悬停时像水滴一样轻轻晃动，按下会收缩，并从按压的位置亮起；分段控件的选中镜片顺着弹簧滑到新选项。弹簧参数沿用原库。
- **不留硬边**：页面滚到工具条下方时融进背景，玻璃的阴影可以落在纸页上。

MCP 交互阅读器 `mcp/ui/reader.html` 用 CSS `backdrop-filter` 做同一套玻璃。在 Chromium 内核的宿主里，每块玻璃还会按自身尺寸生成位移贴图，弯折背后的画面；其他浏览器退回普通磨砂。

![MCP 交互阅读器的液态玻璃界面](media/glass/mcp-reader.jpg)

## 阅读与整理

- **高分屏阅读**。桌面端依据视口和屏幕像素密度渲染 PDF，单页尺寸超过 3,072 物理像素时改用 1,024 像素分块。支持 25%–500% 缩放、适宽和适页。
- **24 种背景与 15 种纸墨**。背景可选本地图片并调整暗度和虚化。智能保图在纸墨换色时保留图像的色彩层次，查看要求颜色准确的图表时可切回「原色」。
- **定位和整理**。支持文档标签、真实 PDF 目录、缩略图、全文及正则搜索、框选文字、书签、高亮、页内笔记和 Markdown 导出。
- **手写批注**。按 `P` 或底部的笔形按钮，用鼠标、数位笔、触摸屏书写，可选钢笔与荧光笔、粗细、橡皮擦和撤销；笔迹按页保存，缩放和旋转后仍贴在原文上。iPad 上 Apple Pencil 一碰就能写，手指照常滚动。
- **阅读与 PDF 工具**。可用标尺、可拖动缩放的番茄钟、专注飞行（登机牌 / 离线大圆航线图 / 选座 / 盲盒航线 / 飞行护照印章与航程日志，按 `G` 打开）和本地阅读统计，工具箱支持提取、拆分、合并、旋转及高分辨率图片导出。

![全文搜索「希望」，命中项在《呐喊》自序中高亮](media/novel/search.png)

<details>
<summary>关于这些截图</summary>

截图里的书是鲁迅短篇小说集《呐喊》全 15 篇（含自序）。鲁迅于 1936 年去世，作品已进入公有领域。正文取自 [Ac-heron/luxun](https://github.com/Ac-heron/luxun) 的整理本，去掉了编者注释，用思源宋体（Noto Serif CJK SC，SIL OFL）排成 148×210 mm、153 页、带章节书签的 PDF，放在 [`media/demo/nahan-luxun.pdf`](media/demo/nahan-luxun.pdf)。

所有画面都由桌面端自带的截图模式在 2 倍像素密度下输出，未经修图。页首的昼夜对比图是同一跨页两张截图各取一半拼接。可以用下面的命令自己复现：

```bash
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 64 --dual --zoom 118 \
  --bg night_voyage --ink black_gold --window 1600x1000 --qa-screenshot dark.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 150 --dual --zoom 118 \
  --bg sea_salt --ink original --window 1600x1000 --qa-screenshot light.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 74 --zoom 118 \
  --bg starry_sky --ink night --panel appearance --window 1600x1000 --qa-screenshot appearance.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 79 --dual --zoom 105 \
  --bg rice_paper --ink parchment --panel toc --window 1600x1000 --qa-screenshot toc.png
./target/release/yejian-pdf media/demo/nahan-luxun.pdf --page 8 --zoom 130 \
  --bg none --ink ink_gray --search 希望 --window 1600x1000 --qa-screenshot search.png
```

</details>

## iPad 与网页版

首次加载需要联网。离线阅读前，请等浏览器完成缓存。示例书和可导出的 3D 模型在首次使用时下载，浏览器清理缓存后需要重新联网。个人文件不会进入应用的离线资源缓存。

在 iPad 的 Safari 里打开 [https://felixjiashengfu.github.io/Yejian-PDF/](https://felixjiashengfu.github.io/Yejian-PDF/)，点「分享 → 添加到主屏幕」，页间就像 App 一样从主屏幕启动，离线也能用。网页版和桌面端是同一套 Rust 代码：同样的液态玻璃界面、楷体品牌条、24 种背景与 15 种纸墨，编译成 WebAssembly 在本机运行。

- **打开文件**：从「文件」App、iCloud 云盘或其他 App 的存储里选 PDF、EPUB、Word、Markdown、图片等文件，也可以在分屏时直接拖进来。文件只在设备上打开，不会上传。
- **目录、搜索与书签**：2.7 起，顶栏可以打开目录和书签，`Ctrl` / `⌘` + `F` 搜索全文，`Ctrl` / `⌘` + `D` 收藏当前页，`Shift` + `R` 旋转页面。
- **缩放**：双指捏合，以手指中心为锚点平滑缩放；外接键盘和触控板同样支持 ⌘ + 滚轮与捏合。
- **Apple Pencil 手写**：笔尖一碰页面就能写，手指照常滚动；笔迹保存在浏览器本地。
- **记住进度**：每本书读到哪一页、书签、旋转方向与专注飞行护照记录均保存在浏览器本地，下次打开自动续读。
- **引擎**：浏览器里没有 PDFium，网页版用纯 Rust 的 Hayro 渲染。

源码在 [`crates/yejian-web`](crates/yejian-web)，本地构建用 `scripts/build_web.sh`，合并到 main 后由 GitHub Actions 自动发布。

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
| [`crates/yejian-core`](crates/yejian-core) | PDF 引擎、多格式导入、纸墨与渲染、搜索、工具箱、存储 |
| [`crates/yejian-desktop`](crates/yejian-desktop) | 原生桌面应用 `yejian-pdf`；液态玻璃在 `glass.rs`（光学与弹簧）和 `glass_ui.rs`（控件） |
| [`crates/yejian-web`](crates/yejian-web) | iPad / 浏览器网页版（WebAssembly），与桌面端共用界面代码 |
| [`crates/yejian-mcp`](crates/yejian-mcp) | MCP 服务与命令行 `yejian-pdf-mcp` |
| [`mcp`](mcp) | 交互阅读器、客户端模板、Docker 配置和内置示例 |

Rust 工作区源码采用 MIT 许可。历史 v1.1.0 桌面安装包与介绍素材沿用原有发布与权利声明。 [源码许可证](LICENSE)

v1.1.0 Windows x64 和 macOS Universal 安装包、介绍视频及原版截图仍可在旧版发布页找到。 [历史发布页](https://github.com/FelixJiashengFu/Yejian-PDF/releases/tag/v1.1.0) · [旧版校验值](SHA256SUMS.txt) · [旧版视频文稿](docs/VIDEO-SCRIPT.zh-CN.md)

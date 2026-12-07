import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  PDFDocument, PDFName, PDFString, StandardFonts, concatTransformationMatrix,
  drawObject, popGraphicsState, pushGraphicsState, rgb,
} from 'pdf-lib';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const outPath = process.argv[2]
  ? path.resolve(process.argv[2])
  : path.resolve(__dirname, '..', 'assets', 'sample-yejian.pdf');

async function generate() {
  const pdfDoc = await PDFDocument.create();
  pdfDoc.setTitle('Yejian PDF 2.0 - Pure Reading Sample');
  pdfDoc.setAuthor('Yejian PDF');
  pdfDoc.setSubject('Reading Backgrounds, Paper-Ink Themes, Local PDF Parsing');
  pdfDoc.setKeywords(['Yejian PDF', 'MCP', 'PDFium', 'Paper Ink', 'Reading']);
  pdfDoc.setCreator('Yejian PDF MCP Sample Generator');
  pdfDoc.setProducer('pdf-lib');
  pdfDoc.setCreationDate(new Date('2026-12-06T00:00:00Z'));
  pdfDoc.setModificationDate(new Date('2026-12-06T00:00:00Z'));

  const fontRegular = await pdfDoc.embedFont(StandardFonts.Helvetica);
  const fontBold = await pdfDoc.embedFont(StandardFonts.HelveticaBold);
  const fontMono = await pdfDoc.embedFont(StandardFonts.Courier);

  // Page 1: Intro, 24 backgrounds & 15 paper-ink themes, 4-swatch strip
  const p1 = pdfDoc.addPage([595, 842]);
  p1.drawRectangle({ x: 0, y: 0, width: 595, height: 842, color: rgb(0.99, 0.99, 0.98) });

  p1.drawText('YEJIAN PDF 2.0', {
    x: 56,
    y: 772,
    size: 11,
    font: fontBold,
    color: rgb(0.45, 0.42, 0.38),
  });
  p1.drawText('Pure, Quiet, Focused Reading Space', {
    x: 56,
    y: 734,
    size: 24,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });
  p1.drawText('Built-in sample for the native reader and MCP service', {
    x: 56,
    y: 708,
    size: 12,
    font: fontRegular,
    color: rgb(0.35, 0.37, 0.41),
  });
  p1.drawLine({
    start: { x: 56, y: 690 },
    end: { x: 539, y: 690 },
    thickness: 1,
    color: rgb(0.84, 0.84, 0.82),
  });

  const introLines = [
    'Yejian PDF (Ye Jian) centers the document and reduces interface noise so your attention',
    'returns to the text. Background environments and page paper-ink themes can be combined',
    'independently: 24 reading backgrounds x 15 paper-ink themes = 360 preset combinations,',
    'plus custom image backgrounds and custom paper/text colors.',
  ];
  let y = 660;
  for (const line of introLines) {
    p1.drawText(line, { x: 56, y, size: 11.5, font: fontRegular, color: rgb(0.16, 0.18, 0.21) });
    y -= 18;
  }

  p1.drawText('Four Reading Background Groups (24 Presets)', {
    x: 56,
    y: 566,
    size: 14,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });

  const bgGroups = [
    '1. Solid (6): Rice Paper, Snow White, Cyan Mist, Sand Beige, Ink Night, Pine Soot',
    '2. Gradient (6): Dawn, Dusk Cloud, Distant Mountain, Sea Salt, Night Voyage, Aurora',
    '3. Texture (6): Linen, Paper Grain, Marble, Wood Desk, Terrazzo, Charcoal',
    '4. Atmosphere (6): Starry Sky, Candlelight, Rain Window, Tundra, Sunset, Blank Space',
  ];
  y = 542;
  for (const item of bgGroups) {
    p1.drawText(item, { x: 64, y, size: 10.5, font: fontRegular, color: rgb(0.2, 0.22, 0.25) });
    y -= 18;
  }

  p1.drawText('Fifteen Paper-Ink Page Themes', {
    x: 56,
    y: 446,
    size: 14,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });

  const inkLines = [
    'Original, Night, Pure Black, Ink Gray, Night Color, Eye Care, Parchment, Grayscale,',
    'Forest, Ocean Night, Rose, Black Gold, Celadon, Amber, Night Purple.',
    'Smart Image Preservation keeps detected raster images in color under other themes.',
    'Select Original when you need to inspect exact chart or photograph colors.',
  ];
  y = 422;
  for (const item of inkLines) {
    p1.drawText(item, { x: 64, y, size: 10.5, font: fontRegular, color: rgb(0.2, 0.22, 0.25) });
    y -= 18;
  }

  p1.drawText('Color Swatch Reference Strip (for Theme Mapping Verification)', {
    x: 56,
    y: 320,
    size: 12,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });

  const swatches = [
    { label: 'Crimson', color: rgb(0.78, 0.18, 0.22) },
    { label: 'Cobalt', color: rgb(0.16, 0.38, 0.76) },
    { label: 'Emerald', color: rgb(0.15, 0.58, 0.38) },
    { label: 'Amber', color: rgb(0.84, 0.56, 0.12) },
  ];
  swatches.forEach((swatch, idx) => {
    const sx = 64 + idx * 120;
    p1.drawRectangle({ x: sx, y: 248, width: 96, height: 52, color: swatch.color });
    p1.drawText(swatch.label, { x: sx + 8, y: 230, size: 10, font: fontBold, color: rgb(0.15, 0.17, 0.2) });
  });

  p1.drawText('Page 1 of 3  |  Yejian PDF 2.0 Sample', {
    x: 56,
    y: 44,
    size: 9.5,
    font: fontMono,
    color: rgb(0.45, 0.45, 0.45),
  });

  // Page 2: Local Parsing, Navigation, Zoom, Reading Memory & Shortcuts
  const p2 = pdfDoc.addPage([595, 842]);
  p2.drawRectangle({ x: 0, y: 0, width: 595, height: 842, color: rgb(0.99, 0.99, 0.98) });

  p2.drawText('Local PDF Parsing, Navigation & Reading Memory', {
    x: 56,
    y: 756,
    size: 18,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });

  const p2Paragraphs = [
    '1. Local Parsing Without Cloud Uploads',
    'Yejian PDF uses PDFium when available, with Hayro as a local rendering fallback.',
    'Documents are read and parsed directly on your device with no account login required.',
    'Use PDFium to open password-protected documents with the correct password.',
    '',
    '2. Smooth Continuous Scrolling, Zoom & Thumbnails',
    'The desktop reader supports 25% to 500% zoom, Fit Width (0), and facing pages.',
    'Visible pages and high-zoom tiles are rendered at the screen pixel density.',
    'Press T for thumbnails and the outline, or Ctrl/Cmd+F to search.',
    '',
    '3. Local Reading Position & Appearance Memory',
    'Yejian PDF remembers page number, relative in-page offset, background, paper-ink theme,',
    'and zoom level keyed locally by file name and file size.',
  ];
  y = 716;
  for (const line of p2Paragraphs) {
    if (line === '') {
      y -= 10;
      continue;
    }
    const isHeader = /^\d+\./.test(line);
    p2.drawText(line, {
      x: 56,
      y,
      size: isHeader ? 12.5 : 10.8,
      font: isHeader ? fontBold : fontRegular,
      color: isHeader ? rgb(0.1, 0.12, 0.15) : rgb(0.22, 0.24, 0.28),
    });
    y -= 18;
  }

  p2.drawText('Keyboard Shortcuts Quick Reference', {
    x: 56,
    y: 416,
    size: 13.5,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });

  const shortcuts = [
    ['Ctrl+O / Cmd+O', 'Open PDF file'],
    ['B', 'Toggle appearance panel (Background & Paper-Ink)'],
    ['T', 'Toggle page thumbnail directory'],
    ['F', 'Toggle fullscreen reading mode'],
    ['Left / Right', 'Previous page / Next page'],
    ['+ / -', 'Zoom in / Zoom out (10% step)'],
    ['0', 'Reset to fit width'],
    ['Ctrl/Cmd + Wheel', 'Continuous zoom'],
    ['Esc', 'Close active panel or exit fullscreen'],
  ];

  y = 388;
  for (const [key, desc] of shortcuts) {
    p2.drawRectangle({ x: 56, y: y - 5, width: 483, height: 22, color: rgb(0.95, 0.95, 0.93) });
    p2.drawText(key, { x: 64, y, size: 10, font: fontMono, color: rgb(0.14, 0.25, 0.45) });
    p2.drawText(desc, { x: 215, y, size: 10, font: fontRegular, color: rgb(0.2, 0.22, 0.25) });
    y -= 26;
  }

  p2.drawText('Page 2 of 3  |  Yejian PDF 2.0 Sample', {
    x: 56,
    y: 44,
    size: 9.5,
    font: fontMono,
    color: rgb(0.45, 0.45, 0.45),
  });

  // Page 3: Vector Chart & Theme Behavior
  const p3 = pdfDoc.addPage([595, 842]);
  p3.drawRectangle({ x: 0, y: 0, width: 595, height: 842, color: rgb(0.99, 0.99, 0.98) });

  p3.drawText('Vector Chart & Theme Behavior Comparison', {
    x: 56,
    y: 756,
    size: 18,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });
  p3.drawText(
    'Compare this vector chart with the embedded raster color strip below it.',
    { x: 56, y: 730, size: 11, font: fontRegular, color: rgb(0.25, 0.27, 0.3) }
  );

  // Chart frame
  p3.drawRectangle({
    x: 72,
    y: 360,
    width: 450,
    height: 300,
    borderColor: rgb(0.75, 0.77, 0.8),
    borderWidth: 1,
    color: rgb(0.97, 0.97, 0.96),
  });

  const bars = [
    { label: 'Focus', value: 220, pct: '92%', color: rgb(0.78, 0.18, 0.22) },
    { label: 'Calm', value: 195, pct: '84%', color: rgb(0.16, 0.38, 0.76) },
    { label: 'Speed', value: 175, pct: '76%', color: rgb(0.15, 0.58, 0.38) },
    { label: 'Clarity', value: 235, pct: '96%', color: rgb(0.84, 0.56, 0.12) },
  ];

  bars.forEach((bar, i) => {
    const bx = 112 + i * 98;
    p3.drawRectangle({ x: bx, y: 400, width: 52, height: bar.value, color: bar.color });
    p3.drawText(bar.pct, {
      x: bx + 11,
      y: 406 + bar.value,
      size: 10,
      font: fontBold,
      color: rgb(0.15, 0.17, 0.2),
    });
    p3.drawText(bar.label, {
      x: bx + 6,
      y: 378,
      size: 10,
      font: fontBold,
      color: rgb(0.2, 0.22, 0.25),
    });
  });

  p3.drawText('Embedded raster color strip', {
    x: 56,
    y: 310,
    size: 12.5,
    font: fontBold,
    color: rgb(0.11, 0.12, 0.14),
  });
  p3.drawText(
    'Enable Smart Image Preservation and switch to Night to compare the two.',
    { x: 56, y: 289, size: 10, font: fontRegular, color: rgb(0.25, 0.27, 0.3) }
  );

  const ctx = pdfDoc.context;
  const rasterWidth = 120;
  const rasterHeight = 16;
  const pixels = new Uint8Array(rasterWidth * rasterHeight * 3);
  for (let y = 0; y < rasterHeight; y++) {
    for (let x = 0; x < rasterWidth; x++) {
      const { red, green, blue } = swatches[Math.floor(x / 30)].color;
      pixels.set([red, green, blue].map(channel => Math.round(255 * channel)), (y * rasterWidth + x) * 3);
    }
  }
  const image = ctx.register(ctx.flateStream(pixels, {
    Type: 'XObject', Subtype: 'Image', Width: rasterWidth, Height: rasterHeight,
    ColorSpace: 'DeviceRGB', BitsPerComponent: 8,
  }));
  const imageName = p3.node.newXObject('ColorStrip', image);
  p3.pushOperators(
    pushGraphicsState(),
    concatTransformationMatrix(450, 0, 0, 32, 72, 230),
    drawObject(imageName),
    popGraphicsState(),
  );

  p3.drawText('Page 3 of 3  |  Yejian PDF 2.0 Sample', {
    x: 56,
    y: 44,
    size: 9.5,
    font: fontMono,
    color: rgb(0.45, 0.45, 0.45),
  });

  const sections = [
    { title: 'Reading and appearance', page: p1 },
    { title: 'Navigation and shortcuts', page: p2 },
    { title: 'Chart and image colors', page: p3 },
  ];
  const outlineRoot = ctx.nextRef();
  const outlines = sections.map(() => ctx.nextRef());
  const destination = (page) => [page.ref, PDFName.of('Fit')];
  sections.forEach(({ title, page }, i) => {
    const item = ctx.obj({ Title: PDFString.of(title), Parent: outlineRoot, Dest: destination(page) });
    if (i > 0) item.set(PDFName.of('Prev'), outlines[i - 1]);
    if (i + 1 < outlines.length) item.set(PDFName.of('Next'), outlines[i + 1]);
    ctx.assign(outlines[i], item);
  });
  ctx.assign(outlineRoot, ctx.obj({
    Type: 'Outlines', First: outlines[0], Last: outlines[2], Count: outlines.length,
  }));
  pdfDoc.catalog.set(PDFName.of('Outlines'), outlineRoot);

  p1.drawText('Go to the color chart on page 3', {
    x: 56, y: 165, size: 11, font: fontBold, color: rgb(0.18, 0.32, 0.55),
  });
  p1.node.addAnnot(ctx.register(ctx.obj({
    Type: 'Annot', Subtype: 'Link', Rect: [56, 162, 250, 178],
    Border: [0, 0, 0], Dest: destination(p3),
  })));

  await fs.mkdir(path.dirname(outPath), { recursive: true });
  const bytes = await pdfDoc.save();
  await fs.writeFile(outPath, bytes);
  console.log(`Generated ${outPath} (${bytes.byteLength} bytes)`);
}

generate().catch((err) => {
  console.error(err);
  process.exit(1);
});

import type { SKRSContext2D } from '@napi-rs/canvas';
import type { BackgroundPreset, ResolvedPaperInk } from '../data/presets.js';

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [h / 6, s, l];
}

function hueToRgb(p: number, q: number, t: number): number {
  let tt = t;
  if (tt < 0) tt += 1;
  if (tt > 1) tt -= 1;
  if (tt < 1 / 6) return p + (q - p) * 6 * tt;
  if (tt < 1 / 2) return q;
  if (tt < 2 / 3) return p + (q - p) * (2 / 3 - tt) * 6;
  return p;
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const r = Math.round(hueToRgb(p, q, h + 1 / 3) * 255);
  const g = Math.round(hueToRgb(p, q, h) * 255);
  const b = Math.round(hueToRgb(p, q, h - 1 / 3) * 255);
  return [r, g, b];
}

export function applyPaperInkToPixels(
  data: Uint8ClampedArray,
  theme: ResolvedPaperInk
): void {
  if (theme.mode === 'original') {
    return;
  }

  if (theme.mode === 'duotone') {
    const pr = theme.paper.rgb.r;
    const pg = theme.paper.rgb.g;
    const pb = theme.paper.rgb.b;
    const ir = theme.ink.rgb.r;
    const ig = theme.ink.rgb.g;
    const ib = theme.ink.rgb.b;

    for (let i = 0; i < data.length; i += 4) {
      const a = data[i + 3];
      if (a === 0) continue;
      // Perceptual luminance 0..1 (0 = black ink, 1 = white paper)
      const lum = (0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]) / 255;
      data[i] = Math.round(ir + (pr - ir) * lum);
      data[i + 1] = Math.round(ig + (pg - ig) * lum);
      data[i + 2] = Math.round(ib + (pb - ib) * lum);
    }
    return;
  }

  // night_color: invert lightness into dark palette while preserving hue & softening glare
  for (let i = 0; i < data.length; i += 4) {
    const a = data[i + 3];
    if (a === 0) continue;
    const [h, s, l] = rgbToHsl(data[i], data[i + 1], data[i + 2]);
    const targetL = 0.085 + (1 - l) * 0.82;
    const targetS = Math.min(1, s * 0.88);
    const [nr, ng, nb] = hslToRgb(h, targetS, targetL);
    data[i] = nr;
    data[i + 1] = ng;
    data[i + 2] = nb;
  }
}

function deterministicRand(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (1664525 * s + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

export function paintYejianBackground(
  ctx: SKRSContext2D,
  width: number,
  height: number,
  bg: BackgroundPreset,
  options?: { dimPercent?: number; blurPx?: number }
): void {
  ctx.save();

  // Base fill or gradient
  if (bg.gradientStops && bg.gradientStops.length >= 2) {
    const grad = ctx.createLinearGradient(0, 0, width * 0.85, height);
    const count = bg.gradientStops.length;
    bg.gradientStops.forEach((stop, i) => {
      grad.addColorStop(i / (count - 1), stop);
    });
    ctx.fillStyle = grad;
  } else {
    ctx.fillStyle = bg.baseColor;
  }
  ctx.fillRect(0, 0, width, height);

  const rand = deterministicRand(
    bg.id.split('').reduce((acc, ch) => acc * 31 + ch.charCodeAt(0), 7)
  );

  // Texture overlays
  if (bg.textureKind === 'linen') {
    ctx.strokeStyle = 'rgba(120, 105, 82, 0.08)';
    ctx.lineWidth = 1;
    for (let x = 0; x < width; x += 6) {
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, height);
      ctx.stroke();
    }
    for (let y = 0; y < height; y += 6) {
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(width, y);
      ctx.stroke();
    }
  } else if (bg.textureKind === 'paper_grain' || bg.textureKind === 'charcoal') {
    const isDark = bg.polarity === 'dark';
    for (let i = 0; i < 900; i++) {
      const x = rand() * width;
      const y = rand() * height;
      const r = 0.6 + rand() * 1.4;
      ctx.fillStyle = isDark
        ? `rgba(255,255,255,${0.02 + rand() * 0.04})`
        : `rgba(90,75,55,${0.02 + rand() * 0.04})`;
      ctx.fillRect(x, y, r, r);
    }
  } else if (bg.textureKind === 'marble') {
    ctx.strokeStyle = 'rgba(150, 158, 166, 0.22)';
    for (let i = 0; i < 10; i++) {
      ctx.lineWidth = 1 + rand() * 2;
      ctx.beginPath();
      let x = rand() * width;
      let y = 0;
      ctx.moveTo(x, y);
      for (let step = 1; step <= 6; step++) {
        x += (rand() - 0.45) * (width * 0.24);
        y = (height / 6) * step;
        ctx.lineTo(x, y);
      }
      ctx.stroke();
    }
  } else if (bg.textureKind === 'wood_desk') {
    for (let y = 0; y < height; y += 10) {
      ctx.strokeStyle =
        y % 20 === 0 ? 'rgba(18, 11, 7, 0.26)' : 'rgba(92, 66, 48, 0.16)';
      ctx.lineWidth = 2 + rand() * 3;
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.bezierCurveTo(
        width * 0.33,
        y + (rand() - 0.5) * 14,
        width * 0.66,
        y + (rand() - 0.5) * 14,
        width,
        y
      );
      ctx.stroke();
    }
  } else if (bg.textureKind === 'terrazzo') {
    const chips = ['#B8A99A', '#8E9B97', '#C88D74', '#A7B0B5', '#D6C8AF'];
    for (let i = 0; i < 220; i++) {
      const cx = rand() * width;
      const cy = rand() * height;
      const size = 2 + rand() * 6;
      ctx.fillStyle = chips[Math.floor(rand() * chips.length)];
      ctx.globalAlpha = 0.42;
      ctx.beginPath();
      ctx.moveTo(cx, cy);
      ctx.lineTo(cx + size, cy + (rand() - 0.5) * size);
      ctx.lineTo(cx + (rand() - 0.5) * size, cy + size);
      ctx.closePath();
      ctx.fill();
    }
    ctx.globalAlpha = 1;
  }

  // Atmosphere overlays
  if (bg.atmosphereKind === 'starry_sky') {
    const glow = ctx.createRadialGradient(
      width * 0.25,
      height * 0.22,
      20,
      width * 0.4,
      height * 0.4,
      Math.max(width, height) * 0.75
    );
    glow.addColorStop(0, 'rgba(64, 108, 178, 0.24)');
    glow.addColorStop(1, 'rgba(12, 18, 32, 0)');
    ctx.fillStyle = glow;
    ctx.fillRect(0, 0, width, height);

    for (let i = 0; i < 160; i++) {
      const x = rand() * width;
      const y = rand() * height;
      const radius = 0.6 + rand() * 1.5;
      ctx.fillStyle = `rgba(235, 242, 255, ${0.25 + rand() * 0.65})`;
      ctx.beginPath();
      ctx.arc(x, y, radius, 0, Math.PI * 2);
      ctx.fill();
    }
  } else if (bg.atmosphereKind === 'candlelight') {
    const glow = ctx.createRadialGradient(
      width * 0.5,
      height * 0.45,
      10,
      width * 0.5,
      height * 0.5,
      Math.max(width, height) * 0.68
    );
    glow.addColorStop(0, 'rgba(232, 152, 72, 0.32)');
    glow.addColorStop(0.5, 'rgba(130, 72, 34, 0.16)');
    glow.addColorStop(1, 'rgba(20, 14, 11, 0.55)');
    ctx.fillStyle = glow;
    ctx.fillRect(0, 0, width, height);
  } else if (bg.atmosphereKind === 'rain_window') {
    for (let i = 0; i < 45; i++) {
      const bx = rand() * width;
      const by = rand() * height;
      const br = 8 + rand() * 24;
      ctx.fillStyle = `rgba(150, 195, 225, ${0.04 + rand() * 0.08})`;
      ctx.beginPath();
      ctx.arc(bx, by, br, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.strokeStyle = 'rgba(195, 220, 240, 0.16)';
    ctx.lineWidth = 1.1;
    for (let i = 0; i < 55; i++) {
      const sx = rand() * width;
      const sy = rand() * height;
      const len = 18 + rand() * 48;
      ctx.beginPath();
      ctx.moveTo(sx, sy);
      ctx.lineTo(sx - 4, sy + len);
      ctx.stroke();
    }
  } else if (bg.atmosphereKind === 'tundra') {
    const mist = ctx.createLinearGradient(0, 0, 0, height);
    mist.addColorStop(0, 'rgba(54, 82, 74, 0.25)');
    mist.addColorStop(0.55, 'rgba(28, 42, 38, 0.1)');
    mist.addColorStop(1, 'rgba(12, 18, 16, 0.45)');
    ctx.fillStyle = mist;
    ctx.fillRect(0, 0, width, height);
  } else if (bg.atmosphereKind === 'sunset') {
    const horizon = ctx.createRadialGradient(
      width * 0.5,
      height * 0.78,
      15,
      width * 0.5,
      height * 0.72,
      Math.max(width, height) * 0.72
    );
    horizon.addColorStop(0, 'rgba(235, 132, 78, 0.42)');
    horizon.addColorStop(0.45, 'rgba(148, 72, 86, 0.24)');
    horizon.addColorStop(1, 'rgba(30, 22, 34, 0)');
    ctx.fillStyle = horizon;
    ctx.fillRect(0, 0, width, height);
  } else if (bg.atmosphereKind === 'blank_space') {
    const vignette = ctx.createRadialGradient(
      width * 0.5,
      height * 0.45,
      Math.min(width, height) * 0.2,
      width * 0.5,
      height * 0.5,
      Math.max(width, height) * 0.8
    );
    vignette.addColorStop(0, 'rgba(255, 255, 255, 0.35)');
    vignette.addColorStop(1, 'rgba(205, 200, 192, 0.22)');
    ctx.fillStyle = vignette;
    ctx.fillRect(0, 0, width, height);
  }

  // Optional blur simulation (0-16px) via soft translucent veil when requested
  const blurPx = Math.max(0, Math.min(16, options?.blurPx ?? 0));
  if (blurPx > 0) {
    const alpha = Math.min(0.32, (blurPx / 16) * 0.28);
    ctx.fillStyle = bg.baseColor;
    ctx.globalAlpha = alpha;
    ctx.fillRect(0, 0, width, height);
    ctx.globalAlpha = 1;
  }

  // Background dimming (0% - 60%, matching Yejian PDF 1.1.0)
  const dimPercent = Math.max(0, Math.min(60, options?.dimPercent ?? 0));
  if (dimPercent > 0) {
    ctx.fillStyle = `rgba(0, 0, 0, ${(dimPercent / 100).toFixed(3)})`;
    ctx.fillRect(0, 0, width, height);
  }

  ctx.restore();
}

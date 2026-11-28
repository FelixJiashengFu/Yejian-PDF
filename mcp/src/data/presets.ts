import { normalizeHexColor, type NormalizedColor } from '../utils/security.js';

export type BackgroundGroup = 'solid' | 'gradient' | 'texture' | 'atmosphere';
export type Polarity = 'light' | 'dark';

export type TextureKind =
  | 'linen'
  | 'paper_grain'
  | 'marble'
  | 'wood_desk'
  | 'terrazzo'
  | 'charcoal';

export type AtmosphereKind =
  | 'starry_sky'
  | 'candlelight'
  | 'rain_window'
  | 'tundra'
  | 'sunset'
  | 'blank_space';

export interface BackgroundPreset {
  id: string;
  nameZh: string;
  nameEn: string;
  group: BackgroundGroup;
  groupZh: string;
  polarity: Polarity;
  descriptionZh: string;
  descriptionEn: string;
  baseColor: string;
  secondaryColor?: string;
  gradientStops?: string[];
  textureKind?: TextureKind;
  atmosphereKind?: AtmosphereKind;
}

export type PaperInkMode = 'original' | 'duotone' | 'night_color';

export interface PaperInkPreset {
  id: string;
  nameZh: string;
  nameEn: string;
  mode: PaperInkMode;
  polarity: Polarity;
  paperColor: string;
  inkColor: string;
  descriptionZh: string;
  descriptionEn: string;
  caveatZh?: string;
  caveatEn?: string;
}

export interface ResolvedPaperInk {
  id: string;
  nameZh: string;
  nameEn: string;
  mode: PaperInkMode;
  polarity: Polarity;
  paper: NormalizedColor;
  ink: NormalizedColor;
  isCustom: boolean;
}

export const BACKGROUNDS: readonly BackgroundPreset[] = [
  // 1. 素色 (Solid - 6)
  {
    id: 'rice_paper',
    nameZh: '宣纸',
    nameEn: 'Rice Paper',
    group: 'solid',
    groupZh: '素色',
    polarity: 'light',
    descriptionZh: '温润柔和的浅米白底色，适合日常专注阅读',
    descriptionEn: 'Warm, gentle off-white rice paper tone for focused daytime reading',
    baseColor: '#F3EFE6',
  },
  {
    id: 'snow_white',
    nameZh: '雪白',
    nameEn: 'Snow White',
    group: 'solid',
    groupZh: '素色',
    polarity: 'light',
    descriptionZh: '干净通透的纯净亮白背景',
    descriptionEn: 'Clean, crisp bright white canvas background',
    baseColor: '#F6F7F9',
  },
  {
    id: 'cyan_mist',
    nameZh: '青雾',
    nameEn: 'Cyan Mist',
    group: 'solid',
    groupZh: '素色',
    polarity: 'light',
    descriptionZh: '清淡微凉的青灰调浅色背景',
    descriptionEn: 'Subtle cool cyan-tinted mist background',
    baseColor: '#E5ECEA',
  },
  {
    id: 'sand_beige',
    nameZh: '米沙',
    nameEn: 'Sand Beige',
    group: 'solid',
    groupZh: '素色',
    polarity: 'light',
    descriptionZh: '柔和自然的暖沙色背景',
    descriptionEn: 'Soft, natural warm sand background',
    baseColor: '#EAE1D0',
  },
  {
    id: 'ink_night',
    nameZh: '墨夜',
    nameEn: 'Ink Night',
    group: 'solid',
    groupZh: '素色',
    polarity: 'dark',
    descriptionZh: '沉静深邃的墨黑夜间背景',
    descriptionEn: 'Deep, calm ink-black night background',
    baseColor: '#12151B',
  },
  {
    id: 'pine_soot',
    nameZh: '松烟',
    nameEn: 'Pine Soot',
    group: 'solid',
    groupZh: '素色',
    polarity: 'dark',
    descriptionZh: '温润不刺眼的深炭灰松烟色背景',
    descriptionEn: 'Soft charcoal pine-soot dark background',
    baseColor: '#1E2126',
  },

  // 2. 渐变 (Gradient - 6)
  {
    id: 'dawn',
    nameZh: '晨曦',
    nameEn: 'Dawn',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'light',
    descriptionZh: '清晨微光般的柔金与浅桃色渐变',
    descriptionEn: 'Gentle morning glow gradient from warm ivory to pale peach',
    baseColor: '#F7EFE2',
    gradientStops: ['#FBF7F0', '#F5E4D3', '#E7D8DE'],
  },
  {
    id: 'dusk_cloud',
    nameZh: '暮云',
    nameEn: 'Dusk Cloud',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'dark',
    descriptionZh: '傍晚天际暮云般的深蓝紫与暗赭渐变',
    descriptionEn: 'Evening twilight gradient of slate violet and muted dusk',
    baseColor: '#252638',
    gradientStops: ['#1A1D2C', '#2E2A42', '#473644'],
  },
  {
    id: 'distant_mountain',
    nameZh: '远山',
    nameEn: 'Distant Mountain',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'light',
    descriptionZh: '水墨远山意境的青灰与雾白渐变',
    descriptionEn: 'Misty mountain ink-wash gradient in celadon gray and pale fog',
    baseColor: '#DCE4E2',
    gradientStops: ['#EEF3F1', '#D3DFDC', '#B4C6C5'],
  },
  {
    id: 'sea_salt',
    nameZh: '海盐',
    nameEn: 'Sea Salt',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'light',
    descriptionZh: '清爽洁净的浅海蓝与海盐白渐变',
    descriptionEn: 'Fresh coastal gradient of sea-salt white and pale aqua',
    baseColor: '#E3EEF2',
    gradientStops: ['#F4FAFC', '#DDECF2', '#C9E0EA'],
  },
  {
    id: 'night_voyage',
    nameZh: '夜航',
    nameEn: 'Night Voyage',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'dark',
    descriptionZh: '深海夜航般的静谧蓝黑渐变',
    descriptionEn: 'Quiet deep-sea midnight blue gradient',
    baseColor: '#0E1929',
    gradientStops: ['#08101C', '#102238', '#17304A'],
  },
  {
    id: 'aurora',
    nameZh: '极光',
    nameEn: 'Aurora',
    group: 'gradient',
    groupZh: '渐变',
    polarity: 'dark',
    descriptionZh: '极夜天幕与微光青绿交织的深色渐变',
    descriptionEn: 'Polar night sky gradient infused with subtle emerald-teal aurora',
    baseColor: '#102129',
    gradientStops: ['#0A121D', '#12313A', '#1B243A'],
  },

  // 3. 纹理 (Texture - 6)
  {
    id: 'linen',
    nameZh: '亚麻',
    nameEn: 'Linen',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'light',
    descriptionZh: '带有细腻交织布纹的温润亚麻底色',
    descriptionEn: 'Warm woven linen cloth texture',
    baseColor: '#EAE4D7',
    secondaryColor: '#DDD5C4',
    textureKind: 'linen',
  },
  {
    id: 'paper_grain',
    nameZh: '纸纹',
    nameEn: 'Paper Grain',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'light',
    descriptionZh: '模拟传统纸张纤维触感的浅米色纹理',
    descriptionEn: 'Tactile fine paper fiber grain texture',
    baseColor: '#EFE9DC',
    secondaryColor: '#E3DBC9',
    textureKind: 'paper_grain',
  },
  {
    id: 'marble',
    nameZh: '大理石',
    nameEn: 'Marble',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'light',
    descriptionZh: '淡雅石材纹理与自然灰白脉络',
    descriptionEn: 'Subtle pale stone marble surface with delicate veining',
    baseColor: '#E8EAEC',
    secondaryColor: '#CFD4D9',
    textureKind: 'marble',
  },
  {
    id: 'wood_desk',
    nameZh: '木桌',
    nameEn: 'Wood Desk',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'dark',
    descriptionZh: '沉稳书房胡桃木桌面纹理',
    descriptionEn: 'Warm dark walnut study desk woodgrain texture',
    baseColor: '#2B211A',
    secondaryColor: '#3A2C22',
    textureKind: 'wood_desk',
  },
  {
    id: 'terrazzo',
    nameZh: '水磨石',
    nameEn: 'Terrazzo',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'light',
    descriptionZh: '点缀细碎矿物颗粒的素雅水磨石质感',
    descriptionEn: 'Minimal terrazzo surface with soft mineral flecks',
    baseColor: '#E7E4DF',
    secondaryColor: '#C8C2B8',
    textureKind: 'terrazzo',
  },
  {
    id: 'charcoal',
    nameZh: '炭黑',
    nameEn: 'Charcoal',
    group: 'texture',
    groupZh: '纹理',
    polarity: 'dark',
    descriptionZh: '带有细腻磨砂颗粒感的炭黑深色纹理',
    descriptionEn: 'Matte grained dark charcoal texture',
    baseColor: '#191A1D',
    secondaryColor: '#24262B',
    textureKind: 'charcoal',
  },

  // 4. 氛围 (Atmosphere - 6)
  {
    id: 'starry_sky',
    nameZh: '星空',
    nameEn: 'Starry Sky',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'dark',
    descriptionZh: '静谧深空与微弱星点光晕氛围',
    descriptionEn: 'Tranquil deep night sky dotted with subtle distant stars',
    baseColor: '#0C1220',
    secondaryColor: '#1B2947',
    atmosphereKind: 'starry_sky',
  },
  {
    id: 'candlelight',
    nameZh: '烛光',
    nameEn: 'Candlelight',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'dark',
    descriptionZh: '温暖柔和的暗夜烛火微光氛围',
    descriptionEn: 'Warm amber candlelight vignette in a quiet dark room',
    baseColor: '#1E1612',
    secondaryColor: '#4A311E',
    atmosphereKind: 'candlelight',
  },
  {
    id: 'rain_window',
    nameZh: '雨窗',
    nameEn: 'Rain Window',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'dark',
    descriptionZh: '雨夜窗玻璃般的冷青灰光斑与雨丝氛围',
    descriptionEn: 'Rainy night window pane with soft cool bokeh and rain streaks',
    baseColor: '#17212B',
    secondaryColor: '#2B3E4F',
    atmosphereKind: 'rain_window',
  },
  {
    id: 'tundra',
    nameZh: '苔原',
    nameEn: 'Tundra',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'dark',
    descriptionZh: '北境苔原般的深青绿薄雾氛围',
    descriptionEn: 'Muted northern tundra mist in deep moss and slate',
    baseColor: '#182220',
    secondaryColor: '#2B3D38',
    atmosphereKind: 'tundra',
  },
  {
    id: 'sunset',
    nameZh: '落日',
    nameEn: 'Sunset',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'dark',
    descriptionZh: '黄昏落日余晖的暖橘与暗紫渐层氛围',
    descriptionEn: 'Warm sunset horizon glow blending amber into twilight plum',
    baseColor: '#281D27',
    secondaryColor: '#7A4236',
    atmosphereKind: 'sunset',
  },
  {
    id: 'blank_space',
    nameZh: '留白',
    nameEn: 'Blank Space',
    group: 'atmosphere',
    groupZh: '氛围',
    polarity: 'light',
    descriptionZh: '极简轻盈的画廊留白光影氛围',
    descriptionEn: 'Minimalist gallery-like soft light negative space',
    baseColor: '#F2F1EE',
    secondaryColor: '#E5E3DD',
    atmosphereKind: 'blank_space',
  },
] as const;

export const PAPER_INKS: readonly PaperInkPreset[] = [
  {
    id: 'original',
    nameZh: '原色',
    nameEn: 'Original',
    mode: 'original',
    polarity: 'light',
    paperColor: '#FFFFFF',
    inkColor: '#111111',
    descriptionZh: '使用 PDF 原本的页面颜色，是核对图表颜色时的优先选择',
    descriptionEn: 'Preserves the original PDF colors; best choice when color accuracy in charts or figures matters',
  },
  {
    id: 'night',
    nameZh: '夜间',
    nameEn: 'Night',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#1B1D22',
    inkColor: '#D8DCE3',
    descriptionZh: '深色纸面搭配浅色文字',
    descriptionEn: 'Dark paper surface paired with soft light text',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'pure_black',
    nameZh: '纯黑',
    nameEn: 'Pure Black',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#000000',
    inkColor: '#EAEAEA',
    descriptionZh: '黑色纸面搭配白色文字',
    descriptionEn: 'True black paper surface paired with crisp white text',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'ink_gray',
    nameZh: '墨灰',
    nameEn: 'Ink Gray',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#2A2C30',
    inkColor: '#D2D4D8',
    descriptionZh: '深灰纸面搭配柔和浅色文字',
    descriptionEn: 'Deep slate-gray paper paired with gentle light-gray text',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'night_color',
    nameZh: '夜间彩色',
    nameEn: 'Night Color',
    mode: 'night_color',
    polarity: 'dark',
    paperColor: '#16181D',
    inkColor: '#E4E7EC',
    descriptionZh: '通过显示滤镜形成带色彩的夜间效果；保留彩色元素但颜色可能变化',
    descriptionEn: 'Colorized dark-mode display filter preserving relative hues; exact original colors are not guaranteed',
    caveatZh: '颜色可能与原图存在差异，如需精确核对请选“原色”',
    caveatEn: 'Colors may shift from original; use "original" for strict color verification',
  },
  {
    id: 'eye_care',
    nameZh: '护眼',
    nameEn: 'Eye Care',
    mode: 'duotone',
    polarity: 'light',
    paperColor: '#F3ECD8',
    inkColor: '#2E2921',
    descriptionZh: '暖米色纸面与深色文字（“护眼”为预设名称，舒适度因人而异）',
    descriptionEn: 'Warm cream paper with dark brown-charcoal text ("Eye Care" is a preset name)',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'parchment',
    nameZh: '羊皮纸',
    nameEn: 'Parchment',
    mode: 'duotone',
    polarity: 'light',
    paperColor: '#EFE3C6',
    inkColor: '#3A2B1B',
    descriptionZh: '复古的暖色纸张风格',
    descriptionEn: 'Vintage warm parchment paper with deep sepia ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'grayscale',
    nameZh: '灰阶',
    nameEn: 'Grayscale',
    mode: 'duotone',
    polarity: 'light',
    paperColor: '#ECECEC',
    inkColor: '#222222',
    descriptionZh: '简洁的浅灰与深色搭配',
    descriptionEn: 'Clean neutral light-gray paper with dark charcoal ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'forest',
    nameZh: '森林',
    nameEn: 'Forest',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#16241C',
    inkColor: '#C5DEC8',
    descriptionZh: '深绿纸面与浅绿文字',
    descriptionEn: 'Deep forest-green paper with soft sage-green ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'ocean_night',
    nameZh: '海夜',
    nameEn: 'Ocean Night',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#111E2D',
    inkColor: '#C6DCF0',
    descriptionZh: '深蓝纸面与浅蓝文字',
    descriptionEn: 'Deep ocean-blue paper with cool pale-blue ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'rose',
    nameZh: '玫瑰',
    nameEn: 'Rose',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#291920',
    inkColor: '#EBD0DA',
    descriptionZh: '深玫瑰色纸面与浅色文字',
    descriptionEn: 'Deep muted rose paper with soft blush-light ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'black_gold',
    nameZh: '黑金',
    nameEn: 'Black Gold',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#151412',
    inkColor: '#DFC384',
    descriptionZh: '深色纸面与暖金色文字',
    descriptionEn: 'Deep obsidian paper with warm muted-gold ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'celadon',
    nameZh: '青瓷',
    nameEn: 'Celadon',
    mode: 'duotone',
    polarity: 'light',
    paperColor: '#E2ECE6',
    inkColor: '#1E3129',
    descriptionZh: '清淡的青绿色纸面',
    descriptionEn: 'Light celadon porcelain-green paper with deep pine-green ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'amber',
    nameZh: '琥珀',
    nameEn: 'Amber',
    mode: 'duotone',
    polarity: 'light',
    paperColor: '#F5E7C4',
    inkColor: '#3B2810',
    descriptionZh: '温暖的浅黄纸面',
    descriptionEn: 'Warm honey-amber light paper with deep umber ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
  {
    id: 'night_purple',
    nameZh: '夜紫',
    nameEn: 'Night Purple',
    mode: 'duotone',
    polarity: 'dark',
    paperColor: '#1E1829',
    inkColor: '#DDD2EE',
    descriptionZh: '深紫纸面与浅紫文字',
    descriptionEn: 'Deep twilight-purple paper with soft lavender-white ink',
    caveatZh: '双色调会连同图片一起重新着色',
    caveatEn: 'Duotone mapping recolors embedded images too',
  },
] as const;

export const BACKGROUND_IDS = BACKGROUNDS.map((b) => b.id);
export const PAPER_INK_IDS = PAPER_INKS.map((p) => p.id);

function normalizeKey(raw: string): string {
  return raw.trim().toLowerCase().replace(/[\s-]+/g, '_');
}

export function resolveBackground(input?: string): BackgroundPreset | null {
  if (!input) return BACKGROUNDS[0];
  const trimmed = input.trim();
  if (!trimmed || trimmed.toLowerCase() === 'none') return null;

  const normalized = normalizeKey(trimmed);
  const found = BACKGROUNDS.find(
    (bg) =>
      bg.id === normalized ||
      bg.nameZh === trimmed ||
      normalizeKey(bg.nameEn) === normalized
  );
  if (!found) {
    const validList = BACKGROUNDS.map((b) => `${b.id}(${b.nameZh})`).join(', ');
    throw new Error(
      `Unknown reading background "${input}". Available 24 presets or "none": ${validList}`
    );
  }
  return found;
}

export function resolvePaperInk(
  input?: string,
  customPaperHex?: string,
  customInkHex?: string
): ResolvedPaperInk {
  const trimmed = (input ?? 'original').trim();
  const normalized = normalizeKey(trimmed);

  if (normalized === 'custom' || trimmed === '自定义' || customPaperHex || customInkHex) {
    if (normalized === 'custom' || trimmed === '自定义' || (!input && (customPaperHex || customInkHex))) {
      const paper = normalizeHexColor(customPaperHex || '#F5EFE2');
      const ink = normalizeHexColor(customInkHex || '#24201B');
      const lum = (0.299 * paper.rgb.r + 0.587 * paper.rgb.g + 0.114 * paper.rgb.b) / 255;
      return {
        id: 'custom',
        nameZh: '自定义纸墨',
        nameEn: 'Custom Paper-Ink',
        mode: 'duotone',
        polarity: lum >= 0.5 ? 'light' : 'dark',
        paper,
        ink,
        isCustom: true,
      };
    }
  }

  const preset = PAPER_INKS.find(
    (p) =>
      p.id === normalized ||
      p.nameZh === trimmed ||
      normalizeKey(p.nameEn) === normalized
  );
  if (!preset) {
    const validList = PAPER_INKS.map((p) => `${p.id}(${p.nameZh})`).join(', ');
    throw new Error(
      `Unknown paper_ink "${input}". Available 15 presets or "custom": ${validList}`
    );
  }

  return {
    id: preset.id,
    nameZh: preset.nameZh,
    nameEn: preset.nameEn,
    mode: preset.mode,
    polarity: preset.polarity,
    paper: normalizeHexColor(preset.paperColor),
    ink: normalizeHexColor(preset.inkColor),
    isCustom: false,
  };
}

export interface ThemeRecommendation {
  scenario: string;
  backgroundId: string;
  backgroundNameZh: string;
  paperInkId: string;
  paperInkNameZh: string;
  reasonZh: string;
  reasonEn: string;
}

export function recommendThemes(scenario?: string): ThemeRecommendation[] {
  const all: ThemeRecommendation[] = [
    {
      scenario: 'night_reading',
      backgroundId: 'starry_sky',
      backgroundNameZh: '星空',
      paperInkId: 'night',
      paperInkNameZh: '夜间',
      reasonZh: '深邃星空氛围搭配柔和深色纸面与浅色文字，适合夜间长文专注阅读。',
      reasonEn: 'Calm starry-sky atmosphere with soft dark paper and light text for late-night reading.',
    },
    {
      scenario: 'daytime_paper',
      backgroundId: 'rice_paper',
      backgroundNameZh: '宣纸',
      paperInkId: 'eye_care',
      paperInkNameZh: '护眼',
      reasonZh: '温润宣纸底色与暖米色纸面自然衔接，降低纯白刺眼感。',
      reasonEn: 'Warm rice-paper backdrop paired with cream Eye Care preset for comfortable daylight reading.',
    },
    {
      scenario: 'color_charts',
      backgroundId: 'blank_space',
      backgroundNameZh: '留白',
      paperInkId: 'original',
      paperInkNameZh: '原色',
      reasonZh: '极简留白环境与原色纸墨，确保论文图表、照片与数据色阶准确还原。',
      reasonEn: 'Minimal gallery blank space with Original paper-ink for exact chart and figure color fidelity.',
    },
    {
      scenario: 'dark_color_charts',
      backgroundId: 'night_voyage',
      backgroundNameZh: '夜航',
      paperInkId: 'night_color',
      paperInkNameZh: '夜间彩色',
      reasonZh: '暗色环境下保留图表色相区分，兼顾暗光舒适度与视觉辨识。',
      reasonEn: 'Dark-mode backdrop with Night Color filter keeping chart hues distinguishable.',
    },
    {
      scenario: 'classical_literature',
      backgroundId: 'wood_desk',
      backgroundNameZh: '木桌',
      paperInkId: 'parchment',
      paperInkNameZh: '羊皮纸',
      reasonZh: '胡桃木桌纹理搭配复古羊皮纸与深棕墨色，营造书房阅读质感。',
      reasonEn: 'Walnut wood desk paired with vintage parchment paper for literary & historical texts.',
    },
    {
      scenario: 'fresh_study',
      backgroundId: 'sea_salt',
      backgroundNameZh: '海盐',
      paperInkId: 'celadon',
      paperInkNameZh: '青瓷',
      reasonZh: '清冽海盐渐变与清淡青瓷纸面，适合讲义、教材与清晰笔记浏览。',
      reasonEn: 'Crisp sea-salt gradient with celadon paper for textbooks and lecture notes.',
    },
  ];

  if (!scenario) return all;
  const q = scenario.trim().toLowerCase();
  const filtered = all.filter(
    (r) =>
      r.scenario.includes(q) ||
      r.reasonZh.toLowerCase().includes(q) ||
      r.reasonEn.toLowerCase().includes(q) ||
      r.backgroundNameZh.includes(q) ||
      r.paperInkNameZh.includes(q)
  );
  return filtered.length > 0 ? filtered : all;
}

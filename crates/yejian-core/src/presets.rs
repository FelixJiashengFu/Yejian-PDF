//! Complete Yejian PDF appearance catalog: 24 reading backgrounds (4 groups × 6)
//! and 15 paper-ink themes (= 360 preset combinations) + custom background &
//! custom paper-ink colors + zh/en resolver + scenario recommendations.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Result, YejianError};
use crate::security::{NormalizedColor, normalize_hex_color};

/// Four background preset categories (6 presets per group = 24 total).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundGroup {
    Solid,
    Gradient,
    Texture,
    Atmosphere,
}

impl BackgroundGroup {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Gradient => "gradient",
            Self::Texture => "texture",
            Self::Atmosphere => "atmosphere",
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Solid => "素色",
            Self::Gradient => "渐变",
            Self::Texture => "纹理",
            Self::Atmosphere => "氛围",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match normalize_key(input).as_str() {
            "solid" | "素色" => Some(Self::Solid),
            "gradient" | "渐变" => Some(Self::Gradient),
            "texture" | "纹理" => Some(Self::Texture),
            "atmosphere" | "氛围" => Some(Self::Atmosphere),
            _ => None,
        }
    }
}

/// Visual polarity of a background or paper-ink theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    Light,
    Dark,
}

impl Polarity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        match normalize_key(input).as_str() {
            "light" | "浅色" => Some(Self::Light),
            "dark" | "深色" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// UI text contrast tone override for custom or preset backgrounds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTone {
    #[default]
    Auto,
    Dark,
    Light,
}

/// Procedural texture overlay styles (6 presets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextureKind {
    Linen,
    PaperGrain,
    Marble,
    WoodDesk,
    Terrazzo,
    Charcoal,
}

/// Procedural atmosphere overlay styles (6 presets).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AtmosphereKind {
    StarrySky,
    Candlelight,
    RainWindow,
    Tundra,
    Sunset,
    BlankSpace,
}

/// Definition of one of the 24 built-in reading backgrounds.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundPreset {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub group: BackgroundGroup,
    pub group_zh: &'static str,
    pub polarity: Polarity,
    pub description_zh: &'static str,
    pub description_en: &'static str,
    pub base_color: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary_color: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient_stops: Option<&'static [&'static str]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture_kind: Option<TextureKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atmosphere_kind: Option<AtmosphereKind>,
    pub css_background: &'static str,
}

/// Recoloring mode for a paper-ink preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperInkMode {
    Original,
    Duotone,
    NightColor,
}

/// Definition of one of the 15 built-in paper-ink themes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperInkPreset {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub mode: PaperInkMode,
    pub polarity: Polarity,
    pub paper_color: &'static str,
    pub ink_color: &'static str,
    pub description_zh: &'static str,
    pub description_en: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat_zh: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat_en: Option<&'static str>,
}

/// Resolved paper-ink theme (either one of the 15 presets or a custom hex pair).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedPaperInk {
    pub id: String,
    pub name_zh: String,
    pub name_en: String,
    pub mode: PaperInkMode,
    pub polarity: Polarity,
    pub paper: NormalizedColor,
    pub ink: NormalizedColor,
    pub is_custom: bool,
}

/// Custom local background image & adjustment settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomBackgroundConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<PathBuf>,
    /// Dimming overlay in `0.0..=60.0` percent.
    #[serde(default)]
    pub dim_percent: f32,
    /// Real Gaussian blur radius in `0.0..=16.0` pixels.
    #[serde(default)]
    pub blur_px: f32,
    /// Interface text contrast mode (`auto`, `dark`, `light`).
    #[serde(default)]
    pub ui_tone: UiTone,
}

impl Default for CustomBackgroundConfig {
    fn default() -> Self {
        Self {
            image_path: None,
            dim_percent: 0.0,
            blur_px: 0.0,
            ui_tone: UiTone::Auto,
        }
    }
}

impl CustomBackgroundConfig {
    pub fn clamped(&self) -> Self {
        Self {
            image_path: self.image_path.clone(),
            dim_percent: self.dim_percent.clamp(0.0, 60.0),
            blur_px: self.blur_px.clamp(0.0, 16.0),
            ui_tone: self.ui_tone,
        }
    }
}

/// Curated background + paper-ink recommendation for a reading scenario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeRecommendation {
    pub scenario: String,
    pub background_id: String,
    pub background_name_zh: String,
    pub paper_ink_id: String,
    pub paper_ink_name_zh: String,
    pub reason_zh: String,
    pub reason_en: String,
}

const DAWN_STOPS: &[&str] = &["#FBF7F0", "#F5E4D3", "#E7D8DE"];
const DUSK_CLOUD_STOPS: &[&str] = &["#1A1D2C", "#2E2A42", "#473644"];
const DISTANT_MOUNTAIN_STOPS: &[&str] = &["#EEF3F1", "#D3DFDC", "#B4C6C5"];
const SEA_SALT_STOPS: &[&str] = &["#F4FAFC", "#DDECF2", "#C9E0EA"];
const NIGHT_VOYAGE_STOPS: &[&str] = &["#08101C", "#102238", "#17304A"];
const AURORA_STOPS: &[&str] = &["#0A121D", "#12313A", "#1B243A"];

/// All 24 built-in reading backgrounds (exact parity with Yejian PDF v1.1.0).
pub const BACKGROUNDS: &[BackgroundPreset] = &[
    // 1. 素色 (Solid - 6)
    BackgroundPreset {
        id: "rice_paper",
        name_zh: "宣纸",
        name_en: "Rice Paper",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Light,
        description_zh: "温润柔和的浅米白底色，适合日常专注阅读",
        description_en: "Warm, gentle off-white rice paper tone for focused daytime reading",
        base_color: "#F3EFE6",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#F3EFE6",
    },
    BackgroundPreset {
        id: "snow_white",
        name_zh: "雪白",
        name_en: "Snow White",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Light,
        description_zh: "干净通透的纯净亮白背景",
        description_en: "Clean, crisp bright white canvas background",
        base_color: "#F6F7F9",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#F6F7F9",
    },
    BackgroundPreset {
        id: "cyan_mist",
        name_zh: "青雾",
        name_en: "Cyan Mist",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Light,
        description_zh: "清淡微凉的青灰调浅色背景",
        description_en: "Subtle cool cyan-tinted mist background",
        base_color: "#E5ECEA",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#E5ECEA",
    },
    BackgroundPreset {
        id: "sand_beige",
        name_zh: "米沙",
        name_en: "Sand Beige",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Light,
        description_zh: "柔和自然的暖沙色背景",
        description_en: "Soft, natural warm sand background",
        base_color: "#EAE1D0",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#EAE1D0",
    },
    BackgroundPreset {
        id: "ink_night",
        name_zh: "墨夜",
        name_en: "Ink Night",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Dark,
        description_zh: "沉静深邃的墨黑夜间背景",
        description_en: "Deep, calm ink-black night background",
        base_color: "#12151B",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#12151B",
    },
    BackgroundPreset {
        id: "pine_soot",
        name_zh: "松烟",
        name_en: "Pine Soot",
        group: BackgroundGroup::Solid,
        group_zh: "素色",
        polarity: Polarity::Dark,
        description_zh: "温润不刺眼的深炭灰松烟色背景",
        description_en: "Soft charcoal pine-soot dark background",
        base_color: "#1E2126",
        secondary_color: None,
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "#1E2126",
    },
    // 2. 渐变 (Gradient - 6)
    BackgroundPreset {
        id: "dawn",
        name_zh: "晨曦",
        name_en: "Dawn",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Light,
        description_zh: "清晨微光般的柔金与浅桃色渐变",
        description_en: "Gentle morning glow gradient from warm ivory to pale peach",
        base_color: "#F7EFE2",
        secondary_color: None,
        gradient_stops: Some(DAWN_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#FBF7F0,#F5E4D3,#E7D8DE)",
    },
    BackgroundPreset {
        id: "dusk_cloud",
        name_zh: "暮云",
        name_en: "Dusk Cloud",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Dark,
        description_zh: "傍晚天际暮云般的深蓝紫与暗赭渐变",
        description_en: "Evening twilight gradient of slate violet and muted dusk",
        base_color: "#252638",
        secondary_color: None,
        gradient_stops: Some(DUSK_CLOUD_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#1A1D2C,#2E2A42,#473644)",
    },
    BackgroundPreset {
        id: "distant_mountain",
        name_zh: "远山",
        name_en: "Distant Mountain",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Light,
        description_zh: "水墨远山意境的青灰与雾白渐变",
        description_en: "Misty mountain ink-wash gradient in celadon gray and pale fog",
        base_color: "#DCE4E2",
        secondary_color: None,
        gradient_stops: Some(DISTANT_MOUNTAIN_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#EEF3F1,#D3DFDC,#B4C6C5)",
    },
    BackgroundPreset {
        id: "sea_salt",
        name_zh: "海盐",
        name_en: "Sea Salt",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Light,
        description_zh: "清爽洁净的浅海蓝与海盐白渐变",
        description_en: "Fresh coastal gradient of sea-salt white and pale aqua",
        base_color: "#E3EEF2",
        secondary_color: None,
        gradient_stops: Some(SEA_SALT_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#F4FAFC,#DDECF2,#C9E0EA)",
    },
    BackgroundPreset {
        id: "night_voyage",
        name_zh: "夜航",
        name_en: "Night Voyage",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Dark,
        description_zh: "深海夜航般的静谧蓝黑渐变",
        description_en: "Quiet deep-sea midnight blue gradient",
        base_color: "#0E1929",
        secondary_color: None,
        gradient_stops: Some(NIGHT_VOYAGE_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#08101C,#102238,#17304A)",
    },
    BackgroundPreset {
        id: "aurora",
        name_zh: "极光",
        name_en: "Aurora",
        group: BackgroundGroup::Gradient,
        group_zh: "渐变",
        polarity: Polarity::Dark,
        description_zh: "极夜天幕与微光青绿交织的深色渐变",
        description_en: "Polar night sky gradient infused with subtle emerald-teal aurora",
        base_color: "#102129",
        secondary_color: None,
        gradient_stops: Some(AURORA_STOPS),
        texture_kind: None,
        atmosphere_kind: None,
        css_background: "linear-gradient(135deg,#0A121D,#12313A,#1B243A)",
    },
    // 3. 纹理 (Texture - 6)
    BackgroundPreset {
        id: "linen",
        name_zh: "亚麻",
        name_en: "Linen",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Light,
        description_zh: "带有细腻交织布纹的温润亚麻底色",
        description_en: "Warm woven linen cloth texture",
        base_color: "#EAE4D7",
        secondary_color: Some("#DDD5C4"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::Linen),
        atmosphere_kind: None,
        css_background: "repeating-linear-gradient(0deg,rgba(120,105,82,0.06) 0 1px,transparent 1px 6px),repeating-linear-gradient(90deg,rgba(120,105,82,0.06) 0 1px,transparent 1px 6px),#EAE4D7",
    },
    BackgroundPreset {
        id: "paper_grain",
        name_zh: "纸纹",
        name_en: "Paper Grain",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Light,
        description_zh: "模拟传统纸张纤维触感的浅米色纹理",
        description_en: "Tactile fine paper fiber grain texture",
        base_color: "#EFE9DC",
        secondary_color: Some("#E3DBC9"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::PaperGrain),
        atmosphere_kind: None,
        css_background: "radial-gradient(circle at 20% 25%,rgba(90,75,55,0.05) 0 1px,transparent 1px),radial-gradient(circle at 75% 65%,rgba(90,75,55,0.05) 0 1px,transparent 1px),#EFE9DC",
    },
    BackgroundPreset {
        id: "marble",
        name_zh: "大理石",
        name_en: "Marble",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Light,
        description_zh: "淡雅石材纹理与自然灰白脉络",
        description_en: "Subtle pale stone marble surface with delicate veining",
        base_color: "#E8EAEC",
        secondary_color: Some("#CFD4D9"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::Marble),
        atmosphere_kind: None,
        css_background: "linear-gradient(125deg,#E8EAEC 0%,#DFE3E7 45%,#CFD4D9 52%,#ECEEEF 100%)",
    },
    BackgroundPreset {
        id: "wood_desk",
        name_zh: "木桌",
        name_en: "Wood Desk",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Dark,
        description_zh: "沉稳书房胡桃木桌面纹理",
        description_en: "Warm dark walnut study desk woodgrain texture",
        base_color: "#2B211A",
        secondary_color: Some("#3A2C22"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::WoodDesk),
        atmosphere_kind: None,
        css_background: "repeating-linear-gradient(6deg,rgba(18,11,7,0.28) 0 2px,rgba(92,66,48,0.12) 2px 12px),#2B211A",
    },
    BackgroundPreset {
        id: "terrazzo",
        name_zh: "水磨石",
        name_en: "Terrazzo",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Light,
        description_zh: "点缀细碎矿物颗粒的素雅水磨石质感",
        description_en: "Minimal terrazzo surface with soft mineral flecks",
        base_color: "#E7E4DF",
        secondary_color: Some("#C8C2B8"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::Terrazzo),
        atmosphere_kind: None,
        css_background: "radial-gradient(circle at 18% 22%,#B8A99A 2px,transparent 2.5px),radial-gradient(circle at 68% 72%,#8E9B97 2px,transparent 2.5px),#E7E4DF",
    },
    BackgroundPreset {
        id: "charcoal",
        name_zh: "炭黑",
        name_en: "Charcoal",
        group: BackgroundGroup::Texture,
        group_zh: "纹理",
        polarity: Polarity::Dark,
        description_zh: "带有细腻磨砂颗粒感的炭黑深色纹理",
        description_en: "Matte grained dark charcoal texture",
        base_color: "#191A1D",
        secondary_color: Some("#24262B"),
        gradient_stops: None,
        texture_kind: Some(TextureKind::Charcoal),
        atmosphere_kind: None,
        css_background: "radial-gradient(circle at 30% 30%,rgba(255,255,255,0.04) 0 1px,transparent 1px),#191A1D",
    },
    // 4. 氛围 (Atmosphere - 6)
    BackgroundPreset {
        id: "starry_sky",
        name_zh: "星空",
        name_en: "Starry Sky",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Dark,
        description_zh: "静谧深空与微弱星点光晕氛围",
        description_en: "Tranquil deep night sky dotted with subtle distant stars",
        base_color: "#0C1220",
        secondary_color: Some("#1B2947"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::StarrySky),
        css_background: "radial-gradient(circle at 28% 24%,rgba(74,122,196,0.28),transparent 52%),radial-gradient(circle at 75% 65%,rgba(130,90,180,0.16),transparent 48%),#0C1220",
    },
    BackgroundPreset {
        id: "candlelight",
        name_zh: "烛光",
        name_en: "Candlelight",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Dark,
        description_zh: "温暖柔和的暗夜烛火微光氛围",
        description_en: "Warm amber candlelight vignette in a quiet dark room",
        base_color: "#1E1612",
        secondary_color: Some("#4A311E"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::Candlelight),
        css_background: "radial-gradient(circle at 50% 45%,rgba(232,152,72,0.34),rgba(130,72,34,0.16) 45%,#140E0B 100%)",
    },
    BackgroundPreset {
        id: "rain_window",
        name_zh: "雨窗",
        name_en: "Rain Window",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Dark,
        description_zh: "雨夜窗玻璃般的冷青灰光斑与雨丝氛围",
        description_en: "Rainy night window pane with soft cool bokeh and rain streaks",
        base_color: "#17212B",
        secondary_color: Some("#2B3E4F"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::RainWindow),
        css_background: "radial-gradient(circle at 35% 30%,rgba(150,195,225,0.15),transparent 40%),linear-gradient(180deg,#17212B,#223242)",
    },
    BackgroundPreset {
        id: "tundra",
        name_zh: "苔原",
        name_en: "Tundra",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Dark,
        description_zh: "北境苔原般的深青绿薄雾氛围",
        description_en: "Muted northern tundra mist in deep moss and slate",
        base_color: "#182220",
        secondary_color: Some("#2B3D38"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::Tundra),
        css_background: "linear-gradient(180deg,#253632,#182220 55%,#0F1715)",
    },
    BackgroundPreset {
        id: "sunset",
        name_zh: "落日",
        name_en: "Sunset",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Dark,
        description_zh: "黄昏落日余晖的暖橘与暗紫渐层氛围",
        description_en: "Warm sunset horizon glow blending amber into twilight plum",
        base_color: "#281D27",
        secondary_color: Some("#7A4236"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::Sunset),
        css_background: "radial-gradient(circle at 50% 82%,rgba(235,132,78,0.44),rgba(148,72,86,0.24) 48%,#1E1622 100%)",
    },
    BackgroundPreset {
        id: "blank_space",
        name_zh: "留白",
        name_en: "Blank Space",
        group: BackgroundGroup::Atmosphere,
        group_zh: "氛围",
        polarity: Polarity::Light,
        description_zh: "极简轻盈的画廊留白光影氛围",
        description_en: "Minimalist gallery-like soft light negative space",
        base_color: "#F2F1EE",
        secondary_color: Some("#E5E3DD"),
        gradient_stops: None,
        texture_kind: None,
        atmosphere_kind: Some(AtmosphereKind::BlankSpace),
        css_background: "radial-gradient(circle at 50% 45%,rgba(255,255,255,0.5),rgba(215,210,202,0.35)),#F2F1EE",
    },
];

/// All 15 built-in paper-ink themes (exact parity with Yejian PDF v1.1.0).
pub const PAPER_INKS: &[PaperInkPreset] = &[
    PaperInkPreset {
        id: "original",
        name_zh: "原色",
        name_en: "Original",
        mode: PaperInkMode::Original,
        polarity: Polarity::Light,
        paper_color: "#FFFFFF",
        ink_color: "#111111",
        description_zh: "使用 PDF 原本的页面颜色，是核对图表颜色时的优先选择",
        description_en: "Preserves the original PDF colors; best choice when color accuracy in charts or figures matters",
        caveat_zh: None,
        caveat_en: None,
    },
    PaperInkPreset {
        id: "night",
        name_zh: "夜间",
        name_en: "Night",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#1B1D22",
        ink_color: "#D8DCE3",
        description_zh: "深色纸面搭配浅色文字",
        description_en: "Dark paper surface paired with soft light text",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "pure_black",
        name_zh: "纯黑",
        name_en: "Pure Black",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#000000",
        ink_color: "#EAEAEA",
        description_zh: "黑色纸面搭配白色文字",
        description_en: "True black paper surface paired with crisp white text",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "ink_gray",
        name_zh: "墨灰",
        name_en: "Ink Gray",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#2A2C30",
        ink_color: "#D2D4D8",
        description_zh: "深灰纸面搭配柔和浅色文字",
        description_en: "Deep slate-gray paper paired with gentle light-gray text",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "night_color",
        name_zh: "夜间彩色",
        name_en: "Night Color",
        mode: PaperInkMode::NightColor,
        polarity: Polarity::Dark,
        paper_color: "#16181D",
        ink_color: "#E4E7EC",
        description_zh: "通过显示滤镜形成带色彩的夜间效果；保留彩色元素但颜色可能变化",
        description_en: "Colorized dark-mode display filter preserving relative hues; exact original colors are not guaranteed",
        caveat_zh: Some("颜色可能与原图存在差异，如需精确核对请选“原色”"),
        caveat_en: Some(
            "Colors may shift from original; use \"original\" for strict color verification",
        ),
    },
    PaperInkPreset {
        id: "eye_care",
        name_zh: "护眼",
        name_en: "Eye Care",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Light,
        paper_color: "#F3ECD8",
        ink_color: "#2E2921",
        description_zh: "暖米色纸面与深色文字（“护眼”为预设名称，舒适度因人而异）",
        description_en: "Warm cream paper with dark brown-charcoal text (\"Eye Care\" is a preset name)",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "parchment",
        name_zh: "羊皮纸",
        name_en: "Parchment",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Light,
        paper_color: "#EFE3C6",
        ink_color: "#3A2B1B",
        description_zh: "复古的暖色纸张风格",
        description_en: "Vintage warm parchment paper with deep sepia ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "grayscale",
        name_zh: "灰阶",
        name_en: "Grayscale",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Light,
        paper_color: "#ECECEC",
        ink_color: "#222222",
        description_zh: "简洁的浅灰与深色搭配",
        description_en: "Clean neutral light-gray paper with dark charcoal ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "forest",
        name_zh: "森林",
        name_en: "Forest",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#16241C",
        ink_color: "#C5DEC8",
        description_zh: "深绿纸面与浅绿文字",
        description_en: "Deep forest-green paper with soft sage-green ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "ocean_night",
        name_zh: "海夜",
        name_en: "Ocean Night",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#111E2D",
        ink_color: "#C6DCF0",
        description_zh: "深蓝纸面与浅蓝文字",
        description_en: "Deep ocean-blue paper with cool pale-blue ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "rose",
        name_zh: "玫瑰",
        name_en: "Rose",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#291920",
        ink_color: "#EBD0DA",
        description_zh: "深玫瑰色纸面与浅色文字",
        description_en: "Deep muted rose paper with soft blush-light ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "black_gold",
        name_zh: "黑金",
        name_en: "Black Gold",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#151412",
        ink_color: "#DFC384",
        description_zh: "深色纸面与暖金色文字",
        description_en: "Deep obsidian paper with warm muted-gold ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "celadon",
        name_zh: "青瓷",
        name_en: "Celadon",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Light,
        paper_color: "#E2ECE6",
        ink_color: "#1E3129",
        description_zh: "清淡的青绿色纸面",
        description_en: "Light celadon porcelain-green paper with deep pine-green ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "amber",
        name_zh: "琥珀",
        name_en: "Amber",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Light,
        paper_color: "#F5E7C4",
        ink_color: "#3B2810",
        description_zh: "温暖的浅黄纸面",
        description_en: "Warm honey-amber light paper with deep umber ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
    PaperInkPreset {
        id: "night_purple",
        name_zh: "夜紫",
        name_en: "Night Purple",
        mode: PaperInkMode::Duotone,
        polarity: Polarity::Dark,
        paper_color: "#1E1829",
        ink_color: "#DDD2EE",
        description_zh: "深紫纸面与浅紫文字",
        description_en: "Deep twilight-purple paper with soft lavender-white ink",
        caveat_zh: Some("双色调会连同图片一起重新着色（可开启智能保图模式保留插图原色）"),
        caveat_en: Some(
            "Duotone mapping recolors embedded images unless Smart Image Preservation is enabled",
        ),
    },
];

/// Total number of preset combinations (`24 * 15 = 360`).
pub const PRESET_COMBINATIONS_COUNT: usize = BACKGROUNDS.len() * PAPER_INKS.len();

fn normalize_key(raw: &str) -> String {
    let trimmed = raw.trim().to_lowercase();
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_sep = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() || ch == '-' {
            if !prev_sep {
                out.push('_');
                prev_sep = true;
            }
        } else {
            out.push(ch);
            prev_sep = false;
        }
    }
    out
}

/// Resolve a background preset by ID, Chinese name, or English name.
///
/// Parity rules:
/// - `None` -> `Ok(Some(&BACKGROUNDS[0]))` (`rice_paper`)
/// - `Some("")` or `Some("none")` (case-insensitive) -> `Ok(None)` (no backdrop)
/// - Unknown input -> `Err(YejianError::UnknownBackground)` listing all 24 presets.
pub fn resolve_background(input: Option<&str>) -> Result<Option<&'static BackgroundPreset>> {
    let Some(raw) = input else {
        return Ok(Some(&BACKGROUNDS[0]));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(None);
    }

    let normalized = normalize_key(trimmed);
    if let Some(bg) = BACKGROUNDS.iter().find(|bg| {
        bg.id == normalized || bg.name_zh == trimmed || normalize_key(bg.name_en) == normalized
    }) {
        return Ok(Some(bg));
    }

    let valid = BACKGROUNDS
        .iter()
        .map(|b| format!("{}({})", b.id, b.name_zh))
        .collect::<Vec<_>>()
        .join(", ");
    Err(YejianError::UnknownBackground {
        input: raw.to_string(),
        valid,
    })
}

/// Resolve a paper-ink preset (15 presets) or custom paper/ink hex colors.
pub fn resolve_paper_ink(
    input: Option<&str>,
    custom_paper_hex: Option<&str>,
    custom_ink_hex: Option<&str>,
) -> Result<ResolvedPaperInk> {
    let trimmed = input.unwrap_or("original").trim();
    let normalized = normalize_key(trimmed);
    let has_custom_hex = custom_paper_hex.is_some_and(|s| !s.trim().is_empty())
        || custom_ink_hex.is_some_and(|s| !s.trim().is_empty());

    if normalized == "custom" || trimmed == "自定义" || (input.is_none() && has_custom_hex) {
        let paper = normalize_hex_color(
            custom_paper_hex
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("#F5EFE2"),
        )?;
        let ink = normalize_hex_color(
            custom_ink_hex
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("#24201B"),
        )?;
        let polarity = if paper.rgb.luma_rec601() >= 0.5 {
            Polarity::Light
        } else {
            Polarity::Dark
        };
        return Ok(ResolvedPaperInk {
            id: "custom".to_string(),
            name_zh: "自定义纸墨".to_string(),
            name_en: "Custom Paper-Ink".to_string(),
            mode: PaperInkMode::Duotone,
            polarity,
            paper,
            ink,
            is_custom: true,
        });
    }

    let preset = PAPER_INKS
        .iter()
        .find(|p| {
            p.id == normalized || p.name_zh == trimmed || normalize_key(p.name_en) == normalized
        })
        .ok_or_else(|| {
            let valid = PAPER_INKS
                .iter()
                .map(|p| format!("{}({})", p.id, p.name_zh))
                .collect::<Vec<_>>()
                .join(", ");
            YejianError::UnknownPaperInk {
                input: input.unwrap_or("").to_string(),
                valid,
            }
        })?;

    Ok(ResolvedPaperInk {
        id: preset.id.to_string(),
        name_zh: preset.name_zh.to_string(),
        name_en: preset.name_en.to_string(),
        mode: preset.mode,
        polarity: preset.polarity,
        paper: normalize_hex_color(preset.paper_color)?,
        ink: normalize_hex_color(preset.ink_color)?,
        is_custom: false,
    })
}

/// Filter backgrounds by optional group and polarity.
pub fn filter_backgrounds(
    group: Option<BackgroundGroup>,
    polarity: Option<Polarity>,
) -> Vec<&'static BackgroundPreset> {
    BACKGROUNDS
        .iter()
        .filter(|bg| group.is_none_or(|g| bg.group == g))
        .filter(|bg| polarity.is_none_or(|p| bg.polarity == p))
        .collect()
}

/// Filter paper-ink themes by optional polarity.
pub fn filter_paper_inks(polarity: Option<Polarity>) -> Vec<&'static PaperInkPreset> {
    PAPER_INKS
        .iter()
        .filter(|p| polarity.is_none_or(|pol| p.polarity == pol))
        .collect()
}

/// Return curated theme recommendations, optionally filtered by natural-language scenario query.
pub fn recommend_themes(scenario: Option<&str>) -> Vec<ThemeRecommendation> {
    let all = vec![
        ThemeRecommendation {
            scenario: "night_reading".into(),
            background_id: "starry_sky".into(),
            background_name_zh: "星空".into(),
            paper_ink_id: "night".into(),
            paper_ink_name_zh: "夜间".into(),
            reason_zh: "深邃星空氛围搭配柔和深色纸面与浅色文字，适合夜间长文专注阅读。".into(),
            reason_en: "Calm starry-sky atmosphere with soft dark paper and light text for late-night reading.".into(),
        },
        ThemeRecommendation {
            scenario: "daytime_paper".into(),
            background_id: "rice_paper".into(),
            background_name_zh: "宣纸".into(),
            paper_ink_id: "eye_care".into(),
            paper_ink_name_zh: "护眼".into(),
            reason_zh: "温润宣纸底色与暖米色纸面自然衔接，降低纯白刺眼感。".into(),
            reason_en: "Warm rice-paper backdrop paired with cream Eye Care preset for comfortable daylight reading.".into(),
        },
        ThemeRecommendation {
            scenario: "color_charts".into(),
            background_id: "blank_space".into(),
            background_name_zh: "留白".into(),
            paper_ink_id: "original".into(),
            paper_ink_name_zh: "原色".into(),
            reason_zh: "极简留白环境与原色纸墨，确保论文图表、照片与数据色阶准确还原。".into(),
            reason_en: "Minimal gallery blank space with Original paper-ink for exact chart and figure color fidelity.".into(),
        },
        ThemeRecommendation {
            scenario: "dark_color_charts".into(),
            background_id: "night_voyage".into(),
            background_name_zh: "夜航".into(),
            paper_ink_id: "night_color".into(),
            paper_ink_name_zh: "夜间彩色".into(),
            reason_zh: "暗色环境下保留图表色相区分，兼顾暗光舒适度与视觉辨识。".into(),
            reason_en: "Dark-mode backdrop with Night Color filter keeping chart hues distinguishable.".into(),
        },
        ThemeRecommendation {
            scenario: "classical_literature".into(),
            background_id: "wood_desk".into(),
            background_name_zh: "木桌".into(),
            paper_ink_id: "parchment".into(),
            paper_ink_name_zh: "羊皮纸".into(),
            reason_zh: "胡桃木桌纹理搭配复古羊皮纸与深棕墨色，营造书房阅读质感。".into(),
            reason_en: "Walnut wood desk paired with vintage parchment paper for literary & historical texts.".into(),
        },
        ThemeRecommendation {
            scenario: "fresh_study".into(),
            background_id: "sea_salt".into(),
            background_name_zh: "海盐".into(),
            paper_ink_id: "celadon".into(),
            paper_ink_name_zh: "青瓷".into(),
            reason_zh: "清冽海盐渐变与清淡青瓷纸面，适合讲义、教材与清晰笔记浏览。".into(),
            reason_en: "Crisp sea-salt gradient with celadon paper for textbooks and lecture notes.".into(),
        },
    ];

    let Some(raw) = scenario.map(str::trim).filter(|s| !s.is_empty()) else {
        return all;
    };
    let q = raw.to_lowercase();
    let filtered: Vec<_> = all
        .iter()
        .filter(|r| {
            r.scenario.contains(&q)
                || r.reason_zh.to_lowercase().contains(&q)
                || r.reason_en.to_lowercase().contains(&q)
                || r.background_name_zh.contains(raw)
                || r.paper_ink_name_zh.contains(raw)
        })
        .cloned()
        .collect();

    if filtered.is_empty() { all } else { filtered }
}

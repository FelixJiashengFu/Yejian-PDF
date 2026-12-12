//! Focus Flight (专注飞行) domain model, geodesic great-circle route engine,
//! simplified offline world-map vector contours, seat/cabin model, frequent-flyer
//! passport & stamps, and atomic local persistence (`flight-log.json`).
//!
//! Designed to compile cleanly on native desktop targets (Windows/macOS/Linux)
//! as well as `wasm32-unknown-unknown` for `yejian-web`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::Result;
use crate::security::atomic_write_file;
use crate::storage::{default_data_dir, now_iso8601};

/// Mean Earth radius in kilometers (WGS-84 spherical approximation).
const EARTH_RADIUS_KM: f64 = 6_371.0;

/// Curated airport/city destination used for Focus Flight routes & passport stamps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Airport {
    pub iata: &'static str,
    pub city_zh: &'static str,
    pub city_en: &'static str,
    pub country_code: &'static str,
    pub region_zh: &'static str,
    pub region_en: &'static str,
    /// Latitude in decimal degrees (`-90..=90`, north positive).
    pub lat: f64,
    /// Longitude in decimal degrees (`-180..=180`, east positive).
    pub lon: f64,
    pub stamp_motto_zh: &'static str,
    pub stamp_motto_en: &'static str,
}

/// 29 iconic global cities spanning Asia-Pacific, Europe, Americas, and Africa.
pub const AIRPORTS: &[Airport] = &[
    // Asia-Pacific
    Airport {
        iata: "PVG",
        city_zh: "上海",
        city_en: "Shanghai",
        country_code: "CN",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 31.1443,
        lon: 121.8083,
        stamp_motto_zh: "浦江灯火",
        stamp_motto_en: "Huangpu Lights",
    },
    Airport {
        iata: "PEK",
        city_zh: "北京",
        city_en: "Beijing",
        country_code: "CN",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 40.0799,
        lon: 116.6031,
        stamp_motto_zh: "京华古韵",
        stamp_motto_en: "Imperial Calm",
    },
    Airport {
        iata: "HKG",
        city_zh: "香港",
        city_en: "Hong Kong",
        country_code: "HK",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 22.3080,
        lon: 113.9185,
        stamp_motto_zh: "维港夜航",
        stamp_motto_en: "Victoria Harbor",
    },
    Airport {
        iata: "TPE",
        city_zh: "台北",
        city_en: "Taipei",
        country_code: "TW",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 25.0797,
        lon: 121.2342,
        stamp_motto_zh: "山城书香",
        stamp_motto_en: "Misty Hills",
    },
    Airport {
        iata: "NRT",
        city_zh: "东京",
        city_en: "Tokyo",
        country_code: "JP",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 35.7720,
        lon: 140.3929,
        stamp_motto_zh: "晴空静读",
        stamp_motto_en: "Quiet Skies",
    },
    Airport {
        iata: "KIX",
        city_zh: "京都 · 大阪",
        city_en: "Kyoto · Osaka",
        country_code: "JP",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 34.4347,
        lon: 135.2441,
        stamp_motto_zh: "古都枫影",
        stamp_motto_en: "Autumn Leaves",
    },
    Airport {
        iata: "ICN",
        city_zh: "首尔",
        city_en: "Seoul",
        country_code: "KR",
        region_zh: "东亚",
        region_en: "East Asia",
        lat: 37.4602,
        lon: 126.4407,
        stamp_motto_zh: "汉江清风",
        stamp_motto_en: "Han River Breeze",
    },
    Airport {
        iata: "SIN",
        city_zh: "新加坡",
        city_en: "Singapore",
        country_code: "SG",
        region_zh: "东南亚",
        region_en: "Southeast Asia",
        lat: 1.3644,
        lon: 103.9915,
        stamp_motto_zh: "赤道花园",
        stamp_motto_en: "Garden City",
    },
    Airport {
        iata: "DEL",
        city_zh: "新德里",
        city_en: "New Delhi",
        country_code: "IN",
        region_zh: "南亚",
        region_en: "South Asia",
        lat: 28.5562,
        lon: 77.1000,
        stamp_motto_zh: "恒河晨光",
        stamp_motto_en: "Golden Dawn",
    },
    Airport {
        iata: "DXB",
        city_zh: "迪拜",
        city_en: "Dubai",
        country_code: "AE",
        region_zh: "中东",
        region_en: "Middle East",
        lat: 25.2532,
        lon: 55.3657,
        stamp_motto_zh: "沙海星辰",
        stamp_motto_en: "Desert Stars",
    },
    Airport {
        iata: "SYD",
        city_zh: "悉尼",
        city_en: "Sydney",
        country_code: "AU",
        region_zh: "大洋洲",
        region_en: "Oceania",
        lat: -33.9399,
        lon: 151.1753,
        stamp_motto_zh: "南溟白帆",
        stamp_motto_en: "Harbor Sails",
    },
    Airport {
        iata: "AKL",
        city_zh: "奥克兰",
        city_en: "Auckland",
        country_code: "NZ",
        region_zh: "大洋洲",
        region_en: "Oceania",
        lat: -37.0082,
        lon: 174.7850,
        stamp_motto_zh: "长白云乡",
        stamp_motto_en: "Long White Cloud",
    },
    // Europe
    Airport {
        iata: "LHR",
        city_zh: "伦敦",
        city_en: "London",
        country_code: "GB",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 51.4700,
        lon: -0.4543,
        stamp_motto_zh: "泰晤士雾",
        stamp_motto_en: "Thames Mist",
    },
    Airport {
        iata: "CDG",
        city_zh: "巴黎",
        city_en: "Paris",
        country_code: "FR",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 49.0097,
        lon: 2.5479,
        stamp_motto_zh: "左岸书页",
        stamp_motto_en: "Left Bank Pages",
    },
    Airport {
        iata: "ZRH",
        city_zh: "苏黎世",
        city_en: "Zurich",
        country_code: "CH",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 47.4582,
        lon: 8.5555,
        stamp_motto_zh: "雪岭湖畔",
        stamp_motto_en: "Alpine Lake",
    },
    Airport {
        iata: "AMS",
        city_zh: "阿姆斯特丹",
        city_en: "Amsterdam",
        country_code: "NL",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 52.3105,
        lon: 4.7683,
        stamp_motto_zh: "运河微光",
        stamp_motto_en: "Canal Glow",
    },
    Airport {
        iata: "FCO",
        city_zh: "罗马",
        city_en: "Rome",
        country_code: "IT",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 41.8003,
        lon: 12.2389,
        stamp_motto_zh: "永恒之城",
        stamp_motto_en: "Eternal City",
    },
    Airport {
        iata: "ARN",
        city_zh: "斯德哥尔摩",
        city_en: "Stockholm",
        country_code: "SE",
        region_zh: "北欧",
        region_en: "Nordic",
        lat: 59.6519,
        lon: 17.9186,
        stamp_motto_zh: "北海群岛",
        stamp_motto_en: "Nordic Archipelago",
    },
    Airport {
        iata: "KEF",
        city_zh: "雷克雅未克",
        city_en: "Reykjavik",
        country_code: "IS",
        region_zh: "北欧",
        region_en: "Nordic",
        lat: 63.9850,
        lon: -22.6056,
        stamp_motto_zh: "极光守夜",
        stamp_motto_en: "Aurora Watch",
    },
    Airport {
        iata: "IST",
        city_zh: "伊斯坦布尔",
        city_en: "Istanbul",
        country_code: "TR",
        region_zh: "欧亚",
        region_en: "Eurasia",
        lat: 41.2753,
        lon: 28.7519,
        stamp_motto_zh: "海峡双岸",
        stamp_motto_en: "Two Continents",
    },
    Airport {
        iata: "ATH",
        city_zh: "雅典",
        city_en: "Athens",
        country_code: "GR",
        region_zh: "欧洲",
        region_en: "Europe",
        lat: 37.9364,
        lon: 23.9445,
        stamp_motto_zh: "爱琴清辉",
        stamp_motto_en: "Aegean Light",
    },
    // Americas & Africa
    Airport {
        iata: "YYZ",
        city_zh: "多伦多",
        city_en: "Toronto",
        country_code: "CA",
        region_zh: "北美",
        region_en: "North America",
        lat: 43.6777,
        lon: -79.6248,
        stamp_motto_zh: "安大略湖畔",
        stamp_motto_en: "Lake Ontario",
    },
    Airport {
        iata: "YVR",
        city_zh: "温哥华",
        city_en: "Vancouver",
        country_code: "CA",
        region_zh: "北美",
        region_en: "North America",
        lat: 49.1967,
        lon: -123.1815,
        stamp_motto_zh: "太平洋松林",
        stamp_motto_en: "Pacific Pines",
    },
    Airport {
        iata: "JFK",
        city_zh: "纽约",
        city_en: "New York",
        country_code: "US",
        region_zh: "北美",
        region_en: "North America",
        lat: 40.6413,
        lon: -73.7781,
        stamp_motto_zh: "哈德逊天际",
        stamp_motto_en: "Hudson Skyline",
    },
    Airport {
        iata: "BOS",
        city_zh: "波士顿",
        city_en: "Boston",
        country_code: "US",
        region_zh: "北美",
        region_en: "North America",
        lat: 42.3656,
        lon: -71.0096,
        stamp_motto_zh: "查尔斯河畔",
        stamp_motto_en: "Charles River",
    },
    Airport {
        iata: "SFO",
        city_zh: "旧金山",
        city_en: "San Francisco",
        country_code: "US",
        region_zh: "北美",
        region_en: "North America",
        lat: 37.6213,
        lon: -122.3790,
        stamp_motto_zh: "金门海雾",
        stamp_motto_en: "Golden Gate Fog",
    },
    Airport {
        iata: "GRU",
        city_zh: "圣保罗",
        city_en: "Sao Paulo",
        country_code: "BR",
        region_zh: "南美",
        region_en: "South America",
        lat: -23.4356,
        lon: -46.4731,
        stamp_motto_zh: "南美高原",
        stamp_motto_en: "Southern Plateau",
    },
    Airport {
        iata: "CAI",
        city_zh: "开罗",
        city_en: "Cairo",
        country_code: "EG",
        region_zh: "非洲",
        region_en: "Africa",
        lat: 30.1219,
        lon: 31.4056,
        stamp_motto_zh: "尼罗河夕照",
        stamp_motto_en: "Nile Sunset",
    },
    Airport {
        iata: "CPT",
        city_zh: "开普敦",
        city_en: "Cape Town",
        country_code: "ZA",
        region_zh: "非洲",
        region_en: "Africa",
        lat: -33.9715,
        lon: 18.6021,
        stamp_motto_zh: "桌山云海",
        stamp_motto_en: "Table Mountain",
    },
];

/// Look up an airport by case-insensitive IATA code (e.g. `"PVG"`).
pub fn find_airport(iata: &str) -> Option<&'static Airport> {
    let needle = iata.trim();
    AIRPORTS
        .iter()
        .find(|a| a.iata.eq_ignore_ascii_case(needle))
}

/// Default departure airport (`PVG` Shanghai).
pub fn default_departure_airport() -> &'static Airport {
    &AIRPORTS[0]
}

/// Default arrival airport (`NRT` Tokyo).
pub fn default_arrival_airport() -> &'static Airport {
    find_airport("NRT").unwrap_or(&AIRPORTS[1])
}

/// Cabin class chosen during Focus Flight seat selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CabinClass {
    First,
    #[default]
    Business,
    Economy,
}

impl CabinClass {
    pub const ALL: &[Self] = &[Self::First, Self::Business, Self::Economy];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::First => "头等舱",
            Self::Business => "商务舱",
            Self::Economy => "经济舱",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::First => "First",
            Self::Business => "Business",
            Self::Economy => "Economy",
        }
    }

    pub const fn subtitle_zh(self) -> &'static str {
        match self {
            Self::First => "深度精读 · 零打扰",
            Self::Business => "专注研学 · 高效航段",
            Self::Economy => "轻松泛读 · 自由节奏",
        }
    }

    pub const fn subtitle_en(self) -> &'static str {
        match self {
            Self::First => "Deep study · Quiet suite",
            Self::Business => "Focused research",
            Self::Economy => "Relaxed reading",
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::First => "F",
            Self::Business => "C",
            Self::Economy => "Y",
        }
    }

    pub const fn default_seat(self) -> &'static str {
        match self {
            Self::First => "1A",
            Self::Business => "3A",
            Self::Economy => "6A",
        }
    }
}

/// One clickable seat on the cabin map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CabinSeat {
    pub code: &'static str,
    pub row: u8,
    pub col: char,
    pub is_window: bool,
    pub cabin: CabinClass,
}

/// Compact cabin seat chart (First rows 1-2, Business rows 3-5, Economy rows 6-8).
pub const CABIN_SEATS: &[CabinSeat] = &[
    // First class (1-1 window suites)
    CabinSeat { code: "1A", row: 1, col: 'A', is_window: true, cabin: CabinClass::First },
    CabinSeat { code: "1F", row: 1, col: 'F', is_window: true, cabin: CabinClass::First },
    CabinSeat { code: "2A", row: 2, col: 'A', is_window: true, cabin: CabinClass::First },
    CabinSeat { code: "2F", row: 2, col: 'F', is_window: true, cabin: CabinClass::First },
    // Business class (2-2)
    CabinSeat { code: "3A", row: 3, col: 'A', is_window: true, cabin: CabinClass::Business },
    CabinSeat { code: "3C", row: 3, col: 'C', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "3D", row: 3, col: 'D', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "3F", row: 3, col: 'F', is_window: true, cabin: CabinClass::Business },
    CabinSeat { code: "4A", row: 4, col: 'A', is_window: true, cabin: CabinClass::Business },
    CabinSeat { code: "4C", row: 4, col: 'C', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "4D", row: 4, col: 'D', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "4F", row: 4, col: 'F', is_window: true, cabin: CabinClass::Business },
    CabinSeat { code: "5A", row: 5, col: 'A', is_window: true, cabin: CabinClass::Business },
    CabinSeat { code: "5C", row: 5, col: 'C', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "5D", row: 5, col: 'D', is_window: false, cabin: CabinClass::Business },
    CabinSeat { code: "5F", row: 5, col: 'F', is_window: true, cabin: CabinClass::Business },
    // Economy class (3-3)
    CabinSeat { code: "6A", row: 6, col: 'A', is_window: true, cabin: CabinClass::Economy },
    CabinSeat { code: "6B", row: 6, col: 'B', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "6C", row: 6, col: 'C', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "6D", row: 6, col: 'D', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "6E", row: 6, col: 'E', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "6F", row: 6, col: 'F', is_window: true, cabin: CabinClass::Economy },
    CabinSeat { code: "7A", row: 7, col: 'A', is_window: true, cabin: CabinClass::Economy },
    CabinSeat { code: "7B", row: 7, col: 'B', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "7C", row: 7, col: 'C', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "7D", row: 7, col: 'D', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "7E", row: 7, col: 'E', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "7F", row: 7, col: 'F', is_window: true, cabin: CabinClass::Economy },
    CabinSeat { code: "8A", row: 8, col: 'A', is_window: true, cabin: CabinClass::Economy },
    CabinSeat { code: "8B", row: 8, col: 'B', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "8C", row: 8, col: 'C', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "8D", row: 8, col: 'D', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "8E", row: 8, col: 'E', is_window: false, cabin: CabinClass::Economy },
    CabinSeat { code: "8F", row: 8, col: 'F', is_window: true, cabin: CabinClass::Economy },
];

/// Look up cabin seat metadata by code (e.g. `"3A"`).
pub fn find_seat(code: &str) -> Option<&'static CabinSeat> {
    let needle = code.trim();
    CABIN_SEATS
        .iter()
        .find(|s| s.code.eq_ignore_ascii_case(needle))
}

/// Resolve the [`CabinClass`] for a seat code, defaulting to [`CabinClass::Business`].
pub fn cabin_for_seat(code: &str) -> CabinClass {
    find_seat(code).map(|s| s.cabin).unwrap_or(CabinClass::Business)
}

/// Purpose tag printed on the boarding pass and saved in the flight log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FocusTag {
    #[default]
    DeepRead,
    Research,
    Study,
    Writing,
    Leisure,
}

impl FocusTag {
    pub const ALL: &[Self] = &[
        Self::DeepRead,
        Self::Research,
        Self::Study,
        Self::Writing,
        Self::Leisure,
    ];

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::DeepRead => "精读",
            Self::Research => "科研论文",
            Self::Study => "备考复习",
            Self::Writing => "写作整理",
            Self::Leisure => "闲读漫游",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::DeepRead => "Deep Read",
            Self::Research => "Research",
            Self::Study => "Study",
            Self::Writing => "Writing",
            Self::Leisure => "Leisure",
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::DeepRead => "READ",
            Self::Research => "RSCH",
            Self::Study => "EXAM",
            Self::Writing => "WRIT",
            Self::Leisure => "FLOW",
        }
    }
}

/// Current stage of an active focus flight derived from progress `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlightStage {
    Takeoff,
    Cruising,
    Descent,
    Landed,
}

impl FlightStage {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Takeoff => "起飞爬升",
            Self::Cruising => "平稳巡航",
            Self::Descent => "下降进近",
            Self::Landed => "安全降落",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Takeoff => "Takeoff & Climb",
            Self::Cruising => "Cruising",
            Self::Descent => "Descent & Approach",
            Self::Landed => "Landed",
        }
    }
}

/// Live simulated flight telemetry computed purely from route distance & progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlightTelemetry {
    pub stage: FlightStage,
    pub progress: f64,
    pub altitude_m: u32,
    pub flight_level: u32,
    pub ground_speed_kmh: u32,
    pub flown_km: f64,
    pub remaining_km: f64,
}

/// Compute realistic altitude, groundspeed, and flown distance for `progress` (`0.0..=1.0`).
pub fn compute_flight_telemetry(distance_km: f64, progress: f64) -> FlightTelemetry {
    let p = progress.clamp(0.0, 1.0);
    let dist = distance_km.max(0.0);
    let cruise_alt_m: f64 = if dist < 1_200.0 {
        9_140.0 // FL300
    } else if dist < 4_500.0 {
        10_670.0 // FL350
    } else {
        11_580.0 // FL380
    };
    let cruise_speed: f64 = if dist < 1_200.0 { 780.0 } else { 865.0 };

    let (stage, alt_ratio, speed_ratio) = if p >= 1.0 {
        (FlightStage::Landed, 0.0, 0.0)
    } else if p < 0.08 {
        let k = p / 0.08;
        let smooth = k * k * (3.0 - 2.0 * k);
        (FlightStage::Takeoff, smooth, 0.34 + 0.66 * smooth)
    } else if p <= 0.88 {
        (FlightStage::Cruising, 1.0, 1.0)
    } else {
        let k = ((1.0 - p) / 0.12).clamp(0.0, 1.0);
        let smooth = k * k * (3.0 - 2.0 * k);
        (FlightStage::Descent, smooth, 0.30 + 0.70 * smooth)
    };

    let altitude_m = (cruise_alt_m * alt_ratio).round() as u32;
    let flight_level = ((altitude_m as f64 * 3.28084) / 100.0).round() as u32;
    let ground_speed_kmh = (cruise_speed * speed_ratio).round() as u32;
    let flown_km = dist * p;
    let remaining_km = (dist - flown_km).max(0.0);

    FlightTelemetry {
        stage,
        progress: p,
        altitude_m,
        flight_level,
        ground_speed_kmh,
        flown_km,
        remaining_km,
    }
}

/// Frequent-flyer tier earned from cumulative focus flight distance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlyerTier {
    Bronze,
    Silver,
    Gold,
    Platinum,
    Celestial,
}

impl FlyerTier {
    pub fn from_distance_km(total_km: f64) -> Self {
        if total_km >= 150_000.0 {
            Self::Celestial
        } else if total_km >= 60_000.0 {
            Self::Platinum
        } else if total_km >= 20_000.0 {
            Self::Gold
        } else if total_km >= 5_000.0 {
            Self::Silver
        } else {
            Self::Bronze
        }
    }

    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Bronze => "见习旅客",
            Self::Silver => "银卡常客",
            Self::Gold => "金卡飞行家",
            Self::Platinum => "白金机长",
            Self::Celestial => "星海领航员",
        }
    }

    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Bronze => "Cadet Flyer",
            Self::Silver => "Silver Voyager",
            Self::Gold => "Gold Aviator",
            Self::Platinum => "Platinum Captain",
            Self::Celestial => "Celestial Navigator",
        }
    }

    pub const fn min_km(self) -> f64 {
        match self {
            Self::Bronze => 0.0,
            Self::Silver => 5_000.0,
            Self::Gold => 20_000.0,
            Self::Platinum => 60_000.0,
            Self::Celestial => 150_000.0,
        }
    }

    pub const fn next_tier_km(self) -> Option<f64> {
        match self {
            Self::Bronze => Some(5_000.0),
            Self::Silver => Some(20_000.0),
            Self::Gold => Some(60_000.0),
            Self::Platinum => Some(150_000.0),
            Self::Celestial => None,
        }
    }
}

// ============================================================================
// Geodesic Great-Circle Math
// ============================================================================

fn lat_lon_to_unit_vec(lat_deg: f64, lon_deg: f64) -> [f64; 3] {
    let lat = lat_deg.to_radians();
    let lon = lon_deg.to_radians();
    let cos_lat = lat.cos();
    [cos_lat * lon.cos(), cos_lat * lon.sin(), lat.sin()]
}

fn unit_vec_to_lat_lon(v: [f64; 3]) -> (f64, f64) {
    let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    let x = v[0] / norm;
    let y = v[1] / norm;
    let z = (v[2] / norm).clamp(-1.0, 1.0);
    let lat = z.asin().to_degrees();
    let lon = y.atan2(x).to_degrees();
    (lat, lon)
}

/// Haversine great-circle distance in kilometers between two airports.
pub fn great_circle_distance_km(from: &Airport, to: &Airport) -> f64 {
    let lat1 = from.lat.to_radians();
    let lat2 = to.lat.to_radians();
    let dlat = (to.lat - from.lat).to_radians();
    let dlon = (to.lon - from.lon).to_radians();
    let a = (dlat * 0.5).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon * 0.5).sin().powi(2);
    let c = 2.0 * a.clamp(0.0, 1.0).sqrt().atan2((1.0 - a).max(0.0).sqrt());
    EARTH_RADIUS_KM * c
}

/// Interpolate `(lat_deg, lon_deg)` along the shortest great-circle arc (`t` in `0.0..=1.0`).
pub fn interpolate_great_circle(from: &Airport, to: &Airport, t: f64) -> (f64, f64) {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return (from.lat, from.lon);
    }
    if t >= 1.0 {
        return (to.lat, to.lon);
    }
    let a = lat_lon_to_unit_vec(from.lat, from.lon);
    let b = lat_lon_to_unit_vec(to.lat, to.lon);
    let dot = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0);
    let omega = dot.acos();
    if omega < 1e-6 {
        return (from.lat, from.lon);
    }
    // Guard against exact antipodal points by nudging through a pole.
    if (std::f64::consts::PI - omega).abs() < 1e-5 {
        let mid_lat = (from.lat + to.lat) * 0.5;
        let mid_lon = (from.lon + to.lon) * 0.5;
        let lat = from.lat + (mid_lat - from.lat) * t;
        let lon = from.lon + (mid_lon - from.lon) * t;
        return (lat, lon);
    }
    let sin_omega = omega.sin();
    let wa = ((1.0 - t) * omega).sin() / sin_omega;
    let wb = (t * omega).sin() / sin_omega;
    let p = [
        wa * a[0] + wb * b[0],
        wa * a[1] + wb * b[1],
        wa * a[2] + wb * b[2],
    ];
    unit_vec_to_lat_lon(p)
}

/// Sample the great-circle path between `from` and `to` as 1 or more `(lat, lon)` segments,
/// splitting cleanly at the `±180°` antimeridian so trans-Pacific routes wrap smoothly.
pub fn sample_great_circle_segments(
    from: &Airport,
    to: &Airport,
    steps: usize,
) -> Vec<Vec<(f64, f64)>> {
    let steps = steps.max(2);
    let mut segments: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::with_capacity(steps + 1);

    let mut prev: Option<(f64, f64)> = None;
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let pt = interpolate_great_circle(from, to, t);
        if let Some((prev_lat, prev_lon)) = prev {
            let dlon = pt.1 - prev_lon;
            if dlon.abs() > 180.0 {
                // Crossed antimeridian: split cleanly at +180 / -180.
                let (edge_a, edge_b, span) = if prev_lon > 0.0 {
                    // Crossing eastbound from +17x to -17x
                    let to_edge = 180.0 - prev_lon;
                    let total = to_edge + (pt.1 + 180.0);
                    (180.0, -180.0, (to_edge / total.max(1e-6)).clamp(0.0, 1.0))
                } else {
                    // Crossing westbound from -17x to +17x
                    let to_edge = prev_lon + 180.0;
                    let total = to_edge + (180.0 - pt.1);
                    (-180.0, 180.0, (to_edge / total.max(1e-6)).clamp(0.0, 1.0))
                };
                let cross_lat = prev_lat + (pt.0 - prev_lat) * span;
                current.push((cross_lat, edge_a));
                if current.len() >= 2 {
                    segments.push(std::mem::take(&mut current));
                } else {
                    current.clear();
                }
                current.push((cross_lat, edge_b));
            }
        }
        current.push(pt);
        prev = Some(pt);
    }
    if current.len() >= 2 {
        segments.push(current);
    }
    segments
}

/// Screen-space heading angle (radians, 0 = pointing right/+X, clockwise positive in screen coords)
/// for drawing the rotated aircraft icon along the equirectangular map curve.
pub fn screen_heading_radians(from: &Airport, to: &Airport, t: f64) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let eps = 0.015;
    let t0 = (t - eps).max(0.0);
    let t1 = (t + eps).min(1.0);
    let (lat0, lon0) = interpolate_great_circle(from, to, t0);
    let (lat1, lon1) = interpolate_great_circle(from, to, t1);
    let mut dlon = lon1 - lon0;
    if dlon > 180.0 {
        dlon -= 360.0;
    } else if dlon < -180.0 {
        dlon += 360.0;
    }
    let dx = dlon;
    // Latitude increases upward, screen Y increases downward.
    let dy = -(lat1 - lat0);
    if dx.abs() < 1e-9 && dy.abs() < 1e-9 {
        0.0
    } else {
        (dy as f32).atan2(dx as f32)
    }
}

/// Recommended focus flight duration (in minutes) matched to a route's great-circle distance.
pub fn recommended_focus_minutes(distance_km: f64) -> u32 {
    if distance_km < 1_100.0 {
        15
    } else if distance_km < 2_200.0 {
        25
    } else if distance_km < 3_800.0 {
        35
    } else if distance_km < 6_000.0 {
        45
    } else if distance_km < 8_800.0 {
        60
    } else if distance_km < 11_500.0 {
        90
    } else {
        120
    }
}

/// Pick a realistic destination airport matching the requested focus duration `minutes`.
/// Uses `salt` deterministically so repeated clicks cycle cleanly without external RNG crates.
pub fn suggest_destination_for_duration(
    origin: &Airport,
    minutes: u32,
    salt: u64,
) -> &'static Airport {
    let (min_km, max_km) = match minutes {
        0..=20 => (400.0, 2_200.0),
        21..=35 => (1_100.0, 4_200.0),
        36..=55 => (2_500.0, 7_500.0),
        56..=80 => (5_000.0, 10_500.0),
        _ => (7_500.0, 20_500.0),
    };

    let mut matching: Vec<&'static Airport> = AIRPORTS
        .iter()
        .filter(|a| a.iata != origin.iata)
        .filter(|a| {
            let d = great_circle_distance_km(origin, a);
            d >= min_km && d <= max_km
        })
        .collect();

    if matching.is_empty() {
        matching = AIRPORTS
            .iter()
            .filter(|a| a.iata != origin.iata)
            .collect();
    }

    let mix = salt
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407)
        ^ (minutes as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let idx = (mix as usize) % matching.len();
    matching[idx]
}

/// Build a crisp airline-style flight number (e.g. `"YJ 248"`).
pub fn generate_flight_number(from_iata: &str, to_iata: &str, seq: u32) -> String {
    let mut h: u32 = 17;
    for b in from_iata.bytes().chain(to_iata.bytes()) {
        h = h.wrapping_mul(31).wrapping_add(b as u32);
    }
    let num = 100 + ((h.wrapping_add(seq.wrapping_mul(37))) % 899);
    format!("YJ {num:03}")
}

/// Gate code derived deterministically from route & seat (e.g. `"B12"`).
pub fn derive_gate_code(from_iata: &str, seat: &str) -> String {
    let b0 = from_iata.bytes().next().unwrap_or(b'A');
    let b1 = seat.bytes().fold(0u32, |acc, b| acc.wrapping_add(b as u32));
    let terminal = match b0 % 4 {
        0 => 'A',
        1 => 'B',
        2 => 'C',
        _ => 'D',
    };
    let gate_num = 1 + (b1 % 28);
    format!("{terminal}{gate_num:02}")
}

// ============================================================================
// Simplified Offline Vector World Map Contours (lon, lat in degrees)
// ============================================================================

/// Compact equirectangular coastline polygons `(lon_deg, lat_deg)` for offline vector rendering.
/// Covers all major landmasses without external assets or network map tiles.
pub const WORLD_CONTINENTS: &[&[(f32, f32)]] = &[
    // North America & Central America
    &[
        (-168.0, 65.5),
        (-156.0, 71.2),
        (-136.0, 69.0),
        (-112.0, 69.5),
        (-92.0, 66.0),
        (-82.0, 63.0),
        (-94.0, 58.0),
        (-80.0, 52.0),
        (-64.0, 60.0),
        (-55.0, 52.0),
        (-60.0, 45.0),
        (-70.0, 42.0),
        (-75.5, 35.5),
        (-81.0, 25.2),
        (-83.0, 30.0),
        (-90.0, 29.0),
        (-97.5, 26.0),
        (-96.0, 19.0),
        (-87.0, 21.0),
        (-83.5, 10.5),
        (-78.0, 8.5),
        (-84.5, 8.5),
        (-92.0, 14.5),
        (-105.5, 20.0),
        (-110.5, 24.0),
        (-117.0, 32.5),
        (-122.5, 37.8),
        (-124.5, 48.0),
        (-134.0, 57.0),
        (-150.0, 60.5),
        (-164.0, 55.0),
    ],
    // Greenland
    &[
        (-52.0, 60.0),
        (-42.0, 60.5),
        (-32.0, 68.5),
        (-18.0, 76.0),
        (-28.0, 82.5),
        (-55.0, 81.5),
        (-72.0, 77.0),
        (-56.0, 68.0),
    ],
    // South America
    &[
        (-78.0, 9.0),
        (-71.0, 12.0),
        (-62.0, 10.5),
        (-51.0, 4.0),
        (-49.0, 0.0),
        (-35.0, -6.0),
        (-38.5, -13.0),
        (-41.0, -22.5),
        (-48.5, -26.5),
        (-53.5, -34.0),
        (-62.0, -39.0),
        (-67.5, -52.0),
        (-71.0, -55.0),
        (-75.0, -46.0),
        (-72.0, -34.0),
        (-70.5, -18.0),
        (-81.0, -5.0),
        (-79.5, 2.0),
    ],
    // Europe + Asia (mainland Eurasia)
    &[
        (-9.5, 37.0),
        (-9.0, 43.0),
        (-1.5, 43.5),
        (-4.5, 48.5),
        (2.0, 51.0),
        (8.5, 54.0),
        (10.5, 57.5),
        (5.5, 60.5),
        (16.0, 69.0),
        (28.0, 71.0),
        (41.0, 67.5),
        (60.0, 69.5),
        (74.0, 73.0),
        (104.0, 77.0),
        (135.0, 72.0),
        (166.0, 69.5),
        (178.0, 65.5),
        (162.0, 59.5),
        (157.0, 51.5),
        (142.0, 53.5),
        (136.0, 44.5),
        (129.0, 35.0),
        (126.0, 37.5),
        (121.0, 39.5),
        (118.0, 38.0),
        (122.0, 31.0),
        (119.5, 25.0),
        (114.0, 22.2),
        (108.5, 21.5),
        (109.2, 12.0),
        (104.0, 9.0),
        (100.5, 13.5),
        (103.8, 1.3),
        (98.5, 8.0),
        (96.0, 16.5),
        (90.0, 22.0),
        (80.0, 13.0),
        (77.5, 8.2),
        (72.5, 19.0),
        (67.0, 24.8),
        (57.0, 25.5),
        (50.0, 29.5),
        (59.5, 22.5),
        (44.0, 12.6),
        (35.0, 29.5),
        (36.0, 36.5),
        (27.0, 37.0),
        (29.0, 41.2),
        (23.5, 37.8),
        (19.0, 40.5),
        (13.5, 45.5),
        (16.0, 40.5),
        (12.0, 42.0),
        (8.0, 44.2),
        (3.0, 42.5),
        (-5.5, 36.0),
    ],
    // Great Britain & Ireland
    &[
        (-5.5, 50.2),
        (1.6, 51.4),
        (1.2, 53.0),
        (-2.0, 57.6),
        (-5.2, 58.6),
        (-6.2, 55.0),
        (-4.5, 51.6),
    ],
    // Iceland
    &[
        (-24.0, 64.0),
        (-18.0, 63.4),
        (-13.5, 65.0),
        (-16.0, 66.4),
        (-23.5, 66.0),
    ],
    // Japan
    &[
        (130.5, 31.5),
        (135.5, 33.8),
        (140.8, 35.8),
        (141.6, 40.5),
        (145.0, 43.3),
        (141.5, 45.2),
        (139.5, 41.2),
        (136.5, 37.0),
        (131.0, 34.2),
    ],
    // Taiwan
    &[
        (120.2, 22.0),
        (121.6, 22.8),
        (122.0, 25.2),
        (120.8, 24.8),
    ],
    // Africa
    &[
        (-5.8, 35.8),
        (10.5, 37.0),
        (11.5, 33.0),
        (20.0, 32.5),
        (32.5, 31.2),
        (38.0, 21.0),
        (43.2, 12.2),
        (51.2, 11.8),
        (41.0, -2.0),
        (40.5, -11.0),
        (35.0, -20.0),
        (32.8, -26.5),
        (28.0, -33.0),
        (18.5, -34.4),
        (15.0, -26.0),
        (12.0, -16.0),
        (11.8, -5.0),
        (9.2, 4.0),
        (2.0, 6.2),
        (-7.8, 4.5),
        (-16.5, 12.5),
        (-17.4, 14.8),
        (-13.0, 27.5),
        (-9.6, 30.5),
    ],
    // Madagascar
    &[
        (44.0, -25.0),
        (47.2, -25.2),
        (50.2, -15.5),
        (49.2, -12.2),
        (46.5, -16.0),
        (43.6, -21.0),
    ],
    // Borneo / Sumatra / Java simplified
    &[
        (95.5, 5.5),
        (105.5, -5.8),
        (114.5, -8.3),
        (106.0, -7.0),
        (98.5, 1.5),
    ],
    &[
        (109.5, 1.8),
        (117.5, 6.5),
        (118.8, 1.0),
        (115.8, -3.6),
        (110.5, -3.0),
    ],
    // Australia
    &[
        (114.0, -22.0),
        (122.0, -17.5),
        (131.0, -12.0),
        (136.5, -12.5),
        (142.5, -11.0),
        (146.0, -18.0),
        (153.5, -27.5),
        (150.5, -37.5),
        (141.0, -38.5),
        (135.5, -34.5),
        (128.0, -32.0),
        (115.2, -34.2),
        (113.5, -26.0),
    ],
    // New Zealand
    &[
        (167.5, -46.2),
        (170.5, -45.5),
        (174.2, -41.5),
        (178.2, -37.8),
        (174.5, -35.2),
        (173.2, -39.5),
        (170.0, -43.5),
    ],
];

// ============================================================================
// Persistent Flight Log & Passport (`flight-log.json`)
// ============================================================================

/// One recorded focus flight (completed landing or early diversion).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightRecord {
    pub id: String,
    pub flight_number: String,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub cabin: CabinClass,
    pub tag: FocusTag,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_title: Option<String>,
    pub started_at: String,
    pub ended_at: String,
    pub planned_secs: u64,
    pub actual_secs: u64,
    pub distance_km: f64,
    #[serde(default)]
    pub pages_read: u32,
    pub completed: bool,
    #[serde(default)]
    pub mystery: bool,
}

/// Input payload when recording a finished or diverted focus flight.
#[derive(Debug, Clone)]
pub struct NewFlightRecord {
    pub flight_number: String,
    pub from_iata: String,
    pub to_iata: String,
    pub seat: String,
    pub cabin: CabinClass,
    pub tag: FocusTag,
    pub doc_key: Option<String>,
    pub doc_title: Option<String>,
    pub started_at: String,
    pub ended_at: String,
    pub planned_secs: u64,
    pub actual_secs: u64,
    pub distance_km: f64,
    pub pages_read: u32,
    pub completed: bool,
    pub mystery: bool,
}

/// One unlocked destination stamp in the user's Focus Flight passport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassportStamp {
    pub iata: String,
    pub visits: u32,
    pub first_visited_at: String,
    pub last_visited_at: String,
}

/// Aggregated Focus Flight passport & mileage summary.
#[derive(Debug, Clone, PartialEq)]
pub struct FlightLogSummary {
    pub completed_flights: u32,
    pub diverted_flights: u32,
    pub total_distance_km: f64,
    pub total_focus_secs: u64,
    pub total_pages_read: u32,
    pub unique_cities: usize,
    pub stamps: Vec<PassportStamp>,
    pub completed_routes: Vec<(String, String)>,
    pub tier: FlyerTier,
    pub next_tier_km: Option<f64>,
    pub tier_progress: f32,
}

const fn default_flight_log_version() -> u32 {
    1
}

fn default_from_iata() -> String {
    default_departure_airport().iata.to_string()
}

fn default_to_iata() -> String {
    default_arrival_airport().iata.to_string()
}

fn default_seat_code() -> String {
    CabinClass::Business.default_seat().to_string()
}

const fn default_duration_mins() -> u32 {
    25
}

const fn default_auto_hide() -> bool {
    true
}

/// Quiet by default, including when reading a log from an older release.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SoundPreferences {
    pub enabled: bool,
    pub volume: u8,
    pub cabin: bool,
    pub reading: bool,
}

impl Default for SoundPreferences {
    fn default() -> Self {
        Self {
            enabled: false,
            volume: 35,
            cabin: false,
            reading: true,
        }
    }
}

impl SoundPreferences {
    pub fn level(self) -> f32 {
        if self.enabled {
            self.volume.min(100) as f32 / 100.0
        } else {
            0.0
        }
    }
}

/// Complete serializable Focus Flight state (`flight-log.json` on desktop, `eframe::Storage` on web).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FlightLogState {
    #[serde(default = "default_flight_log_version")]
    pub version: u32,
    #[serde(default = "default_from_iata")]
    pub last_from_iata: String,
    #[serde(default = "default_to_iata")]
    pub last_to_iata: String,
    #[serde(default = "default_seat_code")]
    pub last_seat: String,
    #[serde(default)]
    pub last_tag: FocusTag,
    #[serde(default = "default_duration_mins")]
    pub last_duration_mins: u32,
    #[serde(default = "default_auto_hide")]
    pub auto_hide_on_takeoff: bool,
    #[serde(default)]
    pub mystery_mode: bool,
    #[serde(default)]
    pub records: Vec<FlightRecord>,
    #[serde(default)]
    pub sound: SoundPreferences,
}

impl Default for FlightLogState {
    fn default() -> Self {
        Self {
            version: 1,
            last_from_iata: default_from_iata(),
            last_to_iata: default_to_iata(),
            last_seat: default_seat_code(),
            last_tag: FocusTag::default(),
            last_duration_mins: default_duration_mins(),
            auto_hide_on_takeoff: default_auto_hide(),
            mystery_mode: false,
            records: Vec::new(),
            sound: SoundPreferences::default(),
        }
    }
}

impl FlightLogState {
    /// Append a new flight record, updating preferred route defaults and bounding history to 500 entries.
    pub fn push_record(&mut self, input: NewFlightRecord) -> FlightRecord {
        let record = FlightRecord {
            id: Uuid::new_v4().to_string(),
            flight_number: input.flight_number,
            from_iata: input.from_iata.to_ascii_uppercase(),
            to_iata: input.to_iata.to_ascii_uppercase(),
            seat: input.seat.to_ascii_uppercase(),
            cabin: input.cabin,
            tag: input.tag,
            doc_key: input.doc_key,
            doc_title: input.doc_title,
            started_at: input.started_at,
            ended_at: input.ended_at,
            planned_secs: input.planned_secs,
            actual_secs: input.actual_secs,
            distance_km: input.distance_km.max(0.0),
            pages_read: input.pages_read,
            completed: input.completed,
            mystery: input.mystery,
        };
        self.last_from_iata = record.from_iata.clone();
        self.last_to_iata = record.to_iata.clone();
        self.last_seat = record.seat.clone();
        self.last_tag = record.tag;
        self.records.push(record.clone());
        if self.records.len() > 500 {
            let drain = self.records.len() - 500;
            self.records.drain(0..drain);
        }
        record
    }

    /// Delete one flight record by id; returns `true` if removed.
    pub fn remove_record(&mut self, id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.id != id);
        self.records.len() < before
    }

    /// Compute passport stamps, mileage totals, frequent-flyer tier, and unique flown routes.
    pub fn summary(&self) -> FlightLogSummary {
        let mut completed_flights = 0u32;
        let mut diverted_flights = 0u32;
        let mut total_distance_km = 0.0f64;
        let mut total_focus_secs = 0u64;
        let mut total_pages_read = 0u32;
        let mut stamps_map: BTreeMap<String, PassportStamp> = BTreeMap::new();
        let mut route_set: BTreeSet<(String, String)> = BTreeSet::new();

        for rec in &self.records {
            total_focus_secs = total_focus_secs.saturating_add(rec.actual_secs);
            total_pages_read = total_pages_read.saturating_add(rec.pages_read);
            if rec.completed {
                completed_flights = completed_flights.saturating_add(1);
                total_distance_km += rec.distance_km;
                route_set.insert((rec.from_iata.clone(), rec.to_iata.clone()));
                stamps_map
                    .entry(rec.to_iata.clone())
                    .and_modify(|s| {
                        s.visits = s.visits.saturating_add(1);
                        if rec.ended_at < s.first_visited_at {
                            s.first_visited_at = rec.ended_at.clone();
                        }
                        if rec.ended_at > s.last_visited_at {
                            s.last_visited_at = rec.ended_at.clone();
                        }
                    })
                    .or_insert_with(|| PassportStamp {
                        iata: rec.to_iata.clone(),
                        visits: 1,
                        first_visited_at: rec.ended_at.clone(),
                        last_visited_at: rec.ended_at.clone(),
                    });
            } else {
                diverted_flights = diverted_flights.saturating_add(1);
            }
        }

        let mut stamps: Vec<PassportStamp> = stamps_map.into_values().collect();
        stamps.sort_by(|a, b| {
            b.visits
                .cmp(&a.visits)
                .then_with(|| b.last_visited_at.cmp(&a.last_visited_at))
        });

        let tier = FlyerTier::from_distance_km(total_distance_km);
        let next_tier_km = tier.next_tier_km();
        let tier_progress = match next_tier_km {
            Some(next) => {
                let floor = tier.min_km();
                ((total_distance_km - floor) / (next - floor).max(1.0)).clamp(0.0, 1.0) as f32
            }
            None => 1.0,
        };

        FlightLogSummary {
            completed_flights,
            diverted_flights,
            total_distance_km,
            total_focus_secs,
            total_pages_read,
            unique_cities: stamps.len(),
            stamps,
            completed_routes: route_set.into_iter().collect(),
            tier,
            next_tier_km,
            tier_progress,
        }
    }
}

/// Export the user's Focus Flight passport & flight log as a clean Markdown travel journal.
pub fn export_flight_log_markdown(state: &FlightLogState, is_en: bool) -> String {
    let summary = state.summary();
    let mut md = String::new();
    let hours = summary.total_focus_secs as f64 / 3600.0;

    if is_en {
        md.push_str("# Yejian PDF — Focus Flight Passport & Log\n\n");
        md.push_str(&format!(
            "- **Tier**: {}\n- **Completed Flights**: {} (Diverted: {})\n- **Total Distance**: {:.0} km\n- **Total Focus Time**: {:.1} h\n- **Cities Unlocked**: {} / {}\n- **Pages Read In-Flight**: {}\n\n",
            summary.tier.label_en(),
            summary.completed_flights,
            summary.diverted_flights,
            summary.total_distance_km,
            hours,
            summary.unique_cities,
            AIRPORTS.len(),
            summary.total_pages_read
        ));
        if !summary.stamps.is_empty() {
            md.push_str("## Passport Stamps\n\n");
            for s in &summary.stamps {
                let city = find_airport(&s.iata)
                    .map(|a| a.city_en)
                    .unwrap_or(s.iata.as_str());
                md.push_str(&format!(
                    "- **{} · {}** — {} landing(s) (last: {})\n",
                    s.iata,
                    city,
                    s.visits,
                    short_date(&s.last_visited_at)
                ));
            }
            md.push('\n');
        }
        if !state.records.is_empty() {
            md.push_str("## Flight Log\n\n");
            md.push_str("| Date | Flight | Route | Seat | Purpose | Duration | Distance | Pages | Status | Document |\n");
            md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
            for rec in state.records.iter().rev() {
                let status = if rec.completed { "Landed" } else { "Diverted" };
                let doc = rec.doc_title.as_deref().unwrap_or("-");
                md.push_str(&format!(
                    "| {} | {} | {} -> {} | {} | {} | {} min | {:.0} km | {} | {} | {} |\n",
                    short_date(&rec.ended_at),
                    rec.flight_number,
                    rec.from_iata,
                    rec.to_iata,
                    rec.seat,
                    rec.tag.label_en(),
                    (rec.actual_secs / 60).max(1),
                    rec.distance_km,
                    rec.pages_read,
                    status,
                    doc.replace('|', "\\|")
                ));
            }
        }
    } else {
        md.push_str("# 页间 PDF — 专注飞行护照与航程日志\n\n");
        md.push_str(&format!(
            "- **常客等级**：{}\n- **安全降落**：{} 次（备降 {} 次）\n- **累计里程**：{:.0} km\n- **累计专注**：{:.1} 小时\n- **解锁城市**：{} / {}\n- **飞行阅读**：{} 页\n\n",
            summary.tier.label_zh(),
            summary.completed_flights,
            summary.diverted_flights,
            summary.total_distance_km,
            hours,
            summary.unique_cities,
            AIRPORTS.len(),
            summary.total_pages_read
        ));
        if !summary.stamps.is_empty() {
            md.push_str("## 护照印章\n\n");
            for s in &summary.stamps {
                let city = find_airport(&s.iata)
                    .map(|a| a.city_zh)
                    .unwrap_or(s.iata.as_str());
                md.push_str(&format!(
                    "- **{} · {}** — 降落 {} 次（最近：{}）\n",
                    s.iata,
                    city,
                    s.visits,
                    short_date(&s.last_visited_at)
                ));
            }
            md.push('\n');
        }
        if !state.records.is_empty() {
            md.push_str("## 航程记录\n\n");
            md.push_str("| 日期 | 航班号 | 航线 | 座位 | 专注类型 | 时长 | 里程 | 阅读页数 | 状态 | 文档 |\n");
            md.push_str("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n");
            for rec in state.records.iter().rev() {
                let status = if rec.completed { "已降落" } else { "备降" };
                let doc = rec.doc_title.as_deref().unwrap_or("-");
                md.push_str(&format!(
                    "| {} | {} | {} -> {} | {} | {} | {} 分钟 | {:.0} km | {} | {} | {} |\n",
                    short_date(&rec.ended_at),
                    rec.flight_number,
                    rec.from_iata,
                    rec.to_iata,
                    rec.seat,
                    rec.tag.label_zh(),
                    (rec.actual_secs / 60).max(1),
                    rec.distance_km,
                    rec.pages_read,
                    status,
                    doc.replace('|', "\\|")
                ));
            }
        }
    }
    md
}

fn short_date(iso: &str) -> &str {
    iso.get(..10).unwrap_or(iso)
}

fn lock_store(file_path: &Path) -> Result<File> {
    let lock_path = file_path.with_extension("lock");
    if let Some(parent) = lock_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    Ok(lock)
}

/// Atomic file-backed Focus Flight log & passport store (`<data_dir>/flight-log.json`).
#[derive(Debug, Clone)]
pub struct FlightLogStore {
    file_path: PathBuf,
}

impl FlightLogStore {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            file_path: data_dir.as_ref().join("flight-log.json"),
        }
    }

    pub fn default_store() -> Self {
        Self::new(default_data_dir())
    }

    pub fn storage_path(&self) -> &Path {
        &self.file_path
    }

    pub fn load_state(&self) -> FlightLogState {
        let Ok(raw) = fs::read_to_string(&self.file_path) else {
            return FlightLogState::default();
        };
        let mut parsed: FlightLogState = serde_json::from_str(&raw).unwrap_or_default();
        parsed.version = 1;
        parsed
    }

    pub fn save_state(&self, state: &FlightLogState) -> Result<()> {
        let _lock = lock_store(&self.file_path)?;
        let mut json = serde_json::to_string_pretty(state)?;
        json.push('\n');
        atomic_write_file(&self.file_path, json.as_bytes())
    }

    pub fn record_flight(&self, input: NewFlightRecord) -> Result<FlightRecord> {
        let _lock = lock_store(&self.file_path)?;
        let mut state = self.load_state();
        let rec = state.push_record(input);
        let mut json = serde_json::to_string_pretty(&state)?;
        json.push('\n');
        atomic_write_file(&self.file_path, json.as_bytes())?;
        Ok(rec)
    }

    pub fn remove_record(&self, id: &str) -> Result<bool> {
        let _lock = lock_store(&self.file_path)?;
        let mut state = self.load_state();
        let removed = state.remove_record(id);
        if removed {
            let mut json = serde_json::to_string_pretty(&state)?;
            json.push('\n');
            atomic_write_file(&self.file_path, json.as_bytes())?;
        }
        Ok(removed)
    }
}

/// Convenience helper returning the current RFC 3339 timestamp string (WASM & native safe).
pub fn current_flight_timestamp() -> String {
    now_iso8601()
}

/// Current monotonic-friendly wall-clock seconds via `jiff::Timestamp` (works on desktop & WASM).
pub fn current_unix_secs_f64() -> f64 {
    let ts = jiff::Timestamp::now();
    ts.as_second() as f64 + (ts.subsec_nanosecond() as f64) * 1e-9
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn airports_unique_and_valid_coords() {
        let mut codes = BTreeSet::new();
        for a in AIRPORTS {
            assert_eq!(a.iata.len(), 3);
            assert!(codes.insert(a.iata), "duplicate IATA {}", a.iata);
            assert!((-90.0..=90.0).contains(&a.lat));
            assert!((-180.0..=180.0).contains(&a.lon));
        }
        assert!(find_airport("pvg").is_some());
        assert!(find_airport("YYZ").is_some());
        assert!(find_airport("ZZZ").is_none());
    }

    #[test]
    fn great_circle_distances_and_antimeridian_wrap() {
        let pvg = find_airport("PVG").unwrap();
        let nrt = find_airport("NRT").unwrap();
        let sfo = find_airport("SFO").unwrap();

        let pvg_nrt = great_circle_distance_km(pvg, nrt);
        assert!(
            (1_700.0..=1_900.0).contains(&pvg_nrt),
            "PVG->NRT expected ~1795km, got {pvg_nrt}"
        );

        let pvg_sfo = great_circle_distance_km(pvg, sfo);
        assert!(
            (9_600.0..=10_100.0).contains(&pvg_sfo),
            "PVG->SFO expected ~9890km, got {pvg_sfo}"
        );

        // Trans-Pacific route must split cleanly into 2 segments across ±180°
        let segs = sample_great_circle_segments(pvg, sfo, 64);
        assert_eq!(segs.len(), 2, "PVG->SFO should cross antimeridian into 2 segments");
        for seg in &segs {
            for w in seg.windows(2) {
                assert!(
                    (w[1].1 - w[0].1).abs() < 40.0,
                    "unexpected longitude jump in segment: {:?} -> {:?}",
                    w[0],
                    w[1]
                );
            }
        }
    }

    #[test]
    fn telemetry_stages_and_suggestions() {
        let t0 = compute_flight_telemetry(5000.0, 0.02);
        assert_eq!(t0.stage, FlightStage::Takeoff);
        let t_mid = compute_flight_telemetry(5000.0, 0.5);
        assert_eq!(t_mid.stage, FlightStage::Cruising);
        assert!(t_mid.altitude_m > 10_000);
        assert!((t_mid.flown_km - 2500.0).abs() < 1.0);
        let t_desc = compute_flight_telemetry(5000.0, 0.94);
        assert_eq!(t_desc.stage, FlightStage::Descent);
        let t_end = compute_flight_telemetry(5000.0, 1.0);
        assert_eq!(t_end.stage, FlightStage::Landed);
        assert_eq!(t_end.altitude_m, 0);

        let pvg = find_airport("PVG").unwrap();
        for mins in [15, 25, 45, 60, 120] {
            let dest = suggest_destination_for_duration(pvg, mins, 42);
            assert_ne!(dest.iata, pvg.iata);
        }
    }

    #[test]
    fn flight_log_store_roundtrip_and_summary() {
        let tmp = TempDir::new().unwrap();
        let store = FlightLogStore::new(tmp.path());
        assert!(store.load_state().records.is_empty());

        let rec = store
            .record_flight(NewFlightRecord {
                flight_number: "YJ 204".into(),
                from_iata: "PVG".into(),
                to_iata: "LHR".into(),
                seat: "1A".into(),
                cabin: CabinClass::First,
                tag: FocusTag::Research,
                doc_key: Some("paper.pdf::12345".into()),
                doc_title: Some("paper.pdf".into()),
                started_at: "2026-12-07T10:00:00Z".into(),
                ended_at: "2026-12-07T11:00:00Z".into(),
                planned_secs: 3600,
                actual_secs: 3600,
                distance_km: 9250.0,
                pages_read: 14,
                completed: true,
                mystery: false,
            })
            .unwrap();

        let loaded = store.load_state();
        assert_eq!(loaded.records.len(), 1);
        let summary = loaded.summary();
        assert_eq!(summary.completed_flights, 1);
        assert_eq!(summary.unique_cities, 1);
        assert_eq!(summary.tier, FlyerTier::Silver);
        assert_eq!(summary.total_pages_read, 14);
        assert_eq!(summary.stamps[0].iata, "LHR");

        let md_zh = export_flight_log_markdown(&loaded, false);
        assert!(md_zh.contains("YJ 204"));
        assert!(md_zh.contains("LHR"));
        let md_en = export_flight_log_markdown(&loaded, true);
        assert!(md_en.contains("Silver Voyager"));

        assert!(store.remove_record(&rec.id).unwrap());
        assert!(store.load_state().records.is_empty());
    }
}

#[cfg(test)]
mod sound_preference_tests {
    use super::*;

    #[test]
    fn old_logs_stay_quiet_and_preferences_round_trip() {
        let mut state: FlightLogState =
            serde_json::from_str(r#"{"lastSeat":"6F","records":[]}"#).unwrap();
        assert_eq!(state.last_seat, "6F");
        assert_eq!(state.sound.level(), 0.0);
        state.sound.enabled = true;
        state.sound.cabin = true;
        assert_eq!(state.sound.level(), 0.35);
        let data = serde_json::to_string(&state).unwrap();
        assert_eq!(serde_json::from_str::<FlightLogState>(&data).unwrap(), state);
        state.sound.volume = 200;
        assert_eq!(state.sound.level(), 1.0);
    }
}

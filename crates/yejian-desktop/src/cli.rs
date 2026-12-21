//! Command-line argument parsing for `yejian-pdf` (including deterministic Retina QA screenshot mode).

use std::path::PathBuf;

use yejian_core::{BackgroundPreset, ResolvedPaperInk, resolve_background, resolve_paper_ink};

/// Initial panel/modal to open on startup (used by CLI & automated visual QA).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InitialPanel {
    #[default]
    None,
    Appearance,
    Interface,
    Thumbnails,
    Toc,
    Bookmarks,
    Search,
    Toolkit,
    Pet,
    Flight,
    Seat,
    Sound,
    Passport,
    FlightLog,
    WindowView,
}

impl InitialPanel {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "" => Ok(Self::None),
            "appearance" | "theme" | "style" => Ok(Self::Appearance),
            "interface" => Ok(Self::Interface),
            "thumbnails" | "thumbs" | "thumb" => Ok(Self::Thumbnails),
            "toc" | "outline" => Ok(Self::Toc),
            "bookmarks" | "notes" | "annotations" => Ok(Self::Bookmarks),
            "search" | "find" => Ok(Self::Search),
            "pet" | "garden" => Ok(Self::Pet),
            "toolkit" | "tools" => Ok(Self::Toolkit),
            "flight" | "focus-flight" | "plane" => Ok(Self::Flight),
            "seat" => Ok(Self::Seat),
            "sound" => Ok(Self::Sound),
            "passport" => Ok(Self::Passport),
            "flight-log" => Ok(Self::FlightLog),
            "window-view" => Ok(Self::WindowView),
            other => Err(format!(
                "Unknown --panel value {other:?}. Expected one of: none, appearance, thumbnails, toc, bookmarks, search, toolkit, pet, flight, seat, sound, passport, flight-log, window-view"
            )),
        }
    }
}

/// Reading layout mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LayoutMode {
    #[default]
    Continuous,
    Single,
    DualSpread,
}

impl LayoutMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "continuous" | "scroll" => Ok(Self::Continuous),
            "single" | "page" => Ok(Self::Single),
            "dual" | "spread" | "book" => Ok(Self::DualSpread),
            other => Err(format!(
                "Unknown --layout value {other:?}. Expected one of: continuous, single, dual"
            )),
        }
    }
}

/// Parsed CLI options for launching `yejian-pdf`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CliArgs {
    pub pdf_path: Option<PathBuf>,
    pub use_sample: bool,
    pub password: Option<String>,
    pub page: Option<u32>,
    pub zoom_pct: Option<f32>,
    pub background: Option<String>,
    pub paper_ink: Option<String>,
    pub custom_paper_color: Option<String>,
    pub custom_ink_color: Option<String>,
    pub preserve_images: Option<bool>,
    pub adaptive_diagram: Option<bool>,
    pub contrast: Option<f32>,
    pub gamma: Option<f32>,
    pub sharpen: Option<f32>,
    pub dual: bool,
    pub cover_page: Option<bool>,
    pub layout: Option<LayoutMode>,
    pub panel: InitialPanel,
    pub search_query: Option<String>,
    pub ruler: bool,
    pub focus_timer: bool,
    pub focus_flight: bool,
    pub window_size: Option<[f32; 2]>,
    pub qa_screenshot: Option<PathBuf>,
    pub language: Option<crate::i18n::Lang>,
    pub ink: bool,
    pub show_help: bool,
    pub show_version: bool,
}

impl CliArgs {
    /// Parse CLI arguments from an iterator (typically `std::env::args().skip(1)`).
    pub fn parse_from<I, S>(iter: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let raw: Vec<String> = iter.into_iter().map(Into::into).collect();
        let mut out = Self::default();
        let mut i = 0usize;

        while i < raw.len() {
            let arg = raw[i].as_str();
            match arg {
                "-h" | "--help" => {
                    out.show_help = true;
                    return Ok(out);
                }
                "-v" | "--version" => {
                    out.show_version = true;
                    return Ok(out);
                }
                "--sample" => {
                    out.use_sample = true;
                }
                "--dual" => {
                    if let Some(next) = raw.get(i + 1)
                        && let Ok(val) = parse_bool_token(next)
                    {
                        out.dual = val;
                        i += 1;
                    } else {
                        out.dual = true;
                    }
                }
                "--cover-page" => {
                    if let Some(next) = raw.get(i + 1)
                        && let Ok(val) = parse_bool_token(next)
                    {
                        out.cover_page = Some(val);
                        i += 1;
                    } else {
                        out.cover_page = Some(true);
                    }
                }
                "--ruler" => {
                    if let Some(next) = raw.get(i + 1)
                        && let Ok(val) = parse_bool_token(next)
                    {
                        out.ruler = val;
                        i += 1;
                    } else {
                        out.ruler = true;
                    }
                }
                "--focus-timer" | "--stats" => {
                    out.focus_timer = true;
                }
                "--focus-flight" | "--flight" => {
                    out.focus_flight = true;
                }
                "--page" => {
                    let v = take_value(&raw, &mut i, "--page")?;
                    let p: u32 = v
                        .parse()
                        .map_err(|_| format!("Invalid --page value {v:?}: expected >= 1"))?;
                    if p == 0 {
                        return Err("--page must be >= 1".to_string());
                    }
                    out.page = Some(p);
                }
                "--zoom" => {
                    let v = take_value(&raw, &mut i, "--zoom")?;
                    let cleaned = v.trim_end_matches('%');
                    let z: f32 = cleaned
                        .parse()
                        .map_err(|_| format!("Invalid --zoom value {v:?}: expected 25..=500"))?;
                    out.zoom_pct = Some(z.clamp(25.0, 500.0));
                }
                "--bg" | "--background" => {
                    out.background = Some(take_value(&raw, &mut i, arg)?);
                }
                "--ink" | "--paper-ink" => {
                    out.paper_ink = Some(take_value(&raw, &mut i, arg)?);
                }
                "--custom-paper" => {
                    out.custom_paper_color = Some(take_value(&raw, &mut i, "--custom-paper")?);
                }
                "--custom-ink" => {
                    out.custom_ink_color = Some(take_value(&raw, &mut i, "--custom-ink")?);
                }
                "--preserve-images" => {
                    let v = take_value(&raw, &mut i, "--preserve-images")?;
                    out.preserve_images = Some(parse_bool_token(&v)?);
                }
                "--adaptive-diagram" => {
                    let v = take_value(&raw, &mut i, "--adaptive-diagram")?;
                    out.adaptive_diagram = Some(parse_bool_token(&v)?);
                }
                "--contrast" => {
                    let v = take_value(&raw, &mut i, "--contrast")?;
                    let c: f32 = v
                        .parse()
                        .map_err(|_| format!("Invalid --contrast value {v:?}"))?;
                    out.contrast = Some(c.clamp(0.7, 1.5));
                }
                "--gamma" => {
                    let v = take_value(&raw, &mut i, "--gamma")?;
                    let g: f32 = v
                        .parse()
                        .map_err(|_| format!("Invalid --gamma value {v:?}"))?;
                    out.gamma = Some(g.clamp(0.7, 1.4));
                }
                "--sharpen" => {
                    let v = take_value(&raw, &mut i, "--sharpen")?;
                    let s: f32 = v
                        .parse()
                        .map_err(|_| format!("Invalid --sharpen value {v:?}"))?;
                    out.sharpen = Some(s.clamp(0.0, 1.0));
                }
                "--layout" => {
                    let v = take_value(&raw, &mut i, "--layout")?;
                    out.layout = Some(LayoutMode::parse(&v)?);
                }
                "--panel" => {
                    let v = take_value(&raw, &mut i, "--panel")?;
                    out.panel = InitialPanel::parse(&v)?;
                }
                "--search" => {
                    out.search_query = Some(take_value(&raw, &mut i, "--search")?);
                }
                "--password" => {
                    out.password = Some(take_value(&raw, &mut i, "--password")?);
                }
                "--pen" => out.ink = true,
                "--lang" | "--language" => {
                    let v = take_value(&raw, &mut i, arg)?;
                    out.language = Some(
                        crate::i18n::Lang::parse(&v)
                            .ok_or_else(|| format!("Invalid --lang {v:?}: expected zh or en"))?,
                    );
                }
                "--window" => {
                    let v = take_value(&raw, &mut i, "--window")?;
                    out.window_size = Some(parse_window_size(&v)?);
                }
                "--qa-screenshot" => {
                    let v = take_value(&raw, &mut i, "--qa-screenshot")?;
                    out.qa_screenshot = Some(PathBuf::from(v));
                }
                _ if arg.starts_with("--") => {
                    if let Some((flag, val)) = arg.split_once('=') {
                        let pair = vec![flag.to_string(), val.to_string()];
                        let sub = Self::parse_from(pair)?;
                        merge_single_flag(&mut out, sub, flag);
                    } else {
                        return Err(format!("Unknown option: {arg}. Run with --help for usage."));
                    }
                }
                _ => {
                    if out.pdf_path.is_none() {
                        out.pdf_path = Some(PathBuf::from(arg));
                    } else {
                        return Err(format!("Unexpected extra positional argument: {arg}"));
                    }
                }
            }
            i += 1;
        }

        if out.dual && out.layout.is_none() {
            out.layout = Some(LayoutMode::DualSpread);
        }

        Ok(out)
    }

    pub fn usage_text() -> &'static str {
        "\
页间 PDF (Yejian PDF) — Native Rust Retina/HiDPI Desktop Reader

USAGE:
    yejian-pdf [pdf_path] [OPTIONS]

OPTIONS:
    --sample                      Open built-in sample PDF
    --page <N>                    Open at 1-based page N
    --zoom <PCT>                  Zoom percentage (25..=500, e.g. 150)
    --bg <ID>                     Reading background (24 presets, 'none', or aliases: starfield -> starry_sky)
    --ink <ID>                    Paper-ink theme (15 presets, 'custom', or aliases: obsidian -> night)
    --custom-paper <#RRGGBB>      Custom paper hex color
    --custom-ink <#RRGGBB>        Custom ink hex color
    --preserve-images <bool>      Smart Image Preservation (true|false)
    --adaptive-diagram <bool>     Adaptive diagram margin blending (true|false)
    --contrast <0.7..1.5>         Contrast adjustment
    --gamma <0.7..1.4>            Gamma adjustment
    --sharpen <0.0..1.0>          Edge unsharp strength
    --dual                        Enable Dual-page Book Spread layout
    --cover-page                  Show page 1 solo as book cover in dual mode
    --layout <mode>               Layout: continuous | single | dual
    --panel <panel>               Initial panel: none | appearance | thumbnails | toc | bookmarks | search | toolkit | pet | flight | seat | sound | passport | flight-log | window-view
    --search <QUERY>              Run full-text search on open and highlight hits
    --ruler                       Enable Reading Focus Ruler
    --focus-timer                 Show Focus Timer & Session Stats HUD
    --focus-flight                Start a Focus Flight preview HUD on launch
    --password <PASS>             Password for encrypted PDF
    --lang <zh|en>                Interface language (简体中文 or English)
    --pen                         Start in handwriting mode
    --window <WxH>                Initial window size in logical pixels (e.g. 1440x900)
    --qa-screenshot <PATH>        Render settled Retina frame to PNG and exit cleanly
    -h, --help                    Print help
    -v, --version                 Print version"
    }
}

fn take_value(raw: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    if *idx + 1 >= raw.len() {
        return Err(format!("Option {flag} requires a value"));
    }
    *idx += 1;
    Ok(raw[*idx].clone())
}

fn parse_bool_token(s: &str) -> Result<bool, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(format!("Expected boolean (true/false), got {other:?}")),
    }
}

/// Parse window dimensions like `"1440x900"` or `"1440X900"`.
pub fn parse_window_size(raw: &str) -> Result<[f32; 2], String> {
    let normalized = raw.trim().to_ascii_lowercase();
    let (w_str, h_str) = normalized
        .split_once('x')
        .ok_or_else(|| format!("Invalid --window {raw:?}: expected WxH (e.g. 1440x900)"))?;
    let w: f32 = w_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid window width in {raw:?}"))?;
    let h: f32 = h_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid window height in {raw:?}"))?;
    if !(320.0..=7680.0).contains(&w) || !(240.0..=4320.0).contains(&h) {
        return Err(format!(
            "Window dimensions {w}x{h} out of valid range (320..=7680 x 240..=4320)"
        ));
    }
    Ok([w, h])
}

fn merge_single_flag(dst: &mut CliArgs, src: CliArgs, flag: &str) {
    match flag {
        "--page" => dst.page = src.page,
        "--zoom" => dst.zoom_pct = src.zoom_pct,
        "--bg" | "--background" => dst.background = src.background,
        "--ink" | "--paper-ink" => dst.paper_ink = src.paper_ink,
        "--custom-paper" => dst.custom_paper_color = src.custom_paper_color,
        "--custom-ink" => dst.custom_ink_color = src.custom_ink_color,
        "--preserve-images" => dst.preserve_images = src.preserve_images,
        "--adaptive-diagram" => dst.adaptive_diagram = src.adaptive_diagram,
        "--contrast" => dst.contrast = src.contrast,
        "--gamma" => dst.gamma = src.gamma,
        "--sharpen" => dst.sharpen = src.sharpen,
        "--dual" => dst.dual = src.dual,
        "--cover-page" => dst.cover_page = src.cover_page,
        "--layout" => dst.layout = src.layout,
        "--panel" => dst.panel = src.panel,
        "--search" => dst.search_query = src.search_query,
        "--ruler" => dst.ruler = src.ruler,
        "--password" => dst.password = src.password,
        "--window" => dst.window_size = src.window_size,
        "--lang" | "--language" => dst.language = src.language,
        "--qa-screenshot" => dst.qa_screenshot = src.qa_screenshot,
        _ => {}
    }
}

/// Normalize friendly CLI background aliases before calling `yejian_core::resolve_background`.
pub fn resolve_cli_background(input: &str) -> Result<Option<&'static BackgroundPreset>, String> {
    let trimmed = input.trim();
    let alias = match trimmed.to_ascii_lowercase().as_str() {
        "starfield" | "stars" | "starry" => "starry_sky",
        "dark" => "ink_night",
        "light" | "default" => "rice_paper",
        "paper" => "paper_grain",
        "wood" => "wood_desk",
        "rain" => "rain_window",
        "candle" => "candlelight",
        "blank" => "blank_space",
        _ => trimmed,
    };
    resolve_background(Some(alias)).map_err(|e| e.to_string())
}

/// Normalize friendly CLI paper-ink aliases before calling `yejian_core::resolve_paper_ink`.
pub fn resolve_cli_paper_ink(
    input: &str,
    custom_paper: Option<&str>,
    custom_ink: Option<&str>,
) -> Result<ResolvedPaperInk, String> {
    let trimmed = input.trim();
    let alias = match trimmed.to_ascii_lowercase().as_str() {
        "obsidian" | "dark" => "night",
        "sepia" => "parchment",
        "eyecare" | "warm" => "eye_care",
        "oled" | "black" => "pure_black",
        "gray" | "grey" => "grayscale",
        "midnight" => "ocean_night",
        "light" | "default" => "original",
        _ => trimmed,
    };
    resolve_paper_ink(Some(alias), custom_paper, custom_ink).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_qa_smoke_command_flags() {
        let cli = CliArgs::parse_from([
            "mcp/assets/sample-yejian.pdf",
            "--bg",
            "starfield",
            "--ink",
            "obsidian",
            "--preserve-images",
            "true",
            "--panel",
            "appearance",
            "--window",
            "1440x900",
            "--qa-screenshot",
            "/tmp/desktop-smoke.png",
        ])
        .expect("should parse smoke args");

        assert_eq!(
            cli.pdf_path,
            Some(PathBuf::from("mcp/assets/sample-yejian.pdf"))
        );
        assert_eq!(cli.background.as_deref(), Some("starfield"));
        assert_eq!(cli.paper_ink.as_deref(), Some("obsidian"));
        assert_eq!(cli.preserve_images, Some(true));
        assert_eq!(cli.panel, InitialPanel::Appearance);
        assert_eq!(cli.window_size, Some([1440.0, 900.0]));
        assert_eq!(
            cli.qa_screenshot,
            Some(PathBuf::from("/tmp/desktop-smoke.png"))
        );

        let bg = resolve_cli_background(cli.background.as_deref().unwrap())
            .expect("starfield alias resolves")
            .expect("not none");
        assert_eq!(bg.id, "starry_sky");

        let ink = resolve_cli_paper_ink(cli.paper_ink.as_deref().unwrap(), None, None)
            .expect("obsidian alias resolves");
        assert_eq!(ink.id, "night");
    }

    #[test]
    fn parses_dual_search_ruler_and_equals_syntax() {
        let cli = CliArgs::parse_from([
            "--sample",
            "--page=2",
            "--zoom=300%",
            "--dual",
            "--ruler",
            "--panel",
            "search",
            "--search",
            "Yejian",
            "--contrast",
            "1.25",
            "--gamma",
            "0.95",
            "--sharpen",
            "0.4",
        ])
        .expect("should parse extended args");

        assert!(cli.use_sample);
        assert_eq!(cli.page, Some(2));
        assert_eq!(cli.zoom_pct, Some(300.0));
        assert!(cli.dual);
        assert_eq!(cli.layout, Some(LayoutMode::DualSpread));
        assert!(cli.ruler);
        assert_eq!(cli.panel, InitialPanel::Search);
        assert_eq!(cli.search_query.as_deref(), Some("Yejian"));
        assert_eq!(cli.contrast, Some(1.25));
        assert_eq!(cli.gamma, Some(0.95));
        assert_eq!(cli.sharpen, Some(0.4));
    }

    #[test]
    fn rejects_invalid_page_and_window() {
        assert!(CliArgs::parse_from(["--page", "0"]).is_err());
        assert!(CliArgs::parse_from(["--window", "bad"]).is_err());
        assert!(CliArgs::parse_from(["--panel", "invalid_panel"]).is_err());
        assert!(CliArgs::parse_from(["--preserve-images", "maybe"]).is_err());
    }

    #[test]
    fn parses_focus_flight_flags() {
        let cli = CliArgs::parse_from(["--sample", "--panel", "flight", "--focus-flight"])
            .expect("should parse focus flight flags");
        assert_eq!(cli.panel, InitialPanel::Flight);
        assert!(cli.focus_flight);
    }
}

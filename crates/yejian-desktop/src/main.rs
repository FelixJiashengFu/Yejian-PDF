//! Entry point for **Yejian PDF (页间 PDF)** — Native Rust Retina/HiDPI Desktop PDF Reader.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod cache;
mod cli;
#[cfg(target_os = "macos")]
mod finder;
mod glass;
mod glass_ui;
mod icons;
mod ink;
mod panels;
mod pet;
mod print;
mod shared_ui;
mod sound;
mod state;
mod style;
mod viewport;
mod worker;

use std::sync::Arc;

use eframe::egui;
#[cfg(target_os = "linux")]
use egui_winit as _;
use yejian_core::YEJIAN_RUST_VERSION;

use crate::app::YejianDesktopApp;
use crate::cli::CliArgs;

/// Load the Yejian PDF brand mark for the native window/taskbar icon.
///
/// The same artwork is embedded as a Windows executable resource by
/// `build.rs` (so Explorer and the taskbar show it even before the window
/// opens); this is the runtime copy eframe needs for the live window icon.
fn load_app_icon() -> egui::IconData {
    let bytes = include_bytes!("../assets/icon.png");
    eframe::icon_data::from_png_bytes(bytes).expect("bundled assets/icon.png must decode")
}

fn main() -> eframe::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,yejian_desktop=info")),
        )
        .with_writer(std::io::stderr)
        .try_init();

    let cli = match CliArgs::parse_from(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("Error: {err}\n");
            eprintln!("{}", CliArgs::usage_text());
            std::process::exit(2);
        }
    };

    if cli.show_help {
        println!("{}", CliArgs::usage_text());
        return Ok(());
    }
    if cli.show_version {
        println!("yejian-pdf {YEJIAN_RUST_VERSION}");
        return Ok(());
    }

    let initial_size = cli.window_size.unwrap_or([1440.0, 900.0]);

    // Configure wgpu with max_texture_dimension_2d = 16384 (prevents default 8192 ceiling on Retina displays)
    let mut wgpu_setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    wgpu_setup.device_descriptor = Arc::new(|adapter| {
        let supported = adapter.limits().max_texture_dimension_2d;
        let base_limits = if adapter.get_info().backend == eframe::wgpu::Backend::Gl {
            eframe::wgpu::Limits::downlevel_webgl2_defaults()
        } else {
            eframe::wgpu::Limits::default()
        };
        eframe::wgpu::DeviceDescriptor {
            label: Some("yejian-desktop-wgpu-device"),
            required_limits: eframe::wgpu::Limits {
                max_texture_dimension_2d: supported.min(16_384),
                ..base_limits
            },
            ..Default::default()
        }
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("页间 PDF — Yejian PDF")
            .with_inner_size(initial_size)
            .with_min_inner_size([840.0, 560.0])
            .with_drag_and_drop(true)
            .with_icon(load_app_icon()),
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(wgpu_setup),
            ..Default::default()
        },
        ..Default::default()
    };

    #[cfg(target_os = "macos")]
    let finder = finder::Finder::install();

    eframe::run_native(
        "yejian_pdf_desktop",
        options,
        Box::new(move |cc| {
            Ok(Box::new(YejianDesktopApp::new(
                cc,
                cli,
                #[cfg(target_os = "macos")]
                finder,
            )))
        }),
    )
}

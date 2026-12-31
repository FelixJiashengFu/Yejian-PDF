//! 页间 PDF in the browser.
//!
//! The same Rust engine and Liquid Glass interface as the desktop reader, compiled to
//! WebAssembly so it runs in Safari on iPad (and any modern browser) with nothing to install.
//! PDFs are opened from the Files app or by drag and drop, rendered on the device by the
//! pure-Rust Hayro engine, and never uploaded anywhere.
//!
//! The interface modules are shared with `yejian-desktop` file for file.

#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

#[macro_use]
#[path = "../../yejian-desktop/src/i18n.rs"]
#[allow(dead_code)]
mod i18n;
#[path = "../../yejian-desktop/src/glass.rs"]
#[allow(dead_code)]
mod glass;
#[path = "../../yejian-desktop/src/glass_ui.rs"]
#[allow(dead_code)]
mod glass_ui;
#[path = "../../yejian-desktop/src/icons.rs"]
#[allow(dead_code)]
mod icons;
#[path = "../../yejian-desktop/src/ink.rs"]
#[allow(dead_code)]
mod ink;
#[path = "../../yejian-desktop/src/style.rs"]
#[allow(dead_code)]
mod style;
#[path = "../../yejian-desktop/src/panels/flight.rs"]
#[allow(dead_code)]
mod flight;
#[path = "../../yejian-desktop/src/panels/print.rs"]
#[allow(dead_code)]
mod print_ui;
#[path = "../../yejian-desktop/src/sound.rs"]
#[allow(dead_code)]
mod sound;
#[path = "../../yejian-desktop/src/shared_ui.rs"]
#[allow(dead_code)]
mod shared_ui;

mod a11y;
mod app;
mod idb;
mod layout;
mod platform;
#[path = "../../yejian-desktop/src/pet.rs"]
mod pet;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    let args = app::DevArgs::from_env();
    let size = args.window.unwrap_or([1180.0, 820.0]);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("页间 PDF — Web")
            .with_inner_size(size),
        ..Default::default()
    };
    eframe::run_native(
        "yejian-web",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::WebReaderApp::new(
                cc,
                args,
                a11y::A11yBridge::noop(),
            )))
        }),
    )
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Warn).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window()
            .and_then(|w| w.document())
            .expect("no document");
        let canvas = document
            .get_element_by_id("yejian_canvas")
            .expect("missing #yejian_canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("#yejian_canvas is not a canvas");
        let a11y_doc = document.clone();
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(move |cc| {
                    Ok(Box::new(app::WebReaderApp::new(
                        cc,
                        app::DevArgs::default(),
                        a11y::A11yBridge::new(a11y_doc),
                    )))
                }),
            )
            .await;
        if let Some(loading) = document.get_element_by_id("yejian_loading") {
            match result {
                Ok(()) => loading.remove(),
                Err(e) => {
                    let _ = loading.set_attribute("role", "alert");
                    let _ = loading.set_attribute("aria-live", "assertive");
                    loading.set_text_content(None);
                    if let (Ok(heading), Ok(detail)) = (
                        document.create_element("p"),
                        document.create_element("pre"),
                    ) {
                        heading.set_text_content(Some("页间 PDF 无法启动 · Could not start"));
                        detail.set_text_content(Some(&format!("{e:?}")));
                        let _ = loading.append_child(&heading);
                        let _ = loading.append_child(&detail);
                    } else {
                        loading.set_text_content(Some(&format!(
                            "页间 PDF 无法启动 · Could not start: {e:?}"
                        )));
                    }
                }
            }
        }
    });
}

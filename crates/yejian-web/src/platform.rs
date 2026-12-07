//! Getting PDF bytes into the reader: the system file picker and the bundled sample.
//!
//! In the browser both are asynchronous (a file `<input>` and `fetch`); the results land in an
//! [`Inbox`] that the app drains every frame.

use std::sync::{Arc, Mutex};

use eframe::egui;

/// A PDF that finished loading: file name and bytes, or a message for the user.
pub type Incoming = Result<(String, Vec<u8>), String>;

#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<Vec<Incoming>>>);

impl Inbox {
    pub fn push(&self, item: Incoming) {
        if let Ok(mut q) = self.0.lock() {
            q.push(item);
        }
    }

    pub fn drain(&self) -> Vec<Incoming> {
        self.0
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

/// File name of the sample book, served next to `index.html`.
pub const SAMPLE_FILE: &str = "nahan-luxun.pdf";

/// Show the system file picker (on iPad: the Files app, iCloud Drive, other apps' storage).
#[cfg(target_arch = "wasm32")]
pub fn pick_pdf(inbox: &Inbox, ctx: &egui::Context) {
    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let picked = rfd::AsyncFileDialog::new()
            .add_filter("PDF", &["pdf", "PDF"])
            .pick_file()
            .await;
        if let Some(file) = picked {
            let name = file.file_name();
            let bytes = file.read().await;
            inbox.push(Ok((name, bytes)));
            ctx.request_repaint();
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn pick_pdf(inbox: &Inbox, _ctx: &egui::Context) {
    inbox.push(Err(
        "The native development build opens files from the command line.".into(),
    ));
}

/// Download the bundled sample book.
#[cfg(target_arch = "wasm32")]
pub fn fetch_sample(inbox: &Inbox, ctx: &egui::Context) {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let result: Result<Vec<u8>, String> = async {
            let window = web_sys::window().ok_or("no window")?;
            let resp = JsFuture::from(window.fetch_with_str(SAMPLE_FILE))
                .await
                .map_err(|e| format!("{e:?}"))?;
            let resp: web_sys::Response = resp.dyn_into().map_err(|e| format!("{e:?}"))?;
            if !resp.ok() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?)
                .await
                .map_err(|e| format!("{e:?}"))?;
            Ok(js_sys::Uint8Array::new(&buf).to_vec())
        }
        .await;
        inbox.push(result.map(|bytes| (SAMPLE_FILE.to_string(), bytes)));
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_sample(inbox: &Inbox, _ctx: &egui::Context) {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../media/demo/nahan-luxun.pdf"
    );
    inbox.push(
        std::fs::read(path)
            .map(|b| (SAMPLE_FILE.to_string(), b))
            .map_err(|e| e.to_string()),
    );
}

/// Read a file the user dropped onto the page (desktop browsers; on iPad, dragging a PDF in
/// from another app in Split View works the same way). The bytes arrive in the inbox.
pub fn read_dropped(file: egui::DroppedFileHandle, inbox: &Inbox, ctx: &egui::Context) {
    let name = file
        .path()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".into());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        inbox.push(file.bytes().map(|b| (name, b)));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let inbox = inbox.clone();
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let read = file.bytes_async().await;
            inbox.push(read.map(|b| (name, b)));
            ctx.request_repaint();
        });
    }
}

/// Whether the contact touching the screen right now is a pen (Apple Pencil). Set by a
/// pointer-event listener in index.html.
#[cfg(target_arch = "wasm32")]
pub fn pencil_down() -> bool {
    web_sys::window()
        .and_then(|w| js_sys::Reflect::get(&w, &"__yejianPen".into()).ok())
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn pencil_down() -> bool {
    false
}

//! Getting file bytes into the reader: the system file picker and the bundled sample.
//!
//! In the browser both are asynchronous (a file `<input>` and `fetch`); the results land in an
//! [`Inbox`] that the app drains every frame.

use std::sync::{Arc, Mutex};

use eframe::egui;

/// Outcome of an asynchronous file load or file picker request.
pub enum Incoming {
    /// A file finished loading with its file name and raw bytes.
    Loaded { name: String, bytes: Vec<u8> },
    /// The user dismissed the file picker without choosing a file.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Cancelled,
    /// Loading or reading the file failed with a user-facing message.
    Error(String),
}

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
pub fn pick_file(inbox: &Inbox, ctx: &egui::Context) {
    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        // No filter: iPadOS greys out extensions that no installed app has registered.
        let picked = rfd::AsyncFileDialog::new().pick_file().await;
        match picked {
            Some(file) => {
                let name = file.file_name();
                let bytes = file.read().await;
                inbox.push(Incoming::Loaded { name, bytes });
            }
            None => {
                inbox.push(Incoming::Cancelled);
            }
        }
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn pick_file(inbox: &Inbox, _ctx: &egui::Context) {
    inbox.push(Incoming::Error(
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
        inbox.push(match result {
            Ok(bytes) => Incoming::Loaded {
                name: SAMPLE_FILE.to_string(),
                bytes,
            },
            Err(e) => Incoming::Error(e),
        });
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_sample(inbox: &Inbox, _ctx: &egui::Context) {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../media/demo/nahan-luxun.pdf"
    );
    inbox.push(match std::fs::read(path) {
        Ok(bytes) => Incoming::Loaded {
            name: SAMPLE_FILE.to_string(),
            bytes,
        },
        Err(e) => Incoming::Error(e.to_string()),
    });
}

/// Read a file the user dropped onto the page (desktop browsers; on iPad, dragging a PDF in
/// from another app in Split View works the same way). The bytes arrive in the inbox.
pub fn read_dropped(file: egui::DroppedFileHandle, inbox: &Inbox, ctx: &egui::Context) {
    let name = file
        .path()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document".into());
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        inbox.push(match file.bytes() {
            Ok(bytes) => Incoming::Loaded { name, bytes },
            Err(e) => Incoming::Error(e),
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        let inbox = inbox.clone();
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let read = file.bytes_async().await;
            inbox.push(match read {
                Ok(bytes) => Incoming::Loaded { name, bytes },
                Err(e) => Incoming::Error(e),
            });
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

/// BCP 47 language tag for `<html lang>`.
#[cfg(any(target_arch = "wasm32", test))]
pub const fn html_lang_tag(lang: crate::i18n::Lang) -> &'static str {
    match lang {
        crate::i18n::Lang::Zh => "zh-CN",
        crate::i18n::Lang::En => "en",
    }
}

/// Keep `<html lang>` in sync with the active interface language.
#[cfg(target_arch = "wasm32")]
pub fn sync_document_lang(lang: crate::i18n::Lang) {
    if let Some(root) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = root.set_attribute("lang", html_lang_tag(lang));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn sync_document_lang(_lang: crate::i18n::Lang) {}

/// Announce a polite status update to screen readers via `#yejian_a11y_status`.
#[cfg(target_arch = "wasm32")]
pub fn announce_status(msg: &str) {
    let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("yejian_a11y_status"))
    else {
        return;
    };
    // Clear first so repeated identical messages still trigger live-region announcements.
    if el.text_content().as_deref() == Some(msg) {
        el.set_text_content(Some(""));
    }
    el.set_text_content(Some(msg));
}

#[cfg(not(target_arch = "wasm32"))]
pub fn announce_status(_msg: &str) {}

// Share one download path for GLB mascots and handwriting backups. Blob copies
// the bytes synchronously before wasm-bindgen releases the borrowed slice.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export function download(filename, content, mime) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  setTimeout(() => {
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  }, 1000);
}
"#)]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(catch)]
    pub fn download(filename: &str, content: &[u8], mime: &str) -> Result<(), wasm_bindgen::JsValue>;
}

#[cfg(test)]
mod tests {
    use super::html_lang_tag;
    use crate::i18n::Lang;

    #[test]
    fn html_lang_tag_maps_languages() {
        assert_eq!(html_lang_tag(Lang::Zh), "zh-CN");
        assert_eq!(html_lang_tag(Lang::En), "en");
    }
}

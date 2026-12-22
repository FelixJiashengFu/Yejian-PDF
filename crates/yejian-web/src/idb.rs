//! Browser IndexedDB persistence and JSON backup import/export for Web handwriting strokes.
//!
//! Stores per-document stroke arrays in IndexedDB (`yejian_pdf_ink` / `strokes`), avoiding
//! `localStorage`'s ~5 MB quota. When IndexedDB is blocked (e.g., private browsing mode),
//! operations fail gracefully so the reader stays in-memory and prompts the user to export a
//! JSON backup.

use std::sync::{Arc, Mutex};

use eframe::egui;
use yejian_core::{
    DocumentNavState, InkBackupBundle, InkStroke, serialize_doc_nav, serialize_ink_strokes,
};

/// Asynchronous storage & backup events delivered back to `WebReaderApp` each frame.
pub enum InkStorageEvent {
    LoadedAll(Result<Vec<(String, Vec<InkStroke>)>, String>),
    SavedDoc {
        doc_key: String,
        result: Result<(), String>,
    },
    LoadedAllNav(Result<Vec<(String, DocumentNavState)>, String>),
    SavedNav {
        doc_key: String,
        result: Result<(), String>,
    },
    ImportedBackup(Result<InkBackupBundle, String>),
    ExportedBackup(Result<usize, String>),
}

#[derive(Clone, Default)]
pub struct InkStorageInbox(Arc<Mutex<Vec<InkStorageEvent>>>);

impl InkStorageInbox {
    pub fn push(&self, ev: InkStorageEvent) {
        if let Ok(mut q) = self.0.lock() {
            q.push(ev);
        }
    }

    pub fn drain(&self) -> Vec<InkStorageEvent> {
        self.0
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_impl {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(inline_js = r#"
const DB_VERSION = 1;
const STORE_NAME = "strokes";
const NAV_STORE_NAME = "doc_nav";
// Each store has a database of its own. Adding a store to the handwriting database would need
// a version upgrade, and a tab that still runs an older release blocks upgrades.
const DB_NAMES = { [STORE_NAME]: "yejian_pdf_ink", [NAV_STORE_NAME]: "yejian_pdf_nav" };

const openDbs = {};

function openDb(storeName) {
  if (openDbs[storeName]) {
    return openDbs[storeName];
  }
  const promise = new Promise((resolve, reject) => {
    if (typeof indexedDB === "undefined") {
      reject(new Error("IndexedDB is not available in this browser context"));
      return;
    }
    let req;
    try {
      req = indexedDB.open(DB_NAMES[storeName], DB_VERSION);
    } catch (err) {
      reject(err);
      return;
    }
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(storeName)) {
        db.createObjectStore(storeName);
      }
    };
    req.onsuccess = () => {
      const db = req.result;
      db.onclose = () => {
        if (openDbs[storeName] === promise) {
          delete openDbs[storeName];
        }
      };
      db.onversionchange = () => {
        if (openDbs[storeName] === promise) {
          delete openDbs[storeName];
        }
        try {
          db.close();
        } catch (_) {}
      };
      resolve(db);
    };
    req.onerror = () => reject(req.error || new Error("Failed to open IndexedDB"));
    req.onblocked = () => reject(new Error("IndexedDB open was blocked"));
  });
  openDbs[storeName] = promise;
  promise.catch(() => {
    if (openDbs[storeName] === promise) {
      delete openDbs[storeName];
    }
  });
  return promise;
}

function resetIfClosed(storeName, err) {
  if (err && err.name === "InvalidStateError") {
    delete openDbs[storeName];
  }
}

function loadStoreAll(storeName) {
  return openDb(storeName).then((db) => new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(storeName, "readonly");
      const store = tx.objectStore(storeName);
      const out = [];
      const cursorReq = store.openCursor();
      cursorReq.onsuccess = (ev) => {
        const cursor = ev.target.result;
        if (cursor) {
          out.push([String(cursor.key), String(cursor.value)]);
          cursor.continue();
        } else {
          resolve(JSON.stringify(out));
        }
      };
      cursorReq.onerror = () => reject(cursorReq.error || new Error("IndexedDB cursor failed"));
      tx.onabort = () => reject(tx.error || new Error("IndexedDB read aborted"));
    } catch (err) {
      resetIfClosed(storeName, err);
      reject(err);
    }
  }));
}

function putStoreKey(storeName, docKey, payloadJson) {
  return openDb(storeName).then((db) => new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(storeName, "readwrite");
      const store = tx.objectStore(storeName);
      store.put(payloadJson, docKey);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error || new Error("IndexedDB write failed"));
      tx.onabort = () => reject(tx.error || new Error("IndexedDB write aborted"));
    } catch (err) {
      resetIfClosed(storeName, err);
      reject(err);
    }
  }));
}

function deleteStoreKey(storeName, docKey) {
  return openDb(storeName).then((db) => new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(storeName, "readwrite");
      const store = tx.objectStore(storeName);
      store.delete(docKey);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error || new Error("IndexedDB delete failed"));
      tx.onabort = () => reject(tx.error || new Error("IndexedDB delete aborted"));
    } catch (err) {
      resetIfClosed(storeName, err);
      reject(err);
    }
  }));
}

export async function idb_load_all() {
  return await loadStoreAll(STORE_NAME);
}

export async function idb_put_doc(docKey, strokesJson) {
  return await putStoreKey(STORE_NAME, docKey, strokesJson);
}

export async function idb_delete_doc(docKey) {
  return await deleteStoreKey(STORE_NAME, docKey);
}

export async function idb_load_all_nav() {
  return await loadStoreAll(NAV_STORE_NAME);
}

export async function idb_put_nav(docKey, navJson) {
  return await putStoreKey(NAV_STORE_NAME, docKey, navJson);
}

export async function idb_delete_nav(docKey) {
  return await deleteStoreKey(NAV_STORE_NAME, docKey);
}

"#)]
    extern "C" {
        pub fn idb_load_all() -> js_sys::Promise;
        pub fn idb_put_doc(doc_key: &str, strokes_json: &str) -> js_sys::Promise;
        pub fn idb_delete_doc(doc_key: &str) -> js_sys::Promise;
        pub fn idb_load_all_nav() -> js_sys::Promise;
        pub fn idb_put_nav(doc_key: &str, nav_json: &str) -> js_sys::Promise;
        pub fn idb_delete_nav(doc_key: &str) -> js_sys::Promise;
    }
}

/// Load all persisted handwriting documents from IndexedDB.
#[cfg(target_arch = "wasm32")]
pub fn load_all(inbox: &InkStorageInbox, ctx: &egui::Context) {
    use wasm_bindgen_futures::JsFuture;

    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let res = async {
            let val = JsFuture::from(wasm_impl::idb_load_all())
                .await
                .map_err(|e| format!("{e:?}"))?;
            let raw = val
                .as_string()
                .ok_or_else(|| "Unexpected IndexedDB response".to_string())?;
            parse_idb_entries(&raw)
        }
        .await;
        inbox.push(InkStorageEvent::LoadedAll(res));
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_all(inbox: &InkStorageInbox, _ctx: &egui::Context) {
    inbox.push(InkStorageEvent::LoadedAll(Ok(Vec::new())));
}

/// Persist one document's strokes into IndexedDB (or delete the key if empty).
#[cfg(target_arch = "wasm32")]
pub fn save_doc(
    doc_key: &str,
    strokes: &[InkStroke],
    inbox: &InkStorageInbox,
    ctx: &egui::Context,
) {
    use wasm_bindgen_futures::JsFuture;

    let key = doc_key.to_string();
    let inbox = inbox.clone();
    let ctx = ctx.clone();
    let serialized = if strokes.is_empty() {
        Ok(None)
    } else {
        serialize_ink_strokes(strokes)
            .map(Some)
            .map_err(|e| e.to_string())
    };
    wasm_bindgen_futures::spawn_local(async move {
        let result = match serialized {
            Ok(Some(json)) => JsFuture::from(wasm_impl::idb_put_doc(&key, &json))
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}")),
            Ok(None) => JsFuture::from(wasm_impl::idb_delete_doc(&key))
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}")),
            Err(e) => Err(e),
        };
        inbox.push(InkStorageEvent::SavedDoc {
            doc_key: key,
            result,
        });
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_doc(
    doc_key: &str,
    strokes: &[InkStroke],
    inbox: &InkStorageInbox,
    _ctx: &egui::Context,
) {
    let result = if strokes.is_empty() {
        Ok(())
    } else {
        serialize_ink_strokes(strokes)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    inbox.push(InkStorageEvent::SavedDoc {
        doc_key: doc_key.to_string(),
        result,
    });
}

/// Load all persisted per-document navigation state (bookmarks + rotation) from IndexedDB.
#[cfg(target_arch = "wasm32")]
pub fn load_all_nav(inbox: &InkStorageInbox, ctx: &egui::Context) {
    use wasm_bindgen_futures::JsFuture;

    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let res = async {
            let val = JsFuture::from(wasm_impl::idb_load_all_nav())
                .await
                .map_err(|e| format!("{e:?}"))?;
            let raw = val
                .as_string()
                .ok_or_else(|| "Unexpected IndexedDB response".to_string())?;
            parse_idb_nav_entries(&raw)
        }
        .await;
        inbox.push(InkStorageEvent::LoadedAllNav(res));
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_all_nav(inbox: &InkStorageInbox, _ctx: &egui::Context) {
    inbox.push(InkStorageEvent::LoadedAllNav(Ok(Vec::new())));
}

/// Persist one document's bookmarks and rotation into IndexedDB (or delete if default/empty).
#[cfg(target_arch = "wasm32")]
pub fn save_doc_nav(
    doc_key: &str,
    nav: &DocumentNavState,
    inbox: &InkStorageInbox,
    ctx: &egui::Context,
) {
    use wasm_bindgen_futures::JsFuture;

    let key = doc_key.to_string();
    let inbox = inbox.clone();
    let ctx = ctx.clone();
    let serialized = if nav.is_empty() {
        Ok(None)
    } else {
        serialize_doc_nav(nav)
            .map(Some)
            .map_err(|e| e.to_string())
    };
    wasm_bindgen_futures::spawn_local(async move {
        let result = match serialized {
            Ok(Some(json)) => JsFuture::from(wasm_impl::idb_put_nav(&key, &json))
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}")),
            Ok(None) => JsFuture::from(wasm_impl::idb_delete_nav(&key))
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:?}")),
            Err(e) => Err(e),
        };
        inbox.push(InkStorageEvent::SavedNav {
            doc_key: key,
            result,
        });
        ctx.request_repaint();
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_doc_nav(
    doc_key: &str,
    nav: &DocumentNavState,
    inbox: &InkStorageInbox,
    _ctx: &egui::Context,
) {
    let result = if nav.is_empty() {
        Ok(())
    } else {
        serialize_doc_nav(nav)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    inbox.push(InkStorageEvent::SavedNav {
        doc_key: doc_key.to_string(),
        result,
    });
}

/// Export all handwriting strokes as a downloadable JSON backup file.
pub fn export_backup(bundle: &InkBackupBundle, inbox: &InkStorageInbox, ctx: &egui::Context) {
    let count = bundle.total_strokes();
    match bundle.to_json_pretty() {
        Ok(json) => {
            #[cfg(target_arch = "wasm32")]
            {
                let result = crate::platform::download(
                    "yejian-handwriting-backup.json",
                    json.as_bytes(),
                    "application/json;charset=utf-8",
                )
                .map(|()| count)
                .map_err(|e| format!("{e:?}"));
                inbox.push(InkStorageEvent::ExportedBackup(result));
                ctx.request_repaint();
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let _ = (json, ctx);
                inbox.push(InkStorageEvent::ExportedBackup(Ok(count)));
            }
        }
        Err(e) => {
            inbox.push(InkStorageEvent::ExportedBackup(Err(e.to_string())));
            ctx.request_repaint();
        }
    }
}

/// Open a file picker to import a previously exported handwriting JSON backup.
#[cfg(target_arch = "wasm32")]
pub fn import_backup(inbox: &InkStorageInbox, ctx: &egui::Context) {
    let inbox = inbox.clone();
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let picked = rfd::AsyncFileDialog::new()
            .add_filter("JSON", &["json", "JSON"])
            .pick_file()
            .await;
        if let Some(file) = picked {
            let bytes = file.read().await;
            let res = String::from_utf8(bytes)
                .map_err(|e| e.to_string())
                .and_then(|s| InkBackupBundle::from_json(&s).map_err(|e| e.to_string()));
            inbox.push(InkStorageEvent::ImportedBackup(res));
            ctx.request_repaint();
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
pub fn import_backup(inbox: &InkStorageInbox, _ctx: &egui::Context) {
    inbox.push(InkStorageEvent::ImportedBackup(Err(
        "Import backup via file picker is available in the browser build.".into(),
    )));
}

#[cfg(target_arch = "wasm32")]
fn parse_idb_entries(raw: &str) -> Result<Vec<(String, Vec<InkStroke>)>, String> {
    // `raw` is a JSON array of `[docKey, strokesJson]` pairs produced by `idb_load_all`.
    let parsed = js_sys::JSON::parse(raw).map_err(|e| format!("{e:?}"))?;
    let arr = js_sys::Array::from(&parsed);
    let mut out = Vec::with_capacity(arr.length() as usize);
    for item in arr.iter() {
        let pair = js_sys::Array::from(&item);
        if let (Some(k), Some(v)) = (pair.get(0).as_string(), pair.get(1).as_string())
            && let Ok(strokes) = yejian_core::deserialize_ink_strokes(&v)
        {
            out.push((k, strokes));
        }
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
fn parse_idb_nav_entries(raw: &str) -> Result<Vec<(String, DocumentNavState)>, String> {
    // `raw` is a JSON array of `[docKey, navJson]` pairs produced by `idb_load_all_nav`.
    let parsed = js_sys::JSON::parse(raw).map_err(|e| format!("{e:?}"))?;
    let arr = js_sys::Array::from(&parsed);
    let mut out = Vec::with_capacity(arr.length() as usize);
    for item in arr.iter() {
        let pair = js_sys::Array::from(&item);
        if let (Some(k), Some(v)) = (pair.get(0).as_string(), pair.get(1).as_string())
            && let Ok(nav) = yejian_core::deserialize_doc_nav(&v)
        {
            out.push((k, nav));
        }
    }
    Ok(out)
}

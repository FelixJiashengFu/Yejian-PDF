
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


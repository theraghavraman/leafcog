// Folioscope Capture: captures are kept in the extension's own IndexedDB (on this computer only)
// between the service worker that takes them and the preview page that shows and saves them.
const DB = 'folioscope-captures';

function open() {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => {
      req.result.createObjectStore('captures', { keyPath: 'id' });
      req.result.createObjectStore('blobs');
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function tx(stores, mode, fn) {
  const db = await open();
  return new Promise((resolve, reject) => {
    const t = db.transaction(stores, mode);
    let out;
    t.oncomplete = () => {
      db.close();
      resolve(out);
    };
    t.onerror = () => reject(t.error);
    out = fn(t);
  });
}

export async function putBlob(key, blob) {
  await tx(['blobs'], 'readwrite', (t) => t.objectStore('blobs').put(blob, key));
}

export function getBlob(key) {
  return new Promise(async (resolve, reject) => {
    const db = await open();
    const req = db.transaction('blobs').objectStore('blobs').get(key);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

export async function putCapture(record) {
  await tx(['captures'], 'readwrite', (t) => t.objectStore('captures').put(record));
}

export function getCapture(id) {
  return new Promise(async (resolve, reject) => {
    const db = await open();
    const req = db.transaction('captures').objectStore('captures').get(id);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

/** Remove a capture and its images (after it was saved, or when a newer one replaces it). */
export async function deleteCapture(record) {
  await tx(['captures', 'blobs'], 'readwrite', (t) => {
    t.objectStore('captures').delete(record.id);
    for (const s of record.sections || []) t.objectStore('blobs').delete(s.key);
    if (record.visibleKey) t.objectStore('blobs').delete(record.visibleKey);
  });
}

/** Keep only the newest `keep` captures. */
export async function prune(keep = 5) {
  const db = await open();
  const all = await new Promise((resolve) => {
    const req = db.transaction('captures').objectStore('captures').getAll();
    req.onsuccess = () => resolve(req.result || []);
  });
  db.close();
  all.sort((a, b) => b.createdAt - a.createdAt);
  for (const r of all.slice(keep)) await deleteCapture(r);
}

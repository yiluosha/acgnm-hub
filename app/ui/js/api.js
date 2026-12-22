// Bridge to the Rust core. Every module talks to the backend only through `call(method, args)`
// and to other modules only through the event bus.

const T = window.__TAURI__;
export const inTauri = !!(T && T.core);

export async function call(method, args = {}) {
  if (!inTauri) throw new Error('需要在 ACGNM Hub 桌面程式中執行');
  return T.core.invoke('api', { method, args });
}

export function listen(event, cb) {
  if (!inTauri) return () => {};
  let un = null;
  T.event.listen(event, (e) => cb(e.payload)).then((f) => (un = f));
  return () => un && un();
}

// Tiny event bus for module-to-module messages.
const handlers = new Map();
export const bus = {
  on(ev, fn) {
    if (!handlers.has(ev)) handlers.set(ev, new Set());
    handlers.get(ev).add(fn);
    return () => handlers.get(ev).delete(fn);
  },
  emit(ev, data) {
    (handlers.get(ev) || []).forEach((fn) => {
      try { fn(data); } catch (e) { console.error(e); }
    });
  },
};

/** Whether this action exists here. The tablet page (remote/) offers only part of them. */
export const can = () => true;

export const app = { info: null, settings: {} };

export async function loadInfo() {
  app.info = await call('app.info');
  app.settings = app.info.settings;
  return app.info;
}

export async function setSetting(key, value) {
  app.settings = await call('settings.set', { key, value });
  bus.emit('settings', app.settings);
  return app.settings;
}

export function coverUrl(cover) {
  if (!cover) return '';
  if (/^https?:|^data:/.test(cover)) return cover;
  return (app.info?.assetBase || 'acgnm://localhost/') + cover.split('/').map(encodeURIComponent).join('/');
}

/** A page of a comic, picture of a novel or illustration, in full size. `version` changes with the file. */
export const pageUrl = (mediaId, n, version) => coverUrl(`read/${mediaId}/page/${n}`) + (version ? `?v=${version}` : '');
export const thumbUrl = (uid, n = 0) => coverUrl(`thumb/${uid}/${n}`);

/** Reading position. (The tablet keeps it until the laptop has it.) */
export const saveReading = (mediaId, position, total, finished) => call('read.save', { mediaId, position, total, finished });

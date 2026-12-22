// Bridge for the tablet page: same interface as the desktop's js/api.js, but over HTTP to the laptop.

export const inTauri = false;
export const app = { info: null, settings: {} };

/** What the laptop lets a paired device do (crates/acgnm-share/src/remote.rs has the binding list). */
const ALLOWED = new Set(['home', 'search', 'works.list', 'works.get', 'tags.list', 'comments.list', 'creators.list', 'creators.get', 'player.context',
  'works.update', 'works.addTag', 'works.removeTag', 'watched.set', 'ratings.set', 'comments.add', 'comments.update', 'comments.delete',
  'read.open', 'read.chapter', 'read.search', 'read.save', 'read.prefs', 'read.pin', 'read.clearPins', 'bookmarks.toggle']);
export const can = (method) => ALLOWED.has(method);

export class Offline extends Error {}

let seq = null; // library version last seen, to notice changes made on the laptop

async function request(path, options = {}) {
  let r;
  try {
    r = await fetch(path, { credentials: 'same-origin', cache: 'no-store', ...options });
  } catch {
    setOnline(false);
    throw new Offline('連不到筆電。請確認筆電醒著、程式開著，而且在同一個 Wi-Fi。');
  }
  setOnline(true);
  if (r.status === 401) { bus.emit('unpaired'); throw new Error('這台裝置還沒配對'); }
  const data = await r.json().catch(() => null);
  if (!r.ok) throw new Error(data?.error || `筆電回應錯誤（${r.status}）`);
  return data;
}

export const getJson = (path) => request(path);
/** Is the laptop there? Gives up quickly: one that sleeps doesn't answer at all. */
export const ping = () => request('/api/rev', { signal: AbortSignal.timeout(5000) });
export const post = (path, body, extra = {}) =>
  request(path, { method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Acgnm': '1' }, body: JSON.stringify(body), ...extra });

export async function call(method, args = {}) {
  if (method === 'works.clearNew') args = { id: args.id };
  if (method === 'system.openUrl') { window.open(args.url, '_blank', 'noopener'); return null; }
  const r = await post('/api/call', { method, args });
  if (!READS.has(method)) getJson('/api/rev').then((v) => (seq = v)).catch(() => {});
  return r;
}
const READS = new Set(['home', 'search', 'works.list', 'works.get', 'tags.list', 'ratings.get', 'comments.list', 'timeline.marks', 'creators.list', 'creators.get', 'player.context', 'app.info', 'media.ticket', 'read.open', 'read.chapter', 'read.search']);

// Tiny event bus for module-to-module messages.
const handlers = new Map();
export const bus = {
  on(ev, fn) {
    if (!handlers.has(ev)) handlers.set(ev, new Set());
    handlers.get(ev).add(fn);
    return () => handlers.get(ev).delete(fn);
  },
  emit(ev, data) {
    (handlers.get(ev) || []).forEach((fn) => { try { fn(data); } catch (e) { console.error(e); } });
  },
};
/** Desktop events don't exist here; 'library-changed' comes from polling. */
export const listen = (event, cb) => bus.on('event:' + event, cb);

let online = true;
function setOnline(v) {
  if (v === online) return;
  online = v;
  bus.emit('online', v);
  if (v) flushProgress();
}
export const isOnline = () => online;

/** Ask now and then whether the laptop changed something. Runs only while the page is visible. */
export function startPolling(paused) {
  const poll = async () => {
    if (document.hidden || paused()) return;
    try {
      const v = await getJson('/api/rev');
      if (seq != null && v !== seq) bus.emit('event:library-changed');
      seq = v;
    } catch {}
  };
  let n = 0;
  setInterval(() => { if (!online || ++n % 4 === 0) poll(); }, 3000); // every 12 s, sooner while the laptop is away
  document.addEventListener('visibilitychange', () => { if (!document.hidden) poll(); });
  poll();
}

// ── settings: the laptop's, with this device's own choices on top ──
const LOCAL = 'acgnm.settings';
const local = () => { try { return JSON.parse(localStorage.getItem(LOCAL)) || {}; } catch { return {}; } };

export async function loadInfo() {
  app.info = await call('app.info');
  app.settings = { ...app.info.settings, 'touch.subSize': 100, ...local() };
  return app.info;
}
export async function setSetting(key, value) {
  localStorage.setItem(LOCAL, JSON.stringify({ ...local(), [key]: value }));
  app.settings = { ...app.settings, [key]: value };
  bus.emit('settings', app.settings);
  return app.settings;
}

export function coverUrl(cover) {
  if (!cover) return '';
  if (/^https?:|^data:/.test(cover)) return cover;
  return '/' + cover.split('/').map(encodeURIComponent).join('/');
}

/** A page of a comic, picture of a novel or illustration, in full size. `version` changes with the file. */
export const pageUrl = (mediaId, n, version) => coverUrl(`read/${mediaId}/page/${n}`) + (version ? `?v=${version}` : '');
export const thumbUrl = (uid, n = 0) => coverUrl(`thumb/${uid}/${n}`);

// ── progress: sent right away, kept here if the laptop can't be reached ──
const QUEUE = 'acgnm.progress';
const queue = () => { try { return JSON.parse(localStorage.getItem(QUEUE)) || {}; } catch { return {}; } };

export async function saveProgress(mediaId, position, duration, { leaving = false } = {}) {
  const q = queue();
  q[mediaId] = { position, duration, at: Date.now() };
  localStorage.setItem(QUEUE, JSON.stringify(q));
  await flushProgress(leaving);
}
export async function saveReading(mediaId, position, total, finished, { leaving = false } = {}) {
  const q = queue();
  q[mediaId] = { position, total, finished, at: Date.now() };
  localStorage.setItem(QUEUE, JSON.stringify(q));
  await flushProgress(leaving);
}
export async function flushProgress(leaving = false) {
  for (const [id, p] of Object.entries(queue())) {
    try {
      // `age`, not a time: the two devices' clocks needn't agree.
      const age = Math.max(0, Math.round((Date.now() - p.at) / 1000));
      await post('/api/call', p.total != null
        ? { method: 'read.save', args: { mediaId: +id, position: p.position, total: p.total, finished: p.finished, age } }
        : { method: 'progress.save', args: { mediaId: +id, position: p.position, duration: p.duration || null, age } }, { keepalive: leaving });
    } catch (e) {
      if (e instanceof Offline) return;
    }
    const q = queue();
    if (q[id]?.at === p.at) { delete q[id]; localStorage.setItem(QUEUE, JSON.stringify(q)); }
  }
}

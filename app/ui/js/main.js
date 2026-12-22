// App shell: titlebar, sidebar, module registry, global shortcuts and events.
import { h, clear, toast, toastErr } from './util.js';
import { call, listen, loadInfo, app, bus, inTauri } from './api.js';
import { icon } from './icons.js';
import { router } from './router.js';
import * as keys from './shortcuts.js';
import * as player from './modules/player.js';
import * as reader from './modules/reader/index.js';
import { renderHome } from './modules/home.js';
import { renderLibrary } from './modules/library.js';
import { renderWork } from './modules/work.js';
import { renderTracker, initTracker } from './modules/tracker.js';
import { renderCreators, renderCreator, renderTags } from './modules/people.js';
import { renderSettings } from './modules/settings.js';
import { openPalette, openUrlDialog, showHelp } from './modules/palette.js';
import { shareMark } from './modules/share.js';

// Modules register their routes here.
const MODULES = [
  { route: 'home', render: renderHome, nav: ['首頁', 'home'] },
  { route: 'library', render: renderLibrary, nav: ['作品庫', 'library'], params: { kind: null } },
  { route: 'library:anime', nav: ['動畫', 'anime'], alias: ['library', { kind: 'anime' }] },
  { route: 'library:movie', nav: ['電影', 'movie'], alias: ['library', { kind: 'movie' }] },
  { route: 'library:comic', nav: ['漫畫', 'comic'], alias: ['library', { kind: 'comic' }] },
  { route: 'library:novel', nav: ['小說', 'novel'], alias: ['library', { kind: 'novel' }] },
  { route: 'library:illustration', nav: ['插畫', 'image'], alias: ['library', { kind: 'illustration' }] },
  { route: 'tracker', render: renderTracker, nav: ['新集數', 'bell'], badge: true },
  { section: '整理' },
  { route: 'tags', render: renderTags, nav: ['Tags', 'tag'] },
  { route: 'creators', render: renderCreators, nav: ['創作者', 'user'] },
  { route: 'work', render: renderWork },
  { route: 'creator', render: renderCreator },
  { route: 'settings', render: renderSettings },
];

export function applyTheme() {
  const s = app.settings || {};
  document.documentElement.dataset.theme = s['ui.theme'] || 'dark';
  if (s['ui.accent']) document.documentElement.style.setProperty('--accent', s['ui.accent']);
}

function buildSidebar() {
  const nav = document.getElementById('sidebar');
  clear(nav);
  const items = [];
  for (const m of MODULES) {
    if (m.section) { nav.append(h('div.nav-section', m.section)); continue; }
    if (!m.nav) continue;
    const [label, ic] = m.nav;
    const badge = m.badge ? h('span.badge.new.hidden') : null;
    const btn = h('button.nav-item', {
      onclick: () => (m.alias ? router.go(m.alias[0], m.alias[1]) : router.go(m.route, m.params || {})),
      html: icon(ic) + `<span>${label}</span>`,
    }, badge);
    btn.dataset.route = m.route;
    if (badge) btn._badge = badge;
    items.push(btn);
    nav.append(btn);
  }
  nav.append(h('div.sidebar-foot',
    shareMark(),
    h('button.nav-item', { onclick: () => player.openFiles(), html: icon('file') + '<span>開啟檔案</span>' }),
    h('button.nav-item', { onclick: openUrlDialog, html: icon('link') + '<span>開啟網址</span>' }),
    h('button.nav-item', { 'data-route': 'settings', onclick: () => router.go('settings'), html: icon('settings') + '<span>設定</span>' })));
  bus.on('route', (r) => {
    const key = r.name === 'library' && r.params.kind ? `library:${r.params.kind}` : r.name;
    nav.querySelectorAll('.nav-item').forEach((b) => b.classList.toggle('active', b.dataset.route === key));
    document.getElementById('nav-back').style.visibility = router.canGoBack() ? 'visible' : 'hidden';
  });
  const refreshBadge = async () => {
    try {
      const items = await call('tracker.items', { status: 'new', limit: 99 });
      const b = nav.querySelector('[data-route="tracker"]')?._badge;
      if (b) { b.textContent = items.length; b.classList.toggle('hidden', !items.length); }
    } catch {}
  };
  document.addEventListener('badge-refresh', refreshBadge);
  bus.on('route', refreshBadge); // also after every router.refresh(), which follows each change to an item
}

function wireTitlebar() {
  const back = document.getElementById('nav-back');
  back.innerHTML = icon('back');
  back.onclick = () => router.back();
  document.querySelector('#search-trigger .st-icon').innerHTML = icon('search');
  document.getElementById('search-trigger').onclick = openPalette;
  const min = document.getElementById('win-min'), max = document.getElementById('win-max'), cls = document.getElementById('win-close');
  min.innerHTML = icon('win_min'); max.innerHTML = icon('win_max'); cls.innerHTML = icon('win_close');
  min.onclick = () => call('window.minimize');
  max.onclick = () => call('window.toggleMaximize');
  cls.onclick = () => call('window.close');
  document.getElementById('titlebar').addEventListener('dblclick', (e) => { if (e.target.hasAttribute('data-tauri-drag-region')) call('window.toggleMaximize'); });
}

function wireKeys() {
  keys.install();
  keys.on('global', 'palette', openPalette);
  keys.on('global', 'openFiles', () => player.openFiles());
  keys.on('global', 'openUrl', openUrlDialog);
  keys.on('global', 'help', showHelp);
  keys.on('global', 'navBack', () => (reader.isActive() ? reader.close() : player.isActive() ? player.close() : router.back()));
  keys.on('global', 'focusSearch', () => {
    if (player.isActive() || reader.isActive()) return;
    const s = document.getElementById('lib-search');
    if (s) s.focus(); else openPalette();
  });
  window.addEventListener('mouseup', (e) => { if (e.button !== 3) return; if (reader.isActive()) reader.close(); else if (!player.isActive()) router.back(); });
}

/** Something changed from a paired tablet: show it, unless the user is in the middle of something. */
function wireRemoteChanges() {
  let t = 0;
  listen('library-changed', () => {
    clearTimeout(t);
    t = setTimeout(() => {
      const busy = player.isActive() || reader.isActive() || document.querySelector('#overlay-root > *') || /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName);
      if (!busy && ['home', 'library', 'work', 'creator'].includes(router.current?.name)) router.refresh();
    }, 1500);
  });
}

function wireDrops() {
  if (!inTauri) return;
  // Files dropped onto the window, or passed by a second launch (file association).
  listen('tauri://drag-drop', (p) => { const paths = p?.paths || []; if (paths.length) player.openUri(paths[0]); });
  listen('open-files', (files) => files?.length && player.openUri(files[0]));
}

async function start() {
  window.addEventListener('unhandledrejection', (e) => toastErr(e.reason)); // a failed action must not look like nothing happened
  wireTitlebar();
  if (!inTauri) {
    document.getElementById('view').append(h('div.page', h('div.empty', h('h2', 'ACGNM Hub'), h('div', '請用桌面程式開啟。'))));
    return;
  }
  try { await loadInfo(); } catch (e) { toastErr(e); }
  applyTheme();
  bus.on('settings', applyTheme);
  for (const m of MODULES) if (m.render) router.register(m.route, m.render);
  buildSidebar();
  wireKeys();
  wireDrops();
  wireRemoteChanges();
  player.init();
  reader.init();
  initTracker();
  await router.go('home');
  // Launched by double-clicking a video file (file association).
  const files = app.info?.startupFiles || [];
  if (files.length) player.openUri(files[0]);
}

start();

// Tablet page: pairing screen, navigation, and the desktop's own pages (home, library, work, creators).
import { h, clear, toast, toastErr, confirmBox } from './util.js';
import { call, getJson, post, listen, loadInfo, app, bus, setSetting, startPolling, flushProgress, isOnline } from './api.js';
import { icon } from './icons.js';
import { router } from './router.js';
import * as keys from './shortcuts.js';
import * as player from './modules/player.js';
import * as reader from './modules/reader/index.js';
import { renderHome } from './modules/home.js';
import { renderLibrary } from './modules/library.js';
import { renderWork } from './modules/work.js';
import { renderCreators, renderCreator } from './modules/people.js';
import { openPalette } from './modules/palette.js';

const NAV = [
  ['首頁', 'home', 'home', {}],
  ['作品庫', 'library', 'library', { kind: null }],
  ['動畫', 'anime', 'library', { kind: 'anime' }],
  ['電影', 'movie', 'library', { kind: 'movie' }],
  ['漫畫', 'comic', 'library', { kind: 'comic' }],
  ['小說', 'novel', 'library', { kind: 'novel' }],
  ['插畫', 'image', 'library', { kind: 'illustration' }],
  ['創作者', 'user', 'creators', {}],
  ['設定', 'settings', 'settings', {}],
];

function applyTheme() {
  const s = app.settings;
  document.documentElement.dataset.theme = s['ui.theme'] || 'dark';
  if (s['ui.accent']) document.documentElement.style.setProperty('--accent', s['ui.accent']);
}

function buildNav() {
  const nav = clear(document.getElementById('sidebar'));
  for (const [label, ic, route, params] of NAV) {
    const b = h('button.nav-item', { onclick: () => router.go(route, params), html: icon(ic) + `<span>${label}</span>` });
    b.dataset.key = route + (params.kind || '');
    nav.append(b);
  }
  bus.on('route', (r) => {
    const key = r.name + (r.name === 'library' ? r.params.kind || '' : '');
    nav.querySelectorAll('.nav-item').forEach((b) => b.classList.toggle('active', b.dataset.key === key));
    document.getElementById('nav-back').style.visibility = router.canGoBack() ? 'visible' : 'hidden';
  });
}

/** Android's back gesture: closes whatever is on top, then goes back a page, and only then leaves. */
function wireBack() {
  const step = () => {
    if (document.querySelector('#overlay-root > *')) { document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' })); return true; }
    if (reader.isActive()) { reader.back(); return true; }
    if (player.isActive()) { player.back(); return true; }
    if (router.canGoBack()) { router.back(); return true; }
    return false;
  };
  history.replaceState({ base: true }, '');
  history.pushState({ guard: true }, '');
  window.addEventListener('popstate', () => { if (step()) history.pushState({ guard: true }, ''); else history.back(); });
  const back = document.getElementById('nav-back');
  back.innerHTML = icon('back');
  back.onclick = () => router.back();
}

async function renderSettings(page) {
  const s = app.settings;
  const row = (label, desc, control) => h('div.setting', h('div.lbl', h('div', label), desc ? h('div.d', desc) : null), control);
  const group = (title, ...rows) => h('div.setting-group', h('h2', title), h('div', rows));
  const toggle = (key) => { const i = h('input', { type: 'checkbox', checked: !!s[key], onchange: () => setSetting(key, i.checked) }); return h('label.switch', i, h('span')); };
  const seg = (key, opts) => { const el = h('div.seg', opts.map(([v, l]) => h('button' + (s[key] === v ? '.active' : ''), { onclick: (e) => { setSetting(key, v); [...el.children].forEach((b) => b.classList.toggle('active', b === e.target)); } }, l))); return el; };
  page.append(h('h1', { style: { marginBottom: '22px' } }, '這台裝置的設定'),
    group('播放',
      row('從上次的位置繼續', null, toggle('player.resume')),
      row('自動播放下一集', null, toggle('player.autoNext')),
      row('自動跳過片頭', '有 OP 章節，或在筆電上設定過片頭時間時。', toggle('player.autoSkipIntro')),
      row('字幕大小', null, seg('touch.subSize', [[80, '小'], [100, '中'], [125, '大'], [150, '特大']])),
      row('點兩下畫面', '左右兩側倒退、快進的秒數。', seg('player.seekLarge', [[5, '5'], [10, '10'], [30, '30']]))),
    group('閱讀',
      row('從上次的位置繼續', null, toggle('reader.resume')),
      row('看完後自動接下一卷', null, toggle('reader.autoNext')),
      row('漫畫版面', '每部作品也能在閱讀畫面裡另外設定。', seg('reader.comicMode', [['auto', '自動'], ['single', '單頁'], ['double', '雙頁'], ['scroll', '捲動']])),
      row('點左右兩側翻頁', null, toggle('reader.clickZones')),
      row('翻頁動畫', null, toggle('reader.animate'))),
    group('外觀', row('主題', null, seg('ui.theme', [['dark', '深色'], ['light', '淺色']]))),
    group('連線',
      row(`筆電：${app.info.computer}`, `這台裝置叫「${app.info.device}」。`, h('button.btn.sm.danger', { onclick: async () => {
        if (!(await confirmBox('解除配對？', '之後要在筆電上重新產生配對碼才能再連。', { danger: true, ok: '解除' }))) return;
        try { await call('unpair'); } catch (e) { toastErr(e); }
        location.reload();
      } }, '解除配對')),
      row('放到主畫面', '在 Chrome 右上角選單按「加到主畫面」，之後點圖示就能開。', h('span'))));
}

// ── pairing ──
const deviceName = () => {
  const ua = navigator.userAgent;
  const model = ua.match(/Android [^;)]*; ([^;)]+?)(?: Build|\))/)?.[1];
  const kind = /Android/.test(ua) ? (/Mobile/.test(ua) ? 'Android 手機' : 'Android 平板') : /iPad/.test(ua) ? 'iPad' : /iPhone/.test(ua) ? 'iPhone' : '瀏覽器';
  return model && model.length > 2 && model !== 'K' ? model : kind;
};

function pairScreen(computer, message) {
  document.body.classList.add('pairing');
  const inp = h('input.input.pair-input', { inputmode: 'numeric', autocomplete: 'off', placeholder: '000 000', maxlength: 7, 'aria-label': '配對碼' });
  const note = h('div.pair-note', message || '');
  const send = async (code) => {
    note.textContent = '配對中…';
    try {
      await post('/api/pair', { code, name: deviceName() });
      location.replace('/');
      if (location.pathname === '/') location.reload();
    } catch (e) { note.textContent = e.message; inp.value = ''; }
  };
  inp.oninput = () => {
    const d = inp.value.replace(/\D/g, '').slice(0, 6);
    inp.value = d.length > 3 ? d.slice(0, 3) + ' ' + d.slice(3) : d;
    if (d.length === 6) send(d);
  };
  clear(document.getElementById('view')).append(h('div.pair-screen',
    h('span.brand-dot'),
    h('h1', `連到「${computer || '筆電'}」`),
    h('p.text-2', '在筆電的 ACGNM Hub 開啟「設定 → 平板與區網分享 → 配對新裝置」，輸入畫面上的 6 位數。'),
    inp, note));
  return send;
}

async function start() {
  window.addEventListener('unhandledrejection', (e) => toastErr(e.reason)); // a failed action must not look like nothing happened
  // The one-time secret from the QR code; removed from the address right away.
  const secret = location.hash.match(/^#pair=([0-9a-f]+)$/)?.[1];
  if (secret) history.replaceState(null, '', '/');
  const state = document.getElementById('net-state');
  bus.on('online', (v) => { state.classList.toggle('hidden', v); if (v && router.current && !player.isActive() && !reader.isActive()) router.refresh(); });
  let hello;
  try { hello = await getJson('/api/hello'); } catch (e) {
    clear(document.getElementById('view')).append(h('div.pair-screen', h('h1', '連不到筆電'), h('p.text-2', e.message), h('button.btn.primary', { onclick: () => location.reload() }, '再試一次')));
    return;
  }
  if (!hello.paired) {
    const send = pairScreen(hello.computer);
    if (secret) send(secret);
    return;
  }
  try { await loadInfo(); } catch (e) { toastErr(e); return; }
  bus.on('unpaired', () => location.reload());
  applyTheme();
  bus.on('settings', applyTheme);
  document.querySelector('#search-trigger .st-icon').innerHTML = icon('search');
  document.getElementById('search-trigger').onclick = openPalette;
  router.register('home', renderHome);
  router.register('library', renderLibrary);
  router.register('work', renderWork);
  router.register('creators', renderCreators);
  router.register('creator', renderCreator);
  router.register('settings', renderSettings);
  buildNav();
  wireBack();
  keys.install();
  keys.on('global', 'palette', openPalette);
  keys.on('global', 'focusSearch', openPalette);
  player.init();
  reader.init();
  flushProgress();
  const busy = () => player.isActive() || reader.isActive() || document.querySelector('#overlay-root > *') || /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName);
  listen('library-changed', () => { if (!busy()) router.refresh(); });
  startPolling(() => player.isActive() || reader.isActive());
  await router.go('home');
}

start();
export { toast, isOnline };

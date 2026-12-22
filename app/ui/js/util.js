import { icon } from './icons.js';
import { coverUrl } from './api.js';

/** Hyperscript: h('div.a.b', {onclick, style, ...attrs}, ...children) */
export function h(tag, props, ...children) {
  if (props == null || typeof props !== 'object' || props instanceof Node || Array.isArray(props)) {
    children.unshift(props);
    props = {};
  }
  let id = null;
  const hashAt = tag.indexOf('#');
  if (hashAt >= 0) { id = tag.slice(hashAt + 1); tag = tag.slice(0, hashAt); }
  const [name, ...classes] = tag.split('.');
  const el = document.createElement(name || 'div');
  if (classes.length) el.className = classes.join(' ');
  if (id) el.id = id;
  for (const [k, v] of Object.entries(props)) {
    if (v == null || v === false) continue;
    if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2).toLowerCase(), v);
    else if (k === 'class') el.className += (el.className ? ' ' : '') + v;
    else if (k === 'style' && typeof v === 'object') Object.assign(el.style, v);
    else if (k === 'html') el.innerHTML = v;
    else if (k === 'value') el.value = v;
    else if (k === 'checked') el.checked = !!v;
    else if (k.startsWith('--')) el.style.setProperty(k, v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  append(el, children);
  return el;
}

function append(el, children) {
  for (const c of children.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
}

export const ico = (name, cls) => h('span', { class: 'ico', style: { display: 'inline-flex' }, html: icon(name, cls) }).firstChild;
export const $ = (sel, root = document) => root.querySelector(sel);
export function clear(el) { while (el.firstChild) el.firstChild.remove(); return el; }

export function fmtTime(sec) {
  if (sec == null || !isFinite(sec)) return '--:--';
  sec = Math.max(0, Math.floor(sec));
  const hh = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  const p = (n) => String(n).padStart(2, '0');
  return hh ? `${hh}:${p(m)}:${p(s)}` : `${p(m)}:${p(s)}`;
}
export const fmtNum = (n) => (n == null ? '' : Number.isInteger(n) ? String(n) : String(n));
export const fmtScore = (s) => (s == null ? '—' : s.toFixed(1));
export function scoreClass(s) {
  if (s == null) return '';
  return 'score-color-' + (s < 4 ? 0 : s < 6 ? 1 : s < 8 ? 2 : s < 9 ? 3 : 4);
}
export function relTime(ts) {
  if (!ts) return '';
  const d = Date.now() / 1000 - ts;
  if (d < 60) return '剛剛';
  if (d < 3600) return `${Math.floor(d / 60)} 分鐘前`;
  if (d < 86400) return `${Math.floor(d / 3600)} 小時前`;
  if (d < 86400 * 7) return `${Math.floor(d / 86400)} 天前`;
  const dt = new Date(ts * 1000);
  return `${dt.getFullYear()}/${dt.getMonth() + 1}/${dt.getDate()}`;
}

/** The number typed in a field, or null if it isn't one from min to max. Whole numbers unless `step` has decimals. */
export function readNumber(text, { min = -Infinity, max = Infinity, step = 1 } = {}) {
  if (!String(text).trim()) return null;
  const v = Number.isInteger(step) ? Math.round(+text) : Math.round(+text * 100) / 100;
  return v >= min && v <= max ? v : null;
}

export function debounce(fn, ms = 200) {
  let t;
  return (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); };
}

// Deterministic pleasant gradient for items without a cover.
export function phGradient(seed = '') {
  let x = 0;
  for (const c of seed) x = (x * 31 + c.codePointAt(0)) >>> 0;
  const h1 = x % 360, h2 = (h1 + 40 + (x >> 8) % 60) % 360;
  return `linear-gradient(150deg, hsl(${h1} 55% 42%), hsl(${h2} 60% 28%))`;
}

export const KIND = { anime: '動畫', movie: '電影', comic: '漫畫', novel: '小說', illustration: '插畫', game: '遊戲', other: '其他' };
export const STATUS = { none: '未設定', inbox: '待整理', plan: '想看', watching: '觀看中', completed: '看完', on_hold: '暫停', dropped: '棄坑' };
/** Works that open in the Reader instead of the player. */
export const isReading = (kind) => ['comic', 'novel', 'illustration'].includes(kind);
export const statusFor = (kind) => (isReading(kind) ? { ...STATUS, watching: '閱讀中' } : STATUS);
/** 集, 卷, 話… for one entry of a season. */
export const unitOf = (seasonKind) => ({ volume: '卷', chapter: '話', book: '本', art: '張' })[seasonKind] || '集';
/** How far something was watched or read. `format` as in media.format. */
export function placeText(format, position, duration) {
  if (!format) return fmtTime(position);
  if (format === 'text') return duration ? `${Math.round(((position + 1) / duration) * 100)}%` : '';
  return `第 ${Math.round(position) + 1} 頁`;
}
/** Worth showing as "continue": past the first seconds, or the first page. */
export const begun = (format, position) => position > (format ? 0 : 5);

export const REL = {
  sequel: '續作', prequel: '前作', side_story: '外傳', spin_off: '衍生作品', parent: '本篇', source: '原作', adaptation: '改編',
  alternative: '另一版本', same_universe: '同世界觀', summary: '總集篇', full_story: '完整版', other: '其他關聯',
};
export const ROLE = { original: '原作', artist: '作畫 / 繪師', director: '監督', studio: '製作公司', script: '腳本', music: '音樂', character_design: '角色設計', other: '其他' };
export const SEASON_KIND = { tv: 'TV', movie: '劇場版', ova: 'OVA', ona: 'ONA', special: '特別篇', volume: '單行本', chapter: '單話', book: '書', art: '圖' };

export function cover(work, extra = {}) {
  const url = coverUrl(work?.cover);
  if (url) return h('img', { src: url, loading: 'lazy', alt: '', onerror: (e) => e.target.replaceWith(ph(work)), ...extra });
  return ph(work);
}
function ph(work) {
  return h('div.ph', { '--ph': phGradient(work?.title || '') }, h('div', h('small', KIND[work?.kind] || ''), work?.title || ''));
}

/** Poster card used by grids. */
export function posterCard(w, { onClick, sub } = {}) {
  const prog = w.episodeCount ? Math.min(1, w.watchedCount / w.episodeCount) : 0;
  return h('div.poster', { tabindex: 0, onclick: onClick, onkeydown: (e) => e.key === 'Enter' && onClick?.() },
    h('div.art',
      cover(w),
      h('div.tl', w.doujin ? h('span.badge.doujin', '同人') : null, w.newCount ? h('span.badge.new', `NEW ${w.newCount}`) : null, w.missingCount ? h('span.badge.warn', { title: `${w.missingCount} 個項目的檔案已刪除` }, isReading(w.kind) ? '檔案已刪除' : `${w.missingCount} 集檔案已刪除`) : null),
      h('div.tr', w.score != null ? h('span.score-pill', { html: icon('star') + fmtScore(w.score) }) : null),
      prog > 0 && prog < 1 ? h('div.prog', h('i', { style: { width: prog * 100 + '%' } })) : null,
      h('div.hover-play', h('span', { html: icon(isReading(w.kind) ? 'book' : 'play') })),
    ),
    h('div.meta',
      h('div.title', w.title),
      h('div.sub', sub ?? [w.year, isReading(w.kind) && w.episodeCount > 1 ? `已讀 ${w.watchedCount}/${w.episodeCount}` : !isReading(w.kind) && w.kind !== 'movie' && w.episodeCount ? `${w.watchedCount}/${w.episodeCount} 集` : KIND[w.kind]].filter(Boolean).join(' · ')),
    ),
  );
}

// ── toast ──
/** `busy` adds a spinner; `timeout` 0 keeps it until the returned function is called. */
export function toast(msg, { error = false, action, timeout = 3600, busy = false } = {}) {
  const root = document.getElementById('toast-root');
  const el = h('div.toast' + (error ? '.err' : ''), busy ? h('span.spinner') : null, h('span', msg), action ? h('button.btn.sm', { onclick: () => { action.run(); close(); } }, action.label) : null);
  root.append(el);
  const close = () => { el.classList.add('out'); setTimeout(() => el.remove(), 220); };
  if (timeout) setTimeout(close, timeout);
  return close;
}
/** The user is in the middle of something that a page refresh would interrupt or wipe. */
export const inUse = () => ['player', 'reader'].some((id) => document.getElementById(id)?.hidden === false)
  || !!document.querySelector('#overlay-root > *') || /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement?.tagName);

export const toastErr = (e) => toast(String(e?.message || e), { error: true, timeout: 6000 });

// ── loading, working and error states ──
/** Run `fn` with `btn` disabled and a spinner over it (same size, so nothing moves). Errors are shown. */
export async function busy(btn, fn) {
  if (btn.disabled) return;
  btn.disabled = true;
  btn.classList.add('busy');
  try { return await fn(); } catch (e) { toastErr(e); } finally { btn.disabled = false; btn.classList.remove('busy'); }
}
/** Run `fn` with a message on screen if it takes a moment. Errors are shown; the result is undefined then. */
export async function working(msg, fn) {
  let done = null;
  const t = setTimeout(() => { done = toast(msg, { busy: true, timeout: 0 }); }, 300);
  try { return await fn(); } catch (e) { toastErr(e); } finally { clearTimeout(t); done?.(); }
}
export const loadError = (e, retry) => h('div.empty', h('h2', '載入失敗'), h('div', String(e?.message || e)), h('div.actions', h('button.btn', { onclick: retry }, '再試一次')));

// ── layers: open dialogs and menus, topmost last ──
const layers = [];
const dropLayer = (close) => { const i = layers.indexOf(close); if (i >= 0) layers.splice(i, 1); };
// One listener for all of them, so Escape closes only the topmost.
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || !layers.length) return;
  if (e.target.dataset?.ownEscape != null) return; // a field in the dialog that uses Escape itself
  e.stopPropagation();
  if (!e.repeat) layers.at(-1)();
}, true);

// ── modal ──
export function modal(build, { wide = false, onClose } = {}) {
  const root = document.getElementById('overlay-root');
  let closed = false;
  const close = (v) => {
    if (closed) return;
    closed = true;
    dropLayer(close);
    bd.remove();
    onClose?.(v);
  };
  const box = h('div.modal' + (wide ? '.wide' : ''));
  const bd = h('div.backdrop', { onmousedown: (e) => e.target === bd && close() }, box);
  append(box, [build(close)]);
  layers.push(close);
  root.append(bd);
  setTimeout(() => box.querySelector('input, textarea, select, button.primary')?.focus(), 30);
  return close;
}

export function confirmBox(title, text, { danger = false, ok = '確定' } = {}) {
  return new Promise((res) => {
    modal((close) => h('div',
      h('h2', title),
      text ? h('p.text-2', text) : null,
      h('div.foot', h('button.btn.ghost', { onclick: () => close(false) }, '取消'), h('button.btn' + (danger ? '.danger' : '.primary'), { onclick: () => close(true) }, ok)),
    ), { onClose: (v) => res(!!v) });
  });
}

export function promptBox(title, { value = '', placeholder = '', label = '', ok = '確定', multiline = false } = {}) {
  return new Promise((res) => {
    modal((close) => {
      const inp = multiline
        ? h('textarea.textarea', { value, placeholder, rows: 5, style: { width: '100%' } })
        : h('input.input', { value, placeholder, style: { width: '100%' }, onkeydown: (e) => e.key === 'Enter' && close(inp.value) });
      return h('div', h('h2', title), label ? h('div.muted', { style: { marginBottom: '8px' } }, label) : null, inp,
        h('div.foot', h('button.btn.ghost', { onclick: () => close(null) }, '取消'), h('button.btn.primary', { onclick: () => close(inp.value) }, ok)));
    }, { onClose: (v) => res(v ?? null) });
  });
}

// ── context menu ──
let openMenu = null;
export function menu(anchor, items) {
  openMenu?.();
  const root = document.getElementById('overlay-root');
  const el = h('div.menu');
  for (const it of items) {
    if (!it) continue;
    if (it === '-') { el.append(h('hr')); continue; }
    if (it.label && !it.run) { el.append(h('div.label', it.label)); continue; }
    el.append(h('button' + (it.danger ? '.danger' : '') + (it.checked ? '.checked' : ''), {
      onclick: () => { close(); it.run(); },
      html: (it.icon ? icon(it.icon) : '') + `<span>${escapeHtml(it.text)}</span>`,
    }));
  }
  root.append(el);
  const r = anchor instanceof MouseEvent ? { left: anchor.clientX, bottom: anchor.clientY, top: anchor.clientY, right: anchor.clientX } : anchor.getBoundingClientRect();
  const mw = el.offsetWidth, mh = el.offsetHeight;
  let x = r.left, y = r.bottom + 6;
  if (x + mw > innerWidth - 8) x = Math.max(8, (r.right ?? x) - mw);
  if (y + mh > innerHeight - 8) y = Math.max(8, r.top - mh - 6);
  el.style.left = x + 'px';
  el.style.top = y + 'px';
  const onDown = (e) => { if (!el.contains(e.target)) close(); };
  setTimeout(() => document.addEventListener('mousedown', onDown, true));
  layers.push(close);
  function close() {
    dropLayer(close);
    el.remove();
    document.removeEventListener('mousedown', onDown, true);
    openMenu = null;
  }
  openMenu = close;
  return close;
}

export function escapeHtml(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
}

export function rangeFill(input) {
  const min = +input.min || 0, max = +input.max || 100;
  input.style.setProperty('--fill', ((input.value - min) / (max - min)) * 100 + '%');
}

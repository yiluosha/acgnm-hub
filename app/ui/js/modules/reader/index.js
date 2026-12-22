// Reader: comics, novels and illustrations. This file is the frame around the page (bars, panel, settings,
// keys, saving); pages.js and novel.js are the two ways of showing a book. Used by the desktop and the tablet.
import { h, clear, toast, toastErr, menu, cover, fmtScore, debounce, KIND } from '../../util.js';
import { call, app, bus, can, setSetting, saveReading, thumbUrl, inTauri } from '../../api.js';
import { icon } from '../../icons.js';
import * as keys from '../../shortcuts.js';
import { rating, comments } from '../../components.js';
import { router } from '../../router.js';
import { pagesView } from './pages.js';
import { novelView } from './novel.js';

const R = { open: false, book: null, ctx: null, view: null, prefs: {}, pair: null, side: null, pop: null, work: null, token: 0, queue: null, pinned: false, finished: false };
let el = {};

export const isActive = () => R.open;
const btn = (name, tip, onclick, extra = '') => h('button.pbtn' + extra, { onclick, 'aria-label': tip, html: icon(name) + `<span class="tip">${tip}</span>` });

// ── options: what is set for this work, then the app's setting ──
const PER_WORK = { mode: 'comicMode', dir: 'comicDir', coverAlone: 'coverAlone', vertical: 'novelVertical', bilingual: 'bilingual' };
function opt(k) {
  if (k in PER_WORK) {
    if (R.prefs[k] != null) return R.prefs[k];
    if (k === 'dir' && R.kind === 'illustration') return 'ltr'; // a gallery, not a manga
    return app.settings['reader.' + PER_WORK[k]];
  }
  if (k === 'fit') return app.settings['reader.comicFit'] || 'page';
  return app.settings['reader.' + k];
}
async function setOpt(k, v, { reload = false } = {}) {
  try {
    if (k in PER_WORK && R.ctx.work) {
      R.prefs[k] = v;
      call('read.prefs', { workId: R.ctx.work.id, prefs: { [k]: v } }).catch(toastErr);
    } else await setSetting('reader.' + (PER_WORK[k] || (k === 'fit' ? 'comicFit' : k)), v);
  } catch (e) { toastErr(e); }
  R.view?.refresh(reload);
  drawSeek();
  if (R.pop) drawPop();
}

// ── opening ──
/** Let "next" and "previous" walk through these media (a grid of pictures) instead of volumes. */
export function setQueue(ids) { R.queue = ids?.length > 1 ? ids : null; }
const step = (d) => {
  if (R.queue) { const i = R.queue.indexOf(R.ctx.media.id); if (i >= 0) return R.queue[i + d] ?? null; }
  return (d > 0 ? R.ctx.nextMediaId : R.ctx.prevMediaId) ?? null;
};
const ahead = new Map(); // the next picture, fetched early
const fetchBook = (id) => {
  if (!ahead.has(id)) {
    const p = call('read.open', { mediaId: id });
    p.catch(() => {}).then(() => setTimeout(() => ahead.delete(id), 20000));
    ahead.set(id, p);
  }
  return ahead.get(id);
};

const openLink = (id, url) => (inTauri ? call('player.play', { mediaId: id }) : call('system.openUrl', { url })).catch(toastErr);
/** The next or previous volume. It may be a saved official page, which opens as it does from the work's page. */
let asked = 0;
async function openStep(id, auto = false) {
  const my = ++asked, book = R.token;
  const m = await call('player.context', { mediaId: id }).then((c) => c.media, () => null); // openBook says what is wrong
  if (my !== asked || book !== R.token) return;
  if (m?.source !== 'web') return openBook(id);
  if (auto) return void clear(el.card).append(endCard()); // a web page doesn't open by itself
  hideCard();
  openLink(id, m.uri);
}

export async function openBook(mediaId, { at, share, fromEnd = false } = {}) {
  const my = ++R.token;
  flush();
  if (!R.open) {
    R.open = true;
    document.body.classList.add('reading');
    el.root.hidden = false;
    if (R.queue && !R.queue.includes(mediaId)) R.queue = null;
  }
  el.root.classList.add('opening');
  let book;
  try { book = await fetchBook(mediaId); ahead.delete(mediaId); } catch (e) {
    if (my !== R.token) return;
    toastErr(e);
    el.root.classList.remove('opening');
    if (!R.view) close();
    return;
  }
  if (my !== R.token) return;
  el.root.classList.remove('opening');
  R.view?.destroy();
  closePop(); hideCard(); hideStart();
  const ctx = book.context;
  const samePlace = R.work && ctx.work?.id === R.work.work.id;
  Object.assign(R, { book, ctx, prefs: { ...(book.prefs || {}) }, work: samePlace ? R.work : null, finished: false, total: book.total, saved: null, bookmarks: book.bookmarks || [], marks: ctx.marks || [] });
  pickPair();
  if (share != null) at = Math.round(share * (book.total - 1));
  let start = at ?? (fromEnd ? book.total - 1 : app.settings['reader.resume'] !== false ? ctx.resumeAt : 0);
  start = Math.min(Math.max(0, start || 0), Math.max(0, book.total - 1));
  const host = {
    book, mediaId, opt, start, kind: ctx.work?.kind || (book.text ? 'novel' : ctx.media.format === 'image' ? 'illustration' : 'comic'),
    pair: () => R.pair, moved, atEnd, atStart, toggleBars, endCard: () => endCard(true), menu: pageMenu, fontSize, pinStep, redraw: drawSeek,
  };
  R.kind = host.kind;
  R.pos = start;
  R.view = book.text ? novelView(host) : pagesView(host);
  clear(el.view).append(R.view.el);
  el.root.dataset.kind = book.text ? 'text' : 'pages';
  drawBars();
  R.view.mount();
  R.view.el.focus?.({ preventScroll: true });
  drawSeek();
  wake(2600);
  if (at == null && !fromEnd && start > 0) offerStart(start);
  if (inTauri) call('window.setTitle', { title: [ctx.displayTitle, ctx.displaySubtitle].filter(Boolean).join(' · ') }).catch(() => {});
  if (ctx.work && !samePlace) call('works.get', { id: ctx.work.id }).then((w) => { if (my === R.token) { R.work = w; if (R.side) drawSide(); } }).catch(() => {});
  if (R.side) drawSide();
  if (R.queue || R.kind === 'illustration') { const n = step(1); if (n) fetchBook(n).then((b) => { if (b.pages) new Image().src = thumbUrl(b.context.media.uid, 0); }).catch(() => {}); }
}

/** The other language: the version whose language family differs from the one being read. */
function pickPair() {
  const fam = (l) => (l || '').split('-')[0];
  const others = (R.book.versions || []).filter((v) => v.id !== R.ctx.media.id);
  const mine = R.book.text?.lang || R.ctx.media.lang;
  R.pair = R.book.text ? others.find((v) => v.lang && fam(v.lang) !== fam(mine)) || others[0] || null : null;
}

export async function close() {
  if (!R.open) return;
  flush(true);
  R.token++;
  R.open = false;
  R.view?.destroy();
  R.view = null;
  R.queue = null;
  R.side = null;
  clear(el.view);
  closePop(); hideCard(); hideStart();
  el.root.querySelector('.pl-quick-comment')?.remove();
  el.root.classList.remove('side-open', 'opening');
  el.side.classList.remove('open');
  if (isFull()) await fullscreen(false);
  document.body.classList.remove('reading');
  el.root.hidden = true;
  if (inTauri) call('window.setTitle', { title: 'ACGNM Hub' }).catch(() => {});
  bus.emit('reader-closed', R.ctx);
  setTimeout(() => router.refresh(), 80); // after the position has arrived
}
/** Escape and Android's back gesture: the topmost thing first. */
export function back() {
  const q = el.root.querySelector('.pl-quick-comment');
  if (q) q.remove();
  else if (el.root.classList.contains('pin-mode')) pinMode(false);
  else if (R.pop) closePop();
  else if (R.side) toggleSide(R.side);
  else if (el.card.firstChild) hideCard();
  else if (inTauri && isFull()) fullscreen(false);
  else close();
}

// ── position ──
let saveTimer = 0;
function moved(position, { end }) {
  R.pos = position;
  if (end) R.finished = true;
  drawPos();
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => flush(), 700);
  if (!R.pinned && opt('autoHide') !== false && performance.now() > R.awakeUntil) hideBars();
}
function flush(leaving = false) {
  clearTimeout(saveTimer);
  if (!R.ctx || !R.view) return;
  const sig = `${R.ctx.media.id}|${R.pos}|${R.finished}`;
  if (sig === R.saved) return;
  R.saved = sig;
  saveReading(R.ctx.media.id, R.pos, R.total, R.finished, { leaving }).catch(() => { R.saved = null; });
}
function atStart() {
  const p = step(-1);
  if (R.queue && p) return openBook(p, { fromEnd: true });
  osd(p ? '這是第一頁（上一卷：Shift+P）' : '已經是最前面');
}
function atEnd() {
  const n = step(1);
  R.finished = true;
  flush();
  if (R.queue) return n ? openBook(n, { at: 0 }) : osd('最後一張了');
  if (el.card.firstChild) { if (n) openStep(n); return; }
  if (n && app.settings['reader.autoNext']) return openStep(n, true);
  clear(el.card).append(endCard());
}
const hideCard = () => clear(el.card);
const unit = () => (R.kind === 'illustration' ? '這組插畫' : R.ctx.displaySubtitle || (R.kind === 'novel' ? '這本' : '這一卷'));
function endCard(inline = false) {
  const next = R.queue ? null : R.ctx.nextMediaId;
  return h('div.rd-end' + (inline ? '.inline' : ''),
    h('div.k', '看完了'), h('div.t', unit()),
    h('div.muted', '這一卷的評分'), rating({ type: R.ctx.targetType, id: R.ctx.targetId, value: R.ctx.score, onChange: (v) => { R.ctx.score = v; } }),
    h('div.row.wrap', { style: { marginTop: '8px' } },
      next ? h('button.btn.primary', { onclick: () => openStep(next), html: icon('play') + '接著看下一個' }) : null,
      h('button.btn', { onclick: () => { hideCard(); toggleSide('comments', true); }, html: icon('comment') + '留言' }),
      h('button.btn', { onclick: close }, '回到作品頁')));
}
const hideStart = () => el.root.querySelector('.rd-resume')?.remove();
function offerStart(at) {
  const b = h('div.pl-resume.rd-resume', h('span', R.book.text ? `從 ${R.view.label(at)} 繼續` : `從第 ${at + 1} 頁繼續`), h('button.btn', { onclick: () => { b.remove(); R.view.goTo(0); } }, '從頭開始'));
  hideStart();
  el.root.append(b);
  setTimeout(() => b.remove(), 5000);
}

// ── bars ──
R.awakeUntil = 0;
let hideTimer = 0;
const fixed = () => opt('autoHide') === false;
function wake(ms = 1800) {
  el.root.classList.remove('idle');
  R.awakeUntil = performance.now() + ms;
  clearTimeout(hideTimer);
  if (!R.pinned && !fixed()) hideTimer = setTimeout(hideBars, ms);
}
function hideBars() {
  if (R.pop || R.dragging || fixed() || el.top.matches(':hover') || el.bottom.matches(':hover')) return;
  el.root.classList.add('idle');
}
function toggleBars() {
  if (R.pop) return closePop();
  if (el.card.firstChild) return hideCard();
  R.pinned = el.root.classList.contains('idle');
  if (R.pinned) wake(); else { R.awakeUntil = 0; el.root.classList.add('idle'); }
}

const isFull = () => (inTauri ? R.full : !!document.fullscreenElement);
async function fullscreen(on = !isFull()) {
  try {
    if (inTauri) R.full = await call('window.fullscreen', { on });
    else if (on) await el.root.requestFullscreen({ navigationUI: 'hide' });
    else await document.exitFullscreen();
  } catch (e) { toastErr(e); }
  el.full.innerHTML = icon(isFull() ? 'exitFullscreen' : 'fullscreen') + `<span class="tip">${isFull() ? '離開全螢幕' : '全螢幕'} (f)</span>`;
}

function build() {
  const root = document.getElementById('reader');
  el = { root, view: h('div.rd-view'), side: h('div.pl-side'), card: h('div.rd-card'), popBox: h('div'), banner: h('div.rd-banner', { hidden: true }) };
  el.title = h('div.t.ellipsis');
  el.sub = h('div.s.ellipsis');
  el.mark = btn('bookmark', '書籤 (b)', () => bookmark());
  el.full = btn('fullscreen', '全螢幕 (f)', () => fullscreen());
  el.lang = h('button.pbtn.text', { onclick: () => cycleBilingual() });
  el.top = h('div.pl-top',
    h('div.pl-drag', { 'data-tauri-drag-region': '' }),
    btn('back', '返回 (Esc)', close, '.down'),
    h('div.titles', el.title, el.sub),
    el.lang, el.mark,
    btn('comment', '評分與留言 (Shift+C)', () => toggleSide('comments')),
    el.listBtn = btn('list', '目錄 (e)', () => toggleSide('list')),
    btn('settings', '閱讀設定 (o)', () => togglePop()),
    el.full);
  el.prev = btn('prev', '上一卷 (Shift+P)', () => go(-1), '.up');
  el.next = btn('next', '下一卷 (Shift+N)', () => go(1), '.up');
  el.seek = h('div.seek', el.rail = h('div.rail', el.fill = h('div.fill'), el.decor = h('div')), el.knob = h('div.knob'), el.tip = h('div.hover-time'));
  el.num = h('div.pl-time');
  el.bottom = h('div.pl-bottom', h('div.rd-line', el.prev, el.seek, el.num, el.next));
  root.append(el.view, el.top, el.bottom, el.card, el.popBox, el.banner, el.side);
  wireSeek();
  // The bars come out when the mouse goes to the top or bottom edge, not at every move over the page.
  root.addEventListener('mousemove', (e) => {
    root.classList.remove('no-cursor');
    clearTimeout(R.cursorTimer);
    R.cursorTimer = setTimeout(() => root.classList.add('no-cursor'), 2200);
    if (e.pointerType !== 'touch' && !e.sourceCapabilities?.firesTouchEvents && (e.clientY < 64 || e.clientY > innerHeight - 76)) wake();
  });
  document.addEventListener('visibilitychange', () => { if (document.hidden && R.open) flush(true); });
  window.addEventListener('pagehide', () => R.open && flush(true));
  document.addEventListener('fullscreenchange', () => { if (R.open && !inTauri) el.full.innerHTML = icon(isFull() ? 'exitFullscreen' : 'fullscreen'); });
  bus.on('settings', () => R.open && el.root.classList.toggle('bars-fixed', fixed()));
}

const go = (d) => { const id = step(d); if (id) R.queue ? openBook(id) : openStep(id); else osd(d > 0 ? '沒有下一個了' : '沒有上一個了'); };
const LANG = { ja: '日', 'zh-Hant': '中', 'zh-Hans': '简', zh: '中', en: '英' };
const langName = (l) => ({ ja: '日文', 'zh-Hant': '繁體中文', 'zh-Hans': '簡體中文', zh: '中文', en: '英文' })[l] || '未標示';

function drawBars() {
  const c = R.ctx;
  el.root.classList.toggle('bars-fixed', fixed());
  el.title.textContent = c.displayTitle;
  el.sub.textContent = c.displaySubtitle || '';
  el.prev.disabled = !step(-1);
  el.next.disabled = !step(1);
  drawMark();
  drawLang();
}
function drawLang() {
  const has = R.pair || R.book.text?.mixed;
  el.lang.classList.toggle('hidden', !has);
  if (!has) return;
  const m = opt('bilingual') || 'side';
  const a = R.pair ? LANG[R.book.text.lang] || '主' : '原', b = R.pair ? LANG[R.pair.lang] || '譯' : '譯';
  el.lang.innerHTML = `<span class="${m === 'b' ? 'off' : ''}">${a}</span><span class="${m === 'a' ? 'off' : ''}">${b}</span><span class="tip">切換日中對照 (v)</span>`;
}
function drawMark() {
  const on = R.bookmarks.some((b) => b.position === markPlace());
  el.mark.innerHTML = icon(on ? 'bookmarkFill' : 'bookmark') + `<span class="tip">${on ? '移除書籤' : '加書籤'} (b)</span>`;
  el.mark.classList.toggle('active', on);
}
const markPlace = () => R.view?.position() ?? R.pos;

// ── slider ──
const frac = (p) => (R.total > 1 ? p / (R.total - 1) : 1);
function drawPos() {
  const f = frac(R.pos) * 100;
  el.fill.style.width = f + '%';
  el.knob.style[R.view?.rtl() ? 'right' : 'left'] = f + '%';
  el.knob.style[R.view?.rtl() ? 'left' : 'right'] = '';
  if (R.book.text) {
    const k = R.view.chapter?.() ?? 0, ch = R.book.text.chapters;
    el.num.textContent = R.view.label(R.pos);
    el.sub.textContent = [R.ctx.displaySubtitle, ch.length > 1 ? ch[k]?.title : ''].filter(Boolean).join(' · ');
    const cur = el.side.querySelector('.rd-toc .current');
    if (R.side === 'list' && cur && +cur.dataset.k !== k) { cur.classList.remove('current'); el.side.querySelector(`.rd-toc [data-k="${k}"]`)?.classList.add('current'); }
  } else el.num.textContent = `${R.view.label()} / ${R.total}`;
  drawMark();
}
function drawSeek() {
  if (!R.view) return;
  el.seek.classList.toggle('rtl', R.view.rtl());
  clear(el.decor);
  const edge = R.view.rtl() ? 'right' : 'left';
  const dot = (p, cls, title) => el.decor.append(h('div.' + cls, { style: { [edge]: frac(p) * 100 + '%' }, title }));
  R.bookmarks.forEach((b) => dot(b.position, 'bm', b.label || ''));
  if (opt('showMarks') !== false) R.marks.forEach((m) => dot(Math.min(R.total, m.startMs) - 1, 'mark', m.text));
  if (R.book.text) R.book.text.chapters.slice(1, 80).forEach((c) => dot(c.start, 'chap'));
  el.seek.classList.toggle('hidden', R.total < 2);
  drawPos();
}
function wireSeek() {
  const at = (e) => {
    const r = el.rail.getBoundingClientRect();
    let f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    if (R.view.rtl()) f = 1 - f;
    return Math.round(f * (R.total - 1));
  };
  const tip = (e, p) => {
    const r = el.seek.getBoundingClientRect();
    const mark = R.marks.find((m) => Math.abs(frac(m.startMs - 1) - frac(p)) < 0.008);
    const uid = R.ctx.media.uid;
    clear(el.tip).append(
      R.book.text ? h('span.chapter', R.book.text.chapters[R.view.chapterOf(p)]?.title || '') : h('img.rd-peek', { src: thumbUrl(uid, p), alt: '' }),
      h('span', R.book.text ? R.view.label(p) : `第 ${p + 1} 頁`), mark ? h('span.note', mark.text) : '');
    el.tip.style.left = Math.min(r.width - 70, Math.max(70, e.clientX - r.left)) + 'px';
  };
  el.seek.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    el.seek.setPointerCapture(e.pointerId);
    R.dragging = true;
    el.seek.classList.add('dragging');
    move(e);
  });
  const move = (e) => {
    const p = at(e);
    tip(e, p);
    if (!R.dragging) return;
    wake(4000);
    const f = frac(p) * 100;
    el.fill.style.width = f + '%';
    el.knob.style[R.view.rtl() ? 'right' : 'left'] = f + '%';
  };
  el.seek.addEventListener('pointermove', move);
  el.seek.addEventListener('pointerup', (e) => {
    if (!R.dragging) return;
    R.dragging = false;
    el.seek.classList.remove('dragging');
    R.view.goTo(at(e));
    wake();
  });
  el.seek.addEventListener('pointercancel', () => { R.dragging = false; el.seek.classList.remove('dragging'); drawPos(); });
}

function osd(text) {
  el.root.querySelector('.pl-osd')?.remove();
  const o = h('div.pl-osd', text);
  el.root.append(o);
  setTimeout(() => o.remove(), 1100);
}

// ── bookmarks and comments ──
async function bookmark(position = markPlace()) {
  const had = R.bookmarks.some((b) => b.position === position);
  try {
    R.bookmarks = await call('bookmarks.toggle', { mediaId: R.ctx.media.id, position, label: R.view.words?.(position) || '' });
    osd(had ? '書籤已移除' : '已加書籤');
    drawSeek();
    if (R.side === 'list') drawSide();
  } catch (e) { toastErr(e); }
}
const anchor = (p = markPlace()) => (R.book.text ? `@段${p + 1}` : `@p${p + 1}`);
async function reloadMarks() {
  try { R.marks = await call('timeline.marks', { mediaId: R.ctx.media.id }); drawSeek(); } catch {}
}
function quickComment(p = markPlace()) {
  const c = R.ctx; // the comment belongs to this book, even if another one opens before it is sent
  el.root.querySelector('.pl-quick-comment')?.remove();
  const ta = h('textarea.textarea', { value: anchor(p) + ' ', rows: 3 });
  const box = h('div.pl-quick-comment', ta, h('div.row', { style: { marginTop: '10px' } }, h('span.muted.grow', { style: { fontSize: '12px' } }, matchMedia('(hover:none)').matches ? '' : 'Ctrl+Enter 送出 · Esc 取消'),
    h('button.btn.sm.ghost', { onclick: () => box.remove() }, '取消'), h('button.btn.sm.primary', { onclick: () => send() }, '留言')));
  const send = async () => {
    if (ta.disabled || !ta.value.trim()) return;
    ta.disabled = true; // Enter pressed twice is still one comment
    try {
      await call('comments.add', { type: c.targetType, id: c.targetId, body: ta.value.trim() });
      box.remove();
      osd('已留言');
      reloadMarks();
      if (R.side === 'comments') drawSide();
    } catch (e) { ta.disabled = false; toastErr(e); }
  };
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); send(); }
    if (e.key === 'Escape') { e.stopPropagation(); box.remove(); }
  });
  el.root.append(box);
  ta.focus();
  ta.selectionStart = ta.selectionEnd = ta.value.length;
}
function pageMenu(e, p, side = 'a') {
  const w = R.ctx.work;
  menu(e, [
    side === 'a' ? { text: R.bookmarks.some((b) => b.position === p) ? '移除書籤' : '加書籤', icon: 'bookmark', run: () => bookmark(p) } : null,
    side === 'a' ? { text: R.book.text ? '在這一段留言' : '在這一頁留言', icon: 'comment', run: () => quickComment(p) } : null,
    R.pair ? { text: '修正日中對齊…', icon: 'link', run: () => pinMode(true) } : null,
    !R.book.text && w && can('works.pickCover') ? { text: '用這一頁當封面', icon: 'camera', run: async () => { try { await call('works.update', { id: w.id, patch: { cover: `thumb/${R.ctx.media.uid}/${p}` } }); osd('已設成封面'); } catch (er) { toastErr(er); } } } : null,
    '-',
    { text: '閱讀設定', icon: 'settings', run: () => togglePop(true) },
    can('system.reveal') && R.ctx.media.source === 'local' ? { text: '在資料夾中顯示', icon: 'folder', run: () => call('system.reveal', { path: R.ctx.media.uri }).catch(toastErr) } : null,
  ]);
}

// ── pairing paragraphs by hand ──
function pinMode(on) {
  el.root.classList.toggle('pin-mode', on);
  if (on && !['side', 'stack'].includes(R.view.el.dataset.bi)) { setOpt('bilingual', 'stack', { reload: true }).then(() => R.view.pinMode(true)); } else R.view.pinMode(on);
  el.banner.hidden = !on;
  if (on) pinStep({});
}
function pinStep(p) {
  if (!el.root.classList.contains('pin-mode')) return;
  const text = p == null ? '對好了，前後也重新對齊了。還有的話繼續點。' : p.a != null ? '再點對應的譯文' : p.b != null ? '再點對應的原文' : '點一段原文，再點它的譯文';
  clear(el.banner).append(h('span', text), h('button.btn.sm', { onclick: async () => {
    try { await call('read.clearPins', { mediaId: R.ctx.media.id, pairId: R.pair.id }); R.view.forget(); R.view.refresh(true); osd('已清除手動對齊'); } catch (e) { toastErr(e); }
  } }, '全部還原'), h('button.btn.sm.primary', { onclick: () => pinMode(false) }, '完成'));
}

// ── settings popover ──
const seg = (value, options, onpick) => h('div.seg', options.map(([v, l]) => h('button' + (value === v ? '.active' : ''), { onclick: () => onpick(v) }, l)));
const line = (label, control) => h('div.rd-opt', h('span', label), control);
const toggle = (k, label) => { const i = h('input', { type: 'checkbox', checked: !!opt(k), onchange: () => setOpt(k, i.checked) }); return h('label.rd-opt', h('span', label), h('span.switch', i, h('span'))); };
const stepper = (text, down, up) => h('div.nudge', h('button', { onclick: down, 'aria-label': '減少' }, '−'), h('b', text), h('button', { onclick: up, 'aria-label': '增加' }, '+'));
function fontSize(d) {
  const v = Math.min(44, Math.max(12, (opt('novelSize') || 18) + d));
  setOpt('novelSize', v);
  osd(`字級 ${v}`);
}
const num = (k, d, min, max, digits = 0) => setOpt(k, +Math.min(max, Math.max(min, (opt(k) || 0) + d)).toFixed(digits));

function togglePop(on = !R.pop) { if (!on) return closePop(); R.pop = 'settings'; drawPop(); wake(); }
function closePop() { R.pop = null; clear(el.popBox); if (R.view) wake(); }
function drawPop() {
  const scroll = el.popBox.firstChild?.scrollTop || 0;
  const pop = h('div.pl-pop.rd-pop');
  const add = (...c) => pop.append(...c.filter(Boolean));
  const perWork = R.ctx.work ? '（只記在這部作品）' : '';
  if (R.book.text) {
    if (R.pair || R.book.text.mixed) {
      add(h('h4', '日中對照' + perWork),
        seg(opt('bilingual') || 'side', [['side', '並排'], ['stack', '上下'], ['tap', '點了才顯示'], ['a', '只看原文'], ['b', '只看譯文']], (v) => setBilingual(v)),
        R.pair ? h('div.rd-opt', h('span', `${langName(R.book.text.lang)} → ${langName(R.pair.lang)}`), h('button.btn.sm', { onclick: swap }, '對調')) : null,
        R.pair ? h('div.rd-opt', h('span', '有段落對錯了？'), h('button.btn.sm', { onclick: () => { closePop(); pinMode(true); } }, '修正對齊')) : null, h('hr'));
    }
    add(h('h4', '文字'),
      line('字級', stepper(opt('novelSize'), () => num('novelSize', -1, 12, 44), () => num('novelSize', 1, 12, 44))),
      line('行距', stepper((opt('novelLine') || 1.9).toFixed(1), () => num('novelLine', -0.1, 1.2, 3, 1), () => num('novelLine', 0.1, 1.2, 3, 1))),
      line('欄寬', stepper(opt('novelWidth'), () => num('novelWidth', -60, 400, 1600), () => num('novelWidth', 60, 400, 1600))),
      line('字體', seg(opt('novelFont') || 'serif', [['serif', '明體'], ['sans', '黑體']], (v) => setOpt('novelFont', v))),
      h('div.rd-themes', [['app', '跟隨'], ['black', '全黑'], ['paper', '紙'], ['sepia', '米黃'], ['green', '護眼']].map(([v, l]) => h('button' + ((opt('novelTheme') || 'app') === v ? '.active' : ''), { 'data-t': v, onclick: () => setOpt('novelTheme', v) }, l))),
      toggle('novelRuby', '顯示振假名'), toggle('vertical', '直排'));
  } else {
    const m = opt('mode') || 'auto';
    add(h('h4', '版面' + perWork),
      seg(m, [['auto', '自動'], ['single', '單頁'], ['double', '雙頁'], ['scroll', '捲動']], (v) => setOpt('mode', v)),
      line('翻頁方向', seg(opt('dir') || 'rtl', [['rtl', '右到左'], ['ltr', '左到右']], (v) => setOpt('dir', v))),
      R.view.mode === 'double' ? toggle('coverAlone', '封面單獨一頁') : null,
      R.view.mode === 'double' ? h('div.rd-opt', h('span', '跨頁沒對上？'), h('button.btn.sm', { onclick: shift }, R.view.shifted ? '還原錯位' : '錯開一頁')) : null,
      h('hr'), h('h4', '顯示'),
      line('縮放', seg(opt('fit'), [['page', '整頁'], ['width', '滿寬'], ['height', '滿高'], ['original', '原寸']], (v) => setOpt('fit', v))),
      line('底色', seg(opt('background') || 'black', [['black', '黑'], ['gray', '灰'], ['white', '白']], (v) => setOpt('background', v))),
      R.view.mode === 'scroll' ? line('頁與頁的間距', stepper(opt('gap') || 0, () => num('gap', -4, 0, 80), () => num('gap', 4, 0, 80))) : null,
      toggle('wheelTurns', '滾輪翻頁'));
  }
  add(h('hr'), toggle('clickZones', R.book.text ? '點左右空白處翻頁' : '點左右兩側翻頁'), toggle('animate', '翻頁動畫'), toggle('autoHide', '自動隱藏工具列'));
  clear(el.popBox).append(pop);
  pop.scrollTop = scroll;
}
function setBilingual(v) {
  const need = (x) => x !== 'a';
  const reload = need(v) !== need(opt('bilingual') || 'side');
  setOpt('bilingual', v, { reload }).then(drawLang);
  drawLang();
}
function cycleBilingual() {
  if (!R.pair && !R.book.text?.mixed) return osd('這一卷只有一種語言');
  const order = ['side', 'stack', 'tap', 'a', 'b'];
  const v = order[(order.indexOf(opt('bilingual') || 'side') + 1) % order.length];
  setBilingual(v);
  osd({ side: '日中並排', stack: '日中上下對照', tap: '點一段看譯文', a: '只看原文', b: '只看譯文' }[v]);
}
/** Read the other version as the main one, at the same paragraph. */
function swap() {
  if (!R.pair) return;
  const p = R.view.pairPosition();
  openBook(R.pair.id, p != null ? { at: p } : { share: frac(R.pos) });
}
const shift = () => { if (R.view.mode !== 'double') return osd('雙頁模式才需要錯開'); osd(R.view.toggleShift() ? '跨頁錯開一頁' : '跨頁還原'); if (R.pop) drawPop(); };

// ── side panel ──
function toggleSide(name, on = R.side !== name) {
  R.side = on ? name : null;
  el.side.classList.toggle('open', on);
  el.root.classList.toggle('side-open', on);
  if (on) drawSide(); else R.view?.el.focus?.({ preventScroll: true });
}
function drawSide() {
  const tab = (n, label) => h('button.tab' + (R.side === n ? '.active' : ''), { onclick: () => { R.side = n; drawSide(); } }, label);
  const content = h('div.content');
  const lists = R.kind !== 'illustration' || R.total > 1;
  clear(el.side).append(h('div.tabs', lists ? tab('list', R.book.text ? '目錄' : '頁面') : null, R.ctx.work && R.kind !== 'illustration' ? tab('volumes', '卷與話') : null, tab('comments', '留言'), h('span.spacer'), btn('x', '關閉', () => toggleSide(R.side), '.down')), content);
  if (R.side === 'list') R.book.text ? toc(content) : grid(content);
  else if (R.side === 'volumes') volumes(content);
  else talk(content);
}
function bookmarkList(content) {
  if (!R.bookmarks.length) return;
  content.append(h('div.rd-sec', '書籤'), R.bookmarks.map((b) => h('div.rd-bm', { onclick: () => R.view.goTo(b.position, true) },
    h('span', { html: icon('bookmarkFill') }), h('span.grow.ellipsis', R.book.text ? b.label || R.view.label(b.position) : `第 ${b.position + 1} 頁`),
    h('button.icon-btn.sm', { title: '移除', html: icon('x'), onclick: (e) => { e.stopPropagation(); bookmark(b.position); } }))));
}
function toc(content) {
  const res = h('div');
  const list = h('div');
  let turn = 0;
  const search = debounce(async (q) => {
    const my = ++turn;
    clear(res);
    list.classList.toggle('hidden', !!q.trim());
    if (!q.trim()) return;
    try {
      // What is on the screen: the original, the translation or both.
      const mediaId = R.ctx.media.id, m = R.pair && !R.view.alone?.() ? opt('bilingual') || 'side' : 'a';
      const found = await Promise.all([
        m !== 'b' ? call('read.search', { mediaId, q }) : [],
        m !== 'a' ? call('read.search', { mediaId, q, pairId: R.pair.id }).catch((e) => { toastErr(e); return []; }) : []]);
      if (my !== turn) return;
      const hits = found.flat().sort((a, b) => a.block - b.block);
      res.append(h('div.rd-sec', hits.length ? `${hits.length}${found.some((x) => x.length >= 200) ? ' 以上' : ''} 處` : '找不到'));
      hits.forEach((x) => res.append(h('div.rd-hit', { onclick: () => R.view.goTo(x.block, true, x.pair) }, h('small', R.book.text.chapters[x.chapter]?.title || ''), x.text)));
    } catch (e) { toastErr(e); }
  }, 220);
  const inp = h('input.input#rd-search', { placeholder: '在這本裡搜尋', oninput: (e) => search(e.target.value) });
  inp.onkeydown = (e) => { if (e.key === 'Escape') { e.stopPropagation(); inp.blur(); } if (e.key === 'Enter') res.querySelector('.rd-hit')?.click(); };
  content.append(inp, res, list);
  bookmarkList(list);
  const cur = R.view.chapter();
  list.append(h('div.rd-sec', '章節'), h('div.rd-toc', R.book.text.chapters.map((c, k) => { const b = h('button' + (k === cur ? '.current' : ''), { style: { paddingLeft: 10 + (c.level || 0) * 14 + 'px' }, onclick: () => R.view.openChapter(k) }, c.title || `第 ${k + 1} 部分`); b.dataset.k = k; return b; })));
  setTimeout(() => list.querySelector('.current')?.scrollIntoView({ block: 'center' }), 30);
}
function grid(content) {
  bookmarkList(content);
  const uid = R.ctx.media.uid;
  const now = R.view.position();
  content.append(h('div.rd-grid', Array.from({ length: R.total }, (_, i) => h('button' + (i === now ? '.current' : ''), { onclick: (e) => { R.view.goTo(i); content.querySelector('.rd-grid .current')?.classList.remove('current'); e.currentTarget.classList.add('current'); } }, h('img', { src: thumbUrl(uid, i), loading: 'lazy', alt: '' }), h('span', i + 1)))));
  setTimeout(() => content.querySelector('.current')?.scrollIntoView({ block: 'center' }), 30);
}
function volumes(content) {
  if (!R.work) return void content.append(h('div.muted', { style: { padding: '10px' } }, '載入中…'));
  for (const s of R.work.seasons) {
    if (!s.episodes.length) continue;
    content.append(h('div.rd-sec', s.season.title || { volume: '單行本', chapter: '單話', book: '書' }[s.season.kind] || ''));
    for (const e of s.episodes) {
      const m = e.media.find((x) => x.source === 'local' && !x.missing);
      const cur = e.media.some((x) => x.id === R.ctx.media.id);
      const p = e.progress;
      const u = { volume: '卷', chapter: '話' }[s.season.kind];
      content.append(h('div.ep' + (p?.finished ? '.watched' : '') + (cur ? '.current' : '') + (m ? '' : '.missing'), { onclick: () => m && !cur && openBook(m.id) },
        h('div.no', e.number ?? '•'),
        h('div', h('div.t.ellipsis', e.title || (e.number != null && u ? `第 ${e.number} ${u}` : e.media[0]?.title || '')), p && !p.finished && p.duration ? h('div.pbar', h('i', { style: { width: (p.position / p.duration) * 100 + '%' } })) : null),
        e.score != null ? h('div.right.num', fmtScore(e.score)) : null));
    }
  }
  setTimeout(() => content.querySelector('.current')?.scrollIntoView({ block: 'center' }), 30);
}
function talk(content) {
  const c = R.ctx, w = c.work;
  content.append(h('div.rate-box', h('div.muted', { style: { fontSize: '12px', marginBottom: '6px' } }, R.kind === 'illustration' ? '這張的評分' : '這一卷的評分'),
    rating({ type: c.targetType, id: c.targetId, value: c.score, onChange: (v) => { c.score = v; } })));
  if (R.book.links?.length) content.append(h('div.row.wrap', { style: { marginBottom: '14px' } }, R.book.links.map((l) => h('button.btn.sm', { onclick: () => openLink(l.id, l.url), html: icon('globe') + l.site }))));
  const scopes = [{ type: c.targetType, id: c.targetId, label: R.kind === 'illustration' ? '這張' : '這一卷' }];
  if (w && R.kind !== 'illustration') scopes.push({ type: 'work', id: w.id, label: '整部作品', children: true });
  content.append(comments({ type: c.targetType, id: c.targetId, scopes, compact: true,
    getAnchor: () => anchor(), anchorLabel: R.book.text ? '@ 這一段' : '@ 這一頁',
    placeholder: R.book.text ? '寫點什麼…（@段120 標記段落）' : '寫點什麼…（@p12 或 @p12-14 標記頁數）',
    onSeek: (v, cm) => { if (cm.targetType === 'episode' && c.episode && cm.targetId !== c.episode.id) return toast('這則留言屬於另一卷'); R.view.goTo(v - 1, true); },
    onChange: reloadMarks }));
}

// ── keys ──
function wireKeys() {
  const K = (id, fn) => keys.on('reader', id, fn);
  const v = () => R.view;
  const act = (fn) => (combo, e) => { if (v()) fn(combo, e); };
  K('readFwd', act((c, e) => (e?.shiftKey && c === ' ' ? v().backward() : v().forward())));
  K('readBack', act(() => (el.card.firstChild ? hideCard() : v().backward())));
  K('readDown', act(() => v().down(1)));
  K('readUp', act(() => v().down(-1)));
  K('readLeft', act(() => v().side(-1)));
  K('readRight', act(() => v().side(1)));
  K('readStart', act(() => v().jump(-1)));
  K('readEnd', act(() => v().jump(1)));
  K('readNextVol', () => go(1));
  K('readPrevVol', () => go(-1));
  K('readMode', act(() => {
    if (R.book.text) return osd('小說用 v 切換日中對照');
    const order = ['single', 'double', 'scroll'];
    const next = order[(order.indexOf(v().mode) + 1) % 3];
    setOpt('mode', next);
    osd({ single: '單頁', double: '雙頁', scroll: '捲動' }[next]);
  }));
  K('readDir', act(() => {
    if (R.book.text) { const on = !opt('vertical'); setOpt('vertical', on); return osd(on ? '直排' : '橫排'); }
    const d = opt('dir') === 'ltr' ? 'rtl' : 'ltr';
    setOpt('dir', d);
    osd(d === 'rtl' ? '右到左' : '左到右');
  }));
  K('readShift', act(() => (R.book.text ? null : shift())));
  K('readFit', act(() => {
    if (R.book.text) return;
    const order = ['page', 'width', 'height', 'original'], f = order[(order.indexOf(opt('fit')) + 1) % 4];
    setOpt('fit', f);
    osd({ page: '整頁', width: '滿寬', height: '滿高', original: '原寸' }[f]);
  }));
  const zoom = (d) => act(() => (R.book.text ? (d === 0 ? setOpt('novelSize', 18) : fontSize(d)) : osd(v().zoom(d))));
  K('readZoomIn', zoom(1));
  K('readZoomOut', zoom(-1));
  K('readZoomReset', zoom(0));
  K('readMark', act(() => bookmark()));
  K('readComment', act(() => quickComment()));
  K('readList', act(() => toggleSide('list')));
  K('readVolumes', act(() => (R.ctx.work ? toggleSide('volumes') : null)));
  K('readComments', act(() => toggleSide('comments')));
  K('readSearch', act(() => { if (!R.book.text) return gotoPage(); toggleSide('list', true); setTimeout(() => document.getElementById('rd-search')?.focus(), 60); }));
  K('readGoto', act(() => gotoPage()));
  K('readBilingual', act(() => (R.book.text ? cycleBilingual() : null)));
  K('readRuby', act(() => { if (!R.book.text) return; const on = !opt('novelRuby'); setOpt('novelRuby', on); osd(on ? '顯示振假名' : '隱藏振假名'); }));
  K('readSettings', () => togglePop());
  K('readBars', () => toggleBars());
  K('readFull', () => fullscreen());
  K('readExit', () => back());
}
function gotoPage() {
  if (R.book.text) return toggleSide('list', true);
  el.root.querySelector('.pl-quick-comment')?.remove();
  const inp = h('input.input', { type: 'number', min: 1, max: R.total, value: R.view.position() + 1, style: { width: '120px' } });
  const box = h('div.pl-quick-comment.goto', h('span', '跳到第'), inp, h('span', `/ ${R.total} 頁`));
  const go = () => { box.remove(); if (inp.value) R.view.goTo(+inp.value - 1); };
  inp.addEventListener('keydown', (e) => { if (e.key === 'Enter') go(); if (e.key === 'Escape') { e.stopPropagation(); box.remove(); } });
  inp.addEventListener('blur', () => setTimeout(() => box.remove(), 150));
  el.root.append(box);
  inp.focus();
  inp.select();
}

export function init() {
  build();
  wireKeys();
  keys.setReaderActive(isActive);
}

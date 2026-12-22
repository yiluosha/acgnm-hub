// Player module: the overlay UI on top of the embedded mpv video.
import { h, clear, fmtTime, toast, toastErr, menu, rangeFill, cover, phGradient, fmtScore } from '../util.js';
import { call, listen, bus, app } from '../api.js';
import { icon } from '../icons.js';
import * as keys from '../shortcuts.js';
import { rating, comments, commentBody, fmtClock } from '../components.js';
import { router } from '../router.js';
import { openBook } from './reader/index.js';
import { introChapter, outroChapter, fmtSpeed } from '../playback.js';

const S = {
  visible: false,
  ctx: null,
  props: {},
  pos: 0, posAt: 0,
  embedded: true,
  fullscreen: false,
  dragging: false,
  side: null, // 'episodes' | 'comments'
  pop: null,
  idleTimer: 0,
  nextTimer: 0,
  work: null,
  skipShownFor: null,
  askedAt: 0, loadedAt: -1, // when this file was asked for, and when mpv last finished opening one
  exited: false, // mpv is gone (window closed, crash); play starts it again
  subPos: null, subPosSet: null, // the user's sub-pos, and the one in effect
};
let el = {};

const ic = (n) => icon(n);
function pbtn(name, tip, onclick, extra = '') {
  return h('button.pbtn' + extra, { onclick, html: ic(name) + `<span class="tip">${tip}</span>` });
}

export function isActive() { return S.visible; }

export const playMedia = (mediaId, start) => open('player.play', { mediaId, start }, start);
export const openUri = (uri) => open('player.open', { uri });
export const openFiles = () => open('player.openFiles');
export const openPaths = (paths) => paths.length && open('player.openPaths', { paths });

async function open(method, args, start) {
  const askedAt = performance.now();
  try { const r = await call(method, args); if (r) handleResult(r, start, askedAt); } catch (e) { toastErr(e); }
}

function handleResult(r, start, askedAt) {
  if (r.read) {
    if (S.visible) close();
    openBook(r.mediaId, { at: start });
    return;
  }
  if (r.external && (r.web || r.context?.media.source === 'web')) {
    toast('已開啟官方頁面。登入一次後會記住。');
    return;
  }
  if (r.external) {
    toast('已在官方網頁視窗開啟（巴哈姆特動畫瘋需在官方頁面觀看）。看完可在作品頁標記看過。');
    return;
  }
  S.askedAt = askedAt;
  show(r.context, start);
}
/** mpv has opened the file on screen, so positions and chapters are its own. */
const loaded = () => S.loadedAt >= S.askedAt;

function show(ctx, start) {
  hideNextCard();
  S.ctx = ctx;
  S.exited = false;
  S.pos = start ?? ctx.resumeAt ?? 0;
  S.posAt = performance.now();
  S.props['eof-reached'] = false;
  resetSkip();
  S.work = null;
  if (!S.visible) {
    S.visible = true;
    document.body.classList.add('playing');
    el.root.hidden = false;
  }
  el.root.classList.toggle('external-video', !S.embedded);
  renderStatic();
  if (start == null && ctx.resumeAt > 5) showResume(ctx.resumeAt);
  else hideResume();
  call('window.setTitle', { title: `${ctx.displayTitle}${ctx.displaySubtitle ? ' — ' + ctx.displaySubtitle : ''}` }).catch(() => {});
  wake();
  if (S.side) renderSide();
  if (ctx.work) call('works.get', { id: ctx.work.id }).then((w) => { S.work = w; if (S.side === 'episodes') renderSide(); }).catch(() => {});
}

export async function close() {
  if (!S.visible) return;
  hideNextCard();
  S.visible = false;
  try { await call('player.stop'); } catch {}
  if (S.fullscreen) await setFullscreen(false);
  document.body.classList.remove('playing');
  el.root.hidden = true;
  closePop();
  el.root.querySelector('.pl-quick-comment')?.remove();
  call('window.setTitle', { title: 'ACGNM Hub' }).catch(() => {});
  bus.emit('player-closed', S.ctx);
  router.refresh();
}

async function setFullscreen(on) {
  try { S.fullscreen = await call('window.fullscreen', { on }); } catch (e) { toastErr(e); }
  el.fsBtn && (el.fsBtn.innerHTML = ic(S.fullscreen ? 'exitFullscreen' : 'fullscreen') + `<span class="tip">${S.fullscreen ? '離開全螢幕' : '全螢幕'} (f)</span>`);
  el.top?.classList.toggle('fs', S.fullscreen);
}

// ── mpv bridge ──
const cmd = async (...args) => { if (!S.exited) return call('player.cmd', { args }).catch((e) => toastErr(e)); };
const set = async (name, value) => {
  if (S.exited) return osd('播放器已關閉，按播放重新開啟');
  return call('player.set', { name, value }).catch((e) => toastErr(e));
};
function seekTo(t, exact = true) {
  const d = S.props.duration || S.ctx?.media?.duration || 0;
  t = Math.max(0, d ? Math.min(d - 0.2, t) : t);
  hideNextCard();
  S.pos = t;
  S.posAt = performance.now();
  cmd('seek', t, exact ? 'absolute+exact' : 'absolute+keyframes');
  updateTime();
}
function seekBy(d) { seekTo(curTime() + d); osd((d > 0 ? '+' : '−') + Math.abs(d) + ' 秒'); }
function curTime() {
  const p = S.props;
  if (p.pause || S.dragging || p['paused-for-cache'] || p.seeking) return S.pos;
  return Math.min(S.pos + ((performance.now() - S.posAt) / 1000) * (p.speed || 1), p.duration || Infinity);
}

function onMpv(m) {
  if (m.type === 'ready') { S.embedded = m.embedded; el.root?.classList.toggle('external-video', S.visible && !S.embedded); readSubPos(); return; }
  if (m.type === 'error') { hideResume(); toast('無法播放：' + m.message, { error: true }); return; }
  if (m.type === 'exited') { onExited(); return; }
  if (m.type === 'eof') { onEof(); return; }
  if (m.type === 'action') { if (S.visible) keys.run('player', m.id); return; } // key pressed in the separate mpv window
  if (m.type === 'title') { if (S.visible && S.ctx.media.id === m.mediaId) { S.ctx.displayTitle = m.title; el.title.textContent = m.title; call('window.setTitle', { title: m.title }).catch(() => {}); } return; }
  if (m.type === 'event') {
    if (m.name === 'file-loaded') { S.props['eof-reached'] = false; S.exited = false; S.loadedAt = performance.now(); hideNextCard(); S.resumeCard?.countdown(); }
    if (m.name === 'seek' || m.name === 'playback-restart') { /* position arrives with time-pos */ }
    return;
  }
  if (m.type !== 'prop') return;
  const { name, value } = m;
  S.props[name] = value;
  switch (name) {
    case 'time-pos': if (value != null && !S.dragging) { S.pos = value; S.posAt = performance.now(); checkSkip(value); } break;
    case 'pause': updatePlayBtn(); if (!S.props['eof-reached']) flash(value ? 'pause' : 'play'); value ? wake(true) : wake(); break;
    case 'volume': case 'mute': updateVolume(); break;
    case 'speed': updateSpeed(); break;
    case 'paused-for-cache': case 'seeking': updateBuffering(); break;
    case 'duration': case 'demuxer-cache-time': case 'chapter-list': case 'ab-loop-a': case 'ab-loop-b': renderSeekDecor(); break;
    case 'eof-reached': if (!value) hideNextCard(); break; // went back to watch more
    case 'sub-delay': case 'audio-delay': el.popSync?.(); break;
    case 'track-list': case 'sid': case 'aid': if (S.pop === 'subs' || S.pop === 'audio') renderPop(); break;
  }
}

/** The mpv window was closed, or mpv crashed. Everything stays on screen; play opens the file here again. */
function onExited() {
  S.pos = curTime();
  Object.assign(S.props, { pause: true, 'paused-for-cache': false });
  S.exited = true;
  S.subPos = null;
  hideNextCard();
  hideResume();
  updatePlayBtn();
  updateBuffering();
  if (S.visible) { toast('播放器已關閉，按播放可以從這裡繼續', { error: true }); wake(true); }
}

// Subtitles stay clear of the control bar while it shows. sub-pos moves SRT and ordinary ASS lines; ASS lines
// with their own position (signs, effects) stay where they are.
const CONTROLS_HEIGHT = 88;
function readSubPos() {
  S.subPos = null;
  call('player.get', { name: 'sub-pos' }).then((v) => { if (typeof v === 'number') { S.subPos = S.subPosSet = v; placeSubs(); } }).catch(() => {});
}
function placeSubs() {
  if (S.subPos == null || !S.embedded || S.exited) return;
  const up = S.visible && !el.root.classList.contains('idle');
  // Only ever up from the position in the user's own mpv options.
  const pos = up ? Math.min(S.subPos, Math.max(0, Math.round(100 * (1 - CONTROLS_HEIGHT / window.innerHeight)))) : S.subPos;
  if (pos === S.subPosSet) return;
  S.subPosSet = pos;
  call('player.set', { name: 'sub-pos', value: pos }).catch(() => {});
}

// ── layout ──
function build() {
  const root = document.getElementById('player');
  el.root = root;
  el.click = h('div.click-layer');
  let clickT = 0;
  el.click.addEventListener('click', () => {
    if (S.pop) { closePop(); return; }
    if (app.settings['player.clickToPause'] === false) return;
    clearTimeout(clickT);
    // Wait briefly so a double-click (fullscreen) doesn't also pause.
    const delay = app.settings['player.dblClickFullscreen'] === false ? 0 : 180;
    clickT = setTimeout(() => togglePause(), delay);
  });
  el.click.addEventListener('dblclick', () => {
    if (app.settings['player.dblClickFullscreen'] === false) return;
    clearTimeout(clickT);
    setFullscreen(!S.fullscreen);
  });
  root.addEventListener('mousemove', () => wake());
  window.addEventListener('resize', placeSubs);
  root.addEventListener('wheel', (e) => {
    if (e.target.closest('.pl-side, .pl-pop, .pl-quick-comment')) return;
    if (app.settings['player.wheelVolume'] === false) return;
    e.preventDefault();
    changeVolume(e.deltaY < 0 ? 2 : -2);
  }, { passive: false });
  root.addEventListener('contextmenu', (e) => { e.preventDefault(); moreMenu(e); });

  el.title = h('div.t');
  el.subtitle = h('div.s');
  el.top = h('div.pl-top',
    h('div.pl-drag', { 'data-tauri-drag-region': '' }),
    h('button.pbtn', { title: '返回 (Esc)', onclick: close, html: ic('back') }),
    h('div.titles', { 'data-tauri-drag-region': '' }, el.title, el.subtitle),
    pbtn('list', '集數 (e)', () => toggleSide('episodes')),
    pbtn('comment', '評分與留言 (Shift+C)', () => toggleSide('comments')),
    h('button.pbtn', { title: '最小化', onclick: () => call('window.minimize'), html: icon('win_min') }),
    h('button.pbtn', { title: '關閉程式', onclick: () => call('window.close'), html: icon('win_close') }),
  );

  // seek bar
  el.buf = h('div.buf'); el.fill = h('div.fill'); el.knob = h('div.knob');
  el.decor = h('div'); el.marks = h('div');
  el.hover = h('div.hover-time');
  el.rail = h('div.rail', el.buf, el.decor, el.fill, el.marks, el.knob);
  el.seek = h('div.seek', el.rail, el.hover);
  setupSeek();

  el.playBtn = h('button.pbtn.big', { onclick: togglePause });
  el.prevBtn = pbtn('prev', '上一集 (Shift+P)', () => S.ctx?.prevMediaId && playMedia(S.ctx.prevMediaId));
  el.nextBtn = pbtn('next', '下一集 (Shift+N)', () => S.ctx?.nextMediaId && playMedia(S.ctx.nextMediaId));
  el.volBtn = h('button.pbtn', { onclick: () => set('mute', !S.props.mute) });
  el.volRange = h('input', { type: 'range', min: 0, max: 100, step: 1, value: 80 });
  el.volRange.oninput = () => { rangeFill(el.volRange); set('volume', +el.volRange.value); el.volNum.textContent = el.volRange.value; };
  el.volNum = h('span.vol-num.num');
  el.vol = h('div.vol', el.volBtn, h('div.slider-wrap', el.volRange, el.volNum));
  el.time = h('div.pl-time');
  el.speedBtn = h('button.pbtn.text', { onclick: () => togglePop('speed') });
  el.fsBtn = h('button.pbtn', { onclick: () => setFullscreen(!S.fullscreen) });
  el.bottom = h('div.pl-bottom',
    el.seek,
    h('div.pl-controls',
      el.playBtn,
      el.prevBtn,
      pbtn('back10', '倒退 10 秒 (j)', () => seekBy(-(app.settings['player.seekLarge'] || 10))),
      pbtn('fwd10', '快進 10 秒 (l)', () => seekBy(app.settings['player.seekLarge'] || 10)),
      el.nextBtn,
      el.vol,
      el.time,
      h('div.spacer'),
      el.speedBtn,
      pbtn('subtitles', '字幕 (c)', () => togglePop('subs')),
      pbtn('audio', '音軌 (a)', () => togglePop('audio')),
      pbtn('comment', '在目前時間留言 (n)', quickComment),
      pbtn('more', '更多', (e) => moreMenu(e.currentTarget)),
      el.fsBtn,
    ),
  );
  el.center = h('div.pl-center');
  el.osdWrap = h('div');
  el.skip = h('div.pl-skip');
  el.extra = h('div'); // resume / next cards
  el.ext = h('div.pl-ext');
  el.side = h('div.pl-side');
  el.popWrap = h('div');
  root.append(el.ext, el.click, el.top, el.center, el.osdWrap, el.skip, el.extra, el.bottom, el.popWrap, el.side);
  setFullscreen(false).catch(() => {});
  updatePlayBtn(); updateVolume(); updateSpeed();
  requestAnimationFrame(tick);
}

function renderStatic() {
  const c = S.ctx;
  el.title.textContent = c.displayTitle;
  el.subtitle.textContent = c.displaySubtitle || (c.media.source !== 'local' ? c.media.uri : '');
  el.prevBtn.disabled = !c.prevMediaId;
  el.nextBtn.disabled = !c.nextMediaId;
  clear(el.ext);
  if (!S.embedded) {
    el.ext.append(h('div.cov', { '--ph': phGradient(c.displayTitle) }, c.work ? cover(c.work) : null), h('div', '影片在獨立的 mpv 視窗播放，這裡可以控制播放、留言和評分。'));
  }
  renderSeekDecor();
}

function tick() {
  if (S.visible) updateTime();
  requestAnimationFrame(tick);
}

function updateTime() {
  const d = S.props.duration || S.ctx?.media?.duration || 0;
  const t = d ? Math.min(curTime(), d) : curTime();
  const pct = d ? (t / d) * 100 : 0;
  el.fill.style.width = pct + '%';
  el.knob.style.left = pct + '%';
  const cache = S.props['demuxer-cache-time'];
  el.buf.style.width = d && cache ? Math.min(100, (cache / d) * 100) + '%' : '0';
  const txt = `${fmtTime(t)} <span class="dur">/ ${fmtTime(d)}</span>`;
  if (el.time._t !== txt) { el.time.innerHTML = txt; el.time._t = txt; }
}

function renderSeekDecor() {
  if (!el.decor) return;
  const d = S.props.duration || S.ctx?.media?.duration || 0;
  clear(el.decor); clear(el.marks);
  if (!d) return;
  for (const ch of S.props['chapter-list'] || []) {
    if (ch.time > 1) el.decor.append(h('div.chap', { style: { left: (ch.time / d) * 100 + '%' } }));
  }
  const a = S.props['ab-loop-a'], b = S.props['ab-loop-b'];
  if (typeof a === 'number') el.decor.append(h('div.ab', { style: { left: (a / d) * 100 + '%', width: typeof b === 'number' ? ((b - a) / d) * 100 + '%' : '2px' } }));
  for (const m of app.settings['player.showMarks'] === false ? [] : S.ctx?.marks || []) {
    const s = m.startMs / 1000, e = m.endMs ? m.endMs / 1000 : null;
    const style = { left: (s / d) * 100 + '%' };
    if (e) style.width = Math.max(0.4, ((e - s) / d) * 100) + '%';
    el.marks.append(h('div.mark' + (e ? '.range' : ''), { style, title: m.text, onclick: (ev) => { ev.stopPropagation(); seekTo(s); } }));
  }
}

function setupSeek() {
  const tAt = (x) => {
    const r = el.rail.getBoundingClientRect();
    const d = S.props.duration || 0;
    return Math.max(0, Math.min(1, (x - r.left) / r.width)) * d;
  };
  const showHover = (x) => {
    const r = el.rail.getBoundingClientRect();
    const t = tAt(x);
    const d = S.props.duration || 1;
    const chapters = S.props['chapter-list'] || [];
    const ch = [...chapters].reverse().find((c) => c.time <= t);
    const near = (S.ctx?.marks || []).find((m) => Math.abs(m.startMs / 1000 - t) < d * 0.012 || (m.endMs && t >= m.startMs / 1000 && t <= m.endMs / 1000));
    el.hover.innerHTML = '';
    el.hover.append(fmtTime(t));
    if (ch?.title) el.hover.append(h('span.chapter', ch.title));
    if (near) el.hover.append(h('span.note', near.text));
    const left = Math.max(r.left + 40, Math.min(r.right - 40, x)) - el.seek.getBoundingClientRect().left;
    el.hover.style.left = left + 'px';
  };
  el.seek.addEventListener('mousemove', (e) => showHover(e.clientX));
  el.seek.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    S.dragging = true;
    el.seek.classList.add('dragging');
    const move = (ev) => {
      const t = tAt(ev.clientX);
      S.pos = t;
      showHover(ev.clientX);
      updateTime();
      cmd('seek', t, 'absolute+keyframes');
    };
    const up = (ev) => {
      S.dragging = false;
      el.seek.classList.remove('dragging');
      window.removeEventListener('mousemove', move);
      window.removeEventListener('mouseup', up);
      seekTo(tAt(ev.clientX));
    };
    window.addEventListener('mousemove', move);
    window.addEventListener('mouseup', up);
    move(e);
  });
}

function updatePlayBtn() {
  if (!el.playBtn) return;
  const paused = !!S.props.pause;
  el.playBtn.innerHTML = ic(paused ? 'play' : 'pause') + `<span class="tip">${paused ? '播放' : '暫停'} (k)</span>`;
}
function updateVolume() {
  if (!el.volBtn) return;
  const v = Math.round(S.props.volume ?? app.settings['player.volume'] ?? 80);
  const muted = !!S.props.mute;
  el.volBtn.innerHTML = ic(muted || v === 0 ? 'mute' : v < 50 ? 'volLow' : 'vol') + `<span class="tip">${muted ? '取消靜音' : '靜音'} (m)</span>`;
  if (document.activeElement !== el.volRange) { el.volRange.value = v; rangeFill(el.volRange); }
  el.volNum.textContent = v;
}
function updateSpeed() {
  if (!el.speedBtn) return;
  const s = S.props.speed ?? 1;
  el.speedBtn.innerHTML = `${fmtSpeed(s)}<span class="tip">速度（Shift+. / Shift+,）</span>`;
  el.speedBtn.classList.toggle('active', Math.abs(s - 1) > 0.001);
  if (S.pop === 'speed') el.popSync?.();
}
function updateBuffering() {
  clear(el.center);
  if (S.props['paused-for-cache'] || (S.props.seeking && S.props['paused-for-cache'] !== false && false)) el.center.append(h('div.pl-buffer'));
}
function flash(name) {
  if (!S.visible) return;
  clear(el.center).append(h('div.pl-flash', { html: ic(name) }));
}
function osd(text, bar) {
  clear(el.osdWrap).append(h('div.pl-osd', text, bar != null ? h('div.bar', h('i', { style: { width: bar + '%' } })) : null));
}

function wake(stay = false) {
  el.root?.classList.remove('idle');
  placeSubs();
  clearTimeout(S.idleTimer);
  if (stay || S.props.pause || S.pop || S.side || app.settings['player.autoHideControls'] === false) return;
  S.idleTimer = setTimeout(() => { if (!S.props.pause && !S.pop && !S.dragging) { el.root.classList.add('idle'); placeSubs(); } }, 2600);
}

function togglePause() {
  if (!S.exited) return set('pause', !S.props.pause);
  const d = S.props.duration || S.ctx.media.duration;
  return playMedia(S.ctx.media.id, d && S.pos > d - 1 ? 0 : S.pos);
}
function changeVolume(d) {
  const v = Math.max(0, Math.min(100, Math.round((S.props.volume ?? 80) + d)));
  if (S.props.mute) set('mute', false);
  set('volume', v);
  osd(`音量 ${v}%`, v);
}
function changeSpeed(d) {
  const max = app.settings['player.maxSpeed'] || 4;
  const v = Math.round(Math.max(0.1, Math.min(max, (S.props.speed ?? 1) + d)) * 100) / 100;
  set('speed', v);
  osd(`速度 ${fmtSpeed(v)}`);
}

// ── skip intro / outro ──
function introRange() {
  const s = S.ctx?.season;
  if (s?.skipIntroEnd != null) return [s.skipIntroStart ?? 0, s.skipIntroEnd];
  return introChapter(S.props['chapter-list'], S.props.duration);
}
function outroStart() {
  const s = S.ctx?.season;
  if (s?.skipOutroStart != null) return s.skipOutroStart;
  return outroChapter(S.props['chapter-list'], S.props.duration);
}
function resetSkip() { S.skipShownFor = null; clear(el.skip); }
function checkSkip(t) {
  if (!loaded()) return; // still the file before
  if (S.skipShownFor === 'done') return; // skipped to the end; nothing more to offer for this file
  const intro = introRange();
  const out = outroStart();
  let kind = null;
  if (intro && t >= intro[0] && t < intro[1] - 1) kind = 'intro';
  else if (out != null && t >= out && t < out + 120 && (S.props.duration || 0) - t > 3) kind = 'outro';
  if (kind === 'intro' && app.settings['player.autoSkipIntro'] && S.skipShownFor !== 'auto-' + intro[1]) {
    S.skipShownFor = 'auto-' + intro[1];
    seekTo(intro[1]);
    osd('已跳過片頭');
    return;
  }
  if (kind === S.skipShownFor) return;
  S.skipShownFor = kind;
  clear(el.skip);
  if (kind) el.skip.append(h('button.btn.lg', { onclick: doSkip, html: ic('skip') + (kind === 'intro' ? '跳過片頭' : S.ctx?.nextMediaId ? '下一集' : '跳過片尾') }));
}
function doSkip() {
  const t = curTime();
  const intro = introRange();
  if (intro && t >= intro[0] && t < intro[1]) return seekTo(intro[1]);
  const out = outroStart();
  if (out != null && t >= out) {
    if (S.ctx?.nextMediaId) return playMedia(S.ctx.nextMediaId);
    // No next episode: end now. Pause at the last frame first, so it works the same whether or not
    // mpv reaches end-of-file after the seek, then show the end card right away.
    clear(el.skip);
    S.skipShownFor = 'done';
    set('pause', true);
    seekTo((S.props.duration || t) - 0.2);
    onEof();
  }
}

// ── end of file / next episode ──
function onEof() {
  if (!S.visible) return;
  const next = S.ctx?.nextMediaId;
  if (S.props['loop-file'] === 'inf' || S.props['loop-file'] === true) return;
  if (next && app.settings['player.autoNext'] === true) {
    const delay = app.settings['player.autoNextDelay'] ?? 5;
    const bar = h('i');
    const card = h('div.pl-card',
      h('div.k', '即將播放下一集'),
      h('div', { style: { fontWeight: 700 } }, S.ctx.displayTitle),
      h('div.ring', bar),
      h('div.row', h('button.btn.sm.primary', { onclick: () => playMedia(next) }, '立即播放'), h('button.btn.sm', { onclick: hideNextCard }, '取消')),
    );
    clear(el.extra).append(card);
    bar.animate([{ width: '0%' }, { width: '100%' }], { duration: delay * 1000, fill: 'forwards' });
    S.nextTimer = setTimeout(() => playMedia(next), delay * 1000);
  } else {
    clear(el.extra).append(h('div.pl-card',
      h('div.k', next || !S.ctx.work ? '播放完畢' : '已經是目前的最後一集'),
      S.ctx.work ? rating({ type: 'work', id: S.ctx.work.id, value: S.ctx.work.score, compact: true }) : null,
      h('div.row', next ? h('button.btn.sm.primary', { onclick: () => playMedia(next) }, '下一集') : null,
        S.ctx.work ? h('button.btn.sm', { onclick: async () => { const id = S.ctx.work.id; await close(); router.go('work', { id }); } }, '回到作品頁') : null,
        h('button.btn.sm', { onclick: hideNextCard }, '關閉'))));
  }
  wake(true);
}
function hideNextCard() { clearTimeout(S.nextTimer); el.extra.querySelector('.pl-card')?.remove(); }
function showResume(at) {
  const card = h('div.pl-resume', `從 ${fmtTime(at)} 繼續播放`, h('button.btn.sm', { onclick: () => { seekTo(0); card.remove(); } }, '從頭開始'));
  // Seven seconds of the video itself: a stream can take longer than that to open.
  card.countdown = () => setTimeout(() => card.remove(), 7000);
  S.resumeCard = card;
  clear(el.extra).append(card);
  if (loaded()) card.countdown();
}
function hideResume() { S.resumeCard?.remove(); S.resumeCard = null; }

// ── popovers ──
function togglePop(name) { S.pop === name ? closePop() : ((S.pop = name), renderPop(), wake(true)); }
function closePop() { S.pop = null; el.popSync = null; clear(el.popWrap); wake(); }
function renderPop() {
  clear(el.popWrap);
  el.popSync = null; // brings the open popover up to date without replacing what the mouse holds
  if (!S.pop) return;
  const box = h('div.pl-pop', { onclick: (e) => e.stopPropagation() });
  if (S.pop === 'speed') {
    const max = app.settings['player.maxSpeed'] || 4;
    const big = h('div.speed-big');
    const r = h('input', { type: 'range', min: 0.1, max, step: 0.1 });
    const presets = [0.5, 0.75, 1, 1.1, 1.2, 1.25, 1.3, 1.5, 1.75, 2].map((p) => [p, h('button', { onclick: () => set('speed', p) }, p + '×')]);
    let held = false;
    r.oninput = () => { held = true; rangeFill(r); big.textContent = fmtSpeed(r.value); set('speed', +r.value); };
    r.onchange = r.onblur = () => { held = false; };
    el.popSync = () => {
      const s = S.props.speed ?? 1;
      for (const [p, b] of presets) b.classList.toggle('active', Math.abs(p - s) < 0.001);
      if (held) return;
      big.textContent = fmtSpeed(s);
      r.value = s;
      rangeFill(r);
    };
    el.popSync();
    box.append(h('h4', '播放速度', h('span', '每格 0.1×')), big,
      h('div.speed-row', h('button.pbtn.text', { onclick: () => changeSpeed(-0.1), title: '−0.1×' }, '−'), r, h('button.pbtn.text', { onclick: () => changeSpeed(0.1), title: '+0.1×' }, '+')),
      h('div.presets', presets.map(([, b]) => b)));
  } else if (S.pop === 'subs' || S.pop === 'audio') {
    const type = S.pop === 'subs' ? 'sub' : 'audio';
    const tracks = (S.props['track-list'] || []).filter((t) => t.type === type);
    const cur = S.props[type === 'sub' ? 'sid' : 'aid'];
    box.append(h('h4', type === 'sub' ? '字幕' : '音軌'));
    if (type === 'sub') box.append(h('button.opt' + (cur === false || cur === 'no' ? '.active' : ''), { onclick: () => set('sid', 'no') }, '關閉'));
    for (const t of tracks) {
      box.append(h('button.opt' + (t.selected ? '.active' : ''), { onclick: () => set(type === 'sub' ? 'sid' : 'aid', t.id) },
        h('span', trackName(t)), h('span.lang', [t.lang, t.codec, t.external ? '外掛' : '', t.channels ? t.channels + 'ch' : ''].filter(Boolean).join(' · '))));
    }
    if (!tracks.length) box.append(h('div.opt', { style: { opacity: .6 } }, type === 'sub' ? '沒有字幕軌' : '沒有音軌'));
    if (type === 'sub') {
      box.append(h('hr'), delayRow('字幕延遲', 'sub-delay', 0.1, 1),
        h('button.opt', { onclick: () => call('player.addSubtitle').catch(toastErr) }, '載入字幕檔…'));
    } else {
      box.append(h('hr'), delayRow('音訊延遲', 'audio-delay', 0.05, 2));
    }
  }
  el.popWrap.append(box);
}
function delayRow(label, prop, step, digits) {
  const num = h('span.num', { style: { minWidth: '52px', textAlign: 'center' } });
  el.popSync = () => { const v = Math.round((S.props[prop] || 0) * 1000) / 1000 || 0; num.textContent = (v >= 0 ? '+' : '') + v.toFixed(digits) + 's'; };
  el.popSync();
  return h('div.nudge', label, h('span.spacer'), h('button', { onclick: () => cmd('add', prop, -step) }, '−'), num, h('button', { onclick: () => cmd('add', prop, step) }, '+'));
}
const trackName = (t) => t.title || (t.type === 'sub' ? `字幕 ${t.id}` : `音軌 ${t.id}`);
/** Next subtitle (關閉 comes after the last) or next audio track (never none). */
function cycleTrack(type) {
  const [prop, what] = type === 'sub' ? ['sid', '字幕'] : ['aid', '音軌'];
  const tracks = (S.props['track-list'] || []).filter((t) => t.type === type && !(type === 'sub' && t.id === S.props['secondary-sid']));
  let text = `沒有${what}軌`;
  if (tracks.length) {
    const i = tracks.findIndex((t) => t.id === S.props[prop]) + 1; // 0 when off
    const t = tracks[i] || (type === 'audio' ? tracks[0] : null);
    set(prop, t ? t.id : 'no');
    S.props[prop] = t ? t.id : false; // for the next press, before mpv answers
    text = t ? `${what}：${trackName(t)}${t.lang && t.lang !== t.title ? `（${t.lang}）` : ''}` : '字幕：關閉';
    if (type === 'audio' && tracks.length === 1) text += ' · 只有這一條';
  }
  osd(text);
  if (!S.embedded) cmd('show-text', text); // pressed in mpv's own window
}

function moreMenu(anchor) {
  const c = S.ctx;
  const a = S.props['ab-loop-a'];
  menu(anchor, [
    { text: typeof a === 'number' ? '清除 A-B 循環' : 'A-B 循環（設定 A 點）', icon: 'loop', run: () => cmd('ab-loop') },
    { text: '單集循環', icon: 'loop', checked: S.props['loop-file'] === 'inf', run: () => set('loop-file', S.props['loop-file'] === 'inf' ? 'no' : 'inf') },
    { text: '截圖', icon: 'camera', run: screenshot },
    { text: '從頭播放', icon: 'refresh', run: () => seekTo(0) },
    '-',
    c?.season ? { label: '片頭 / 片尾（整季套用）' } : null,
    c?.season ? { text: `片頭開始 = ${fmtTime(curTime())}`, icon: 'edit', run: () => setSkip('skipIntroStart') } : null,
    c?.season ? { text: `片頭結束 = ${fmtTime(curTime())}`, icon: 'edit', run: () => setSkip('skipIntroEnd') } : null,
    c?.season ? { text: `片尾開始 = ${fmtTime(curTime())}`, icon: 'edit', run: () => setSkip('skipOutroStart') } : null,
    c?.season && (c.season.skipIntroEnd != null || c.season.skipOutroStart != null) ? { text: '清除片頭片尾設定', icon: 'x', run: () => setSkip(null) } : null,
    '-',
    c?.episode ? { text: '標記看過並播放下一集', icon: 'check', run: async () => { await call('watched.set', { type: 'episode', id: c.episode.id, watched: true }); c.nextMediaId ? playMedia(c.nextMediaId) : close(); } } : null,
    { text: '播放資訊', icon: 'info', run: stats },
    c?.work ? { text: '開啟作品頁', icon: 'library', run: async () => { const id = c.work.id; await close(); router.go('work', { id }); } } : null,
  ]);
}
async function setSkip(field) {
  const s = S.ctx.season;
  const patch = field ? { [field]: Math.round(curTime() * 10) / 10 } : { skipIntroStart: null, skipIntroEnd: null, skipOutroStart: null };
  try {
    S.ctx.season = await call('seasons.update', { id: s.id, patch });
    osd(field ? '已儲存，整季都會套用' : '已清除');
    resetSkip();
  } catch (e) { toastErr(e); }
}
async function screenshot() {
  try { const dir = await call('player.screenshot'); toast('已截圖', { action: { label: '開啟資料夾', run: () => call('system.openPath', { path: dir }) } }); } catch (e) { toastErr(e); }
}
async function stats() {
  const keys = ['video-codec', 'width', 'height', 'container-fps', 'hwdec-current', 'audio-codec-name', 'video-bitrate', 'file-format'];
  const vals = await Promise.all(keys.map((k) => call('player.get', { name: k }).catch(() => null)));
  toast(keys.map((k, i) => vals[i] != null ? `${k}: ${typeof vals[i] === 'number' ? Math.round(vals[i] * 100) / 100 : vals[i]}` : null).filter(Boolean).join('  ·  '), { timeout: 8000 });
}

// ── side panel ──
function toggleSide(name) {
  S.side = S.side === name ? null : name;
  el.side.classList.toggle('open', !!S.side);
  el.root.classList.toggle('side-open', !!S.side);
  if (S.side) renderSide();
  wake(!!S.side);
}
function renderSide() {
  clear(el.side);
  if (!S.side || !S.ctx) return;
  const tab = (n, label) => h('button.tab' + (S.side === n ? '.active' : ''), { onclick: () => { S.side = n; renderSide(); } }, label);
  const content = h('div.content');
  el.side.append(h('div.tabs', tab('episodes', '集數'), tab('comments', '評分與留言'), h('span.spacer'), h('button.pbtn', { onclick: () => toggleSide(S.side), html: ic('x') })), content);
  const c = S.ctx;
  if (S.side === 'episodes') {
    if (!c.work) { content.append(h('div.muted', '這支影片不在作品庫裡。')); return; }
    if (!S.work) { content.append(h('div.spinner')); return; }
    for (const s of S.work.seasons) {
      if (!s.episodes.length) continue;
      content.append(h('div.muted', { style: { margin: '14px 4px 6px', fontSize: '12px' } }, s.season.title || (s.season.number === 0 ? '特別篇' : `第 ${s.season.number} 季`)));
      for (const e of s.episodes) {
        const p = e.progress;
        const cur = e.media.some((m) => m.id === c.media.id);
        const no = e.number != null ? e.number : '•';
        content.append(h('div.ep' + (p?.finished ? '.watched' : '') + (cur ? '.current' : ''), { onclick: () => e.media[0] && playMedia(e.media[0].id) },
          h('div.no', ['main', 'movie'].includes(e.kind) ? no : e.kind.toUpperCase() + (e.number ?? '')),
          h('div', h('div.t.ellipsis', e.title || (e.number != null ? `第 ${e.number} 集` : '')), p && !p.finished && p.duration ? h('div.pbar', h('i', { style: { width: (p.position / p.duration) * 100 + '%' } })) : null),
          h('div.right', e.score != null ? fmtScore(e.score) : '', e.isNew ? h('span.badge.new', 'NEW') : null)));
      }
    }
  } else {
    content.append(h('div.rate-box', h('div.muted', { style: { fontSize: '12px', marginBottom: '6px' } }, c.episode ? '這一集的評分' : '這支影片的評分'),
      rating({ type: c.targetType, id: c.targetId, value: c.score, onChange: (v) => (c.score = v) })));
    const scopes = [{ type: c.targetType, id: c.targetId, label: '本集' }];
    if (c.season) scopes.push({ type: 'season', id: c.season.id, label: '本季', children: true, writeType: 'season' });
    if (c.work) scopes.push({ type: 'work', id: c.work.id, label: '整部', children: true });
    const box = comments({ type: c.targetType, id: c.targetId, scopes, getTime: curTime, onSeek: (t, cm) => {
      if (cm.targetType === 'episode' && c.episode && cm.targetId !== c.episode.id) return toast('這則留言屬於另一集');
      seekTo(t);
    }, compact: true });
    content.append(box);
    S.reloadComments = () => box.reload();
  }
}

function quickComment() {
  const c = S.ctx; // the comment belongs to this video, even if another one starts before it is sent
  const t = curTime();
  const ta = h('textarea.textarea', { value: `@${fmtClock(t)} `, rows: 3 });
  const close = () => wrap.remove();
  const submit = async () => {
    if (ta.disabled) return;
    ta.disabled = true; // Enter pressed twice is still one comment
    try {
      await call('comments.add', { type: c.targetType, id: c.targetId, body: ta.value });
      const marks = await call('timeline.marks', { mediaId: c.media.id });
      if (S.ctx.media.id === c.media.id) { S.ctx.marks = marks; renderSeekDecor(); }
      S.reloadComments?.();
      osd('已留言');
      close();
    } catch (e) { ta.disabled = false; toastErr(e); }
  };
  ta.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === 'Escape') close();
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); submit(); }
  };
  const wrap = h('div.pl-quick-comment', { onclick: (e) => e.stopPropagation() },
    h('div.muted', { style: { fontSize: '12px', marginBottom: '8px' } }, `在 ${c.displaySubtitle || c.displayTitle} 的 ${fmtClock(t)} 留言 · 可改成 @${fmtClock(t)}-${fmtClock(t + 30)} 標記一段 · Enter 送出、Shift+Enter 換行`),
    ta, h('div.row', { style: { justifyContent: 'flex-end', marginTop: '8px' } }, h('button.btn.sm.ghost', { onclick: close }, '取消'), h('button.btn.sm.primary', { onclick: submit }, '留言')));
  el.root.querySelector('.pl-quick-comment')?.remove();
  el.root.append(wrap);
  ta.focus();
  ta.selectionStart = ta.selectionEnd = ta.value.length;
  wake(true);
}

// ── shortcuts ──
function registerKeys() {
  const small = () => app.settings['player.seekSmall'] || 5;
  const large = () => app.settings['player.seekLarge'] || 10;
  const K = (id, fn) => keys.on('player', id, fn);
  K('togglePause', togglePause);
  K('seekBack', () => seekBy(-small()));
  K('seekFwd', () => seekBy(small()));
  K('seekBackLarge', () => seekBy(-large()));
  K('seekFwdLarge', () => seekBy(large()));
  K('frameBack', () => cmd('frame-back-step'));
  K('frameFwd', () => cmd('frame-step'));
  K('seekStart', () => seekTo(0));
  K('seekEnd', () => seekTo((S.props.duration || 0) - 1));
  K('seekPercent', (k) => { const n = +k.slice(-1); seekTo((S.props.duration || 0) * n / 10); osd(`${n * 10}%`); });
  K('volUp', () => changeVolume(5));
  K('volDown', () => changeVolume(-5));
  K('volUpFine', () => changeVolume(1));
  K('volDownFine', () => changeVolume(-1));
  K('mute', () => { set('mute', !S.props.mute); osd(S.props.mute ? '取消靜音' : '靜音'); });
  K('speedUp', () => changeSpeed(0.1));
  K('speedDown', () => changeSpeed(-0.1));
  K('speedReset', () => { set('speed', 1); osd(`速度 ${fmtSpeed(1)}`); });
  K('fullscreen', () => setFullscreen(!S.fullscreen));
  K('exit', () => {
    if (el.root.querySelector('.pl-quick-comment')) return el.root.querySelector('.pl-quick-comment').remove();
    if (S.pop) return closePop();
    if (S.side) return toggleSide(S.side);
    if (S.fullscreen) return setFullscreen(false);
    close();
  });
  K('nextEp', () => S.ctx?.nextMediaId ? playMedia(S.ctx.nextMediaId) : osd('沒有下一集'));
  K('prevEp', () => S.ctx?.prevMediaId ? playMedia(S.ctx.prevMediaId) : osd('沒有上一集'));
  K('chapterNext', () => cmd('add', 'chapter', 1));
  K('chapterPrev', () => cmd('add', 'chapter', -1));
  K('skip', doSkip);
  K('subCycle', () => cycleTrack('sub'));
  K('subToggle', () => { cmd('cycle', 'sub-visibility'); osd('字幕顯示切換'); });
  K('audioCycle', () => cycleTrack('audio'));
  K('subDelayMinus', () => { cmd('add', 'sub-delay', -0.1); osd('字幕 −0.1 秒'); });
  K('subDelayPlus', () => { cmd('add', 'sub-delay', 0.1); osd('字幕 +0.1 秒'); });
  K('abLoop', () => { cmd('ab-loop'); osd('A-B 循環'); });
  K('loopFile', () => { const on = S.props['loop-file'] !== 'inf'; set('loop-file', on ? 'inf' : 'no'); osd(on ? '單集循環：開' : '單集循環：關'); });
  K('screenshot', screenshot);
  K('comment', quickComment);
  K('panelEpisodes', () => toggleSide('episodes'));
  K('panelComments', () => toggleSide('comments'));
  K('stats', stats);
}

export function init() {
  build();
  registerKeys();
  keys.setPlayerActive(() => S.visible);
  listen('mpv', onMpv);
  bus.on('commented', async () => {
    if (S.visible && S.ctx) { S.ctx.marks = await call('timeline.marks', { mediaId: S.ctx.media.id }).catch(() => S.ctx.marks); renderSeekDecor(); }
  });
}

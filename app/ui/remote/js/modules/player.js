// Touch player for the tablet page: plays the laptop's file in a <video>, with this app's own controls.
// Same looks and data as the desktop player (resume, marks, comments, skipping intros), other engine.
import { openBook } from './reader/index.js';
import { h, clear, fmtTime, toast, toastErr, menu, rangeFill, fmtScore, modal } from '../util.js';
import { call, bus, app, getJson, saveProgress, ping, Offline } from '../api.js';
import { icon } from '../icons.js';
import * as keys from '../shortcuts.js';
import { rating, comments, fmtClock } from '../components.js';
import { router } from '../router.js';
import { parse, SubtitleView } from '../subs.js';
import { introChapter, outroChapter, fmtSpeed } from '../playback.js';

const S = { visible: false, ctx: null, info: null, work: null, side: null, pop: null, subs: [], subIndex: -1, token: 0, dragging: false, lastSave: 0, skipShown: null, speed: null };
const el = {};
let video, subView;
const set = (k, d) => app.settings[k] ?? d;

export const isActive = () => S.visible;
export const openFiles = () => {};
export const openUri = () => {};

// ── opening ──
export async function playMedia(mediaId, start) {
  // Fullscreen is only allowed right after a tap, so ask before anything is awaited.
  try {
    const ctx = await call('player.context', { mediaId });
    if (ctx.media.source !== 'local') {
      const url = ctx.media.uri;
      if (/^https?:/.test(url)) window.open(url, '_blank', 'noopener');
      else toast('這個檔案在另一台裝置上，這裡沒有');
      return;
    }
    if (ctx.media.missing) return void toast('筆電上的檔案已經刪除了');
    if (ctx.media.format) return void openBook(mediaId, { at: start });
    show(ctx, start);
  } catch (e) { toastErr(e); }
}

async function show(ctx, start) {
  save(true);
  const my = ++S.token;
  clearTimeout(S.nextTimer);
  Object.assign(S, { ctx, info: null, work: null, subs: [], subIndex: -1, skipShown: null, failed: false, parked: false });
  subView.set(null);
  clear(el.extra); clear(el.skip); clear(el.problem); closePop();
  if (!S.visible) {
    S.visible = true;
    document.body.classList.add('playing');
    el.root.hidden = false;
  }
  el.title.textContent = ctx.displayTitle;
  el.subtitle.textContent = ctx.displaySubtitle || '';
  el.prev.disabled = !ctx.prevMediaId;
  el.next.disabled = !ctx.nextMediaId;
  const at = start ?? (set('player.resume', true) ? ctx.resumeAt : 0);
  S.startAt = at;
  mediaSession();
  if (S.side) renderSide();
  if (ctx.work) call('works.get', { id: ctx.work.id }).then((w) => { if (my === S.token) { S.work = w; if (S.side === 'episodes') renderSide(); } }).catch(() => {});

  const speed = set('player.rememberSpeed', true) && S.speed ? S.speed : set('player.defaultSpeed', 1);
  video.src = `/media/${ctx.media.id}/file`;
  video.defaultPlaybackRate = video.playbackRate = speed;
  video.preservesPitch = true;
  decor();
  wake();
  try {
    const info = await getJson(`/media/${ctx.media.id}/info`);
    if (my !== S.token) return;
    S.info = info;
    decor();
    const bad = unsupported(info);
    if (bad.video) { problem(`這台平板的瀏覽器應該播不了 ${bad.video}。`, true); return; }
    play();
    if (at > 5) resumeCard(at);
    if (bad.audio) problem(`音訊是 ${bad.audio}，瀏覽器放不出聲音。`, false);
    loadSubs(my, info);
  } catch (e) { if (my === S.token) { play(); } }
}

function play() { video.play().catch((e) => { if (e.name === 'NotAllowedError') wake(true); }); }

/** Codecs this browser says it can't decode. The file is still tried if it gives no clear answer. */
function unsupported(info) {
  const can = (t) => ['video/mp4', 'video/webm'].some((c) => video.canPlayType(`${c}; codecs="${t.codec}"`) !== '');
  const v = info.tracks.find((t) => t.kind === 'video');
  const audio = info.tracks.filter((t) => t.kind === 'audio');
  const a = audio.find((t) => t.default) || audio[0];
  return { video: v && !can(v) ? v.label : null, audio: a && !can(a) ? a.label : null };
}

async function loadSubs(my, info) {
  const inside = info.tracks.filter((t) => t.kind === 'subtitle');
  const pictures = inside.filter((t) => ['pgs', 'vobsub'].includes(t.codec)).length;
  try {
    const subs = await getJson(`/media/${S.ctx.media.id}/subs`);
    if (my !== S.token) return;
    S.subs = subs;
    if (!subs.length && pictures) toast('這支影片的字幕是圖片格式，瀏覽器顯示不了；用 mpv 開啟就看得到。');
    // Same choice next time: by language, else the file's default, preferring Chinese.
    const last = localStorage.getItem('acgnm.sub');
    if (last === 'off') return;
    const zh = (s) => /^(zh|chi|zho|cht|tc|big5|hant)/i.test(s.lang) || /繁|中文|tc|cht/i.test(s.title);
    const hant = (s) => /hant|tw|tc|cht|big5/i.test(s.lang + ' ' + s.title) || /繁/.test(s.title);
    const order = [(s) => last && subKey(s) === last, hant, zh, (s) => s.default, () => true];
    for (const f of order) { const i = subs.findIndex(f); if (i >= 0) return pickSub(i, false); }
  } catch (e) { if (my === S.token && inside.length) toastErr(e); }
}
const subKey = (s) => `${s.lang}|${s.title}`;
function pickSub(i, remember = true) {
  S.subIndex = i;
  const s = S.subs[i];
  if (remember) localStorage.setItem('acgnm.sub', s ? subKey(s) : 'off');
  try { subView.set(s ? (s.parsed ??= parse(s.format, s.text)) : null); } catch (e) { console.error(e); subView.set(null); toast('這條字幕讀不出來'); }
}

// ── closing & saving ──
export async function close() {
  if (!S.visible) return;
  save(true);
  S.token++;
  clearTimeout(S.nextTimer);
  S.visible = false;
  video.pause();
  video.removeAttribute('src');
  video.load();
  subView.set(null);
  if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
  document.body.classList.remove('playing');
  el.root.hidden = true;
  closePop();
  S.side = null;
  el.side.classList.remove('open');
  el.root.classList.remove('side-open');
  if ('mediaSession' in navigator) navigator.mediaSession.metadata = null;
  setTimeout(() => router.refresh(), 120); // after the position has arrived
}
/** Back gesture: the topmost thing first. */
export function back() {
  const q = el.root.querySelector('.pl-quick-comment');
  if (q) q.remove();
  else if (S.pop) closePop();
  else if (S.side) toggleSide(S.side);
  else close();
}
function save(leaving = false) {
  if (!S.ctx || !S.visible || S.failed || S.parked || !(video.currentTime > 0) || video.readyState < 1) return;
  S.lastSave = Date.now();
  saveProgress(S.ctx.media.id, video.currentTime, isFinite(video.duration) ? video.duration : S.info?.duration, { leaving });
}

// ── files the browser can't play: hand over to a player app ──
async function problem(text, blocking) {
  S.failed = blocking;
  const id = S.ctx.media.id;
  const box = h('div.pl-problem' + (blocking ? '' : '.small'), h('div.k', text));
  clear(el.problem).append(box);
  let url;
  try { url = location.origin + (await call('media.ticket', { mediaId: id })).path; } catch (e) { return toastErr(e); }
  const at = Math.round((video.currentTime || S.startAt || 0) * 1000);
  const intent = (pkg) => `intent://${url.replace(/^https?:\/\//, '')}#Intent;scheme=http;action=android.intent.action.VIEW;type=video/*;${pkg ? `package=${pkg};` : ''}i.position=${at};S.title=${encodeURIComponent(S.ctx.displayTitle + ' ' + (S.ctx.displaySubtitle || ''))};end`;
  const opened = () => { video.pause(); const c = S.ctx; document.addEventListener('visibilitychange', function back() { if (document.hidden) return; document.removeEventListener('visibilitychange', back); afterExternal(c); }); };
  const android = /Android/.test(navigator.userAgent);
  box.append(
    h('div.muted', blocking ? 'mpv 和 VLC（免費）能播所有格式，也能顯示完整的字幕特效。' : ''),
    h('div.row.wrap',
      android ? h('a.btn.primary', { href: intent('is.xyz.mpv'), onclick: opened }, '用 mpv 開啟') : null,
      android ? h('a.btn', { href: intent('org.videolan.vlc'), onclick: opened }, '用 VLC 開啟') : null,
      h('button.btn', { onclick: () => copyLink(url) }, '複製連結'),
      blocking ? h('button.btn.ghost', { onclick: () => { S.failed = false; clear(el.problem); play(); loadSubs(S.token, S.info || { tracks: [] }); } }, '還是在這裡試試看') : h('button.btn.ghost', { onclick: () => clear(el.problem) }, '知道了')),
  );
  if (blocking) wake(true);
}

function copyLink(url) {
  // The clipboard API needs https; this older way works on a local address.
  const t = h('textarea', { value: url, style: { position: 'fixed', opacity: 0 } });
  document.body.append(t);
  t.select();
  const ok = document.execCommand('copy');
  t.remove();
  toast(ok ? '已複製。在 mpv 或 VLC 選「開啟網址」貼上，12 小時內有效。' : url, { timeout: 7000 });
}

/** What was watched elsewhere counts now: this player's own place isn't saved until it plays again. */
function park(c, at) {
  if (S.ctx !== c) return;
  S.parked = true;
  if (at == null) return;
  S.startAt = at; // for a file that hasn't loaded
  if (video.readyState >= 1) seekTo(at);
}

/** Other players can't report back, so ask once on return. */
function afterExternal(c) {
  modal((close) => {
    const inp = h('input.input', { placeholder: '例如 12:34', inputmode: 'numeric', style: { width: '120px' } });
    const done = async (fn) => { try { await fn(); } catch (e) { toastErr(e); } close(); if (!S.visible) router.refresh(); };
    return h('div.stack', h('h2', '看到哪裡了？'),
      h('div.muted', `${c.displayTitle} ${c.displaySubtitle || ''}。別的播放器不會回報進度，要在這裡記一下。`),
      h('div.row.wrap',
        h('button.btn.primary', { onclick: () => done(async () => { await call('watched.set', { type: c.episode ? 'episode' : 'media', id: c.episode?.id ?? c.media.id, watched: true }); park(c); }) }, '看完了'),
        inp,
        h('button.btn', { onclick: () => {
          const p = inp.value.trim().split(/[:：.\s]/).map(Number);
          if (!inp.value.trim() || p.some(isNaN)) return toast('請輸入時間，例如 12:34');
          const at = p.reduce((a, b) => a * 60 + b, 0);
          park(c, at);
          done(() => saveProgress(c.media.id, at, c.media.duration || S.info?.duration));
        } }, '記到這個時間'),
        h('button.btn.ghost', { onclick: () => close() }, '略過')));
  });
}

// ── controls ──
const pbtn = (name, label, onclick, cls = '') => h('button.pbtn' + cls, { onclick, 'aria-label': label, title: label, html: icon(name) });

function build() {
  const root = (el.root = document.getElementById('player'));
  video = el.video = h('video', { playsinline: '', preload: 'metadata' });
  subView = new SubtitleView(video);
  subView.size = set('touch.subSize', 100) / 100;
  bus.on('settings', () => { subView.size = set('touch.subSize', 100) / 100; });
  el.tap = h('div.click-layer');
  el.title = h('div.t'); el.subtitle = h('div.s');
  el.top = h('div.pl-top', pbtn('back', '返回', close), h('div.titles', el.title, el.subtitle),
    pbtn('comment', '在目前時間留言', quickComment), pbtn('list', '集數、評分與留言', () => toggleSide(S.side || 'episodes')));
  el.playBtn = pbtn('play', '播放', togglePlay, '.huge');
  el.prev = pbtn('prev', '上一集', () => S.ctx?.prevMediaId && playMedia(S.ctx.prevMediaId), '.large');
  el.next = pbtn('next', '下一集', () => S.ctx?.nextMediaId && playMedia(S.ctx.nextMediaId), '.large');
  el.mid = h('div.pl-mid', el.prev, el.playBtn, el.next);
  el.buf = h('div.buf'); el.fill = h('div.fill'); el.knob = h('div.knob'); el.decor = h('div'); el.marks = h('div'); el.hover = h('div.hover-time');
  el.rail = h('div.rail', el.buf, el.decor, el.fill, el.marks, el.knob);
  el.seek = h('div.seek', el.rail, el.hover);
  el.time = h('div.pl-time');
  el.speedBtn = h('button.pbtn.text', { onclick: () => togglePop('speed'), 'aria-label': '速度' });
  el.fsBtn = pbtn('fullscreen', '全螢幕', toggleFullscreen);
  el.bottom = h('div.pl-bottom', el.seek, h('div.pl-controls', el.time, h('div.spacer'), el.speedBtn, pbtn('subtitles', '字幕', () => togglePop('subs')), pbtn('more', '更多', (e) => more(e.currentTarget)), el.fsBtn));
  el.center = h('div.pl-center'); el.osd = h('div'); el.skip = h('div.pl-skip'); el.extra = h('div'); el.problem = h('div'); el.popWrap = h('div');
  el.side = h('div.pl-side');
  root.append(video, subView.el, el.tap, el.top, el.mid, el.bottom, el.center, el.osd, el.skip, el.extra, el.problem, el.popWrap, el.side);
  wireTaps(); wireSeek(); wireVideo();
  updateSpeed();
  const tick = () => { if (S.visible) updateTime(); requestAnimationFrame(tick); };
  tick();
}

/** One tap shows or hides the controls; two on the left or right jump, further taps jump on. */
function wireTaps() {
  let last = 0, side = 0, timer = 0, total = 0;
  el.tap.addEventListener('click', (e) => {
    if (S.pop) return closePop();
    const x = e.clientX / el.tap.clientWidth;
    const now = performance.now();
    const here = x < 0.35 ? -1 : x > 0.65 ? 1 : 0;
    const again = now - last < 320 && here === side;
    last = now;
    if (again && here) {
      clearTimeout(timer);
      const step = set('player.seekLarge', 10) * here;
      total = Math.sign(total) === here ? total + step : step;
      jump(step);
      ripple(here, total);
      last = now + 250; // keep the streak going a little longer
      return;
    }
    side = here;
    total = 0;
    clearTimeout(timer);
    if (again) { togglePlay(); return; }
    timer = setTimeout(() => (el.root.classList.contains('idle') ? wake() : video.paused ? wake() : el.root.classList.add('idle')), here ? 260 : 200);
  });
}
function ripple(side, total) {
  const n = h('div.pl-ripple' + (side < 0 ? '.left' : '.right'), { html: icon(side < 0 ? 'back10' : 'fwd10').replace(/<text[\s\S]*?<\/text>/, '') }, h('b', `${total > 0 ? '+' : '−'}${Math.abs(total)} 秒`));
  clear(el.osd).append(n);
}

function wireVideo() {
  video.addEventListener('loadedmetadata', () => { if (S.startAt > 0.5 && S.startAt < (video.duration || Infinity) - 1) video.currentTime = S.startAt; S.startAt = 0; decor(); });
  video.addEventListener('play', () => { S.parked = false; updatePlay(); wake(); });
  video.addEventListener('pause', () => { updatePlay(); if (!video.ended) save(); wake(true); });
  video.addEventListener('ratechange', updateSpeed);
  video.addEventListener('waiting', () => clear(el.center).append(h('div.pl-buffer')));
  for (const e of ['playing', 'seeked', 'canplay']) video.addEventListener(e, () => clear(el.center));
  video.addEventListener('ended', ended);
  video.addEventListener('timeupdate', () => {
    if (Date.now() - S.lastSave > 5000 && !video.paused) save();
    skipCheck();
    // Sound but no picture: the browser opened the file but can't decode its video.
    if (video.currentTime > 1 && !video.videoWidth && !S.failed && S.info?.tracks.some((t) => t.kind === 'video')) { video.pause(); problem(`瀏覽器解不開這支影片的畫面（${S.info.tracks.find((t) => t.kind === 'video').label}）。`, true); }
  });
  video.addEventListener('error', async () => {
    if (!S.visible || !video.getAttribute('src') || S.failed) return;
    clear(el.center);
    // Lost connection and unknown format look alike here: ask the laptop.
    const my = S.token;
    const lost = video.error?.code === 2, playing = !video.paused;
    S.startAt = video.currentTime || S.startAt;
    try {
      await ping();
      if (my !== S.token) return;
      if (lost && !S.retried) { S.retried = true; setTimeout(() => (S.retried = false), 8000); reload(playing); return; }
      if (lost) return reconnect('連線不穩，重新連線中…', playing);
      const info = await getJson(`/media/${S.ctx.media.id}/info`);
      if (my !== S.token) return;
      S.info = info;
      const v = info.tracks.find((t) => t.kind === 'video');
      problem(`瀏覽器播不了這個檔案${v ? `（${v.label}）` : ''}。`, true);
    } catch (e) {
      if (my !== S.token) return;
      if (e instanceof Offline) return reconnect(e.message, playing);
      clear(el.problem).append(h('div.pl-problem', h('div.k', e.message), h('div.row', h('button.btn.primary', { onclick: () => reload(true) }, '再試一次'))));
    }
  });
  document.addEventListener('visibilitychange', () => { if (document.hidden) save(true); });
  window.addEventListener('pagehide', () => save(true));
  document.addEventListener('fullscreenchange', () => { el.fsBtn.innerHTML = icon(document.fullscreenElement ? 'exitFullscreen' : 'fullscreen'); });
}

/** Load the same file again and go on where it stopped (S.startAt). */
function reload(playing) {
  const my = S.token;
  clear(el.problem);
  video.load();
  if (playing) play();
  // Lost before the file's details arrived: fetch them now.
  if (!S.info) getJson(`/media/${S.ctx.media.id}/info`).then((info) => { if (my === S.token) { S.info = info; decor(); loadSubs(my, info); } }).catch(() => {});
}
/** The laptop went away: ask every few seconds, and go on by itself once it answers. */
function reconnect(message, playing) {
  const my = S.token;
  let timer = 0;
  const ask = async () => {
    clearTimeout(timer);
    const there = await ping().then(() => true, () => false);
    if (my !== S.token || !box.isConnected) return;
    if (there) return reload(playing);
    clearTimeout(timer);
    timer = setTimeout(ask, 3000);
  };
  const box = h('div.pl-problem', h('div.k', message), h('div.row', h('span.spinner'), h('span.grow', '連上之後會自動繼續。'), h('button.btn', { onclick: ask }, '現在就試')));
  clear(el.problem).append(box);
  timer = setTimeout(ask, 3000);
  wake(true);
}

function mediaSession() {
  if (!('mediaSession' in navigator)) return;
  const c = S.ctx;
  try {
    navigator.mediaSession.metadata = new MediaMetadata({ title: c.displaySubtitle || c.displayTitle, artist: c.displayTitle });
    for (const [a, f] of Object.entries({ play, pause: () => video.pause(), seekbackward: () => jump(-10), seekforward: () => jump(10), previoustrack: c.prevMediaId ? () => playMedia(c.prevMediaId) : null, nexttrack: c.nextMediaId ? () => playMedia(c.nextMediaId) : null, seekto: (d) => seekTo(d.seekTime) })) navigator.mediaSession.setActionHandler(a, f);
  } catch {}
}

const duration = () => (isFinite(video.duration) && video.duration > 0 ? video.duration : S.info?.duration || S.ctx?.media.duration || 0);
function togglePlay() { video.paused ? play() : video.pause(); }
function seekTo(t) { const d = duration(); video.currentTime = Math.max(0, d ? Math.min(d - 0.2, t) : t); updateTime(); }
function jump(s) { seekTo(video.currentTime + s); }
function setSpeed(v) { const max = set('player.maxSpeed', 4); v = Math.round(Math.max(0.1, Math.min(max, v)) * 100) / 100; S.speed = v; video.playbackRate = v; }
async function toggleFullscreen() {
  try {
    if (document.fullscreenElement) return void (await document.exitFullscreen());
    await el.root.requestFullscreen({ navigationUI: 'hide' });
    await screen.orientation?.lock?.('landscape').catch(() => {});
  } catch { toast('這個瀏覽器不能切換全螢幕'); }
}
function osd(t) { clear(el.osd).append(h('div.pl-osd', t)); }

function updatePlay() { el.playBtn.innerHTML = icon(video.paused ? 'play' : 'pause'); el.playBtn.setAttribute('aria-label', video.paused ? '播放' : '暫停'); }
function updateSpeed() { const s = video.playbackRate; el.speedBtn.textContent = fmtSpeed(s); el.speedBtn.classList.toggle('active', Math.abs(s - 1) > 0.001); if (S.pop === 'speed') renderPop(); }
function updateTime() {
  if (S.dragging) return;
  const d = duration(), t = S.startAt && video.readyState < 1 ? S.startAt : video.currentTime;
  paint(t, d);
  const b = video.buffered;
  let end = 0;
  for (let i = 0; i < b.length; i++) if (b.start(i) <= t + 1) end = Math.max(end, b.end(i));
  el.buf.style.width = d ? Math.min(100, (end / d) * 100) + '%' : 0;
}
function paint(t, d) {
  const p = d ? (t / d) * 100 : 0;
  el.fill.style.width = p + '%';
  el.knob.style.left = p + '%';
  const txt = `${fmtTime(t)} <span class="dur">/ ${fmtTime(d)}</span>`;
  if (el.time._t !== txt) el.time.innerHTML = el.time._t = txt;
}
function decor() {
  const d = duration();
  clear(el.decor); clear(el.marks);
  if (!d) return;
  for (const c of S.info?.chapters || []) if (c.time > 1 && c.time < d) el.decor.append(h('div.chap', { style: { left: (c.time / d) * 100 + '%' } }));
  for (const m of set('player.showMarks', true) ? S.ctx?.marks || [] : []) {
    const s = m.startMs / 1000, e = m.endMs ? m.endMs / 1000 : null;
    el.marks.append(h('div.mark' + (e ? '.range' : ''), { style: { left: (s / d) * 100 + '%', width: e ? Math.max(0.4, ((e - s) / d) * 100) + '%' : '' } }));
  }
}
function wireSeek() {
  const at = (e) => { const r = el.rail.getBoundingClientRect(); return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)); };
  const label = (f) => {
    const t = f * duration();
    const ch = [...(S.info?.chapters || [])].reverse().find((c) => c.time <= t);
    const near = (S.ctx?.marks || []).find((m) => Math.abs(m.startMs / 1000 - t) < duration() * 0.015 || (m.endMs && t >= m.startMs / 1000 && t <= m.endMs / 1000));
    clear(el.hover).append(fmtTime(t));
    if (ch?.title) el.hover.append(h('span.chapter', ch.title));
    if (near) el.hover.append(h('span.note', near.text));
    const w = el.seek.clientWidth;
    el.hover.style.left = Math.max(50, Math.min(w - 50, f * w)) + 'px';
    paint(t, duration());
  };
  el.seek.addEventListener('pointerdown', (e) => {
    if (!duration()) return;
    e.preventDefault();
    el.seek.setPointerCapture(e.pointerId);
    S.dragging = true;
    el.seek.classList.add('dragging');
    let f = at(e);
    label(f);
    wake(true);
    const move = (ev) => { f = at(ev); label(f); };
    const up = () => {
      el.seek.removeEventListener('pointermove', move);
      el.seek.classList.remove('dragging');
      S.dragging = false;
      // A tap near a comment's mark goes to exactly that moment.
      const t = f * duration();
      const m = (S.ctx?.marks || []).find((x) => Math.abs(x.startMs / 1000 - t) < duration() * 0.008);
      seekTo(m ? m.startMs / 1000 : t);
      wake();
    };
    el.seek.addEventListener('pointermove', move);
    el.seek.addEventListener('pointerup', up, { once: true });
    el.seek.addEventListener('pointercancel', up, { once: true });
  });
}

function wake(stay = false) {
  el.root.classList.remove('idle');
  clearTimeout(S.idle);
  if (stay || S.pop || S.side) return;
  S.idle = setTimeout(() => { if (!video.paused && !S.pop && !S.side && !S.dragging && !S.failed) el.root.classList.add('idle'); }, 3200);
}

// ── intro, outro, end ──
function introRange() { const s = S.ctx?.season; return s?.skipIntroEnd != null ? [s.skipIntroStart ?? 0, s.skipIntroEnd] : introChapter(S.info?.chapters, duration()); }
function outroStart() { const s = S.ctx?.season; return s?.skipOutroStart ?? outroChapter(S.info?.chapters, duration()); }
function skipCheck() {
  const t = video.currentTime, i = introRange(), o = outroStart();
  const kind = i && t >= i[0] && t < i[1] - 1 ? 'intro' : o != null && t >= o && t < o + 120 && duration() - t > 3 ? 'outro' : null;
  if (kind === 'intro' && set('player.autoSkipIntro', false) && S.autoSkipped !== S.token) { S.autoSkipped = S.token; seekTo(i[1]); osd('已跳過片頭'); return; }
  if (kind === S.skipShown) return;
  S.skipShown = kind;
  clear(el.skip);
  if (kind) el.skip.append(h('button.btn.lg', { onclick: doSkip, html: icon('skip') + (kind === 'intro' ? '跳過片頭' : S.ctx?.nextMediaId ? '下一集' : '跳過片尾') }));
}
function doSkip() {
  const t = video.currentTime, i = introRange(), o = outroStart();
  if (i && t >= i[0] && t < i[1]) return seekTo(i[1]);
  if (o != null && t >= o) S.ctx.nextMediaId ? playMedia(S.ctx.nextMediaId) : seekTo(duration() - 0.5);
}
function ended() {
  save();
  const c = S.ctx, next = c?.nextMediaId;
  const my = S.token; // the <video> is shared: another file seeks too when it opens
  const hide = () => { if (my !== S.token) return; clearTimeout(S.nextTimer); clear(el.extra); };
  if (next && set('player.autoNext', false)) {
    const s = set('player.autoNextDelay', 5), bar = h('i');
    clear(el.extra).append(h('div.pl-card', h('div.k', '即將播放下一集'), h('div.ring', bar), h('div.row', h('button.btn.primary', { onclick: () => playMedia(next) }, '立即播放'), h('button.btn', { onclick: hide }, '取消'))));
    bar.animate([{ width: '0%' }, { width: '100%' }], { duration: s * 1000, fill: 'forwards' });
    S.nextTimer = setTimeout(() => playMedia(next), s * 1000);
  } else {
    clear(el.extra).append(h('div.pl-card', h('div.k', next ? '播放完畢，這一集幾分？' : '已經是目前的最後一集'),
      rating({ type: c.targetType, id: c.targetId, value: c.score, compact: true, onChange: (v) => (c.score = v) }),
      h('div.row', next ? h('button.btn.primary', { onclick: () => playMedia(next) }, '下一集') : null, h('button.btn', { onclick: close }, '回作品頁'))));
  }
  video.addEventListener('seeking', hide, { once: true }); // going back to watch again
  wake(true);
}
function resumeCard(at) {
  const c = h('div.pl-resume', `從 ${fmtTime(at)} 繼續`, h('button.btn.sm', { onclick: () => { seekTo(0); c.remove(); } }, '從頭開始'));
  clear(el.extra).append(c);
  setTimeout(() => c.remove(), 7000);
}

// ── popovers ──
function togglePop(n) { if (S.pop === n) return closePop(); S.pop = n; renderPop(); wake(true); }
function closePop() { S.pop = null; clear(el.popWrap); if (S.visible) wake(); }
function renderPop() {
  clear(el.popWrap);
  const box = h('div.pl-pop');
  if (S.pop === 'speed') {
    const max = set('player.maxSpeed', 4), s = video.playbackRate;
    const big = h('div.speed-big', fmtSpeed(s));
    const r = h('input', { type: 'range', min: 0.1, max, step: 0.1, value: s });
    rangeFill(r);
    r.oninput = () => { rangeFill(r); big.textContent = fmtSpeed(r.value); };
    r.onchange = () => setSpeed(+r.value);
    box.append(h('h4', '播放速度', h('span', '每格 0.1×')), big,
      h('div.speed-row', h('button.pbtn.text', { onclick: () => setSpeed(s - 0.1) }, '−'), r, h('button.pbtn.text', { onclick: () => setSpeed(s + 0.1) }, '+')),
      h('div.presets', [0.5, 0.75, 1, 1.1, 1.2, 1.25, 1.3, 1.5, 1.75, 2].map((p) => h('button' + (Math.abs(p - s) < 0.001 ? '.active' : ''), { onclick: () => setSpeed(p) }, p + '×'))));
  } else {
    box.append(h('h4', '字幕'), h('button.opt' + (S.subIndex < 0 ? '.active' : ''), { onclick: () => { pickSub(-1); renderPop(); } }, '關閉'));
    S.subs.forEach((s, i) => box.append(h('button.opt' + (S.subIndex === i ? '.active' : ''), { onclick: () => { pickSub(i); renderPop(); } }, h('span', s.title || s.lang || `字幕 ${i + 1}`), h('span.lang', [s.title ? s.lang : '', s.format.toUpperCase()].filter(Boolean).join(' · ')))));
    if (!S.subs.length) box.append(h('div.opt', { style: { opacity: .6 } }, S.info?.tracks.some((t) => t.kind === 'subtitle') ? '讀取中，或是圖片字幕' : '沒有字幕'));
    const nudge = (d) => { subView.delay = Math.round((subView.delay + d) * 10) / 10; subView.shown = ''; renderPop(); };
    box.append(h('hr'), h('div.nudge', '字幕延遲', h('span.spacer'), h('button', { onclick: () => nudge(-0.1) }, '−'), h('span.num', { style: { minWidth: '52px', textAlign: 'center' } }, `${subView.delay >= 0 ? '+' : ''}${subView.delay.toFixed(1)}s`), h('button', { onclick: () => nudge(0.1) }, '+')));
  }
  el.popWrap.append(box);
}
function more(anchor) {
  const c = S.ctx;
  menu(anchor, [
    { text: '單集循環', icon: 'loop', checked: video.loop, run: () => { video.loop = !video.loop; osd(video.loop ? '單集循環：開' : '單集循環：關'); } },
    { text: '從頭播放', icon: 'refresh', run: () => seekTo(0) },
    { text: '用其他播放器開啟（mpv、VLC）', icon: 'link', run: () => { video.pause(); problem('在平板上的播放器 app 開啟這支影片。', false); } },
    c.episode ? { text: '標記看過並播下一集', icon: 'check', run: async () => { try { await call('watched.set', { type: 'episode', id: c.episode.id, watched: true }); S.failed = true; c.nextMediaId ? playMedia(c.nextMediaId) : close(); } catch (e) { toastErr(e); } } } : null,
    { text: '播放資訊', icon: 'info', run: () => toast([S.info?.name, ...(S.info?.tracks || []).filter((t) => t.kind !== 'subtitle').map((t) => t.label + (t.width ? ` ${t.width}×${t.height}` : '')), S.info ? `${(S.info.size / 1e6).toFixed(0)} MB` : null].filter(Boolean).join('  ·  '), { timeout: 8000 }) },
  ]);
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
  const c = S.ctx;
  const tab = (n, l) => h('button.tab' + (S.side === n ? '.active' : ''), { onclick: () => { S.side = n; renderSide(); } }, l);
  const content = h('div.content');
  clear(el.side).append(h('div.tabs', tab('episodes', '集數'), tab('comments', '評分與留言'), h('span.spacer'), pbtn('x', '關閉', () => toggleSide(S.side))), content);
  if (S.side === 'episodes') {
    if (!S.work) return void content.append(h('div.spinner'));
    for (const s of S.work.seasons) {
      if (!s.episodes.length) continue;
      content.append(h('div.muted', { style: { margin: '14px 4px 6px', fontSize: '12px' } }, s.season.title || (s.season.number === 0 ? '特別篇' : `第 ${s.season.number} 季`)));
      for (const e of s.episodes) {
        const m = e.media.find((x) => !x.missing), cur = e.media.some((x) => x.id === c.media.id), p = e.progress;
        content.append(h('div.ep' + (p?.finished ? '.watched' : '') + (cur ? '.current' : '') + (m ? '' : '.missing'), { onclick: () => m && !cur && playMedia(m.id) },
          h('div.no', ['main', 'movie'].includes(e.kind) ? e.number ?? '•' : e.kind.toUpperCase() + (e.number ?? '')),
          h('div', h('div.t.ellipsis', e.title || (e.number != null ? `第 ${e.number} 集` : m?.title || '')), p && !p.finished && p.duration ? h('div.pbar', h('i', { style: { width: (p.position / p.duration) * 100 + '%' } })) : null),
          h('div.right', e.score != null ? fmtScore(e.score) : '')));
      }
    }
    content.querySelector('.current')?.scrollIntoView({ block: 'center' });
  } else {
    content.append(h('div.rate-box', h('div.muted', { style: { fontSize: '12px', marginBottom: '6px' } }, '這一集的評分'), rating({ type: c.targetType, id: c.targetId, value: c.score, onChange: (v) => (c.score = v) })));
    const scopes = [{ type: c.targetType, id: c.targetId, label: '本集' }];
    if (c.season) scopes.push({ type: 'season', id: c.season.id, label: '本季', children: true });
    if (c.work) scopes.push({ type: 'work', id: c.work.id, label: '整部', children: true });
    const box = comments({ type: c.targetType, id: c.targetId, scopes, getTime: () => video.currentTime, compact: true, onSeek: (t, cm) => (cm.targetType === 'episode' && c.episode && cm.targetId !== c.episode.id ? toast('這則留言屬於另一集') : seekTo(t)) });
    content.append(box);
    S.reloadComments = () => box.isConnected && box.reload();
  }
}
async function refreshMarks() { if (S.visible && S.ctx) { S.ctx.marks = await call('timeline.marks', { mediaId: S.ctx.media.id }).catch(() => S.ctx.marks); decor(); } }

function quickComment() {
  const c = S.ctx; // the comment belongs to this video, even if another one starts before it is sent
  const t = video.currentTime;
  const resume = !video.paused;
  video.pause();
  const ta = h('textarea.textarea', { value: `@${fmtClock(t)} `, rows: 3 });
  const done = () => { wrap.remove(); if (resume) play(); };
  const submit = async () => {
    if (ta.disabled) return;
    ta.disabled = true; // Enter pressed twice is still one comment
    try {
      await call('comments.add', { type: c.targetType, id: c.targetId, body: ta.value });
      refreshMarks(); S.reloadComments?.(); osd('已留言'); done();
    } catch (e) { ta.disabled = false; toastErr(e); }
  };
  ta.onkeydown = (e) => { e.stopPropagation(); if (e.key === 'Escape') done(); if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) submit(); };
  const wrap = h('div.pl-quick-comment', h('div.muted', { style: { fontSize: '12px', marginBottom: '8px' } }, `在 ${fmtClock(t)} 留言，可以改成 @${fmtClock(t)}-${fmtClock(t + 30)} 標記一段`), ta,
    h('div.row', { style: { justifyContent: 'flex-end', marginTop: '8px' } }, h('button.btn.ghost', { onclick: done }, '取消'), h('button.btn.primary', { onclick: submit }, '留言')));
  el.root.querySelector('.pl-quick-comment')?.remove();
  el.root.append(wrap);
  ta.focus();
  ta.selectionStart = ta.selectionEnd = ta.value.length;
}

// Tablets with a keyboard get the desktop's shortcuts, as far as a browser can do them.
function registerKeys() {
  const K = (id, fn) => keys.on('player', id, (k) => { wake(video.paused); fn(k); });
  const small = () => set('player.seekSmall', 5), large = () => set('player.seekLarge', 10);
  const by = (s) => { jump(s); osd(`${s > 0 ? '+' : '−'}${Math.abs(s)} 秒`); };
  const vol = (d) => { video.muted = false; video.volume = Math.max(0, Math.min(1, Math.round((video.volume + d) * 100) / 100)); osd(`音量 ${Math.round(video.volume * 100)}%`); };
  const speed = (v) => { setSpeed(v); osd(`速度 ${fmtSpeed(video.playbackRate)}`); };
  K('togglePause', togglePlay);
  K('seekBack', () => by(-small())); K('seekFwd', () => by(small()));
  K('seekBackLarge', () => by(-large())); K('seekFwdLarge', () => by(large()));
  K('frameBack', () => seekTo(video.currentTime - 1 / 24)); K('frameFwd', () => seekTo(video.currentTime + 1 / 24));
  K('seekStart', () => seekTo(0)); K('seekEnd', () => seekTo(duration() - 1));
  K('seekPercent', (k) => { const n = +k.slice(-1); seekTo((duration() * n) / 10); osd(`${n * 10}%`); });
  K('volUp', () => vol(0.05)); K('volDown', () => vol(-0.05)); K('volUpFine', () => vol(0.01)); K('volDownFine', () => vol(-0.01));
  K('mute', () => { video.muted = !video.muted; osd(video.muted ? '靜音' : '取消靜音'); });
  K('speedUp', () => speed(video.playbackRate + 0.1)); K('speedDown', () => speed(video.playbackRate - 0.1)); K('speedReset', () => speed(1));
  K('fullscreen', toggleFullscreen);
  K('exit', back);
  K('nextEp', () => (S.ctx?.nextMediaId ? playMedia(S.ctx.nextMediaId) : osd('沒有下一集')));
  K('prevEp', () => (S.ctx?.prevMediaId ? playMedia(S.ctx.prevMediaId) : osd('沒有上一集')));
  K('chapterNext', () => { const c = S.info?.chapters.find((x) => x.time > video.currentTime + 1); if (c) seekTo(c.time); });
  K('chapterPrev', () => { const c = [...(S.info?.chapters || [])].reverse().find((x) => x.time < video.currentTime - 2); seekTo(c?.time ?? 0); });
  K('skip', doSkip);
  K('subCycle', () => { const i = S.subIndex + 1 >= S.subs.length ? -1 : S.subIndex + 1; pickSub(i); osd(i < 0 ? '字幕關閉' : `字幕：${S.subs[i].title || S.subs[i].lang || i + 1}`); });
  K('subToggle', () => { subView.el.hidden = !subView.el.hidden; });
  K('loopFile', () => { video.loop = !video.loop; osd(video.loop ? '單集循環：開' : '單集循環：關'); });
  K('comment', quickComment);
  K('panelEpisodes', () => toggleSide('episodes')); K('panelComments', () => toggleSide('comments'));
}

export function init() {
  build();
  registerKeys();
  keys.setPlayerActive(isActive);
  // Only a real mouse: a tap also sends mousemove, which would undo the tap's own show/hide.
  el.root.addEventListener('pointermove', (e) => { if (e.pointerType === 'mouse') wake(video.paused); });
  bus.on('commented', refreshMarks);
}

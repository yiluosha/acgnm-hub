// Comics and illustrations: one page, two pages or a strip to scroll, with zoom and pan.
import { h, clear } from '../../util.js';
import { pageUrl } from '../../api.js';

const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const SHIFT = 'acgnm.reader.shift'; // volumes whose double pages start one page later

/**
 * host: { book, mediaId, opt(name), kind, moved(position, {end}), atEnd(), atStart(), toggleBars(), endCard(), menu(event, page), redraw() }
 */
export function pagesView(host) {
  const { book, mediaId } = host;
  const pages = book.pages;
  const n = pages.length;
  const url = (i) => pageUrl(mediaId, i, book.version);
  const measured = new Map(); // sizes the server couldn't read from the file
  const size = (i) => (pages[i].w ? pages[i] : measured.get(i) || { w: 700, h: 1000 });
  const ratio = (i) => size(i).w / size(i).h;
  const wide = (i) => ratio(i) > 1.15;

  const root = h('div.rd-pages');
  let mode = null; // single | double | scroll
  let token = 0;
  let page = Math.min(Math.max(0, host.start || 0), Math.max(0, n - 1));
  let ro = null, io = null, gone = false;

  const shifts = () => { try { return JSON.parse(localStorage.getItem(SHIFT)) || {}; } catch { return {}; } };
  let shift = !!shifts()[mediaId];
  const rtl = () => host.opt('dir') !== 'ltr';

  function pickMode() {
    const m = host.opt('mode');
    if (m && m !== 'auto') return m;
    if (host.kind === 'illustration' && n < 2) return 'single';
    // Only sizes that are known; a few are enough when they had to be measured.
    const r = pages.map((_, i) => i).filter((i) => pages[i].w || measured.has(i)).map(ratio).sort((a, b) => a - b);
    if (n > 1 && r.length >= Math.min(3, n) && r[r.length >> 1] < 0.45) return 'scroll'; // long strips
    if (host.kind === 'illustration') return 'single';
    return n > 2 && root.clientWidth > root.clientHeight * 1.12 ? 'double' : 'single';
  }

  // ───────── single and double pages ─────────
  const stage = h('div.rd-stage');
  const canvas = h('div.rd-canvas');
  let spreads = [], cur = 0;
  let aim = 0; // the page the current spread was opened for
  let z = 1, x = 0, y = 0, base = { w: 1, h: 1 };
  const cache = new Map(); // page → Image, so the next ones appear at once

  function buildSpreads() {
    if (mode === 'single') { spreads = pages.map((_, i) => [i]); return; }
    spreads = [];
    let i = 0;
    if (host.opt('coverAlone') && n > 1) spreads.push([i++]);
    if (shift && i < n) spreads.push([i++]);
    while (i < n) {
      if (wide(i) || i + 1 >= n || wide(i + 1)) spreads.push([i++]);
      else { spreads.push([i, i + 1]); i += 2; }
    }
  }
  const spreadOf = (p) => Math.max(0, spreads.findIndex((s) => s.includes(p)));

  function load(i) {
    let img = cache.get(i);
    if (!img) {
      img = new Image();
      img.decoding = 'async';
      img.src = url(i);
      img.ready = img.decode().then(() => {
        if (!pages[i].w && img.naturalWidth) { measured.set(i, { w: img.naturalWidth, h: img.naturalHeight }); remeasure(); }
      }).catch(() => { img.failed = true; });
      cache.set(i, img);
    }
    return img;
  }
  /** A size came in: pages may pair differently now, or turn out to be a long strip. */
  function remeasure() {
    if (gone || mode === 'scroll') return;
    if (pickMode() !== mode) { apply(aim); return host.redraw(); }
    const was = String(spreads[cur]);
    buildSpreads();
    cur = spreadOf(aim);
    if (String(spreads[cur]) === was) layout(); else showSpread(cur, 0, 'start', aim);
  }
  function trim() {
    const near = new Set([-2, -1, 0, 1, 2, 3].flatMap((d) => spreads[cur + d] || []));
    for (const i of cache.keys()) if (!near.has(i)) cache.delete(i);
  }

  async function showSpread(k, from = 0, corner = 'start', want = null) {
    const my = ++token;
    cur = Math.min(Math.max(0, k), spreads.length - 1);
    page = spreads[cur][0];
    aim = want ?? (from < 0 ? spreads[cur].at(-1) : page);
    report();
    const imgs = spreads[cur].map(load);
    const all = Promise.all(imgs.map((i) => i.ready));
    const quick = await Promise.race([all.then(() => true), wait(140).then(() => false)]);
    if (my !== token) return;
    const box = h('div.rd-spread' + (rtl() ? '.rtl' : '') + (from && host.opt('animate') ? (from > 0 === rtl() ? '.in-left' : '.in-right') : ''),
      spreads[cur].map((i) => {
        // The cached picture itself can't be in two places; a second <img> with the same address is instant.
        const img = h('img', { src: url(i), draggable: 'false', alt: `第 ${i + 1} 頁` });
        const cell = h('div.rd-page', img);
        cell.dataset.page = i;
        const bad = () => cell.replaceChildren(h('div.rd-bad', `第 ${i + 1} 頁讀不出來`));
        if (cache.get(i)?.failed) bad(); else img.onerror = bad;
        return cell;
      }));
    clear(canvas).append(box);
    layout(corner);
    if (!quick) {
      stage.classList.add('loading');
      all.then(() => my === token && stage.classList.remove('loading'));
    } else stage.classList.remove('loading');
    [1, 2, -1].forEach((d) => (spreads[cur + d] || []).forEach(load));
    trim();
  }

  /** Work out the size at zoom 1 and put the content inside the window again. */
  function layout(corner) {
    if (mode === 'scroll' || !spreads.length) return;
    const W = stage.clientWidth, H = stage.clientHeight;
    if (!W || !H) return;
    const s = spreads[cur];
    const R = s.reduce((a, i) => a + ratio(i), 0);
    const fit = host.opt('fit');
    let ph = Math.min(H, W / R);
    if (fit === 'width') ph = W / R;
    if (fit === 'height') ph = H;
    if (fit === 'original') ph = Math.max(...s.map((i) => size(i).h)) / devicePixelRatio;
    base = { w: ph * R, h: ph };
    [...canvas.querySelectorAll('.rd-page')].forEach((c) => { c.style.width = (ratio(+c.dataset.page) / R) * 100 + '%'; });
    if (corner) { x = rtl() ? -1e9 : 0; y = corner === 'end' ? -1e9 : 0; }
    place();
  }
  function place() {
    const W = stage.clientWidth, H = stage.clientHeight, w = base.w * z, hh = base.h * z;
    x = w <= W ? (W - w) / 2 : Math.min(0, Math.max(W - w, x));
    y = hh <= H ? (H - hh) / 2 : Math.min(0, Math.max(H - hh, y));
    canvas.style.width = w + 'px';
    canvas.style.height = hh + 'px';
    canvas.style.transform = `translate(${x}px, ${y}px)`;
    stage.classList.toggle('pan', w > W + 1 || hh > H + 1);
  }
  const bigX = () => base.w * z > stage.clientWidth + 1;
  const bigY = () => base.h * z > stage.clientHeight + 1;
  function pan(dx, dy) {
    const [ox, oy] = [x, y];
    x += dx; y += dy;
    place();
    return Math.abs(x - ox) > 0.5 || Math.abs(y - oy) > 0.5;
  }
  function zoomAt(cx, cy, nz) {
    const r = stage.getBoundingClientRect();
    cx -= r.left; cy -= r.top;
    nz = Math.min(8, Math.max(0.25, nz));
    if (Math.abs(nz - 1) < 0.03) nz = 1;
    x = cx - ((cx - x) / z) * nz;
    y = cy - ((cy - y) / z) * nz;
    z = nz;
    place();
  }

  function turn(d) {
    const k = cur + d;
    if (k >= spreads.length) return host.atEnd();
    if (k < 0) return host.atStart();
    showSpread(k, d, d > 0 ? 'start' : 'end');
  }

  function wireStage() {
    let acc = 0, last = 0, panned = 0;
    stage.addEventListener('wheel', (e) => {
      e.preventDefault();
      if (e.ctrlKey) return zoomAt(e.clientX, e.clientY, z * Math.exp(-e.deltaY * 0.0022));
      const unit = e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? stage.clientHeight : 1;
      const now = performance.now();
      if ((bigX() || bigY()) && pan(-e.deltaX * unit, -e.deltaY * unit)) { panned = now; acc = 0; return; }
      if (!host.opt('wheelTurns') || now - panned < 260) return;
      if (now - last > 400) acc = 0;
      acc += e.deltaY * unit;
      if (Math.abs(acc) >= 50 && now - last > 170) { turn(Math.sign(acc)); acc = 0; last = now; } else if (!acc) last = now;
    }, { passive: false });

    const pts = new Map();
    let start = null, pinch = null, moved = false, tapTimer = 0, lastTap = null;
    stage.addEventListener('pointerdown', (e) => {
      if (e.pointerType === 'mouse' && e.button !== 0) return;
      stage.setPointerCapture(e.pointerId);
      pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (pts.size === 1) { start = { x: e.clientX, y: e.clientY, px: x, py: y, t: performance.now() }; moved = false; }
      if (pts.size === 2) pinch = grip();
    });
    const grip = () => { const [a, b] = [...pts.values()]; return { d: Math.hypot(a.x - b.x, a.y - b.y) || 1, cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2 }; };
    stage.addEventListener('pointermove', (e) => {
      if (!pts.has(e.pointerId)) return;
      pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (pts.size >= 2 && pinch) {
        const g = grip();
        zoomAt(g.cx, g.cy, z * (g.d / pinch.d));
        pan(g.cx - pinch.cx, g.cy - pinch.cy);
        pinch = g;
        moved = true;
        start = null;
        return;
      }
      if (!start) return;
      const dx = e.clientX - start.x, dy = e.clientY - start.y;
      if (!moved && Math.hypot(dx, dy) < (e.pointerType === 'mouse' ? 4 : 9)) return;
      moved = true;
      if (bigX() || bigY()) { x = start.px + dx; y = start.py + dy; place(); }
      // A finger moving sideways drags the page along, so the turn feels attached to it.
      if (!bigX() && e.pointerType !== 'mouse') canvas.style.transform = `translate(${x + dx * 0.55}px, ${y}px)`;
    });
    const up = (e) => {
      if (!pts.delete(e.pointerId)) return;
      if (pts.size) { pinch = pts.size === 2 ? grip() : null; start = null; return; }
      pinch = null;
      if (!start) return void (z < 1 && zoomAt(innerWidth / 2, innerHeight / 2, 1));
      const dx = e.clientX - start.x, dy = e.clientY - start.y, dt = performance.now() - start.t;
      start = null;
      if (e.type === 'pointercancel') return place();
      if (!moved) { if (dt < 500) tap(e); return; }
      place();
      if (!bigX() && e.pointerType !== 'mouse' && Math.abs(dx) > 48 && Math.abs(dx) > Math.abs(dy) * 1.2) turn(dx > 0 === rtl() ? 1 : -1);
    };
    stage.addEventListener('pointerup', up);
    stage.addEventListener('pointercancel', up);
    stage.addEventListener('contextmenu', (e) => {
      const p = e.target.closest('.rd-page')?.dataset.page;
      e.preventDefault();
      host.menu(e, p != null ? +p : page);
    });

    function tap(e) {
      const r = stage.getBoundingClientRect(), fx = (e.clientX - r.left) / r.width;
      if (host.opt('clickZones') && (fx < 0.3 || fx > 0.7)) return turn(fx < 0.3 === rtl() ? 1 : -1);
      const now = performance.now();
      if (lastTap && now - lastTap.t < 290 && Math.hypot(e.clientX - lastTap.x, e.clientY - lastTap.y) < 40) {
        clearTimeout(tapTimer);
        lastTap = null;
        return zoomAt(e.clientX, e.clientY, z > 1.05 ? 1 : 2.2);
      }
      lastTap = { t: now, x: e.clientX, y: e.clientY };
      tapTimer = setTimeout(() => host.toggleBars(), 240);
    }
  }

  // ───────── strip ─────────
  const strip = h('div.rd-strip', { tabindex: -1 });
  let cells = [], tail = null, raf = 0;

  function buildStrip() {
    clear(strip);
    io?.disconnect();
    // Only what is near the window is loaded; what is far away gives its memory back.
    io = new IntersectionObserver((es) => es.forEach((e) => {
      const img = e.target.firstChild;
      if (e.isIntersecting) { if (!img.src) img.src = url(+e.target.dataset.page); } else if (img.src) img.removeAttribute('src');
    }), { root: strip, rootMargin: '250% 0px' });
    cells = pages.map((_, i) => {
      const s = size(i);
      const img = h('img', { alt: `第 ${i + 1} 頁`, draggable: 'false', decoding: 'async' });
      const c = h('div.rd-cell', { style: { aspectRatio: `${s.w} / ${s.h}` } }, img);
      c.dataset.page = i;
      if (!pages[i].w) img.onload = () => { measured.set(i, { w: img.naturalWidth, h: img.naturalHeight }); c.style.aspectRatio = `${img.naturalWidth} / ${img.naturalHeight}`; };
      img.onerror = () => { if (img.getAttribute('src')) c.classList.add('bad'); };
      io.observe(c);
      return c;
    });
    tail = h('div.rd-tail', host.endCard());
    strip.append(...cells, tail);
    stripWidth();
  }
  function stripWidth() {
    const fit = host.opt('fit');
    const W = strip.clientWidth || root.clientWidth, H = root.clientHeight;
    const r = ratio(Math.min(page, n - 1));
    let w = Math.min(W, 900);
    if (fit === 'width') w = W;
    if (fit === 'height') w = Math.min(W, H * r);
    if (fit === 'original') w = Math.max(...pages.slice(0, 40).map((_, i) => size(i).w)) / devicePixelRatio;
    strip.style.setProperty('--w', Math.round(w * z) + 'px');
    strip.style.setProperty('--gap', (host.opt('gap') || 0) + 'px');
  }
  function stripPage() {
    // The page at 40 % of the window; offsets are sorted, so halving finds it.
    const line = strip.scrollTop + strip.clientHeight * 0.4;
    let lo = 0, hi = n - 1;
    while (lo < hi) { const m = (lo + hi + 1) >> 1; if (cells[m].offsetTop <= line) lo = m; else hi = m - 1; }
    return lo;
  }
  const stripEnd = () => tail.offsetTop <= strip.scrollTop + strip.clientHeight + 4;
  strip.addEventListener('scroll', () => {
    cancelAnimationFrame(raf);
    raf = requestAnimationFrame(() => { if (mode === 'scroll') { page = stripPage(); report(); } });
  }, { passive: true });
  strip.addEventListener('wheel', (e) => { if (e.ctrlKey) { e.preventDefault(); view.zoom(e.deltaY < 0 ? 1 : -1); } }, { passive: false });
  strip.addEventListener('click', (e) => { if (!e.target.closest('.rd-tail')) host.toggleBars(); });
  strip.addEventListener('contextmenu', (e) => { e.preventDefault(); host.menu(e, +(e.target.closest('.rd-cell')?.dataset.page ?? page)); });

  // ───────── both ─────────
  function report() {
    const end = mode === 'scroll' ? stripEnd() : spreads[cur]?.includes(n - 1);
    host.moved(mode === 'scroll' && end ? n - 1 : page, { end });
  }
  function apply(keep = page) {
    const m = pickMode();
    const changed = m !== mode;
    mode = m;
    token++;
    root.dataset.bg = host.opt('background') || 'black';
    if (m === 'scroll') {
      if (changed) clear(root).append(strip);
      buildStrip();
      strip.scrollTop = cells[keep]?.offsetTop ?? 0;
      page = keep;
      report();
    } else {
      if (changed) { io?.disconnect(); clear(root).append(stage); }
      buildSpreads();
      showSpread(spreadOf(keep), 0, 'start', keep);
    }
  }

  const view = {
    el: root,
    total: n,
    get mode() { return mode; },
    get shifted() { return shift; },
    rtl: () => mode !== 'scroll' && rtl(),
    mount() {
      stage.append(canvas);
      wireStage();
      apply();
      let first = true;
      ro = new ResizeObserver(() => {
        if (first) { first = false; return; }
        if (pickMode() !== mode) apply(); else if (mode === 'scroll') { const p = page; stripWidth(); strip.scrollTop = cells[p]?.offsetTop ?? 0; } else layout();
      });
      ro.observe(root);
    },
    destroy() { gone = true; token++; ro?.disconnect(); io?.disconnect(); cache.clear(); strip.replaceChildren(); },
    position: () => page,
    label(p = page) {
      const s = p === page && mode === 'double' ? spreads[cur] : [p];
      return s.length > 1 ? `${s[0] + 1}–${s[1] + 1}` : String(p + 1);
    },
    goTo(p) {
      p = Math.min(n - 1, Math.max(0, Math.round(p)));
      if (mode === 'scroll') strip.scrollTop = cells[p].offsetTop;
      else { const k = spreadOf(p); showSpread(k, Math.sign(k - cur), 'start', p); }
    },
    forward() {
      if (mode === 'scroll') { stripEnd() && strip.scrollTop + strip.clientHeight >= strip.scrollHeight - 4 ? host.atEnd() : strip.scrollBy({ top: strip.clientHeight * 0.86, behavior: host.opt('animate') ? 'smooth' : 'auto' }); return; }
      if (bigY() && pan(0, -stage.clientHeight * 0.85)) return;
      turn(1);
    },
    backward() {
      if (mode === 'scroll') { strip.scrollTop <= 0 ? host.atStart() : strip.scrollBy({ top: -strip.clientHeight * 0.86, behavior: host.opt('animate') ? 'smooth' : 'auto' }); return; }
      if (bigY() && pan(0, stage.clientHeight * 0.85)) return;
      turn(-1);
    },
    down(d) {
      if (mode === 'scroll') return void strip.scrollBy({ top: d * 140 });
      if (bigY() && pan(0, -d * 120)) return;
      turn(d);
    },
    side(d) { // −1 left, +1 right
      if (mode === 'scroll') return this.goTo(page + d);
      if (bigX() && z > 1 && pan(-d * 160, 0)) return;
      turn(rtl() ? -d : d);
    },
    jump(d) { this.goTo(d < 0 ? 0 : n - 1); },
    zoom(d) {
      if (mode === 'scroll') {
        const p = page, off = strip.scrollTop - cells[p].offsetTop, was = cells[p].offsetHeight;
        z = d === 0 ? 1 : Math.min(3, Math.max(0.3, z * (d > 0 ? 1.12 : 1 / 1.12)));
        stripWidth();
        strip.scrollTop = cells[p].offsetTop + off * (cells[p].offsetHeight / was);
      } else {
        const r = stage.getBoundingClientRect();
        zoomAt(r.left + r.width / 2, r.top + r.height / 2, d === 0 ? 1 : z * (d > 0 ? 1.25 : 0.8));
      }
      return Math.round(z * 100) + '%';
    },
    toggleShift() {
      shift = !shift;
      const s = shifts();
      if (shift) s[mediaId] = 1; else delete s[mediaId];
      localStorage.setItem(SHIFT, JSON.stringify(s));
      apply();
      return shift;
    },
    /** After a setting changed. */
    refresh() { apply(); },
  };
  return view;
}

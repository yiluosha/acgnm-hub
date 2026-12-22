// Novels: a chapter at a time, across or vertical, alone or with the other language beside it.
import { h, clear, toastErr } from '../../util.js';
import { call, pageUrl } from '../../api.js';
import { icon } from '../../icons.js';

const kana = /[\u3041-\u30fa]/;

/**
 * host: { book, mediaId, opt(name), pair() → version or null, moved(position, {end}), atEnd(), atStart(),
 *         toggleBars(), endCard(), menu(event, paragraph), pinned() }
 */
export function novelView(host) {
  const { book, mediaId } = host;
  const text = book.text;
  const chapters = text.chapters;
  const root = h('div.rd-novel', { tabindex: -1 });
  const art = h('article.rd-text');
  root.append(art);
  const cache = new Map();
  let c = 0, token = 0, cur = Math.min(Math.max(0, host.start || 0), Math.max(0, text.total - 1));
  let ro = null, raf = 0, pin = null;
  let alone = false; // the other version can't be opened

  const chapterOf = (i) => { let k = chapters.findIndex((x) => i < x.start + x.len); return k < 0 ? chapters.length - 1 : k; };
  const vertical = () => !!host.opt('vertical');
  const both = () => !alone && (host.pair() || text.mixed) && host.opt('bilingual') !== 'a';

  // ───────── content ─────────
  const key = (k) => `${k}|${both() ? host.pair()?.id || 'split' : ''}`;
  function fetchChapter(k) {
    if (k < 0 || k >= chapters.length) return null;
    const id = key(k);
    if (!cache.has(id)) {
      const p = call('read.chapter', { mediaId, chapter: k, pairId: both() ? host.pair()?.id : undefined, split: both() && !host.pair() });
      p.catch(() => cache.delete(id));
      cache.set(id, p);
      if (cache.size > 8) cache.delete(cache.keys().next().value);
    }
    return cache.get(id);
  }

  const run = (r) => {
    if (typeof r === 'string') return r;
    let n = r.r ? h('ruby', r.t, h('rp', '（'), h('rt', r.r), h('rp', '）')) : document.createTextNode(r.t);
    if (r.b) n = h('b', n);
    if (r.i) n = h('i', n);
    return n;
  };
  function block([i, b], lang, media) {
    const guess = lang || (kana.test(typeof b === 'string' ? b : (b.r || []).map((r) => r.t || r).join('')) ? 'ja' : 'zh-Hant');
    let el;
    if (typeof b === 'string') el = h('p', b);
    else if (b.k === 'h') el = h('h' + Math.min(4, (b.l || 1) + 1), b.r.map(run));
    else if (b.k === 'img') el = h('p.pic', h('img', { src: pageUrl(media, b.n, media === mediaId ? book.version : 0), alt: '', onerror: (e) => e.target.remove() }));
    else if (b.k === 'hr') el = h('p.rule', '＊　＊　＊');
    else el = h('p', b.r.map(run));
    el.lang = guess;
    el.dataset.i = i;
    return el;
  }

  async function show(k, { at, end = false } = {}) {
    const my = ++token;
    k = Math.min(Math.max(0, k), chapters.length - 1);
    let d;
    try {
      const slow = setTimeout(() => my === token && root.classList.add('loading'), 180);
      d = await fetchChapter(k);
      clearTimeout(slow);
    } catch (e) { root.classList.remove('loading'); toastErr(e); return; }
    if (my !== token) return;
    root.classList.remove('loading');
    c = k;
    if (d.pairError && !alone) { alone = true; cache.clear(); toastErr(`譯文打不開，只顯示原文：${d.pairError}`); }
    clear(art);
    const p = host.pair();
    if (d.rows) {
      // In a file with both languages, paragraphs on this side are Japanese even without kana.
      const la = ([, b]) => (p ? text.lang : typeof b === 'string' || b.k === 'p' ? 'ja' : null), lb = p?.lang;
      for (const r of d.rows) {
        const row = h('div.rd-row', h('div.a', r.a.map((x) => block(x, la(x), mediaId))), h('div.b', r.b.map((x) => block(x, lb, p?.id ?? mediaId))));
        if (!r.a.length) row.classList.add('only-b');
        if (!r.b.length) row.classList.add('only-a');
        art.append(row);
      }
    } else for (const b of d.blocks) art.append(block(b, text.mixed ? null : text.lang, mediaId));
    if (!art.firstChild) art.append(h('p.muted', '（這一段是空的）'));
    const next = chapters[k + 1];
    art.append(h('div.rd-tail', next
      ? h('button.btn.lg', { onclick: () => show(k + 1), html: '下一章　' + icon('right') }, h('span.muted', next.title))
      : host.endCard()));
    look();
    if (end) toEnd(); else if (at != null) toBlock(at); else toStart();
    report();
    // Pictures change where things are; keep the place until they are in.
    if (at != null) art.querySelectorAll('img').forEach((im) => im.addEventListener('load', () => my === token && !root.dataset.touched && toBlock(at), { once: true }));
    delete root.dataset.touched;
    fetchChapter(k + 1);
  }

  function look() {
    const o = host.opt;
    const narrow = root.clientWidth < 760;
    let bi = both() ? o('bilingual') || 'side' : 'none';
    if (bi === 'side' && (narrow || vertical())) bi = 'stack';
    root.dataset.bi = bi;
    root.dataset.theme = o('novelTheme') || 'app';
    root.dataset.font = o('novelFont') || 'serif';
    root.classList.toggle('vertical', vertical());
    root.classList.toggle('no-ruby', !o('novelRuby'));
    root.style.setProperty('--size', (o('novelSize') || 18) + 'px');
    root.style.setProperty('--line', o('novelLine') || 1.9);
    root.style.setProperty('--width', (o('novelWidth') || 760) + 'px');
  }

  // ───────── place ─────────
  const box = () => root.getBoundingClientRect();
  const marks = () => [...art.querySelectorAll(root.dataset.bi === 'none' ? '[data-i]' : '.a [data-i]')];
  /** First paragraph that is still partly visible. */
  function here() {
    const r = box(), v = vertical();
    const els = marks();
    let lo = 0, hi = els.length - 1;
    const past = (el) => { const e = (el.offsetParent ? el : el.closest('.rd-row')).getBoundingClientRect(); return v ? e.left >= r.right - 40 : e.bottom <= r.top + 40; };
    while (lo < hi) { const m = (lo + hi) >> 1; if (past(els[m])) lo = m + 1; else hi = m; }
    return els[lo] ? +els[lo].dataset.i : chapters[c].start;
  }
  function toBlock(i) {
    const els = marks();
    const el = els.find((e) => +e.dataset.i >= i) || els[els.length - 1];
    if (el) toEl(el); else toStart();
  }
  const shown = (el) => (el.offsetParent ? el : el.closest('.rd-row'));
  function toEl(el) {
    const row = shown(el).getBoundingClientRect(), r = box();
    if (vertical()) root.scrollLeft += row.right - r.right + 36; else root.scrollTop += row.top - r.top - 36;
  }
  const max = () => (vertical() ? root.scrollWidth - root.clientWidth : root.scrollHeight - root.clientHeight);
  const pos = () => (vertical() ? -root.scrollLeft : root.scrollTop); // right-to-left scrolling counts down from 0
  const by = (d, smooth = true) => root.scrollBy({ [vertical() ? 'left' : 'top']: vertical() ? -d : d, behavior: smooth && host.opt('animate') ? 'smooth' : 'auto' });
  const toStart = () => { root.scrollTop = 0; root.scrollLeft = 0; };
  const toEnd = () => { if (vertical()) root.scrollLeft = -max(); else root.scrollTop = max(); };
  const atBottom = () => pos() >= max() - 3;

  function report() {
    cur = here();
    const last = c === chapters.length - 1 && atBottom();
    host.moved(last ? text.total - 1 : cur, { end: last });
  }
  root.addEventListener('scroll', () => { cancelAnimationFrame(raf); raf = requestAnimationFrame(report); }, { passive: true });
  root.addEventListener('wheel', (e) => {
    root.dataset.touched = 1;
    if (e.ctrlKey) { e.preventDefault(); return host.fontSize(e.deltaY < 0 ? 1 : -1); }
    if (vertical() && !e.deltaX) { e.preventDefault(); by(e.deltaMode === 1 ? e.deltaY * 32 : e.deltaY, false); }
  }, { passive: false });
  root.addEventListener('touchstart', () => { root.dataset.touched = 1; }, { passive: true });

  root.addEventListener('click', (e) => {
    if (e.target.closest('button, a, input, .rd-tail')) return;
    const p = e.target.closest('[data-i]');
    if (root.classList.contains('pinning')) return pinClick(p);
    if (String(getSelection()).trim()) return;
    const row = e.target.closest('.rd-row');
    if (root.dataset.bi === 'tap' && row && p) return void row.classList.toggle('open');
    if (host.opt('clickZones') && !p) {
      // Only the empty margins turn pages, so a click on the text never moves it.
      const r = box(), f = vertical() ? (e.clientY - r.top) / r.height : (e.clientX - r.left) / r.width;
      if (f > 0.75) return view.forward();
      if (f < 0.25) return view.backward();
    }
    host.toggleBars();
  });
  root.addEventListener('contextmenu', (e) => {
    if (matchMedia('(hover:none)').matches || String(getSelection()).trim()) return; // long press selects text
    const p = e.target.closest('[data-i]');
    if (!p) return;
    e.preventDefault();
    host.menu(e, +p.dataset.i, p.closest('.b') ? 'b' : 'a');
  });

  // ───────── pairs set by hand ─────────
  function pinClick(p) {
    if (!p) return;
    const side = p.closest('.b') ? 'b' : 'a';
    art.querySelectorAll('.pick.' + side + '-pick').forEach((x) => x.classList.remove('pick', side + '-pick'));
    p.classList.add('pick', side + '-pick');
    pin = { ...pin, [side]: +p.dataset.i };
    host.pinStep(pin);
    if (pin.a == null || pin.b == null) return;
    const { a, b } = pin;
    pin = null;
    call('read.pin', { mediaId, pairId: host.pair().id, a, b }).then(() => { cache.clear(); return show(c, { at: a }); }).then(() => host.pinStep(null)).catch(toastErr);
  }

  const view = {
    el: root,
    total: text.total,
    rtl: () => vertical(),
    mount() {
      look();
      show(chapterOf(cur), { at: cur });
      let w = root.clientWidth;
      ro = new ResizeObserver(() => { if (Math.abs(root.clientWidth - w) < 2) return; w = root.clientWidth; const i = cur; look(); toBlock(i); });
      ro.observe(root);
    },
    destroy() { token++; ro?.disconnect(); clear(art); cache.clear(); },
    position: () => cur,
    chapter: () => c,
    chapterOf,
    label: (p = cur) => Math.round(((p + 1) / text.total) * 100) + '%',
    /** Paragraph of the other version next to the one being read, for switching sides. */
    pairPosition() {
      const row = art.querySelector(`.a [data-i="${cur}"]`)?.closest('.rd-row');
      for (let r = row; r; r = r.previousElementSibling) { const b = r.querySelector('.b [data-i]'); if (b) return +b.dataset.i; }
      return null;
    },
    words: (i) => (art.querySelector(`.a [data-i="${i}"], .rd-text > [data-i="${i}"]`)?.textContent || '').trim().slice(0, 28),
    /** `other`: go to this paragraph of the other version, which stands next to `i`. */
    goTo(i, flash = false, other = null) {
      i = Math.min(text.total - 1, Math.max(0, Math.round(i)));
      const k = chapterOf(i);
      const mark = () => {
        if (!flash) return;
        let e = other != null ? art.querySelector(`.b [data-i="${other}"]`) : null;
        // A file with both languages has one numbering for the two sides.
        e ||= marks().find((x) => +x.dataset.i === i) || (host.pair() ? null : art.querySelector(`[data-i="${i}"]`));
        if (!e) return;
        if (root.dataset.bi === 'tap' && e.closest('.b')) e.closest('.rd-row').classList.add('open');
        toEl(e);
        e = shown(e);
        e.classList.add('found');
        setTimeout(() => e.classList.remove('found'), 1600);
      };
      if (k === c && art.firstChild) { toBlock(i); mark(); report(); } else show(k, { at: i }).then(mark);
    },
    openChapter: (k) => show(k),
    forward() {
      if (atBottom()) return c + 1 < chapters.length ? void show(c + 1) : host.atEnd();
      // Whole lines only, so none is cut in half at the edge.
      const line = (host.opt('novelSize') || 18) * (host.opt('novelLine') || 1.9);
      const len = vertical() ? root.clientWidth : root.clientHeight;
      by(Math.max(line, Math.floor((len * 0.94 - line) / line) * line));
    },
    backward() {
      if (pos() <= 2) return c > 0 ? void show(c - 1, { end: true }) : host.atStart();
      const line = (host.opt('novelSize') || 18) * (host.opt('novelLine') || 1.9);
      const len = vertical() ? root.clientWidth : root.clientHeight;
      by(-Math.max(line, Math.floor((len * 0.94 - line) / line) * line));
    },
    down(d) { if (vertical()) return d > 0 ? this.forward() : this.backward(); by(d * 90, false); },
    side(d) {
      if (vertical()) return d < 0 ? this.forward() : this.backward();
      // No chapter on that side: go through the rest of this one before saying it is over.
      if (!chapters[c + d]) return d > 0 ? this.forward() : this.backward();
      show(c + d);
    },
    jump(d) { this.goTo(d < 0 ? 0 : text.total - 1); },
    pinMode(on) { root.classList.toggle('pinning', on); pin = null; art.querySelectorAll('.pick').forEach((x) => x.classList.remove('pick', 'a-pick', 'b-pick')); },
    /** After a setting changed: `reload` when other text is needed (a language switched on or off). */
    refresh(reload = false) {
      const i = cur;
      if (reload) alone = false;
      if (reload || !art.firstChild) return void show(c, { at: i });
      look();
      toBlock(i);
    },
    forget: () => cache.clear(),
    alone: () => alone,
  };
  return view;
}

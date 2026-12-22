// Subtitles over the <video>: reads ASS/SSA, SRT and WebVTT and draws them with the tablet's own fonts.
// Dialogue, positions, colours, bold/italic, outlines and fades are followed. Vector drawings and karaoke are
// not drawn; mpv shows those.
import { h, clear } from './util.js';

const time = (t) => {
  const m = t.trim().match(/^(?:(\d+):)?(\d{1,2}):(\d{1,2})(?:[.,](\d{1,3}))?/);
  return m ? (+(m[1] || 0)) * 3600 + +m[2] * 60 + +m[3] + (m[4] ? +('0.' + m[4]) : 0) : NaN;
};

export function parse(format, text) {
  text = text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
  const subs = format === 'ass' ? parseAss(text) : parseSimple(text);
  subs.events = subs.events.filter((e) => e.end > e.start).sort((a, b) => a.start - b.start || a.i - b.i);
  subs.longest = Math.max(0, ...subs.events.map((e) => e.end - e.start));
  return subs;
}

function parseSimple(text) {
  const events = [];
  for (const block of text.split(/\n\s*\n/)) {
    const lines = block.split('\n');
    const i = lines.findIndex((l) => l.includes('-->'));
    if (i < 0) continue;
    const [a, b] = lines[i].split('-->');
    const body = lines.slice(i + 1).join('\n').trim();
    if (!body) continue;
    // Only <i>, <b>, <u> mean something here; anything else in angle brackets is dropped.
    const ass = body.replace(/\{[^}]*\}/g, '').replace(/<(\/?)([ibu])>/gi, (_, off, t) => `{\\${t.toLowerCase()}${off ? 0 : 1}}`).replace(/<[^>\n]*>/g, '').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&').replace(/\n/g, '\\N');
    events.push({ i: events.length, start: time(a), end: time(b), style: 'Default', text: ass, layer: 0, margins: [0, 0, 0] });
  }
  return { w: 1280, h: 720, simple: true, styles: { Default: DEFAULT }, events };
}

const DEFAULT = { font: '', size: 52, color: '#fff', outlineColor: '#101010', shadowColor: 'rgba(0,0,0,.6)', bold: true, italic: false, underline: false, strike: false, outline: 2.6, shadow: 0, align: 2, ml: 40, mr: 40, mv: 36, box: false };

// &HAABBGGRR, alpha 00 = solid
function color(v, fallback = '#fff') {
  const m = String(v).match(/&?H?([0-9a-f]{1,8})/i);
  if (!m) return fallback;
  const n = parseInt(m[1], 16) >>> 0;
  const a = 1 - (n >>> 24) / 255;
  return `rgba(${n & 255},${(n >>> 8) & 255},${(n >>> 16) & 255},${a.toFixed(3)})`;
}

function parseAss(text) {
  const out = { w: 384, h: 288, styles: { Default: DEFAULT }, events: [] };
  let section = '', fmt = [];
  let sawW = false, sawH = false;
  for (const line of text.split('\n')) {
    const l = line.trim();
    if (l.startsWith('[')) { section = l.toLowerCase(); fmt = []; continue; }
    const at = l.indexOf(':');
    if (at < 0 || l.startsWith(';')) continue;
    const key = l.slice(0, at).trim().toLowerCase(), val = l.slice(at + 1).trim();
    if (key === 'playresx') { out.w = +val || out.w; sawW = true; }
    else if (key === 'playresy') { out.h = +val || out.h; sawH = true; }
    else if (key === 'format') fmt = val.split(',').map((x) => x.trim().toLowerCase());
    else if (key === 'style' && section.includes('styles')) {
      const v = val.split(',');
      const g = (n) => v[fmt.indexOf(n)]?.trim();
      const old = !section.includes('+'); // SSA numbers alignments differently
      const al = +g('alignment') || 2;
      out.styles[(g('name') || '').replace(/^\*/, '')] = {
        font: g('fontname') || '', size: +g('fontsize') || 40, color: color(g('primarycolour')), outlineColor: color(g('outlinecolour') ?? g('tertiarycolour'), '#000'), shadowColor: color(g('backcolour'), '#000'),
        bold: +g('bold') !== 0, italic: +g('italic') !== 0, underline: +g('underline') === -1, strike: +g('strikeout') === -1,
        outline: +g('outline') || 0, shadow: +g('shadow') || 0, align: old ? legacyAlign(al) : al, ml: +g('marginl') || 0, mr: +g('marginr') || 0, mv: +g('marginv') || 0, box: +g('borderstyle') === 3,
      };
    } else if (key === 'dialogue' && section === '[events]') {
      if (!fmt.length) fmt = ['layer', 'start', 'end', 'style', 'name', 'marginl', 'marginr', 'marginv', 'effect', 'text'];
      const v = val.split(',');
      const n = fmt.length - 1;
      const g = (k) => v[fmt.indexOf(k)]?.trim();
      out.events.push({ i: out.events.length, start: time(g('start') || ''), end: time(g('end') || ''), style: (g('style') || 'Default').replace(/^\*/, ''), text: v.slice(n).join(','), layer: +g('layer') || 0, margins: [+g('marginl') || 0, +g('marginr') || 0, +g('marginv') || 0] });
    }
  }
  if (sawH && !sawW) out.w = (out.h * 4) / 3;
  if (sawW && !sawH) out.h = (out.w * 3) / 4;
  return out;
}
const legacyAlign = (a) => (a >= 9 ? a - 5 : a >= 5 ? a + 2 : a);

/** Splits an event into styled runs. Returns null if nothing readable is left (e.g. only a drawing). */
function runs(ev, subs) {
  const base = subs.styles[ev.style] || subs.styles.Default;
  let s = { ...base };
  const o = { align: base.align, pos: null, move: null, fad: null, rot: 0 };
  const parts = [];
  let drawing = false;
  for (const piece of ev.text.split(/(\{[^}]*\})/)) {
    if (!piece) continue;
    if (piece[0] === '{') {
      for (const m of piece.slice(1, -1).matchAll(/\\(pos|move|fade?|org|clip|iclip|t)\(((?:[^()]|\([^()]*\))*)\)|\\(an?|alpha|fscx|fscy|fsp|fs|fn|frx|fry|frz?|bord|shad|1c|2c|3c|4c|1a|2a|3a|4a|c|b|i|u|s|p|r|q|be|blur|k[fo]?|K)([^\\]*)/g)) {
        const [, fn, args, tag, v] = m;
        if (fn) {
          const n = args.split(',').map(Number);
          if (fn === 'pos') o.pos = n; else if (fn === 'move') o.move = n; else if (fn === 'fad') o.fad = n;
          continue;
        }
        const n = parseFloat(v);
        if (tag === 'an') o.align = n || o.align;
        else if (tag === 'a') o.align = legacyAlign(n) || o.align;
        else if (tag === 'c' || tag === '1c') s.color = v ? color(v) : base.color;
        else if (tag === '3c') s.outlineColor = v ? color(v) : base.outlineColor;
        else if (tag === '1a' || tag === 'alpha') s.opacity = 1 - (parseInt(v.replace(/[&H]/gi, ''), 16) || 0) / 255;
        else if (tag === 'b') s.bold = v === '' ? base.bold : n !== 0;
        else if (tag === 'i') s.italic = v === '' ? base.italic : n !== 0;
        else if (tag === 'u') s.underline = n === 1;
        else if (tag === 's') s.strike = n === 1;
        else if (tag === 'fn') s.font = v || base.font;
        else if (tag === 'fs') s.size = /^[+-]/.test(v) ? s.size * (1 + n / 10) : n || base.size;
        else if (tag === 'fscy') s.scale = n / 100;
        else if (tag === 'bord') s.outline = isNaN(n) ? base.outline : n;
        else if (tag === 'shad') s.shadow = isNaN(n) ? base.shadow : n;
        else if (tag === 'frz' || tag === 'fr') o.rot = n || 0;
        else if (tag === 'p') drawing = n > 0;
        else if (tag === 'r') s = { ...(subs.styles[v] || base) };
      }
    } else if (!drawing) {
      parts.push([piece.replace(/\\N/g, '\n').replace(/\\n/g, ' ').replace(/\\h/g, '\u00A0'), { ...s }]);
    }
  }
  if (!parts.some(([t]) => t.trim())) return null;
  return { parts, o, base };
}

export class SubtitleView {
  constructor(video) {
    this.video = video;
    this.el = h('div.subs');
    this.subs = null;
    this.delay = 0;
    this.size = 1;
    this.shown = '';
    const loop = () => { this.draw(); this.raf = requestAnimationFrame(loop); };
    loop();
    new ResizeObserver(() => (this.shown = '')).observe(this.el);
  }
  set(subs) { this.subs = subs; this.shown = ''; clear(this.el); }

  /** The picture inside the element (black bars excluded). */
  rect() {
    const W = this.el.clientWidth, H = this.el.clientHeight, v = this.video;
    const r = v.videoWidth ? v.videoWidth / v.videoHeight : 16 / 9;
    const w = Math.min(W, H * r), hh = w / r;
    return { x: (W - w) / 2, y: (H - hh) / 2, w, h: hh };
  }

  draw() {
    if (!this.subs) return;
    const t = this.video.currentTime - this.delay;
    const ev = this.subs.events;
    // Events are sorted by start; nothing before (t − longest) can still be showing.
    let lo = 0, hi = ev.length;
    const from = t - this.subs.longest;
    while (lo < hi) { const m = (lo + hi) >> 1; if (ev[m].start < from) lo = m + 1; else hi = m; }
    const active = [];
    for (let i = lo; i < ev.length && ev[i].start <= t; i++) if (ev[i].end > t) active.push(ev[i]);
    const r = this.rect();
    const key = active.map((e) => e.i).join() + '|' + this.size + '|' + Math.round(r.w) + 'x' + Math.round(r.h);
    if (key === this.shown) return;
    this.shown = key;
    clear(this.el);
    if (!active.length) return;
    const k = r.h / this.subs.h;
    const kx = r.w / this.subs.w;
    const box = h('div.subs-area', { style: { left: r.x + 'px', top: r.y + 'px', width: r.w + 'px', height: r.h + 'px' } });
    const stacks = {};
    active.sort((a, b) => a.layer - b.layer || a.i - b.i);
    for (const e of active) {
      const x = runs(e, this.subs);
      if (!x) continue;
      const { parts, o, base } = x;
      const al = Math.min(9, Math.max(1, o.align || 2));
      const col = (al - 1) % 3, row = Math.floor((al - 1) / 3); // 0 left/bottom … 2 right/top
      const el = h('div.sub', { style: { textAlign: ['left', 'center', 'right'][col] } });
      for (const [text, s] of parts) {
        const px = s.size * (s.scale || 1) * k * this.size;
        const st = {
          // ASS sizes include line spacing; browsers size the letters themselves.
          fontSize: px * 0.78 + 'px', color: s.color, fontWeight: s.bold ? 700 : 500, fontStyle: s.italic ? 'italic' : '', opacity: s.opacity ?? '',
          textDecoration: [s.underline ? 'underline' : '', s.strike ? 'line-through' : ''].join(' ').trim(),
          webkitTextStroke: s.outline && !s.box ? `${s.outline * 2 * k}px ${s.outlineColor}` : '',
          textShadow: s.shadow && !s.box ? `${s.shadow * k}px ${s.shadow * k}px 0 ${s.shadowColor}` : '',
          background: s.box ? s.outlineColor : '',
        };
        if (s.font) st.fontFamily = `"${s.font.replace(/["\\;{}]/g, '').replace(/^@/, '')}", var(--sub-font)`;
        el.append(h('span', { style: st }, text));
      }
      if (o.fad) el.animate([{ opacity: 0 }, { opacity: 1, offset: Math.min(0.5, (o.fad[0] || 0) / 1000 / (e.end - e.start)) }, { opacity: 1, offset: Math.max(0.5, 1 - (o.fad[1] || 0) / 1000 / (e.end - e.start)) }, { opacity: 0 }], { duration: (e.end - e.start) * 1000, delay: -(t - e.start) * 1000 });
      const p = o.pos || (o.move && o.move.slice(0, 2));
      if (p && p.length >= 2 && !p.some(isNaN)) {
        el.classList.add('at');
        Object.assign(el.style, { left: p[0] * kx + 'px', top: p[1] * k + 'px', transform: `translate(${[0, -50, -100][col]}%, ${[-100, -50, 0][row]}%) rotate(${-o.rot}deg)` });
        box.append(el);
      } else {
        const [ml, mr, mv] = [e.margins[0] || base.ml, e.margins[1] || base.mr, e.margins[2] || base.mv];
        const id = al;
        if (!stacks[id]) {
          stacks[id] = h('div.sub-stack', { style: { left: ml * kx + 'px', right: mr * kx + 'px', [row === 0 ? 'bottom' : 'top']: row === 1 ? '50%' : row === 0 ? `max(${mv * k}px, var(--controls, 0px) - ${r.y}px)` : mv * k + 'px', alignItems: ['flex-start', 'center', 'flex-end'][col], transform: row === 1 ? 'translateY(-50%)' : '' } });
          box.append(stacks[id]);
        }
        // Lines that show together stack away from their edge, as players do.
        row === 0 ? stacks[id].prepend(el) : stacks[id].append(el);
      }
    }
    this.el.append(box);
  }
}

// The library side of the Reader: adding folders, saving links to official pages, and the wall of pictures.
import { h, clear, modal, toast, toastErr, confirmBox, promptBox, debounce, phGradient, statusFor, KIND, menu, busy, working } from '../util.js';
import { call, listen, coverUrl, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { workPicker } from '../components.js';
import { playMedia } from './player.js';
import { setQueue } from './reader/index.js';

// ── folders ──
const HELP = {
  anime: '依檔名整理成作品、季和集數。',
  comic: 'cbz / zip / rar / 7z 一個檔案算一卷或一話，放圖片的資料夾也可以。會從檔名認出作品、卷數和作者。',
  novel: 'epub 和 txt。同一本書的日文版和中文版放在一起，就會變成同一卷的兩個版本，可以對照著看。',
  illustration: 'jpg、png、webp、gif、avif。Pixiv 存下來的檔名（12345678_p0）會自動合成一組，並連回原本的頁面。',
};

/** Ask what is in the folder, then let the user pick it. */
export function addFolderFlow(kind = null) {
  modal((close) => {
    let k = kind || 'anime';
    let group = 'image', sub = 'artist';
    const box = h('div.stack');
    const seg = (value, options, set) => h('div.seg', options.map(([v, l]) => h('button' + (v === value ? '.active' : ''), { onclick: () => { set(v); draw(); } }, l)));
    const draw = () => {
      clear(box).append(h('h2', '加入資料夾'),
        h('div.choice', { style: { gridTemplateColumns: 'repeat(4, 1fr)' } }, [['anime', '動畫 / 電影', 'anime'], ['comic', '漫畫', 'comic'], ['novel', '小說', 'novel'], ['illustration', '插畫', 'image']].map(([v, l, ic]) =>
          h('button' + (k === v ? '.active' : ''), { onclick: () => { k = v; draw(); }, html: icon(ic) + `<span>${l}</span>` }))),
        h('div.muted', { style: { fontSize: '13px', lineHeight: 1.7 } }, HELP[k]));
      if (k === 'illustration') box.append(
        h('div.kv', h('label', '怎麼算一件'), seg(group, [['image', '每張圖（或每則 Pixiv）'], ['folder', '每個資料夾一組']], (v) => { group = v; }),
          group === 'image' ? [h('label', '子資料夾名稱是'), seg(sub, [['artist', '繪師'], ['tag', 'Tag'], ['', '都不是']], (v) => { sub = v; })] : null));
      box.append(h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: () => { close(); pick(k, group, sub); }, html: icon('folder') + '選擇資料夾…' })));
    };
    draw();
    return box;
  }, { wide: true });
}
async function pick(kind, group, sub) {
  // The folder dialog comes first; 'scan-start' says that one was picked.
  let done = null;
  const off = listen('scan-start', () => { done ??= toast('正在整理，第一次加入大量檔案需要一點時間…', { busy: true, timeout: 0 }); });
  try {
    const r = kind === 'anime' ? await call('library.addFolder') : await call('read.addFolder', { folder: kind === 'illustration' ? { kind, group, sub: group === 'image' ? sub : '' } : { kind } });
    if (!r?.report) return;
    const rep = r.report, what = kind === 'anime' ? '支影片' : kind === 'illustration' ? '件插畫' : '個檔案';
    toast(rep.scanned ? `找到 ${rep.scanned} ${what}，新增 ${rep.newWorks.length} 部作品${rep.errors.length ? `；${rep.errors.length} 個讀不出來` : ''}` : `這個資料夾裡沒有找到${KIND[kind]}`,
      rep.errors.length ? { timeout: 9000, action: { label: '看是哪些', run: () => modal(() => h('div', h('h2', '讀不出來的檔案'), h('div.stack', rep.errors.slice(0, 200).map((e) => h('div', { style: { userSelect: 'text', wordBreak: 'break-all', fontSize: '13px' } }, e)))), { wide: true }) } } : {});
    if (kind === 'anime') router.refresh(); else router.go('library', { kind });
  } catch (e) { toastErr(e); } finally { off(); done?.(); }
}

// ── links ──
const KNOWN = [[/(^|\.)pixiv\.net/, 'Pixiv'], [/(^|\.)(x|twitter)\.com/, 'X'], [/(^|\.)pinterest\.|(^|\.)pin\.it/, 'Pinterest'], [/bookwalker/, 'BOOK☆WALKER'], [/webtoons\.com/, 'WEBTOON'], [/shonenjumpplus\.com/, '少年ジャンプ+'], [/syosetu\.com/, '小説家になろう'], [/kakuyomu\.jp/, 'カクヨム']];
export function siteOf(url) {
  try { const host = new URL(url.trim()).hostname; return KNOWN.find(([r]) => r.test(host))?.[1] || null; } catch { return null; }
}
const kindOf = (url) => (/\/novel\/|syosetu|kakuyomu/.test(url) ? 'novel' : /webtoons|shonenjumpplus|bookwalker/.test(url) ? 'comic' : 'illustration');

/** Save an official page as a work (or onto one). The page itself is only opened, never copied. */
export function addLinkDialog({ workId, url = '', kind } = {}) {
  modal((close) => {
    let k = kind || (url ? kindOf(url) : 'illustration'), chosen = !!kind;
    const inp = h('input.input', { value: url, placeholder: 'https://www.pixiv.net/artworks/…', style: { width: '100%' } });
    const title = h('input.input', { placeholder: '標題（可以空著）', style: { width: '100%' } });
    const segBox = h('div');
    const drawSeg = () => clear(segBox).append(h('div.seg', ['illustration', 'comic', 'novel'].map((v) => h('button' + (v === k ? '.active' : ''), { onclick: () => { k = v; chosen = true; drawSeg(); } }, KIND[v]))));
    drawSeg();
    inp.oninput = () => { if (!chosen) { k = kindOf(inp.value); drawSeg(); } };
    const save = () => busy(ok, async () => {
      if (!inp.value.trim()) return;
      const r = await call('links.add', { url: inp.value.trim(), title: title.value.trim() || undefined, workId, kind: k });
      close();
      if (r.existing) toast('這個連結已經在作品庫裡了');
      if (workId) router.refresh(); else router.go('work', { id: r.workId });
    });
    const ok = h('button.btn.primary', { onclick: save }, '儲存');
    for (const i of [inp, title]) i.onkeydown = (e) => { if (e.key === 'Enter' && !e.isComposing) save(); };
    return h('div.stack', h('h2', workId ? '加入官方頁連結' : '存一個連結'), inp, title,
      workId ? null : h('div.row', h('span.muted', '類型'), segBox),
      h('div.muted', { style: { fontSize: '12.5px', lineHeight: 1.7 } }, '支援 Pixiv、X、Pinterest 和其他網站。這裡只記下連結，開啟時用官方網頁（登入一次後會記住），不會自動下載圖片。你自己存下來的圖放進插畫資料夾，Pixiv 檔名會自動對上這個連結。'),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), ok));
  });
}

// ── pictures ──
export function openArt(w, list) {
  if (!w.mediaId || !w.cover) return router.go('work', { id: w.id });
  setQueue(list.filter((x) => x.mediaId && x.cover).map((x) => x.mediaId));
  playMedia(w.mediaId);
}

export function artItem(w, { onClick, tick = false } = {}) {
  const url = coverUrl(w.cover);
  const el = h('div.art-item', { tabindex: 0, onclick: onClick, onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); onClick(e); } } },
    url ? h('img', { src: url, loading: 'lazy', alt: w.title, draggable: 'false' }) : h('div.ph', { '--ph': phGradient(w.title) }, h('div', h('small', '連結'), w.title)),
    h('div.cap', h('span.grow.ellipsis', w.title), w.score != null ? h('b', w.score.toFixed(1)) : null,
      h('button.info-btn', { title: '作品頁', 'aria-label': '作品頁', html: icon('info'), onclick: (e) => { e.stopPropagation(); router.go('work', { id: w.id }); } })),
    w.doujin ? h('span.badge.many', '同人') : null,
    tick ? h('span.tick', { html: icon('check') }) : null);
  el.dataset.id = w.id;
  return el;
}
export const artRow = (ws) => h('div.art-row', ws.map((w) => artItem(w, { onClick: () => openArt(w, ws) })));

/** A wall of pictures that fills in as it is scrolled, with a mode to change many at once.
 *  `keep`: the `selection()` of the wall this one replaces. */
export function artWall(ws, { size = 'm', reload, keep }) {
  const root = h('div');
  const wall = h('div.art-wall.' + size);
  const end = h('div', { style: { height: '1px' } });
  const picked = new Set(keep && ws.filter((w) => keep.picked.has(w.id)).map((w) => w.id));
  const STEP = 80;
  let shown = 0, selecting = false, anchor = null;
  const items = [];

  const more = () => {
    for (const w of ws.slice(shown, shown + STEP)) {
      const i = items.length;
      const el = artItem(w, { tick: true, onClick: (e) => (selecting ? toggle(i, e.shiftKey) : openArt(w, ws)) });
      if (picked.has(w.id)) el.classList.add('picked');
      items.push(el);
      wall.append(el);
    }
    shown = Math.min(ws.length, shown + STEP);
  };
  const io = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting) && shown < ws.length) { more(); io.unobserve(end); io.observe(end); } }, { rootMargin: '1200px' });
  const set = (i, on) => { on ? picked.add(ws[i].id) : picked.delete(ws[i].id); items[i]?.classList.toggle('picked', on); };
  const toggle = (i, range) => {
    const on = !picked.has(ws[i].id);
    if (range && anchor != null) for (let k = Math.min(anchor, i); k <= Math.max(anchor, i); k++) set(k, true); else set(i, on);
    anchor = i;
    drawBar();
  };

  const bar = h('div.bulk-bar.hidden');
  const run = async (args, done) => {
    bar.inert = true;
    const ok = await working('處理中…', () => call('works.bulk', { ids: [...picked], ...args }).then(() => true));
    bar.inert = false;
    if (ok) { toast(done); reload(); } // the new wall takes over the selection
  };
  const drawBar = () => {
    const n = picked.size, off = n ? null : true;
    clear(bar).append(h('b', n ? `已選 ${n} 張` : '點圖片來選（Shift 選一段）'),
      h('button.btn.sm.ghost', { onclick: () => { const all = n < ws.length; ws.forEach((_, i) => set(i, all)); drawBar(); } }, n < ws.length ? '全選' : '全不選'),
      h('button.btn.sm', { disabled: off, onclick: () => modal((close) => bulkTag(close, (name) => run({ addTag: name }, `已加上 #${name}`))), html: icon('tag') + '加 tag' }),
      h('button.btn.sm', { disabled: off, onclick: async () => { const v = await promptBox('這些圖的繪師', { placeholder: '名字' }); if (v?.trim()) run({ creator: v.trim(), role: 'artist' }, `已設定繪師：${v.trim()}`); }, html: icon('user') + '繪師' }),
      h('button.btn.sm', { disabled: off, onclick: () => modal(workPicker({ title: '同人原作', notKinds: ['illustration'], extra: h('div.muted', { style: { marginBottom: '10px' } }, '選中的圖都會連到這部作品。原作不在作品庫也可以先打名稱。'), onName: (name) => run({ origin: { name } }, `已記下原作：${name}`), onPick: (o) => run({ origin: { originId: o.id } }, `已連到「${o.title}」`) }), { wide: true }), html: icon('doujin') + '同人原作' }),
      h('button.btn.sm', { disabled: off, onclick: (e) => menu(e.currentTarget, Object.entries(statusFor('illustration')).map(([k, l]) => ({ text: l, run: () => run({ watchStatus: k }, `已改成「${l}」`) }))) }, '狀態'),
      h('button.btn.sm.danger', { disabled: off, onclick: async () => { if (await confirmBox(`從作品庫移除 ${n} 張？`, '圖片檔不會刪除，之後掃描也不會再加回來。評分和留言會一起移除。', { danger: true, ok: '移除' })) run({ delete: true }, `移除了 ${n} 張`); }, html: icon('trash') + '移除' }),
      h('button.btn.sm.primary', { onclick: () => select(false) }, '完成'));
  };
  function select(on) {
    selecting = on;
    wall.classList.toggle('selecting', on);
    bar.classList.toggle('hidden', !on);
    if (!on) { ws.forEach((_, i) => picked.has(ws[i].id) && set(i, false)); picked.clear(); }
    drawBar();
  }
  do more(); while (keep && shown < Math.min(keep.shown, ws.length));
  root.append(wall, end, bar);
  if (keep) select(true);
  io.observe(end);
  root.select = () => select(!selecting);
  root.selection = () => (selecting ? { picked, shown } : null);
  root.stop = () => io.disconnect();
  return root;
}
function bulkTag(close, onPick) {
  const inp = h('input.input', { placeholder: '輸入或選一個 tag', style: { width: '100%' } });
  const list = h('div.row.wrap', { style: { maxHeight: '40vh', overflowY: 'auto' } });
  let all = [];
  const done = (name) => { if (!name.trim()) return; close(); onPick(name.trim().replace(/^#/, '')); };
  const draw = debounce(() => { const q = inp.value.trim().replace(/^#/, '').toLowerCase(); clear(list).append(...all.filter((t) => t.name.toLowerCase().includes(q)).slice(0, 60).map((t) => h('button.chip', { '--c': t.color || 'var(--muted)', onclick: () => done(t.name) }, '#' + t.name))); }, 60);
  call('tags.list').then((t) => { all = t; draw(); }).catch(() => {});
  inp.oninput = draw;
  inp.onkeydown = (e) => { if (e.key === 'Enter' && !e.isComposing) done(inp.value); };
  return h('div.stack', h('h2', '加 tag'), inp, list, h('div.foot', h('button.btn.primary', { onclick: () => done(inp.value) }, '加上')));
}
export const canBulk = () => can('works.bulk');

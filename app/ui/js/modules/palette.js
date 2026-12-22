// Command palette (Ctrl+K), open-URL dialog (Ctrl+U), shortcut help (?).
import { h, clear, modal, debounce, toastErr, KIND, escapeHtml, busy, working } from '../util.js';
import { call, coverUrl } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { openFiles, openUri } from './player.js';
import { ACTIONS, SCOPES, keysFor, prettyKey } from '../shortcuts.js';
import { addFolderFlow, addLinkDialog, siteOf } from './shelf.js';
import { rescan } from './library.js';

const COMMANDS = [
  ['開啟檔案', 'file', () => openFiles(), 'Ctrl O'],
  ['開啟網址（YouTube 等）', 'link', () => openUrlDialog(), 'Ctrl U'],
  ['加入資料夾（動畫、漫畫、小說、插畫）', 'folder', () => addFolderFlow()],
  ['存 Pixiv / X / Pinterest 連結', 'link', () => addLinkDialog()],
  ['重新掃描作品庫', 'refresh', () => rescan()],
  ['檢查新集數', 'bell', () => router.go('tracker')],
  ['漫畫', 'comic', () => router.go('library', { kind: 'comic' })],
  ['小說', 'novel', () => router.go('library', { kind: 'novel' })],
  ['插畫', 'image', () => router.go('library', { kind: 'illustration' })],
  ['作品庫', 'library', () => router.go('library', { kind: null })],
  ['Tags', 'tag', () => router.go('tags')],
  ['創作者', 'user', () => router.go('creators')],
  ['設定', 'settings', () => router.go('settings')],
  ['快捷鍵說明', 'keyboard', () => showHelp(), '?'],
];

export function openPalette() {
  let items = [];
  let focus = 0;
  let shown = null; // the text the list belongs to
  let enter = false; // Enter was pressed before the list for the text was there
  modal((close) => {
    const inp = h('input', { placeholder: '搜尋作品、創作者、tag，或輸入指令…' });
    const res = h('div.results');
    const box = h('div.palette', inp, res);
    const pick = (i) => { const it = items[i]; if (it) { close(); it.run(); } };
    const render = (groups) => {
      clear(res);
      items = [];
      for (const [title, list] of groups) {
        if (!list.length) continue;
        res.append(h('div.group', title));
        for (const it of list) {
          const idx = items.length;
          items.push(it);
          res.append(h('div.item' + (idx === focus ? '.focus' : ''), { onmouseenter: () => { focus = idx; highlight(); }, onclick: () => pick(idx) },
            h('div.ic', it.img ? h('img', { src: it.img }) : null, it.img ? null : h('span', { html: icon(it.icon || 'search'), style: { display: 'inline-flex' } })),
            h('div.grow', h('div.t', it.title), it.sub ? h('div.s', it.sub) : null),
            it.kbd ? h('kbd', it.kbd) : null));
        }
      }
      if (!items.length) res.append(h('div.muted', { style: { padding: '16px' } }, '沒有結果'));
    };
    const highlight = () => [...res.querySelectorAll('.item')].forEach((n, i) => n.classList.toggle('focus', i === focus));
    const show = (q, groups) => {
      if (q !== inp.value || !box.isConnected) return; // typed on or closed meanwhile
      focus = 0;
      shown = q;
      render(groups);
      if (enter) { enter = false; pick(0); }
    };
    const search = async (q) => {
      const cmds = COMMANDS.filter(([t]) => !q || t.toLowerCase().includes(q.toLowerCase())).map(([t, ic, run, kbd]) => ({ title: t, icon: ic, run, kbd }));
      if (/^(https?:\/\/|[a-zA-Z]:\\|\/)/.test(q.trim())) {
        cmds.unshift({ title: '開啟：' + q.trim(), icon: 'play', run: () => openUri(q.trim()) });
        if (siteOf(q)) cmds.unshift({ title: `存成 ${siteOf(q)} 連結`, icon: 'link', run: () => addLinkDialog({ url: q.trim() }) });
      }
      if (!q.trim()) return show(q, [['指令', cmds]]);
      try {
        const r = await call('search', { q });
        show(q, [
          ['作品', r.works.map((w) => ({ title: w.title, sub: [KIND[w.kind], w.year, w.titleNative].filter(Boolean).join(' · '), img: coverUrl(w.cover), icon: 'anime', run: () => router.go('work', { id: w.id }) }))],
          ['創作者', r.creators.map((c) => ({ title: c.name, sub: c.nameNative, icon: 'user', run: () => router.go('creator', { id: c.id }) }))],
          ['Tags', r.tags.map((t) => ({ title: '#' + t.name, sub: `${t.count} 部`, icon: 'tag', run: () => router.go('library', { tagId: t.id, kind: null }) }))],
          ['指令', cmds],
        ]);
      } catch (e) { enter = false; toastErr(e); }
    };
    const searchSoon = debounce(search, 90);
    inp.oninput = () => { enter = false; searchSoon(inp.value); };
    inp.onkeydown = (e) => {
      if (e.isComposing) return;
      if (e.key === 'ArrowDown') { focus = Math.min(items.length - 1, focus + 1); highlight(); e.preventDefault(); res.querySelector('.focus')?.scrollIntoView({ block: 'nearest' }); }
      if (e.key === 'ArrowUp') { focus = Math.max(0, focus - 1); highlight(); e.preventDefault(); res.querySelector('.focus')?.scrollIntoView({ block: 'nearest' }); }
      if (e.key === 'Enter') { if (shown === inp.value) pick(focus); else if (inp.value.trim()) { enter = true; search(inp.value); } }
    };
    setTimeout(() => { inp.focus(); search(inp.value); }, 20);
    return box;
  });
  // the palette replaces the modal box chrome
  const m = document.querySelector('#overlay-root .modal:last-child');
  if (m) { m.style.padding = '0'; m.style.background = 'transparent'; m.style.border = '0'; m.style.boxShadow = 'none'; m.style.width = 'auto'; m.style.overflow = 'visible'; }
}

export function openUrlDialog() {
  modal((close) => {
    const inp = h('input.input', { placeholder: 'https://www.youtube.com/watch?v=…、播放清單、或任何影片網址', style: { width: '100%' } });
    const title = h('input.input', { placeholder: '作品名稱（匯入播放清單時用）', style: { width: '100%' } });
    const play = async () => { if (!inp.value.trim()) return; close(); openUri(inp.value.trim()); };
    // Block body on purpose: an onkeydown property that returns false cancels the key, which made
    // this box ignore all typing and pasting.
    inp.onkeydown = (e) => { if (e.key === 'Enter') play(); };
    const hint = h('div.hidden');
    inp.oninput = () => {
      const s = siteOf(inp.value);
      hint.className = s ? 'row' : 'hidden';
      if (s) clear(hint).append(h('span.grow', `這是 ${s} 的頁面。要放進作品庫嗎？`), h('button.btn.sm', { onclick: () => { close(); addLinkDialog({ url: inp.value.trim() }); } }, '存成連結'));
    };
    return h('div.stack', h('h2', '開啟網址'),
      inp, hint,
      h('div.muted', { style: { fontSize: '12.5px' } }, '支援 YouTube 和 yt-dlp 支援的上千個網站、直連影片與串流。巴哈姆特動畫瘋會用官方網頁視窗開啟。'),
      h('div.foot', { style: { justifyContent: 'space-between' } },
        h('div.row', title, h('button.btn', { onclick: (e) => busy(e.currentTarget, async () => {
          if (!inp.value.trim()) return;
          const r = await working('正在讀取清單並匯入…', () => call('online.import', { url: inp.value.trim(), title: title.value || undefined }));
          if (r) { close(); router.go('work', { id: r.workId }); }
        }), title: '把播放清單整個匯入成一部作品，並自動追蹤新集數' }, '匯入成作品')),
        h('button.btn.primary', { onclick: play, html: icon('play') + '播放' })));
  });
}

export function showHelp() {
  modal(() => h('div', h('h2', '快捷鍵'),
    Object.entries(SCOPES).map(([sc, name]) => [h('h3', { style: { margin: '18px 0 8px' } }, name),
      h('div.help-grid', ACTIONS.filter((a) => a[3] === sc).map(([id, label]) => h('div.r', h('span', label), h('span', keysFor(id).slice(0, 3).map((k) => h('kbd', prettyKey(k)))))))]),
    h('div.muted', { style: { marginTop: '14px', fontSize: '12.5px' } }, '可在 設定 → 快捷鍵 修改。')), { wide: true });
}

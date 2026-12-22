import { h, clear, posterCard, cover, KIND, statusFor, isReading, fmtScore, debounce, toast, toastErr, promptBox, busy, working, loadError, inUse } from '../util.js';
import { call, app, setSetting, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { addFolderFlow, addLinkDialog, artWall, canBulk } from './shelf.js';

const state = { kind: null, status: null, tags: [], doujin: null, favorite: false, sort: 'recent', query: '', view: 'grid' };

let applied = null; // the visit whose tag is in the filter
export async function renderLibrary(page, params = {}) {
  if (params.kind !== undefined) state.kind = params.kind;
  if (params.tagId && params !== applied) { // followed a tag: everything that has it. Only once, a refresh keeps what was changed since.
    applied = params;
    Object.assign(state, { tags: [params.tagId], status: null, doujin: null, favorite: false, query: '' });
  }
  if (params.status !== undefined) state.status = params.status;
  if (params.doujin !== undefined) state.doujin = params.doujin;
  const allTags = await call('tags.list');
  state.tags = state.tags.filter((id) => allTags.some((t) => t.id === id)); // merged or deleted since
  const results = h('div.results-area');
  const art = state.kind === 'illustration';
  let wall = null;
  const titleText = state.kind ? KIND[state.kind] : '作品庫';

  const search = h('input.input#lib-search', { placeholder: '搜尋標題（含別名）', value: state.query, oninput: debounce((e) => { state.query = e.target.value; load(); }, 150) });
  const seg = h('div.seg.kinds' + (state.kind && state.kind !== 'game' ? '.chosen' : ''), [[null, '全部'], ['anime', '動畫'], ['movie', '電影'], ['comic', '漫畫'], ['novel', '小說'], ['illustration', '插畫'], ['game', '遊戲']].map(([k, l]) =>
    h('button' + (state.kind === k ? '.active' : ''), { onclick: () => { state.kind = k; router.go('library', { kind: k }, { replace: true }); } }, l)));
  const status = h('select.select', { onchange: (e) => { state.status = e.target.value || null; load(); } },
    h('option', { value: '' }, '所有狀態'), Object.entries(statusFor(state.kind)).filter(([k]) => k !== 'none').map(([k, l]) => h('option', { value: k, selected: state.status === k }, l)));
  const doujin = h('select.select', { title: '同人作品', onchange: (e) => { state.doujin = { only: true, none: false }[e.target.value] ?? null; load(); } },
    [['', '含同人'], ['only', '只看同人'], ['none', '不看同人']].map(([k, l]) => h('option', { value: k, selected: ({ true: 'only', false: 'none' }[state.doujin] ?? '') === k }, l)));
  const fav = h('button.icon-btn' + (state.favorite ? '.active' : ''), { title: '只看最愛', 'aria-label': '只看最愛', 'aria-pressed': String(state.favorite), html: icon(state.favorite ? 'heartFill' : 'heart'), onclick: () => {
    state.favorite = !state.favorite;
    fav.classList.toggle('active', state.favorite);
    fav.setAttribute('aria-pressed', state.favorite);
    fav.innerHTML = icon(state.favorite ? 'heartFill' : 'heart');
    load();
  } });
  const sort = h('select.select', { onchange: (e) => { state.sort = e.target.value; load(); } },
    [['recent', isReading(state.kind) ? '最近看過' : '最近觀看'], ['added', '最近加入'], ['title', '標題'], ['year', '年份'], ['score', '評分'], ['updated', '最近更新']].map(([k, l]) => h('option', { value: k, selected: state.sort === k }, l)));
  const viewBtn = h('button.icon-btn', { title: '切換檢視', html: icon(state.view === 'grid' ? 'list' : 'library'), onclick: () => { state.view = state.view === 'grid' ? 'list' : 'grid'; viewBtn.innerHTML = icon(state.view === 'grid' ? 'list' : 'library'); load(); } });
  const sizes = h('div.seg', ['s', 'm', 'l'].map((s) => h('button' + ((app.settings['ui.cardSize'] || 'm') === s ? '.active' : ''), { onclick: async () => { await setSetting('ui.cardSize', s); load(); [...sizes.children].forEach((b, i) => b.classList.toggle('active', ['s', 'm', 'l'][i] === s)); } }, { s: '小', m: '中', l: '大' }[s])));

  const tagBar = h('div.tag-filter', allTags.map((t) => h('button.chip' + (state.tags.includes(t.id) ? '.active' : ''), { '--c': t.color || 'var(--muted)', onclick: (e) => {
    state.tags = state.tags.includes(t.id) ? state.tags.filter((x) => x !== t.id) : [...state.tags, t.id];
    e.currentTarget.classList.toggle('active');
    load();
  } }, t.color ? h('span.dot') : null, '#' + t.name, h('span.muted', t.count))));

  page.append(
    h('div.lib-head', h('h1', titleText), h('span.spacer'),
      art && canBulk() ? h('button.btn', { onclick: () => wall?.select(), html: icon('check') + '選取' }) : null,
      isReading(state.kind) && can('links.add') ? h('button.btn', { onclick: () => addLinkDialog({ kind: state.kind }), html: icon('link') + '存連結' }) : null,
      !art && can('works.create') ? h('button.btn', { onclick: newWork, html: icon('plus') + '新增作品' }) : null,
      can('library.addFolder') ? h('button.btn', { onclick: () => addFolderFlow(isReading(state.kind) ? state.kind : 'anime'), html: icon('folder') + '加入資料夾' }) : null,
      can('library.scan') ? scanButton('button.btn', icon('refresh') + '重新掃描') : null),
    h('div.filter-bar', seg, search, status, doujin, fav, sort, h('span.spacer'), sizes, art ? null : viewBtn),
    allTags.length ? tagBar : '',
    results,
  );

  const filtered = () => state.query || state.tags.length || state.status || state.favorite || state.doujin != null;
  let latest = 0;
  async function load() {
    const my = ++latest;
    results.classList.add('waiting');
    try {
      // Pictures would drown everything else in "all", but a tag or the favourites are asked for as a whole.
      const notKinds = state.kind || state.tags.length || state.favorite ? [] : ['illustration'];
      const ws = await call('works.list', { filter: { kind: state.kind, notKinds, watchStatus: state.status, doujin: state.doujin, favorite: state.favorite || null, tagIds: state.tags, tagMode: 'all', query: state.query, sort: art && state.sort === 'recent' ? 'added' : state.sort, limit: art ? 20000 : 2000 } });
      if (my !== latest) return; // typed or clicked on meanwhile
      const keep = wall?.selection();
      wall?.stop();
      wall = null;
      clear(results);
      if (!ws.length) {
        results.append(h('div.empty', h('div.art-icon', { html: icon({ comic: 'comic', novel: 'novel', illustration: 'image' }[state.kind] || 'library') }), h('h2', filtered() ? '沒有符合的作品' : '這裡還是空的'),
          h('div', filtered() ? '換個關鍵字或清除篩選。' : !can('library.addFolder') ? '在筆電上加入資料夾後就會出現。' : art ? '加入放插畫的資料夾，或存一個 Pixiv、X、Pinterest 連結。' : isReading(state.kind) ? `加入放${KIND[state.kind]}的資料夾，或存一個官方頁連結。` : '加入資料夾，或手動新增作品。')));
        return;
      }
      results.append(h('div.muted', { style: { margin: '0 0 12px', fontSize: '12.5px' } }, `${ws.length} ${art ? '張' : '部'}`));
      if (art) { wall = artWall(ws, { size: app.settings['ui.cardSize'] || 'm', reload: load, keep }); results.append(wall); return; }
      if (state.view === 'grid') {
        results.append(h('div.poster-grid.' + (app.settings['ui.cardSize'] || 'm'), ws.map((w) => posterCard(w, { onClick: () => router.go('work', { id: w.id }) }))));
      } else {
        results.append(h('div.list-view', ws.map((w) => h('div.list-row', { onclick: () => router.go('work', { id: w.id }) },
          h('div.mini', cover(w)),
          h('div', h('div', { style: { fontWeight: 600 } }, w.title, w.newCount ? h('span.badge.new', { style: { marginLeft: '8px' } }, 'NEW') : null), h('div.muted', { style: { fontSize: '12px' } }, [KIND[w.kind], w.doujin ? '同人' : null, w.year, w.tags.map((t) => '#' + t.name).join(' ')].filter(Boolean).join(' · '))),
          h('div.muted', statusFor(w.kind)[w.watchStatus] || ''),
          h('div.num', w.episodeCount ? `${w.watchedCount}/${w.episodeCount}` : ''),
          h('div.num', { style: { fontWeight: 700 } }, fmtScore(w.score))))));
      }
    } catch (e) {
      if (my !== latest) return;
      wall?.stop();
      wall = null;
      clear(results).append(loadError(e, load));
    } finally { if (my === latest) results.classList.remove('waiting'); }
  }
  await load();
}

async function newWork() {
  const title = await promptBox('新增作品', { placeholder: '作品名稱', label: '之後可以加入季、集數、片源，或用 AniList 自動補資料。' });
  if (!title?.trim()) return;
  try {
    const w = await call('works.create', { kind: state.kind || 'anime', title });
    router.go('work', { id: w.id });
  } catch (e) { toastErr(e); }
}

let scanning = null; // the scan that is running, whatever started it
export async function rescan() {
  if (scanning) return void toast('正在掃描，完成後會通知你。');
  scanning = working('正在掃描資料夾…', () => call('library.scan', { markNew: true }));
  const r = await scanning;
  scanning = null;
  if (!r) return;
  toast(`掃描完成（${(r.millis / 1000).toFixed(1)} 秒）：新增 ${r.added} 個檔案${r.newEpisodes.length ? `，其中 ${r.newEpisodes.length} 個是新的集數或卷` : ''}${r.missing ? `，${r.missing} 個檔案已不在原位置` : ''}${r.restored ? `，${r.restored} 個檔案回來了` : ''}${r.errors.length ? `；${r.errors.length} 個讀不出來` : ''}`);
  if (r.errors.length) toastErr(r.errors.slice(0, 3).join('\n'));
  if (router.current?.name === 'library' || !inUse()) router.refresh(); // elsewhere a refresh could wipe unsent text
}
/** Stays busy for the whole scan, also on a page opened after it began. */
export function scanButton(tag, html) {
  const btn = h(tag, { onclick: () => busy(btn, rescan), html });
  if (scanning) busy(btn, () => scanning);
  return btn;
}

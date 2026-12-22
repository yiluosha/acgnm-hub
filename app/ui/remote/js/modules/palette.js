// Search on the tablet: full-width sheet instead of the desktop's command palette.
import { h, clear, modal, debounce, toastErr, KIND } from '../util.js';
import { call, coverUrl } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';

export function openPalette() {
  modal((close) => {
    const res = h('div.results');
    const go = (...a) => { close(); router.go(...a); };
    const item = (title, sub, img, ic, run) => h('div.item', { onclick: run }, h('div.ic', img ? h('img', { src: img }) : h('span', { html: icon(ic) })), h('div.grow', h('div.t', title), sub ? h('div.s', sub) : null));
    const search = debounce(async (q) => {
      if (!q.trim()) { clear(res); return; }
      try {
        const r = await call('search', { q });
        clear(res).append(
          ...r.works.map((w) => item(w.title, [KIND[w.kind], w.doujin ? '同人' : null, w.year].filter(Boolean).join(' · '), coverUrl(w.cover), 'anime', () => go('work', { id: w.id }))),
          ...r.creators.map((c) => item(c.name, c.nameNative || '創作者', null, 'user', () => go('creator', { id: c.id }))),
          ...r.tags.map((t) => item('#' + t.name, `${t.count} 部`, null, 'tag', () => go('library', { tagId: t.id, kind: null }))));
        if (!res.firstChild) res.append(h('div.muted', { style: { padding: '16px' } }, '沒有結果'));
      } catch (e) { toastErr(e); }
    }, 150);
    return h('div.palette', h('input', { type: 'search', placeholder: '搜尋作品、創作者、tag…', oninput: (e) => search(e.target.value) }), res);
  });
  document.querySelector('#overlay-root .modal:last-child')?.classList.add('bare');
}
export const openUrlDialog = () => {};
export const showHelp = () => {};

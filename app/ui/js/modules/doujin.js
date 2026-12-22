// 同人作品: a property of a work, with any number of originals (works, a universe, or just a name).
import { h, clear, cover, posterCard, KIND, modal, confirmBox, toastErr, debounce, escapeHtml } from '../util.js';
import { call, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';

/** Line under the title of a fan work: what it is based on. */
export function doujinPanel(w, d) {
  if (!w.doujin) return null;
  const edit = can('doujin.add');
  return h('div.origins', h('span.muted', '同人原作'),
    d.origins.map((o) => {
      if (o.work) return h('button.chip.clickable', { onclick: () => router.go('work', { id: o.work.id }), html: icon('link') + escapeHtml(o.name) });
      if (o.universe) return h('span.chip', { title: '整個系列', html: icon('universe') + escapeHtml(o.universe.name) });
      return h('span.chip', o.name, edit && o.candidates.length
        ? h('button.link', { title: `作品庫裡有「${o.candidates[0].title}」（${KIND[o.candidates[0].kind]}）`, onclick: () => (o.candidates.length === 1 ? link(o, o.candidates[0].id) : doujinDialog(w, d)) }, '連到作品庫')
        : null);
    }),
    !d.origins.length ? h('span.muted', '還沒指定') : null,
    edit ? h('button.icon-btn.sm', { title: '編輯同人原作', html: icon('edit'), onclick: () => doujinDialog(w, d) }) : null);
}

/** On an original: the fan works based on it, apart from official relations. */
export function doujinSection(d) {
  return h('div.section', h('div.section-head', h('h2', '同人作品'), h('span.count', d.doujins.length)),
    h('div.mini-cards', d.doujins.map((x) => posterCard(x, { onClick: () => router.go('work', { id: x.id }), sub: [KIND[x.kind], x.year].filter(Boolean).join(' · ') }))));
}

async function link(o, originId) {
  try { await call('doujin.link', { id: o.id, originId }); router.refresh(); } catch (e) { toastErr(e); }
}

export function doujinDialog(w, d) {
  let origins = d.origins;
  let on = w.doujin;
  let changed = false;
  modal((close) => {
    const list = h('div.origin-list');
    const results = h('div.origin-results');
    const sw = h('input', { type: 'checkbox', checked: on });
    const body = h('div.stack');
    const run = async (fn) => {
      try { await fn(); changed = true; } catch (e) { toastErr(e); }
      const fresh = await call('works.get', { id: w.id });
      origins = fresh.origins;
      on = fresh.work.doujin;
      render();
    };
    sw.onchange = async () => {
      if (!sw.checked && origins.length && !(await confirmBox('不再是同人作品？', `會移除記下的 ${origins.length} 筆原作，作品本身不受影響。`, { ok: '移除' }))) { sw.checked = true; return; }
      run(() => call('doujin.set', { id: w.id, on: sw.checked }));
    };
    const add = (args) => { inp.value = ''; return run(() => call('doujin.add', { workId: w.id, ...args })); };
    let latest = 0;
    const inp = h('input.input', { placeholder: '搜尋原作，或直接打名稱', style: { width: '100%' } });
    const searchNow = async () => {
      const q = inp.value.trim(), my = ++latest;
      const [works, universes] = await Promise.all([
        call('works.list', { filter: { query: q, doujin: false, limit: 8, sort: q ? 'title' : 'recent' } }),
        call('universes.list'),
      ]);
      if (my !== latest) return; // typed on meanwhile
      const has = (k, id) => origins.some((o) => o[k]?.id === id);
      clear(results);
      for (const x of works.filter((x) => x.id !== w.id && !has('work', x.id))) {
        results.append(h('button.origin-row', { onclick: () => add({ originId: x.id }) }, h('div.mini', cover(x)), h('div.grow', h('div', x.title), h('div.muted', [KIND[x.kind], x.year].filter(Boolean).join(' · '))), h('span', { html: icon('plus') })));
      }
      for (const u of universes.filter((u) => !has('universe', u.id) && (!q || u.name.toLowerCase().includes(q.toLowerCase()))).slice(0, 4)) {
        results.append(h('button.origin-row', { onclick: () => add({ universeId: u.id }) }, h('div.mini.ic', { html: icon('universe') }), h('div.grow', h('div', u.name), h('div.muted', '整個系列（世界觀）')), h('span', { html: icon('plus') })));
      }
      if (q) results.append(h('button.origin-row', { onclick: () => add({ name: q }) }, h('div.mini.ic', { html: icon('edit') }), h('div.grow', h('div', `先記下「${q}」`), h('div.muted', '原作還不在作品庫；之後加入時可以一鍵連上')), h('span', { html: icon('plus') })));
    };
    inp.oninput = debounce(searchNow, 120);
    inp.onkeydown = async (e) => { if (e.key === 'Enter' && !e.isComposing && inp.value.trim()) { await searchNow(); results.firstChild?.click(); } };
    function render() {
      sw.checked = on;
      clear(list);
      for (const o of origins) {
        list.append(h('div.origin-row.picked', o.work ? h('div.mini', cover(o.work)) : h('div.mini.ic', { html: icon(o.universe ? 'universe' : 'edit') }),
          h('div.grow', h('div', o.name), h('div.muted', o.work ? [KIND[o.work.kind], o.work.year].filter(Boolean).join(' · ') : o.universe ? '整個系列（世界觀）' : '只有名稱，不在作品庫'),
            o.candidates.length ? h('div.row.wrap', o.candidates.map((c) => h('button.btn.sm', { onclick: () => run(() => call('doujin.link', { id: o.id, originId: c.id })) }, `連到「${c.title}」（${KIND[c.kind]}）`))) : null),
          h('button.icon-btn.sm', { title: '移除', html: icon('x'), onclick: () => run(() => call('doujin.remove', { id: o.id })) })));
      }
      searchNow();
    }
    body.append(h('h2', '同人作品'),
      h('label.row', h('span.grow', h('div', { style: { fontWeight: 600 } }, '這是同人作品'), h('div.muted', { style: { fontSize: '12.5px' } }, '和官方的「原作／改編」分開記，原作還沒確定也可以先標。')), h('span.switch', sw, h('span'))),
      list, inp, results,
      h('div.foot', h('button.btn.primary', { onclick: () => close() }, '完成')));
    render();
    if (matchMedia('(hover:hover)').matches) setTimeout(() => inp.focus(), 40);
    return body;
  }, { onClose: () => changed && router.refresh() });
}

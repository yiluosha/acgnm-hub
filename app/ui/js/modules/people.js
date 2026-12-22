// Creators and tags.
import { h, clear, posterCard, KIND, ROLE, toastErr, confirmBox, phGradient, debounce, menu, modal } from '../util.js';
import { call, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { rating, comments } from '../components.js';

export async function renderCreators(page) {
  const list = h('div', { style: { display: 'grid', gridTemplateColumns: 'repeat(auto-fill, minmax(240px, 1fr))', gap: '8px' } });
  const load = async (q) => {
    const cs = await call('creators.list', { q });
    clear(list);
    if (!cs.length) list.append(h('div.muted', { style: { gridColumn: '1 / -1' } }, can('works.addCreator') ? '還沒有創作者。在作品頁加入原作者、監督或製作公司，或用 AniList 自動補上。' : '還沒有創作者，可以在筆電上加入。'));
    cs.forEach((c) => list.append(h('div.creator-chip', { style: { background: 'var(--surface)', border: '1px solid var(--border)' }, onclick: () => router.go('creator', { id: c.id }) },
      h('div.av', { '--ph': phGradient(c.name) }, c.name.slice(0, 1)),
      h('div.grow', h('div.ellipsis', { style: { fontWeight: 600 } }, c.name), h('div.role', c.nameNative || (c.kind === 'studio' ? '製作公司' : '個人'))))));
  };
  page.append(h('div.lib-head', h('h1', '創作者'), h('span.spacer'), h('input.input', { placeholder: '搜尋', oninput: debounce((e) => load(e.target.value), 150) })), list);
  await load('');
}

export async function renderCreator(page, { id }) {
  const d = await call('creators.get', { id });
  const c = d.creator;
  const byRole = new Map();
  d.works.forEach(({ role, work }) => { if (!byRole.has(role)) byRole.set(role, []); byRole.get(role).push(work); });
  page.append(
    h('div.row', { style: { gap: '20px', alignItems: 'center' } },
      h('div.av', { style: { width: '84px', height: '84px', borderRadius: '50%', background: phGradient(c.name), display: 'flex', alignItems: 'center', justifyContent: 'center', fontSize: '34px', fontWeight: 800, color: '#fff' } }, c.name.slice(0, 1)),
      h('div.grow', h('h1', c.name), c.nameNative ? h('div.text-2', c.nameNative) : null, h('div.muted', `${c.kind === 'studio' ? '製作公司' : '個人'} · ${d.works.length} 部作品`)),
      h('div', h('div.muted', { style: { fontSize: '12px' } }, '評分'), rating({ type: 'creator', id, value: d.score })),
      !can('creators.update') ? null : h('button.icon-btn', { html: icon('more'), onclick: (e) => menu(e.currentTarget, [
        { text: '編輯', icon: 'edit', run: () => edit(c) },
        { text: '刪除', icon: 'trash', danger: true, run: async () => { if (await confirmBox(`刪除「${c.name}」？`, '只會移除創作者資料，作品不受影響。', { danger: true, ok: '刪除' })) { await call('creators.delete', { id }); router.back(); } } },
      ]) })),
    c.note ? h('div.synopsis', { style: { marginTop: '16px' } }, c.note) : '',
  );
  for (const [role, works] of byRole) {
    page.append(h('div.section', h('div.section-head', h('h2', ROLE[role] || role), h('span.count', works.length)),
      h('div.poster-grid', works.map((w) => posterCard(w, { onClick: () => router.go('work', { id: w.id }), sub: [KIND[w.kind], w.year].filter(Boolean).join(' · ') })))));
  }
  page.append(h('div.section', h('div.section-head', h('h2', '留言')), comments({ type: 'creator', id })));
}

function edit(c) {
  modal((close) => {
    const name = h('input.input', { value: c.name });
    const native = h('input.input', { value: c.nameNative });
    const kind = h('select.select', [['person', '個人'], ['studio', '製作公司 / 社團']].map(([k, l]) => h('option', { value: k, selected: c.kind === k }, l)));
    const note = h('textarea.textarea', { value: c.note, rows: 4 });
    return h('div.stack', h('h2', '編輯創作者'), h('div.kv', h('label', '名字'), name, h('label', '原文名'), native, h('label', '類型'), kind, h('label', '備註'), note),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        try { await call('creators.update', { id: c.id, name: name.value, nameNative: native.value, kind: kind.value, note: note.value }); close(); router.refresh(); } catch (e) { toastErr(e); }
      } }, '儲存')));
  });
}

const SWATCHES = ['', '#7c9cff', '#c79bff', '#ff8fb3', '#ff6b7a', '#ffc46b', '#5fd3a2', '#4fd1e8', '#a3a8b8'];

export async function renderTags(page) {
  const tags = await call('tags.list');
  const table = h('div.tag-table');
  const newInp = h('input.input', { placeholder: '新 tag 名稱', onkeydown: (e) => e.key === 'Enter' && add() });
  async function add() {
    if (!newInp.value.trim()) return;
    try { await call('tags.create', { name: newInp.value }); router.refresh(); } catch (e) { toastErr(e); }
  }
  page.append(h('div.lib-head', h('h1', 'Tags'), h('span.spacer'), newInp, h('button.btn', { onclick: add, html: icon('plus') + '新增' })),
    h('div.muted', { style: { marginBottom: '16px', marginTop: '-6px' } }, '改名成已存在的 tag 會自動合併。顏色和分組只影響顯示。'));
  if (!tags.length) table.append(h('div.muted', '還沒有 tag。在作品頁直接打字就能新增。'));
  for (const t of tags) {
    const name = h('input.input', { value: t.name, onchange: async () => { try { await call('tags.update', { id: t.id, name: name.value }); router.refresh(); } catch (e) { toastErr(e); } } });
    const grp = h('input.input', { value: t.group, placeholder: '分組（選填）', onchange: () => call('tags.update', { id: t.id, group: grp.value }).catch(toastErr) });
    const sw = h('div.swatches', SWATCHES.map((c) => h('span.swatch' + (t.color === c ? '.active' : ''), { '--c': c || 'var(--surface-3)', title: c || '無', onclick: async () => { await call('tags.update', { id: t.id, color: c }); router.refresh(); } })));
    table.append(h('div.tag-row',
      h('span.chip', { '--c': t.color || 'var(--muted)' }, t.color ? h('span.dot') : null, '#'),
      h('div.row', name, sw),
      grp,
      h('a', { href: '#', onclick: (e) => { e.preventDefault(); router.go('library', { tagId: t.id, kind: null }); } }, `${t.count} 部`),
      h('div.row',
        h('button.icon-btn.sm', { title: '合併到…', html: icon('merge'), onclick: (e) => menu(e.currentTarget, [{ label: `把 #${t.name} 合併到` }, ...tags.filter((x) => x.id !== t.id).map((x) => ({ text: '#' + x.name, run: async () => { await call('tags.merge', { into: x.id, from: t.id }); router.refresh(); } }))]) }),
        h('button.icon-btn.sm', { title: '刪除', html: icon('trash'), onclick: async () => { if (await confirmBox(`刪除 #${t.name}？`, `會從 ${t.count} 部作品上移除。`, { danger: true, ok: '刪除' })) { await call('tags.delete', { id: t.id }); router.refresh(); } } }))));
  }
  page.append(table);
}

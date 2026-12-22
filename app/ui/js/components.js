// Shared widgets: rating (0.0–10.0), comments with @時間 anchors, tag editor, work picker.
import { h, ico, fmtScore, scoreClass, relTime, toastErr, confirmBox, menu, escapeHtml, rangeFill, posterCard, KIND, clear, debounce } from './util.js';
import { call, bus } from './api.js';
import { icon } from './icons.js';

/** Rating widget. Click the number to type an exact value; slider moves in 0.1 steps. */
export function rating({ type, id, value, compact = false, onChange }) {
  let cur = value;
  const root = h('div.rating' + (compact ? '.compact' : ''));
  const render = () => {
    clear(root);
    const num = h('div.value.num' + (cur == null ? '.unset' : ''), { title: '點一下輸入分數', class: scoreClass(cur) }, cur == null ? '未評分' : fmtScore(cur));
    const slider = h('input', { type: 'range', min: 0, max: 10, step: 0.1, value: cur ?? 5, title: '0.0 – 10.0' });
    rangeFill(slider);
    slider.oninput = () => { rangeFill(slider); num.textContent = (+slider.value).toFixed(1); num.className = 'value num ' + scoreClass(+slider.value); };
    slider.onchange = () => save(+slider.value);
    num.onclick = () => {
      const inp = h('input.input.value-input', { type: 'number', min: 0, max: 10, step: 0.1, value: cur ?? '', 'data-own-escape': true });
      inp.onkeydown = (e) => { if (e.key === 'Enter') inp.blur(); if (e.key === 'Escape') { inp.value = cur ?? ''; inp.blur(); } };
      inp.onblur = () => { const v = inp.value.trim(); inp.validity.badInput ? render() : v === '' ? (cur != null ? save(null) : render()) : save(+v); };
      num.replaceWith(inp);
      inp.focus();
      inp.select();
    };
    root.append(num, slider);
    if (cur != null) root.append(h('button.icon-btn.sm', { title: '清除評分', onclick: () => save(null), html: icon('x') }));
  };
  async function save(v) {
    if (v != null) v = Math.round(Math.min(10, Math.max(0, v)) * 10) / 10;
    try {
      cur = await call('ratings.set', { type, id, score: v });
      onChange?.(cur);
      bus.emit('rated', { type, id, score: cur });
    } catch (e) { toastErr(e); }
    render();
  }
  render();
  return root;
}

const ANCHOR_RE = /@((?:\d{1,2}:)?\d{1,2}:\d{2}(?:\.\d{1,3})?)(?:\s?[-~～]\s?((?:\d{1,2}:)?\d{1,2}:\d{2}(?:\.\d{1,3})?))?/g;
export function parseTime(t) {
  const [main, frac = '0'] = t.split('.');
  const p = main.split(':').map(Number);
  const s = p.length === 3 ? p[0] * 3600 + p[1] * 60 + p[2] : p[0] * 60 + p[1];
  return s + Number('0.' + frac);
}

const PLACE_RE = /@([pP]|頁|段)\s?(\d{1,7})(?:\s?[-~～]\s?(\d{1,7}))?/g; // @p12, @p12-14, @段120

/** Render a comment body with @時間, @p12 and @段120 turned into clickable chips. onSeek(value, unit). */
export function commentBody(body, onSeek) {
  const el = h('div.body');
  let last = 0;
  const found = [
    ...[...body.matchAll(ANCHOR_RE)].map((m) => ({ m, at: parseTime(m[1]), unit: 'ms', label: m[2] ? `${m[1]}–${m[2]}` : m[1], title: '跳到這個時間', ic: 'play' })),
    ...[...body.matchAll(PLACE_RE)].filter((m) => +m[2] > 0).map((m) => { const s = m[1] === '段'; const n = m[3] ? `${m[2]}–${m[3]}` : m[2]; return { m, at: +m[2], unit: s ? 's' : 'p', label: s ? `第 ${n} 段` : `第 ${n} 頁`, title: s ? '跳到這一段' : '跳到這一頁', ic: 'book' }; }),
  ].sort((a, b) => a.m.index - b.m.index);
  for (const { m, at, unit, label, title, ic } of found) {
    if (m.index < last) continue;
    el.append(document.createTextNode(body.slice(last, m.index)));
    el.append(h('button.ts-chip', { title, onclick: (e) => { e.stopPropagation(); onSeek?.(at, unit); }, html: icon(ic) + escapeHtml(label) }));
    last = m.index + m[0].length;
  }
  el.append(document.createTextNode(body.slice(last)));
  return el;
}

/**
 * Comment thread for a target. `scopes` lets the user switch between e.g. 整部 / 本季 / 含各集.
 * `getTime` (optional) supplies the current playback time for the @ button, or `getAnchor` the text of an anchor
 * ("@p12"); `onSeek(value, comment, unit)` handles chip clicks, `onChange` runs after every change.
 */
export function comments({ type, id, scopes, getTime, getAnchor, anchorLabel, onSeek, onChange, placeholder, compact = false }) {
  const root = h('div.comments');
  let scope = scopes ? scopes[0] : { type, id, label: '', children: false };
  const list = h('div.comments');
  const ta = h('textarea.textarea', { placeholder: placeholder || '寫點什麼…（用 @12:34 或 @12:34-13:05 標記片段）', rows: compact ? 3 : 3 });
  const insertAt = () => {
    const t = getAnchor ? getAnchor() : getTime ? '@' + fmtClock(getTime()) : null;
    if (t == null) return;
    const s = t + ' ';
    const p = ta.selectionStart ?? ta.value.length;
    ta.value = ta.value.slice(0, p) + s + ta.value.slice(p);
    ta.focus();
    ta.selectionStart = ta.selectionEnd = p + s.length;
  };
  ta.onkeydown = (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); submit(); }
    if (e.key === '@' && (getTime || getAnchor) && ta.value.slice(0, ta.selectionStart).match(/(^|\s)$/)) {
      e.preventDefault();
      insertAt();
    }
  };
  async function submit() {
    const body = ta.value.trim();
    if (!body) return;
    try {
      await call('comments.add', { type: scope.writeType || scope.type, id: scope.writeId || scope.id, body });
      ta.value = '';
      load();
      bus.emit('commented', scope);
      onChange?.();
    } catch (e) { toastErr(e); }
  }
  const tools = h('div.tools',
    getTime || getAnchor ? h('button.btn.sm', { onclick: insertAt, title: '插入目前位置（在輸入框打 @ 也可以）' }, anchorLabel || '@ 目前時間') : null,
    h('span.hint.grow', matchMedia('(hover:none)').matches ? '' : 'Ctrl+Enter 送出'),
    h('button.btn.sm.primary', { onclick: submit }, '留言'),
  );
  const scopeBar = scopes && scopes.length > 1
    ? h('div.seg', scopes.map((s, i) => h('button' + (i === 0 ? '.active' : ''), {
      onclick: (e) => { scope = s; [...e.target.parentNode.children].forEach((b) => b.classList.toggle('active', b === e.target)); load(); },
    }, s.label)))
    : null;
  root.append(scopeBar || '', h('div.composer', ta, tools), list);

  async function load() {
    try {
      const items = await call('comments.list', { type: scope.type, id: scope.id, children: !!scope.children });
      clear(list);
      if (!items.length) list.append(h('div.muted', { style: { padding: '8px 2px' } }, '還沒有留言。'));
      const byParent = new Map();
      items.forEach((c) => { const k = c.parentId || 0; if (!byParent.has(k)) byParent.set(k, []); byParent.get(k).push(c); });
      for (const c of byParent.get(0) || []) {
        list.append(row(c));
        (byParent.get(c.id) || []).reverse().forEach((r) => list.append(row(r, true)));
      }
    } catch (e) { toastErr(e); }
  }
  function row(c, reply = false) {
    const showLabel = scope.children && !(c.targetType === scope.type && c.targetId === scope.id);
    const el = h('div.comment' + (reply ? '.reply' : ''),
      h('div.grow',
        h('div.head', showLabel ? h('span.badge', c.targetLabel) : null, h('span', relTime(c.createdAt)), c.updatedAt > c.createdAt + 5 ? h('span', '（已編輯）') : null),
        commentBody(c.body, (t, unit) => onSeek?.(t, c, unit)),
      ),
      h('div.actions',
        !reply ? h('button.icon-btn.sm', { title: '回覆', onclick: () => replyTo(c), html: icon('comment') }) : null,
        h('button.icon-btn.sm', { title: '更多', onclick: (e) => menu(e.currentTarget, [
          { text: '編輯', icon: 'edit', run: () => edit(c, el) },
          { text: '刪除', icon: 'trash', danger: true, run: async () => { if (await confirmBox('刪除這則留言？', null, { danger: true, ok: '刪除' })) { await call('comments.delete', { id: c.id }); load(); onChange?.(); } } },
        ]), html: icon('more') }),
      ),
    );
    return el;
  }
  function edit(c, el) {
    const t = h('textarea.textarea', { value: c.body, rows: 3, style: { width: '100%' } });
    const box = h('div.comment', h('div.grow', t, h('div.row', { style: { marginTop: '8px', justifyContent: 'flex-end' } },
      h('button.btn.sm.ghost', { onclick: () => load() }, '取消'),
      h('button.btn.sm.primary', { onclick: async () => { try { await call('comments.update', { id: c.id, body: t.value }); load(); onChange?.(); } catch (e) { toastErr(e); } } }, '儲存'))));
    el.replaceWith(box);
    t.focus();
  }
  function replyTo(c) {
    const t = h('textarea.textarea', { rows: 2, placeholder: '回覆…', style: { width: '100%' } });
    const box = h('div.comment.reply', h('div.grow', t, h('div.row', { style: { marginTop: '8px', justifyContent: 'flex-end' } },
      h('button.btn.sm.ghost', { onclick: () => box.remove() }, '取消'),
      h('button.btn.sm.primary', { onclick: async () => {
        try { await call('comments.add', { type: c.targetType, id: c.targetId, body: t.value, parentId: c.id }); load(); } catch (e) { toastErr(e); }
      } }, '回覆'))));
    const anchor = [...list.children].find((n) => n.contains(document.activeElement)) || null;
    (anchor || list.firstChild)?.after(box);
    t.focus();
  }
  load();
  root.reload = load;
  root.focusInput = () => ta.focus();
  return root;
}

export function fmtClock(sec) {
  sec = Math.max(0, Math.floor(sec));
  const hh = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
  const p = (n) => String(n).padStart(2, '0');
  return hh ? `${hh}:${p(m)}:${p(s)}` : `${p(m)}:${p(s)}`;
}

/** Inline tag editor with autocomplete; tags are created on the fly. */
export function tagEditor({ workId, tags, onChange }) {
  const root = h('div.tag-editor');
  let all = null;
  const render = () => {
    clear(root);
    for (const t of tags) {
      root.append(h('span.chip', { '--c': t.color || 'var(--muted)' }, t.color ? h('span.dot') : null, '#' + t.name,
        h('button.x', { title: '移除', html: icon('x'), onclick: async () => { tags = await call('works.removeTag', { workId, tagId: t.id }); onChange?.(tags); render(); } })));
    }
    const inp = h('input.input', { placeholder: '+ 新增 tag' });
    const sug = h('div.menu.suggest.hidden');
    const wrap = h('div.add', inp, sug);
    let focus = -1, items = [];
    const show = async () => {
      all ??= await call('tags.list');
      const q = inp.value.trim().replace(/^#/, '').toLowerCase();
      items = all.filter((t) => !tags.some((x) => x.id === t.id) && (!q || t.name.toLowerCase().includes(q))).slice(0, 8);
      clear(sug);
      if (q && !all.some((t) => t.name.toLowerCase() === q)) items.push({ name: inp.value.trim().replace(/^#/, ''), create: true });
      items.forEach((t, i) => sug.append(h('button' + (i === focus ? '.focus' : ''), { onmousedown: (e) => { e.preventDefault(); add(t.name); } }, t.create ? `建立「${t.name}」` : '#' + t.name)));
      sug.classList.toggle('hidden', !items.length || document.activeElement !== inp);
    };
    async function add(name) {
      if (!name.trim()) return;
      try {
        tags = await call('works.addTag', { workId, name });
        all = null;
        onChange?.(tags);
        render();
        root.querySelector('input')?.focus();
      } catch (e) { toastErr(e); }
    }
    inp.oninput = () => { focus = -1; show(); };
    inp.onfocus = show;
    inp.onblur = () => setTimeout(() => sug.classList.add('hidden'), 100);
    inp.onkeydown = (e) => {
      if (e.key === 'ArrowDown') { focus = Math.min(items.length - 1, focus + 1); show(); e.preventDefault(); }
      if (e.key === 'ArrowUp') { focus = Math.max(-1, focus - 1); show(); e.preventDefault(); }
      if (e.key === 'Enter') { add(focus >= 0 ? items[focus].name : inp.value); }
      if (e.key === 'Backspace' && !inp.value && tags.length) { call('works.removeTag', { workId, tagId: tags[tags.length - 1].id }).then((t) => { tags = t; onChange?.(t); render(); root.querySelector('input')?.focus(); }); }
    };
    root.append(wrap);
  };
  render();
  return root;
}

/** Modal content: search the library and pick a work. */
export function workPicker({ exclude, onPick, onName, notKinds, title = '選擇作品', extra }) {
  return (close) => {
    const res = h('div.poster-grid.s', { style: { marginTop: '14px', maxHeight: '46vh', overflowY: 'auto', padding: '4px' } });
    const search = debounce(async (q) => {
      const ws = await call('works.list', { filter: { query: q, limit: 60, sort: q ? 'title' : 'recent', notKinds: notKinds || [] } });
      clear(res);
      if (q.trim() && onName) res.append(h('button.btn', { style: { gridColumn: '1 / -1' }, onclick: () => { close(); onName(q.trim()); }, html: icon('edit') + `先記下「${escapeHtml(q.trim())}」` }));
      ws.filter((w) => w.id !== exclude).forEach((w) => res.append(posterCard(w, { onClick: () => { close(); onPick(w); }, sub: [w.year, KIND[w.kind]].filter(Boolean).join(' · ') })));
    }, 150);
    const inp = h('input.input', { placeholder: '搜尋標題…', style: { width: '100%' }, oninput: (e) => search(e.target.value) });
    search('');
    return h('div', h('h2', title), extra || '', inp, res);
  };
}

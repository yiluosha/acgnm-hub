// 自動抓新集數: inbox of new items + subscriptions.
import { h, clear, toast, toastErr, modal, confirmBox, relTime, menu, busy, working } from '../util.js';
import { call, listen } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { section } from './home.js';
import { playMedia } from './player.js';

const ACTIONS = { notify: '只通知我', add: '自動加入作品庫（串流播放）', download: '自動下載', open: '交給系統預設程式開啟（例如你的下載工具）' };
const STATUS = { new: ['新', 'new'], added: ['已加入', 'ok'], downloaded: ['已下載', 'ok'], ignored: ['已忽略', ''], baseline: ['既有', ''], failed: ['失敗', 'err'] };

// What is going on now, as told by the events: checks and downloads also start in the background.
let checking = false;
let runBtn = null;
const downloading = new Set(); // feed item ids
const asked = new Set(); // downloads started from this page, which reports on them itself
const showChecking = () => { if (runBtn) { runBtn.disabled = checking; runBtn.classList.toggle('busy', checking); } };

export async function renderTracker(page) {
  const [items, subs, settings] = await Promise.all([call('tracker.items', { limit: 200 }), call('tracker.list'), call('settings.get')]);
  runBtn = h('button.btn.primary', { html: icon('refresh') + '立即檢查全部', onclick: async () => {
    try {
      const r = await call('tracker.runAll');
      if (r.busy) return void toast('背景正在檢查，稍後再看。');
      const failed = r.subscriptions.filter((s) => s.error).length;
      if (failed) toast(`${failed} 個來源檢查失敗，原因寫在下面的清單。`, { error: true });
      else if (!r.newCount) toast('目前沒有新集數'); // new ones are announced by 'done'
    } catch (e) { toastErr(e); }
  } });
  showChecking();
  page.append(h('div.lib-head', h('h1', '追蹤新集數'), h('span.spacer'), runBtn),
    h('div.muted', { style: { marginTop: '-8px' } }, {
      startup: '每次開啟程式時檢查一次作品庫資料夾和下面的追蹤來源。程式關掉時不會在背景執行。',
      interval: `開啟程式時檢查，之後每 ${settings['tracker.intervalMinutes']} 分鐘再檢查（只在程式開著時）。`,
      manual: '只在你按「立即檢查全部」時檢查。可在設定中改。',
    }[settings['tracker.mode']] || ''));

  const inbox = items.filter((i) => i.status !== 'baseline');
  const box = h('div');
  if (!inbox.length) box.append(h('div.muted', '還沒有抓到新集數。'));
  for (const it of inbox.slice(0, 100)) box.append(itemRow(it));
  page.append(section('抓到的新集數', inbox.length, box));

  const subBox = h('div');
  if (!subs.length) subBox.append(h('div.empty', { style: { padding: '30px' } }, h('div', '在作品頁按「追蹤新集數」來新增來源。'),
    h('div.muted', { style: { fontSize: '12.5px', marginTop: '6px' } }, '支援 YouTube 播放清單或頻道、RSS / Atom feed、yt-dlp 能讀的清單網址，以及 plugin 片源。')));
  for (const s of subs) {
    subBox.append(h('div.sub-row',
      h('div', { style: { minWidth: 0 } },
        h('div.row', h('a', { href: '#', onclick: (e) => { e.preventDefault(); router.go('work', { id: s.workId }); }, style: { fontWeight: 600 } }, s.workTitle), h('span.badge', s.provider), !s.enabled ? h('span.badge', '已暫停') : null, h('span.badge.accent', ACTIONS[s.action].split('（')[0])),
        h('div.url', s.url),
        h('div.muted', { style: { fontSize: '12px' } }, s.lastError ? h('span', { style: { color: 'var(--red)' } }, '錯誤：' + s.lastError) : s.lastChecked ? `上次檢查 ${relTime(s.lastChecked)}` : '還沒檢查')),
      h('div.row',
        h('button.btn.sm', { onclick: (e) => busy(e.currentTarget, async () => { const r = await call('tracker.check', { id: s.id }); toast(r.error ? '檢查失敗：' + r.error : `找到 ${r.found} 個項目，${r.newItems?.length || 0} 個是新的`, { error: !!r.error }); router.refresh(); }) }, '檢查'),
        h('button.icon-btn.sm', { html: icon('edit'), onclick: async () => { const d = await call('works.get', { id: s.workId }); subscriptionDialog({ workId: s.workId, seasons: d.seasons, sub: s, onSaved: () => router.refresh() }); } }))));
  }
  page.append(section('追蹤來源', subs.length, subBox));
}

function itemRow(it) {
  const loading = downloading.has(it.id);
  const [label, cls] = loading ? ['下載中…', 'accent'] : STATUS[it.status] || [it.status, ''];
  return h('div.inbox-item',
    h('div', { style: { minWidth: 0 } },
      h('div.row', h('span', { style: { fontWeight: 600 } }, it.workTitle), it.episode != null ? h('span.badge', `第 ${it.episode} 集`) : null, h('span.badge' + (cls ? '.' + cls : ''), label)),
      h('div.muted.ellipsis', { style: { fontSize: '12.5px' } }, it.title),
      h('div.muted', { style: { fontSize: '11.5px' } }, relTime(it.published || it.foundAt))),
    h('div.row',
      it.mediaId ? h('button.btn.sm.primary', { onclick: () => playMedia(it.mediaId), html: icon('play') + '播放' }) : h('button.btn.sm.primary', { onclick: (e) => busy(e.currentTarget, () => act(it, 'play')), html: icon('play') + '播放' }),
      h('button.icon-btn.sm', { title: '更多', html: icon('more'), onclick: (e) => menu(e.currentTarget, [
        !it.mediaId ? { text: '加入作品庫', icon: 'plus', run: () => act(it, 'add') } : null,
        loading ? null : { text: '下載', icon: 'download', run: () => act(it, 'download') },
        { text: '用系統預設程式開啟', icon: 'globe', run: () => act(it, 'open') },
        it.status === 'new' ? { text: '忽略', icon: 'x', run: () => act(it, 'ignore') } : null,
      ]) })));
}

async function act(it, action) {
  try {
    if (action === 'download') { asked.add(it.id); toast('開始下載…'); }
    const r = await call('tracker.itemAction', { id: it.id, action });
    if (action === 'play' && r?.context && !r.external) {
      const { playMedia: pm } = await import('./player.js');
      pm(r.context.media.id);
    }
    if (action === 'download') toast('下載完成，已加入作品庫');
    router.refresh();
  } catch (e) { toastErr(e); }
}

/** Create / edit a subscription for a work. */
export async function subscriptionDialog({ workId, seasons, sub, onSaved }) {
  const providers = await call('providers.list');
  const s = sub ? { ...sub } : { id: 0, workId, provider: 'youtube', url: '', includePattern: '', excludePattern: '', action: 'notify', targetDir: '', enabled: true, seasonId: null };
  modal((close) => {
    const listable = providers.filter((p) => p.canList);
    const prov = h('select.select', listable.map((p) => h('option', { value: p.id, selected: s.provider === p.id }, p.name)));
    const url = h('input.input', { value: s.url, placeholder: 'YouTube 播放清單 / 頻道網址、RSS feed 網址…', style: { width: '100%' } });
    const inc = h('input.input', { value: s.includePattern, placeholder: '標題要包含（regex，選填），例如 1080p|中文' });
    const exc = h('input.input', { value: s.excludePattern, placeholder: '標題不要包含（regex，選填），例如 720p|PV' });
    const action = h('select.select', Object.entries(ACTIONS).map(([k, l]) => h('option', { value: k, selected: s.action === k }, l)));
    const season = h('select.select', h('option', { value: '' }, '依標題自動判斷（預設第 1 季）'), seasons.map((x) => h('option', { value: x.season.id, selected: s.seasonId === x.season.id }, x.season.title || (x.season.number === 0 ? '特別篇' : `第 ${x.season.number} 季`))));
    const dir = h('input.input', { value: s.targetDir, placeholder: '下載位置（留空用設定裡的預設資料夾）' });
    const enabled = h('input', { type: 'checkbox', checked: s.enabled });
    const preview = h('div', { style: { maxHeight: '180px', overflowY: 'auto', fontSize: '12.5px' } });
    const note = h('div.muted', { style: { fontSize: '12px' } });
    const showNote = () => { note.textContent = providers.find((p) => p.id === prov.value)?.note || ''; };
    prov.onchange = showNote;
    url.oninput = () => {
      const v = url.value;
      if (/youtube\.com|youtu\.be/.test(v)) prov.value = 'youtube';
      else if (/rss|atom|feed|\.xml/i.test(v)) prov.value = 'feed';
      showNote();
    };
    showNote();
    const test = async () => {
      clear(preview).append(h('div.spinner'));
      try {
        const items = await call('tracker.preview', { url: url.value, provider: prov.value });
        const re = (p) => { try { return p ? new RegExp(p, 'i') : null; } catch { return null; } };
        const ri = re(inc.value), rx = re(exc.value);
        clear(preview).append(h('div.muted', `讀到 ${items.length} 個項目（顯示前 50 個；劃掉的是被規則排除的）`));
        for (const it of items) {
          const ok = (!ri || ri.test(it.title)) && (!rx || !rx.test(it.title));
          preview.append(h('div.row', { style: { padding: '3px 0', opacity: ok ? 1 : 0.45, textDecoration: ok ? 'none' : 'line-through' } },
            h('span.badge', it.episode != null ? `#${it.episode}` : '—'), h('span.ellipsis.grow', it.title)));
        }
      } catch (e) { clear(preview).append(h('div', { style: { color: 'var(--red)' } }, String(e))); }
    };
    return h('div.stack', h('h2', sub ? '編輯追蹤來源' : '追蹤新集數'),
      h('div.field', h('label', '來源網址'), url),
      h('div.kv',
        h('label', '來源類型'), prov,
        h('label', '有新集數時'), action,
        h('label', '放到'), season,
        h('label', '包含'), inc,
        h('label', '排除'), exc,
        h('label', '下載位置'), dir,
        h('label', '啟用'), h('label.switch', enabled, h('span'))),
      note,
      h('div.muted', { style: { fontSize: '12px' } }, '第一次檢查時已存在的項目只會記下來（不會自動下載），之後新出現的才會照設定處理。BT / magnet 連結請選「交給系統預設程式開啟」，由你自己的下載工具處理。'),
      h('div.row', h('button.btn.sm', { onclick: test }, '預覽來源'), h('span.spacer')),
      preview,
      h('div.foot',
        sub ? h('button.btn.danger.ghost', { onclick: async () => { if (await confirmBox('刪除這個追蹤來源？', null, { danger: true, ok: '刪除' })) { await call('tracker.delete', { id: s.id }); close(); onSaved?.(); } } }, '刪除') : null,
        h('span.spacer'),
        h('button.btn.ghost', { onclick: () => close() }, '取消'),
        h('button.btn.primary', { onclick: async () => {
          let saved;
          try {
            saved = await call('tracker.save', { sub: { ...s, provider: prov.value, url: url.value, includePattern: inc.value, excludePattern: exc.value, action: action.value, targetDir: dir.value, enabled: enabled.checked, seasonId: season.value ? +season.value : null } });
          } catch (e) { return toastErr(e); }
          close();
          onSaved?.();
          const r = await working('已儲存，正在檢查這個來源…', () => call('tracker.check', { id: saved.id }));
          if (r) { toast(r.error ? '檢查失敗：' + r.error : `讀到 ${r.found} 個項目`, { error: !!r.error }); onSaved?.(); }
        } }, '儲存')));
  }, { wide: true });
}

export function initTracker() {
  listen('tracker', (m) => {
    if (m.type === 'start' || m.type === 'done') { checking = m.type === 'start'; showChecking(); }
    if (m.type === 'done' && m.summary?.newCount) toast(`有 ${m.summary.newCount} 個新集數`, { action: { label: '查看', run: () => router.go('tracker') } });
    if (m.type === 'download-start') downloading.add(m.id);
    if (m.type === 'download-done' || m.type === 'download-failed') {
      downloading.delete(m.id);
      if (asked.delete(m.id)) { /* act() says how it went */ }
      else if (m.type === 'download-done') toast('下載完成，已加入作品庫');
      else toast('下載失敗：' + m.error, { error: true });
    }
    if (m.type === 'start') return;
    if (router.current?.name === 'tracker') router.refresh(); // counts the badge too
    else document.dispatchEvent(new CustomEvent('badge-refresh'));
  });
}

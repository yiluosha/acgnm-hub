import { h, cover, posterCard, phGradient, toastErr, placeText, begun } from '../util.js';
import { call, coverUrl, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { playMedia, openFiles } from './player.js';
import { openUrlDialog } from './palette.js';
import { addFolderFlow, artRow } from './shelf.js';

export { addFolderFlow };

export async function renderHome(page) {
  const d = await call('home');
  if (!d.workCount && !d.continue.length && !d.illustrations?.length) {
    page.append(h('div.empty',
      h('div.art-icon', { html: icon('anime') }),
      h('h2', can('library.addFolder') ? '歡迎使用 ACGNM Hub' : '作品庫還是空的'),
      !can('library.addFolder') ? h('div', '先在筆電上加入動畫、漫畫、小說或插畫的資料夾，這裡就會出現。') : [
      h('div', '加入放動畫、漫畫、小說或插畫的資料夾，我會依檔名自動整理好。'),
      h('div.actions',
        h('button.btn.primary.lg', { onclick: () => addFolderFlow(), html: icon('folder') + '加入資料夾' }),
        h('button.btn.lg', { onclick: openFiles, html: icon('file') + '直接開啟檔案' }),
        h('button.btn.lg', { onclick: openUrlDialog, html: icon('link') + '開啟網址（YouTube 等）' }),
      ),
      h('div.muted', { style: { marginTop: '28px', fontSize: '12.5px' } }, '也可以直接把影片、漫畫或 epub 拖進視窗。按 ? 看所有快捷鍵。')],
    ));
    return;
  }
  const [first, ...rest] = d.continue;
  const at = (c) => placeText(c.format, c.position, c.duration);
  const pct = (c) => Math.min(100, ((c.position + (c.format ? 1 : 0)) / c.duration) * 100) + '%';
  if (first) {
    const url = coverUrl(first.cover);
    page.append(h('div.home-hero', { onclick: () => playMedia(first.mediaId), style: { cursor: 'pointer' } },
      h('div.bg' + (url ? '' : '.ph'), { style: url ? { backgroundImage: `url("${url}")` } : {}, '--ph': phGradient(first.title) }),
      h('div.content',
        h('div.cover', cover({ cover: first.cover, title: first.title })),
        h('div.grow',
          h('div.kicker', begun(first.format, first.position) ? (first.format ? '繼續閱讀' : '繼續觀看') : first.format ? '接下來讀' : '下一集'),
          h('h1', first.title),
          h('div.hero-ep', first.subtitle),
          first.duration ? h('div.bar', h('i', { style: { width: pct(first) } })) : h('div', { style: { height: '14px' } }),
          h('div.row',
            h('button.btn.primary.lg', { onclick: (e) => { e.stopPropagation(); playMedia(first.mediaId); }, html: icon(first.format ? 'book' : 'play') + (begun(first.format, first.position) ? `從 ${at(first)} 繼續` : first.format ? '開始閱讀' : '開始播放') }),
            first.workId ? h('button.btn.lg', { onclick: (e) => { e.stopPropagation(); router.go('work', { id: first.workId }); } }, '作品頁') : null,
          ),
        ),
      ),
    ));
  }
  if (rest.length) {
    page.append(section('繼續看', rest.length, h('div.wide-row', rest.map((c) => {
      const url = coverUrl(c.cover);
      return h('div.wide-card', { onclick: () => playMedia(c.mediaId) },
        h('div.thumb', url ? h('img', { src: url, loading: 'lazy', style: { objectPosition: 'center 25%' } }) : h('div.ph', { '--ph': phGradient(c.title) }),
          h('div.play-dot', { html: icon(c.format ? 'book' : 'play') }),
          c.duration && begun(c.format, c.position) ? h('div.bar', h('i', { style: { width: pct(c) } })) : null),
        h('div.info', h('div.t.ellipsis', c.title), h('div.s.ellipsis', [c.subtitle, begun(c.format, c.position) ? at(c) : ''].filter(Boolean).join(' · ') || '下一集')));
    }))));
  }
  if (d.inbox.length) {
    page.append(section('抓到的新集數', d.inbox.length, h('div', d.inbox.slice(0, 5).map((it) =>
      h('div.inbox-item', h('div', h('div', { style: { fontWeight: 600 } }, it.workTitle, ' ', h('span.badge.new', it.episode != null ? `第 ${it.episode} 集` : 'NEW')), h('div.muted.ellipsis', { style: { fontSize: '12px' } }, it.title)),
        h('div.row', h('button.btn.sm.primary', { onclick: () => playFound(it), html: icon('play') + '播放' }),
          h('button.btn.sm', { onclick: () => router.go('tracker') }, '全部')))),
    ), h('button.btn.sm.ghost', { onclick: () => router.go('tracker') }, '查看全部')));
  }
  if (d.newEpisodes.length) page.append(section('有新內容的作品', d.newEpisodes.length, grid(d.newEpisodes)));
  if (d.watching.length) page.append(section('正在看', d.watching.length, grid(d.watching)));
  if (d.inboxWorks?.length) page.append(section('待整理', d.inboxWorks.length, grid(d.inboxWorks.slice(0, 12)),
    h('button.btn.sm.ghost', { onclick: () => router.go('library', { kind: null, status: 'inbox' }) }, '全部')));
  if (d.illustrations?.length) page.append(section('插畫', null, artRow(d.illustrations), h('button.btn.sm.ghost', { onclick: () => router.go('library', { kind: 'illustration' }) }, '全部')));
  if (d.recent.length) page.append(section('最近加入', null, grid(d.recent), h('button.btn.sm.ghost', { onclick: () => router.go('library') }, '整個作品庫')));
}

/** Put a found item in the library if it isn't there yet, and open it in the player. */
async function playFound(it) {
  try {
    await playMedia(it.mediaId ?? await call('tracker.itemAction', { id: it.id, action: 'add' }));
    router.refresh();
  } catch (e) { toastErr(e); }
}

function grid(ws) {
  return h('div.poster-grid', ws.map((w) => posterCard(w, { onClick: () => router.go('work', { id: w.id }) })));
}

export function section(title, count, body, action) {
  return h('div.section', h('div.section-head', h('h2', title), count != null ? h('span.count', count) : null, h('span.spacer'), action || null), body);
}

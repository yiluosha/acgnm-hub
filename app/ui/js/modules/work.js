import { h, clear, escapeHtml, cover, posterCard, KIND, REL, ROLE, SEASON_KIND, statusFor, isReading, unitOf, placeText, begun, fmtTime, fmtScore, toast, toastErr, confirmBox, promptBox, modal, menu, phGradient, relTime, readNumber, busy, working } from '../util.js';
import { call, coverUrl, can } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { rating, comments, tagEditor, workPicker } from '../components.js';
import { doujinPanel, doujinSection, doujinDialog } from './doujin.js';
import { playMedia } from './player.js';
import { subscriptionDialog } from './tracker.js';
import { addLinkDialog, siteOf } from './shelf.js';

let currentSeason = new Map(); // workId -> season id
const NOT_BACK = '之後掃描也不會再加回來；要找回來，用設定 → 作品庫 →「找回移除過的項目」。';

export async function renderWork(page, { id }) {
  const d = await call('works.get', { id });
  const w = d.work;
  const url = coverUrl(w.cover);
  const totalMain = d.seasons.reduce((n, s) => n + s.episodes.filter((e) => ['main', 'movie'].includes(e.kind)).length, 0);
  const watched = d.seasons.reduce((n, s) => n + s.episodes.filter((e) => ['main', 'movie'].includes(e.kind) && e.progress?.finished).length, 0);
  const nextEp = d.nextUp && findEpisodeByMedia(d, d.nextUp);
  const reading = isReading(w.kind);
  const art = w.kind === 'illustration';
  const subs = can('tracker.list') && !reading ? await call('tracker.list', { workId: id }) : [];
  if (d.seasons.some((s) => s.episodes.some((e) => e.isNew))) call('works.clearNew', { id }).catch(() => {});

  // ── hero ──
  const statusSel = h('select.select', { onchange: (e) => update({ watchStatus: e.target.value }) },
    Object.entries(statusFor(w.kind)).map(([k, l]) => h('option', { value: k, selected: w.watchStatus === k }, l)));
  const fav = h('button.icon-btn' + (w.favorite ? '.active' : ''), { title: '最愛', html: icon(w.favorite ? 'heartFill' : 'heart'), onclick: async () => { await update({ favorite: !w.favorite }); router.refresh(); } });
  const linkOnly = nextEp?.ep.media.every((m) => m.source === 'web');
  const playLabel = nextEp
    ? (nextEp.ep.progress && !nextEp.ep.progress.finished && begun(formatOf(nextEp.ep), nextEp.ep.progress.position) ? `繼續 ${epName(nextEp)}（${placeText(formatOf(nextEp.ep), nextEp.ep.progress.position, nextEp.ep.progress.duration)}）` : linkOnly ? '開啟官方頁面' : art ? '看圖' : `${reading ? '閱讀' : '播放'} ${epName(nextEp)}`)
    : null;
  const openCover = art && d.nextUp ? () => playMedia(d.nextUp) : null;
  page.append(h('div.work-hero' + (art ? '.art-hero' : ''),
    h('div.backdrop-img' + (url ? '' : '.ph'), { style: url ? { backgroundImage: `url("${url}")` } : {}, '--ph': phGradient(w.title) }),
    h('div.inner',
      can('works.pickCover') ? h('div.work-cover', { onclick: (e) => (openCover ? openCover() : coverMenu(e.currentTarget, w)) }, cover(w), h('button.btn.sm.edit', { onclick: (e) => { e.stopPropagation(); coverMenu(e.currentTarget, w); }, html: icon('edit') + '封面' })) : h('div.work-cover', { onclick: openCover, style: openCover ? {} : { cursor: 'default' } }, cover(w)),
      h('div.work-info',
        h('div.kind', (KIND[w.kind] || w.kind) + (w.doujin ? ' · 同人' : '')),
        h('h1', { style: { userSelect: 'text' } }, w.title),
        w.titleNative ? h('div.native', { style: { userSelect: 'text' } }, w.titleNative) : null,
        h('div.meta-line',
          w.year ? h('span', w.year) : null,
          reading ? d.seasons.filter((s) => s.episodes.length && !art).map((s) => h('span', `${s.episodes.length} ${unitOf(s.season.kind)}`)) : totalMain ? h('span', `${totalMain} 集`) : null,
          totalMain && !art ? h('span', `${reading ? '讀過' : '看過'} ${watched}`) : null,
          !reading && d.seasons.length > 1 ? h('span', `${d.seasons.filter((s) => s.season.number > 0).length} 季`) : null,
          d.universe ? h('span.chip' + (can('works.setUniverse') ? '.clickable' : ''), { onclick: () => can('works.setUniverse') && universeDialog(w, d), html: icon('universe') + escapeHtml(d.universe.name) }) : null,
        ),
        doujinPanel(w, d),
        h('div', { style: { marginTop: '14px' } }, tagEditor({ workId: id, tags: d.tags })),
        h('div.work-actions',
          playLabel ? h('button.btn.primary.lg', { onclick: () => playMedia(d.nextUp), html: icon(linkOnly ? 'globe' : reading ? 'book' : 'play') + escapeHtml(playLabel) }) : null,
          statusSel, fav,
          !can('tracker.save') || reading ? null : h('button.btn', { onclick: () => subscriptionDialog({ workId: id, seasons: d.seasons, onSaved: () => router.refresh() }), html: icon('bell') + (subs.length ? `追蹤中（${subs.length}）` : '追蹤新集數') }),
          h('button.icon-btn', { title: '更多', html: icon('more'), onclick: (e) => workMenu(e.currentTarget, w, d) }),
        ),
      ),
      h('div.work-side', h('div.muted', { style: { fontSize: '12px' } }, '整部作品評分'), rating({ type: 'work', id, value: d.score })),
    ),
  ));

  // ── body ──
  const main = h('div');
  const side = h('div', { style: { display: 'flex', flexDirection: 'column', gap: '18px' } });
  page.append(h('div.work-body', main, side));

  if (w.synopsis) {
    const syn = h('div.synopsis.clamp', w.synopsis);
    main.append(h('div.section', { style: { marginTop: '0' } }, syn, w.synopsis.length > 180 ? h('button.btn.sm.ghost', { style: { marginTop: '6px', paddingLeft: 0 }, onclick: (e) => { syn.classList.toggle('clamp'); e.target.textContent = syn.classList.contains('clamp') ? '展開' : '收合'; } }, '展開') : null));
  }

  // the same title as something else in the library: the comic of this anime, the novel of this comic
  if (d.sameTitle?.length && can('relations.set')) {
    const rank = { novel: 0, comic: 1 };
    main.append(h('div.panel.same-title', h('span', '作品庫裡還有同名的'),
      d.sameTitle.map((o) => {
        const older = (rank[o.kind] ?? 2) < (rank[w.kind] ?? 2);
        return h('div.row', h('button.chip.clickable', { onclick: () => router.go('work', { id: o.id }) }, `${KIND[o.kind]}「${o.title}」`),
          h('button.btn.sm', { onclick: async () => { try { await call('relations.set', { from: w.id, to: o.id, kind: older ? 'source' : 'adaptation' }); router.refresh(); } catch (e) { toastErr(e); } }, html: icon('link') + (older ? '連成原作' : '連成改編') }));
      })));
  }

  // files that were deleted from disk
  const missingEps = d.seasons.flatMap((s) => s.episodes).filter((e) => e.media.length && e.media.every((m) => m.missing));
  if (missingEps.length) {
    main.append(h('div.panel', { style: { marginBottom: '18px', display: 'flex', gap: '14px', alignItems: 'center', flexWrap: 'wrap', padding: '14px 18px' } },
      h('div.grow', h('div', { style: { fontWeight: 600 } }, reading ? `${missingEps.length} 個檔案已經不在了` : `${missingEps.length} 集的影片檔已經不在了`),
        h('div.muted', { style: { fontSize: '12.5px' } }, reading ? '作品資訊、評分、留言和閱讀紀錄都還在。檔案放回原位後重新掃描就會恢復，也可以清掉沒看過的。' : '作品資訊、評分、留言和看過紀錄都還在。可以為這些集數加上線上片源（點該集），或清掉沒看過的那幾集。')),
      !can('works.cleanMissing') ? null : h('button.btn.sm', { onclick: async () => {
        if (!(await confirmBox('清除找不到檔案的集數？', '只清掉沒看過、沒評分也沒留言的集數；看過或有留言的集數會保留成「只留資訊」。', { ok: '清除' }))) return;
        try { const r = await call('works.cleanMissing', { id }); toast(`清掉 ${r.episodes} ${reading ? '個' : '集'}`); router.refresh(); } catch (e) { toastErr(e); }
      } }, '清除沒看過的')));
  }

  // seasons & episodes
  const seasonsEl = h('div.section', { style: { marginTop: w.synopsis ? '26px' : '0' } });
  main.append(seasonsEl);
  renderSeasons(seasonsEl, d);

  // relations
  const relSec = h('div.section');
  const groups = new Map();
  for (const r of d.related) {
    if (!groups.has(r.relation)) groups.set(r.relation, []);
    groups.get(r.relation).push(r);
  }
  relSec.append(h('div.section-head', h('h2', '關聯作品'), h('span.spacer'),
    can('relations.set') ? h('button.btn.sm', { onclick: () => addRelation(w), html: icon('plus') + '新增關聯' }) : null,
    can('works.setUniverse') ? h('button.btn.sm', { onclick: () => universeDialog(w, d), html: icon('universe') + '世界觀' }) : null));
  if (!d.related.length && !d.sameUniverse.length) relSec.append(h('div.muted', !can('relations.set') ? '還沒有關聯作品。' : '還沒有關聯作品。可以連到前作、續作、原作漫畫或小說，或用 AniList 自動補上。'));
  for (const [rel, items] of groups) {
    relSec.append(h('div.rel-group', h('h3', REL[rel] || rel), h('div.mini-cards', items.map((r) => {
      const card = posterCard(r.work, { onClick: () => router.go('work', { id: r.work.id }), sub: [KIND[r.work.kind], r.work.year].filter(Boolean).join(' · ') });
      if (can('relations.remove')) card.addEventListener('contextmenu', (e) => { e.preventDefault(); menu(e, [{ text: '移除關聯', icon: 'x', danger: true, run: async () => { await call('relations.remove', { a: id, b: r.work.id }); router.refresh(); } }]); });
      return card;
    }))));
  }
  if (d.sameUniverse.length) relSec.append(h('div.rel-group', h('h3', `同世界觀 · ${d.universe.name}`), h('div.mini-cards', d.sameUniverse.map((x) => posterCard(x, { onClick: () => router.go('work', { id: x.id }), sub: [KIND[x.kind], x.year].filter(Boolean).join(' · ') })))));
  for (const c of d.sameCreator) {
    relSec.append(h('div.rel-group', h('h3', `${c.creator.name} 的其他作品`), h('div.mini-cards', c.works.map((x) => posterCard(x, { onClick: () => router.go('work', { id: x.id }), sub: [KIND[x.kind], x.year].filter(Boolean).join(' · ') })))));
  }
  main.append(relSec);
  if (d.doujins.length) main.append(doujinSection(d));

  // comments
  const scopes = [{ type: 'work', id, label: '整部作品' }, { type: 'work', id, label: '全部（含各季各集）', children: true }];
  main.append(h('div.section', h('div.section-head', h('h2', '留言'), h('span.count', d.commentCount)),
    comments({ type: 'work', id, scopes, placeholder: reading ? '寫點什麼…' : undefined, onSeek: (t, c, unit) => seekFromComment(d, unit === 'ms' ? t : t - 1, c) })));

  // side: creators
  const creators = h('div.side-card', h('div.row', h('h3.grow', '創作者'), can('works.addCreator') ? h('button.icon-btn.sm', { title: '新增', html: icon('plus'), onclick: () => addCreator(w) }) : null));
  if (!d.creators.length) creators.append(h('div.muted', { style: { fontSize: '13px' } }, '原作者、監督、製作公司…'));
  for (const c of d.creators) {
    creators.append(h('div.creator-chip', { onclick: () => router.go('creator', { id: c.id }), oncontextmenu: (e) => { e.preventDefault(); if (can('works.removeCreator')) menu(e, [{ text: '從這部作品移除', icon: 'x', danger: true, run: async () => { await call('works.removeCreator', { workId: id, creatorId: c.id, role: c.role }); router.refresh(); } }]); } },
      h('div.av', { '--ph': phGradient(c.name) }, c.name.slice(0, 1)),
      h('div.grow', h('div.ellipsis', c.name), h('div.role', ROLE[c.role] || c.role))));
  }
  if (d.creators.length || can('works.addCreator')) side.append(creators);

  // side: tracking
  const track = h('div.side-card', h('div.row', h('h3.grow', '追蹤新集數'), h('button.icon-btn.sm', { title: '新增來源', html: icon('plus'), onclick: () => subscriptionDialog({ workId: id, seasons: d.seasons, onSaved: () => router.refresh() }) })));
  if (!subs.length) track.append(h('div.muted', { style: { fontSize: '13px' } }, '加上 YouTube 播放清單、RSS 或資料夾來源，有新集數時自動抓。'));
  for (const s of subs) {
    track.append(h('div', { style: { fontSize: '13px' } },
      h('div.row', h('span.badge', s.provider), h('span.grow.ellipsis', s.url), h('button.icon-btn.sm', { html: icon('edit'), onclick: () => subscriptionDialog({ workId: id, seasons: d.seasons, sub: s, onSaved: () => router.refresh() }) })),
      h('div.muted', { style: { fontSize: '12px' } }, s.lastError ? h('span', { style: { color: 'var(--red)' } }, s.lastError) : s.lastChecked ? `上次檢查 ${relTime(s.lastChecked)}` : '還沒檢查')));
  }
  if (can('tracker.save') && !reading) side.append(track);

  // side: info
  side.append(h('div.side-card', h('h3', '資訊'),
    h('div.kv', { style: { fontSize: '13px' } },
      h('label', '類型'), h('div', KIND[w.kind]),
      h('label', '年份'), h('div', w.year || '—'),
      w.titleAlt.length ? [h('label', '別名'), h('div', { style: { userSelect: 'text' } }, w.titleAlt.join('、'))] : null,
      h('label', '加入'), h('div', relTime(w.createdAt)),
      w.externalIds?.anilist ? [h('label', 'AniList'), h('a', { href: '#', onclick: (e) => { e.preventDefault(); call('system.openUrl', { url: `https://anilist.co/${['comic', 'novel'].includes(w.kind) ? 'manga' : 'anime'}/${w.externalIds.anilist}` }); } }, '#' + w.externalIds.anilist)] : null,
    ),
    can('works.create') ? h('button.btn.sm', { onclick: () => editWork(w), html: icon('edit') + '編輯資料' }) : null));

  async function update(patch) {
    try { Object.assign(w, await call('works.update', { id, patch })); } catch (e) { toastErr(e); }
  }
}

function epName({ season, ep }) {
  const unit = unitOf(season.season.kind);
  const n = ep.number != null ? `第 ${ep.number} ${unit}` : ep.title || '';
  if (unit !== '集') return n;
  return season.season.number > 1 ? `S${season.season.number} ${n}` : n;
}

function findEpisodeByMedia(d, mediaId) {
  for (const s of d.seasons) for (const e of s.episodes) if (e.media.some((m) => m.id === mediaId)) return { season: s, ep: e };
  return null;
}

function seekFromComment(d, t, c) {
  let mediaId = null;
  if (c.targetType === 'episode') {
    for (const s of d.seasons) for (const e of s.episodes) if (e.id === c.targetId) mediaId = e.media[0]?.id;
  } else if (c.targetType === 'media') mediaId = c.targetId;
  if (mediaId) playMedia(mediaId, t);
  else toast('這則留言沒有對應到某一集或某一卷，跳不過去。');
}

function renderSeasons(root, d) {
  clear(root);
  const w = d.work;
  const idx = Math.max(0, d.seasons.findIndex((s) => s.season.id === currentSeason.get(w.id)));
  const reading = isReading(w.kind);
  const tabs = h('div.season-tabs', d.seasons.map((s, i) => h('button' + (i === idx ? '.active' : ''), { onclick: () => { currentSeason.set(w.id, s.season.id); renderSeasons(root, d); } },
    seasonTitle(s.season), h('span.cnt', s.episodes.length))));
  root.append(h('div.section-head', h('h2', w.kind === 'illustration' ? '圖與連結' : reading ? '卷與話' : '集數'), h('span.spacer'),
    !can('seasons.add') ? null : reading ? [h('button.btn.sm', { onclick: () => addBook(w, d), html: icon('plus') + '加入檔案' }), h('button.btn.sm', { onclick: () => addLinkDialog({ workId: w.id, kind: w.kind }), html: icon('link') + '加入連結' })] : h('button.btn.sm', { onclick: (e) => busy(e.currentTarget, async () => { const s = await call('seasons.add', { workId: w.id }); currentSeason.set(w.id, s.id); router.refresh(); }), html: icon('plus') + '新增季' })));
  if (!d.seasons.length) {
    root.append(h('div.muted', !can('seasons.add') ? '這裡還沒有東西。' : reading ? '還沒有檔案。把放檔案的資料夾加進作品庫，或在這裡加入單一檔案、官方頁連結。' : '還沒有集數。掃描資料夾、加入追蹤來源，或手動新增一季。'));
    return;
  }
  if (!reading || d.seasons.length > 1) root.append(tabs);
  const sv = d.seasons[idx];
  const s = sv.season;
  root.append(h('div.season-bar',
    h('span.muted', { style: { fontSize: '12.5px' } }, [SEASON_KIND[s.kind] || s.kind, s.year].filter(Boolean).join(' · ')),
    h('span.spacer'),
    rating({ type: 'season', id: s.id, value: sv.score, compact: true }),
    h('button.btn.sm', { onclick: () => seasonComments(s), html: icon('comment') + (reading ? '留言' : '本季留言') + (sv.commentCount ? ` ${sv.commentCount}` : '') }),
    h('button.icon-btn.sm', { title: '更多選項', html: icon('more'), onclick: (e) => seasonMenu(e.currentTarget, sv, d) })));
  const list = h('div.ep-list');
  if (!sv.episodes.length) list.append(h('div.muted', { style: { padding: '10px' } }, '這裡還沒有東西。'));
  for (const e of sv.episodes) list.append(episodeRow(e, s, d));
  root.append(list);
}

function seasonTitle(s) {
  if (s.title) return s.title;
  if (['volume', 'chapter', 'book', 'art'].includes(s.kind)) return SEASON_KIND[s.kind];
  if (s.number === 0) return '特別篇';
  return `第 ${s.number} 季`;
}

function episodeRow(e, s, d) {
  const p = e.progress;
  const watched = !!p?.finished;
  const main = ['main', 'movie'].includes(e.kind);
  const missing = e.media.length && e.media.every((m) => m.missing);
  const dur = e.media.find((m) => m.duration)?.duration;
  const reading = isReading(d.work.kind), unit = unitOf(s.kind), fmt = formatOf(e);
  const srcs = [...new Set(e.media.map((m) => m.source.split(':')[0]))].filter((x) => x !== 'web');
  const pages = e.media.filter((m) => m.source === 'web');
  const langs = fmt === 'text' ? [...new Set(e.media.map((m) => ({ ja: '日文', zh: '中文', 'zh-Hant': '繁中', 'zh-Hans': '簡中', en: '英文' })[m.lang]).filter(Boolean))] : [];
  const no = main ? (e.number ?? '•') : (e.kind.toUpperCase() + (e.number ?? ''));
  // Of several equal sources, the one that was begun.
  const media = (p && !watched && e.media.find((m) => m.id === p.mediaId && !m.missing && m.source === e.media[0].source)) || e.media[0];
  const row = h('div.ep' + (watched ? '.watched' : '') + (missing ? '.missing' : ''), {
    onclick: () => (e.media.length && !missing ? playMedia(media.id) : can('episodes.addSource') ? addSource(e, d.work.kind) : toast(missing ? '筆電上的檔案已經刪除了' : reading ? '這裡還沒有檔案' : '這一集還沒有片源')),
    oncontextmenu: (ev) => { ev.preventDefault(); epMenu(ev, e, s, d); },
  },
    h('div.no', no),
    h('div', { style: { minWidth: 0 } },
      h('div.t.ellipsis', e.title || (e.number != null ? (main ? `第 ${e.number} ${unit}` : `${e.kind.toUpperCase()} ${e.number}`) : e.media[0]?.title || '未命名')),
      h('div.s',
        e.isNew ? h('span.badge.new', 'NEW') : null,
        srcs.map((x) => x !== 'local' ? h('span.src-badge.' + x, { youtube: 'YouTube', bahamut: '動畫瘋', url: '網址', plugin: 'Plugin', feed: 'RSS' }[x] || x) : null),
        langs.length ? h('span.src-badge' + (langs.length > 1 ? '.web' : ''), langs.length > 1 ? `${langs.join('＋')} 對照` : langs[0]) : null,
        pages.map((m) => h('button.src-badge.web', { title: '開啟官方頁面', onclick: (ev) => { ev.stopPropagation(); playMedia(m.id); } }, siteOf(m.uri) || '官方頁')),
        !e.media.length ? h('span', (reading ? '沒有檔案' : '沒有片源') + (can('episodes.addSource') ? ' · 點一下加入' : '')) : null,
        missing ? h('span', { style: { color: 'var(--amber)' } }, watched ? '已看過 · 檔案已刪除' : reading ? '檔案已刪除' : can('episodes.addSource') ? '檔案已刪除 · 點一下加入線上片源' : '檔案已刪除') : null,
        dur && !fmt ? h('span.num', fmtTime(dur)) : fmt === 'pages' && dur ? h('span.num', `${dur} 頁`) : null,
        p && !watched && begun(fmt, p.position) ? h('span', `看到 ${placeText(fmt, p.position, p.duration || dur)}`) : null,
        e.commentCount ? h('span', { html: icon('comment') + e.commentCount, style: { display: 'inline-flex', gap: '3px', alignItems: 'center' } }) : null,
      ),
      p && !watched && (p.duration || dur) ? h('div.pbar', h('i', { style: { width: (p.position / (p.duration || dur)) * 100 + '%' } })) : null,
    ),
    h('div.right',
      e.score != null ? h('span.num', { style: { fontWeight: 700, color: 'var(--text-2)' } }, fmtScore(e.score)) : null,
      h('button.icon-btn.sm', { title: '評分與留言', html: icon('comment'), onclick: (ev) => { ev.stopPropagation(); episodeDialog(e, s, d); } }),
      h('button.check', { title: watched ? '標記為未看' : '標記看過', html: icon('check'), onclick: async (ev) => { ev.stopPropagation(); try { await call('watched.set', { type: 'episode', id: e.id, watched: !watched }); router.refresh(); } catch (er) { toastErr(er); } } }),
    ),
  );
  return row;
}

function epMenu(ev, e, s, d) {
  menu(ev, [
    e.media.length ? { text: isReading(d.work.kind) ? '從頭開始看' : '從頭播放', icon: isReading(d.work.kind) ? 'book' : 'play', run: () => playMedia(e.media[0].id, 0) } : null,
    { text: '評分與留言', icon: 'comment', run: () => episodeDialog(e, s, d) },
    { text: e.progress?.finished ? '標記為未看' : '標記看過', icon: 'check', run: async () => { await call('watched.set', { type: 'episode', id: e.id, watched: !e.progress?.finished }); router.refresh(); } },
    ...(!can('episodes.update') ? [] : [
    { text: d.work.kind === 'novel' ? '加入另一種語言的版本…' : isReading(d.work.kind) ? '加入檔案或連結…' : '加入片源（檔案或網址）', icon: 'link', run: () => addSource(e, d.work.kind) },
    { text: isReading(d.work.kind) ? '編輯卷數與標題' : '編輯集數', icon: 'edit', run: () => editEpisode(e, d) },
    '-',
    ...e.media.map((m) => ({ text: `${m.source === 'local' ? '在資料夾中顯示' : '開啟網址'}：${m.title || m.uri}`.slice(0, 60), icon: m.source === 'local' ? 'folder' : 'globe', run: () => m.source === 'local' ? call('system.reveal', { path: m.uri }) : call('system.openUrl', { url: m.uri }) })),
    e.media.length ? '-' : null,
    { text: isReading(d.work.kind) ? '移除這一項' : '刪除這一集', icon: 'trash', danger: true, run: async () => { if (await confirmBox(isReading(d.work.kind) ? '移除這一項？' : '刪除這一集？', '只刪除作品庫裡的紀錄，不會刪除檔案。' + NOT_BACK, { danger: true, ok: '刪除' })) { await call('episodes.delete', { id: e.id }); router.refresh(); } } },
    ]),
  ]);
}

function episodeDialog(e, s, d) {
  const reading = isReading(d.work.kind);
  const label = (s.number > 1 ? `第 ${s.number} 季 · ` : '') + (e.number != null ? `第 ${e.number} ${unitOf(s.kind)}` : e.title);
  modal((close) => h('div.stack',
    h('h2', [d.work.title, label].filter(Boolean).join(' · ')),
    h('div.row', h('span.muted', reading ? '評分' : '這一集的評分'), rating({ type: 'episode', id: e.id, value: e.score, onChange: () => {} })),
    comments({ type: 'episode', id: e.id, onSeek: (t, c, unit) => { if (!e.media[0]) return toast(reading ? '這裡還沒有檔案' : '這一集還沒有片源'); close(); playMedia(e.media[0].id, unit === 'ms' ? t : t - 1); }, placeholder: formatOf(e) === 'text' ? '寫點什麼…（@段120 標記段落，點一下就能跳過去）' : reading ? '寫點什麼…（@p12 或 @p12-14 標記頁數，點一下就能跳過去）' : '寫點什麼…（@12:34 或 @12:34-13:05 標記片段，點一下就能從那裡播放）' }),
  ), { wide: true, onClose: () => router.refresh() });
}

function seasonComments(s) {
  modal(() => h('div.stack', h('h2', `${seasonTitle(s)} · 留言`),
    comments({ type: 'season', id: s.id, scopes: [{ type: 'season', id: s.id, label: '本季' }, { type: 'season', id: s.id, label: '含各集', children: true }] })), { wide: true, onClose: () => router.refresh() });
}

/** Kind of file behind an entry: '' video, 'pages', 'text' or 'image'. */
const formatOf = (e) => e.media.find((m) => m.format)?.format || '';

/** One more file for a comic, novel or picture that isn't in a scanned folder. */
async function addBook(w, d) {
  const kind = w.kind === 'illustration' ? 'art' : 'volume';
  try {
    const s = d.seasons.find((x) => x.season.kind === kind) || null;
    const no = kind === 'art' ? null : Math.max(0, ...(s?.episodes || []).map((e) => e.number || 0)) + 1;
    const answer = kind === 'art' ? '' : await promptBox('第幾卷？', { value: String(no), label: '選好之後再挑檔案。空著表示不分卷。', ok: '選擇檔案…' });
    if (answer == null) return;
    const seasonId = s?.season.id ?? (await call('seasons.add', { workId: w.id, kind })).id;
    const number = answer.trim() === '' || isNaN(+answer) ? null : +answer;
    const had = number != null && s?.episodes.find((e) => e.number === number);
    const ep = had || await call('episodes.add', { seasonId, number });
    let m = null;
    try { m = await call('episodes.addSource', { episodeId: ep.id }); } finally {
      if (!m && !had) await call('episodes.delete', { id: ep.id }); // nothing was picked
      if (!m && !s) await call('seasons.delete', { id: seasonId });
    }
    router.refresh();
  } catch (e) { toastErr(e); }
}

async function addSource(e, kind) {
  if (isReading(kind)) {
    return void modal((close) => {
      const inp = h('input.input', { placeholder: 'https://…', style: { width: '100%' } });
      const add = async (uri) => { close(); try { await call('episodes.addSource', { episodeId: e.id, uri }); router.refresh(); } catch (er) { toastErr(er); } };
      return h('div.stack', h('h2', kind === 'novel' ? '加入另一個版本' : '加入檔案或連結'),
        h('div.muted', kind === 'novel' ? '選同一卷的日文或中文檔案，就能對照著看。如果那個檔案已經自成一部作品，會搬過來合在一起。' : '同一項可以有多個檔案，也可以連到官方頁面。'),
        h('button.btn', { onclick: () => add(), html: icon('file') + '選擇本機檔案…' }),
        h('div.field', h('label', '或貼上官方頁網址'), inp),
        h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: () => inp.value.trim() && add(inp.value.trim()) }, '加入連結')));
    });
  }
  modal((close) => {
    const inp = h('input.input', { placeholder: 'https://www.youtube.com/watch?v=… 或任何影片網址', style: { width: '100%' } });
    return h('div.stack', h('h2', '加入片源'),
      h('div.muted', '同一集可以有多個片源（例如本機檔案和 YouTube），播放時優先使用本機檔案。'),
      h('button.btn', { onclick: async () => { close(); try { await call('episodes.addSource', { episodeId: e.id }); router.refresh(); } catch (er) { toastErr(er); } }, html: icon('file') + '選擇本機檔案…' }),
      h('div.field', h('label', '或貼上網址'), inp),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        if (!inp.value.trim()) return;
        try { await call('episodes.addSource', { episodeId: e.id, uri: inp.value.trim() }); close(); router.refresh(); } catch (er) { toastErr(er); }
      } }, '加入網址')));
  });
}

function editEpisode(e, d) {
  modal((close) => {
    const num = h('input.input', { type: 'number', step: 0.5, value: e.number ?? '' });
    const title = h('input.input', { value: e.title, placeholder: '集數標題（選填）' });
    const kind = h('select.select', [['main', '正篇'], ['sp', 'SP'], ['ova', 'OVA'], ['op', 'OP'], ['ed', 'ED'], ['pv', 'PV / 預告'], ['movie', '電影']].map(([k, l]) => h('option', { value: k, selected: e.kind === k }, l)));
    const season = h('select.select', d.seasons.map((s) => h('option', { value: s.season.id, selected: s.season.id === e.seasonId }, seasonTitle(s.season))));
    return h('div.stack', h('h2', '編輯集數'),
      h('div.kv', h('label', '集數'), num, h('label', '標題'), title, h('label', '類型'), kind, h('label', '所屬季'), season),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        if (num.validity.badInput) return toast('集數要填數字', { error: true });
        try {
          await call('episodes.update', { id: e.id, number: num.value === '' ? null : +num.value, title: title.value, kind: kind.value, seasonId: +season.value });
          close(); router.refresh();
        } catch (er) { toastErr(er); }
      } }, '儲存')));
  });
}

function seasonMenu(anchor, sv, d) {
  const s = sv.season;
  const all = isReading(d.work.kind) ? '全部' : '整季';
  menu(anchor, [
    { text: all + '標記看過', icon: 'check', run: async () => { await call('watched.set', { type: 'season', id: s.id, watched: true }); router.refresh(); } },
    { text: all + '標記未看', icon: 'x', run: async () => { await call('watched.set', { type: 'season', id: s.id, watched: false }); router.refresh(); } },
    ...(!can('seasons.update') ? [] : [
    isReading(d.work.kind) ? null : { text: '新增一集', icon: 'plus', run: async () => {
      const last = Math.max(0, ...sv.episodes.filter((e) => e.kind === 'main').map((e) => e.number || 0));
      await call('episodes.add', { seasonId: s.id, number: last + 1 }); router.refresh();
    } },
    { text: '編輯這一季', icon: 'edit', run: () => editSeason(s) },
    '-',
    { text: '刪除這一季', icon: 'trash', danger: true, run: async () => { if (await confirmBox('刪除這一季？', '集數紀錄會一起刪除，檔案不受影響。' + NOT_BACK, { danger: true, ok: '刪除' })) { await call('seasons.delete', { id: s.id }); router.refresh(); } } },
    ]),
  ]);
}

function editSeason(s) {
  modal((close) => {
    const num = h('input.input', { type: 'number', min: 0, step: 1, value: s.number });
    const title = h('input.input', { value: s.title, placeholder: '例如：第二季、劇場版、鎮魂歌篇' });
    const kind = h('select.select', Object.entries(SEASON_KIND).map(([k, l]) => h('option', { value: k, selected: s.kind === k }, l)));
    const year = h('input.input', { type: 'number', value: s.year ?? '' });
    const t = (v) => (v == null ? '' : fmtTime(v));
    const parse = (v) => { if (!v.trim()) return null; const p = v.split(':').map(Number); return p.length === 3 ? p[0] * 3600 + p[1] * 60 + p[2] : p.length === 2 ? p[0] * 60 + p[1] : p[0]; };
    const is = h('input.input', { value: t(s.skipIntroStart), placeholder: '01:30' });
    const ie = h('input.input', { value: t(s.skipIntroEnd), placeholder: '03:00' });
    const os = h('input.input', { value: t(s.skipOutroStart), placeholder: '21:40' });
    return h('div.stack', h('h2', '編輯季'),
      h('div.kv', h('label', '季數'), num, h('label', '名稱'), title, h('label', '類型'), kind, h('label', '年份'), year,
        h('label', '片頭'), h('div.row', is, '到', ie), h('label', '片尾開始'), os),
      h('div.muted', { style: { fontSize: '12px' } }, '片頭片尾時間整季共用。影片有 OP/ED 章節時會自動偵測，不用填。播放時也能在「更多」選單用目前時間設定。'),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        const n = readNumber(num.value, { min: 0 });
        if (n == null) { num.value = s.number; return toast('季數要填 0 以上的整數（0 是特別篇）', { error: true }); }
        if (year.validity.badInput) return toast('年份要填數字', { error: true });
        if ([is, ie, os].some((i) => Number.isNaN(parse(i.value)))) return toast('時間請填成 01:30 這樣的格式', { error: true });
        try {
          await call('seasons.update', { id: s.id, patch: { number: n, title: title.value, kind: kind.value, year: year.value ? +year.value : null, skipIntroStart: parse(is.value), skipIntroEnd: parse(ie.value), skipOutroStart: parse(os.value) } });
          close(); router.refresh();
        } catch (er) { toastErr(er); }
      } }, '儲存')));
  });
}

function coverMenu(anchor, w) {
  menu(anchor, [
    { text: '選擇圖片檔…', icon: 'file', run: async () => { try { await call('works.pickCover', { id: w.id }); router.refresh(); } catch (e) { toastErr(e); } } },
    { text: '從網址下載…', icon: 'link', run: async () => { const u = await promptBox('封面圖片網址', { placeholder: 'https://…' }); if (u && await working('正在下載封面…', () => call('works.setCoverUrl', { id: w.id, url: u }))) router.refresh(); } },
    w.kind === 'illustration' ? null : { text: '從 AniList 抓資料與封面…', icon: 'sparkle', run: () => anilistDialog(w) },
    w.cover ? { text: '移除封面', icon: 'x', run: async () => { await call('works.update', { id: w.id, patch: { cover: '' } }); router.refresh(); } } : null,
  ]);
}

function workMenu(anchor, w, d) {
  const edit = can('works.create'); // the tablet page only marks things as watched
  menu(anchor, [
    edit ? { text: '編輯資料', icon: 'edit', run: () => editWork(w) } : null,
    edit && w.kind !== 'illustration' ? { text: '從 AniList 抓資料…', icon: 'sparkle', run: () => anilistDialog(w) } : null,
    { text: '整部標記看過', icon: 'check', run: async () => { await call('watched.set', { type: 'work', id: w.id, watched: true }); router.refresh(); } },
    { text: '整部標記未看', icon: 'x', run: async () => { await call('watched.set', { type: 'work', id: w.id, watched: false }); router.refresh(); } },
    ...(!edit ? [] : [
    { text: '新增創作者', icon: 'user', run: () => addCreator(w) },
    { text: '新增關聯作品', icon: 'link', run: () => addRelation(w) },
    { text: w.doujin ? '同人原作…' : '標記為同人作品…', icon: 'doujin', run: () => doujinDialog(w, d) },
    { text: '設定世界觀', icon: 'universe', run: () => universeDialog(w, d) },
    '-',
    { text: '把另一部作品合併進來…', icon: 'merge', run: () => modal(workPicker({ exclude: w.id, title: `合併到「${w.title}」`, extra: h('div.muted', { style: { marginBottom: '10px' } }, '選中的作品的季、集數、tag、留言會移到這裡，然後刪除那一筆。相同的季和集數會合成一個，片源和看過紀錄都保留。'), onPick: async (o) => {
      if (await confirmBox(`把「${o.title}」合併到「${w.title}」？`, null, { ok: '合併' })) { await working('正在合併…', () => call('works.merge', { into: w.id, from: o.id })); router.refresh(); }
    } }), { wide: true }) },
    { text: '刪除作品', icon: 'trash', danger: true, run: async () => {
      if (await confirmBox(`刪除「${w.title}」？`, '作品庫裡的紀錄、評分和留言會刪除；檔案不會刪除。' + NOT_BACK, { danger: true, ok: '刪除' })) { await call('works.delete', { id: w.id }); router.back(); }
    } },
    ]),
  ]);
}

function editWork(w) {
  modal((close) => {
    const f = {
      title: h('input.input', { value: w.title }),
      native: h('input.input', { value: w.titleNative, placeholder: '日文 / 原文標題' }),
      alt: h('textarea.textarea', { value: w.titleAlt.join('\n'), rows: 3, placeholder: '每行一個；用來比對檔名' }),
      kind: h('select.select', Object.entries(KIND).map(([k, l]) => h('option', { value: k, selected: w.kind === k }, l))),
      year: h('input.input', { type: 'number', value: w.year ?? '' }),
      syn: h('textarea.textarea', { value: w.synopsis, rows: 5 }),
    };
    return h('div.stack', h('h2', '編輯作品'),
      h('div.kv', h('label', '標題'), f.title, h('label', '原文標題'), f.native, h('label', '別名'), f.alt, h('label', '類型'), f.kind, h('label', '年份'), f.year, h('label', '簡介'), f.syn),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        if (f.year.validity.badInput) return toast('年份要填數字', { error: true });
        try {
          await call('works.update', { id: w.id, patch: { title: f.title.value, titleNative: f.native.value, titleAlt: f.alt.value.split('\n'), kind: f.kind.value, year: f.year.value ? +f.year.value : null, synopsis: f.syn.value } });
          close(); router.refresh();
        } catch (e) { toastErr(e); }
      } }, '儲存')));
  }, { wide: true });
}

function addCreator(w) {
  modal((close) => {
    const name = h('input.input', { placeholder: '名字，例如：山田鐘人、MADHOUSE' });
    const first = { illustration: 'artist', comic: 'artist' }[w.kind] || 'original';
    const role = h('select.select', Object.entries(ROLE).map(([k, l]) => h('option', { value: k, selected: k === first }, l)));
    return h('div.stack', h('h2', '新增創作者'), h('div.kv', h('label', '名字'), name, h('label', '角色'), role),
      h('div.muted', { style: { fontSize: '12px' } }, '同一位創作者的其他作品會自動出現在作品頁的「其他作品」。'),
      h('div.foot', h('button.btn.ghost', { onclick: () => close() }, '取消'), h('button.btn.primary', { onclick: async () => {
        if (!name.value.trim()) return;
        try { await call('works.addCreator', { workId: w.id, name: name.value, role: role.value }); close(); router.refresh(); } catch (e) { toastErr(e); }
      } }, '新增')));
  });
}

function addRelation(w) {
  let kind = 'sequel';
  const sel = h('select.select', { onchange: (e) => (kind = e.target.value) }, Object.entries(REL).map(([k, l]) => h('option', { value: k }, l)));
  modal(workPicker({ exclude: w.id, title: '新增關聯作品', extra: h('div.row', { style: { marginBottom: '12px' } }, h('span.muted', `選中的作品是「${w.title}」的`), sel), onPick: async (o) => {
    try { await call('relations.set', { from: w.id, to: o.id, kind }); router.refresh(); } catch (e) { toastErr(e); }
  } }), { wide: true });
}

async function universeDialog(w, d) {
  const list = await call('universes.list');
  modal((close) => {
    const inp = h('input.input', { value: d.universe?.name || '', placeholder: '例如：Fate 系列、型月世界', list: 'uni-list' });
    return h('div.stack', h('h2', '世界觀'),
      h('div.muted', '同一個世界觀的作品會互相顯示在「同世界觀」。'),
      inp, h('datalist#uni-list', list.map((u) => h('option', { value: u.name }))),
      h('div.foot', d.universe ? h('button.btn.ghost', { onclick: async () => { await call('works.setUniverse', { id: w.id, name: null }); close(); router.refresh(); } }, '移除') : null,
        h('span.spacer'), h('button.btn.ghost', { onclick: () => close() }, '取消'),
        h('button.btn.primary', { onclick: async () => { await call('works.setUniverse', { id: w.id, name: inp.value }); close(); router.refresh(); } }, '儲存')));
  });
}

function anilistDialog(w) {
  modal((close) => {
    const res = h('div', { style: { display: 'flex', flexDirection: 'column', gap: '8px', marginTop: '12px', maxHeight: '50vh', overflowY: 'auto' } });
    const genres = h('input', { type: 'checkbox', checked: true });
    const inp = h('input.input', { value: w.titleNative || w.title, style: { width: '100%' }, onkeydown: (e) => e.key === 'Enter' && search() });
    async function search() {
      clear(res).append(h('div.spinner'));
      try {
        const items = await call('meta.search', { q: inp.value, kind: w.kind });
        clear(res);
        if (!items.length) res.append(h('div.muted', '找不到。換個標題試試（日文或羅馬拼音通常最準）。'));
        for (const m of items) {
          res.append(h('div.list-row', { style: { gridTemplateColumns: '44px 1fr auto' }, onclick: () => apply(m) },
            h('div.mini', h('img', { src: m.coverImage?.large || '', loading: 'lazy' })),
            h('div', h('div', { style: { fontWeight: 600 } }, m.title.native || m.title.romaji), h('div.muted', { style: { fontSize: '12px' } }, [m.title.romaji, m.format, m.seasonYear || m.startDate?.year, m.episodes ? m.episodes + ' 集' : null].filter(Boolean).join(' · '))),
            h('button.btn.sm', '套用')));
        }
      } catch (e) { clear(res).append(h('div', { style: { color: 'var(--red)' } }, String(e))); }
    }
    async function apply(m) {
      clear(res).append(h('div.spinner'));
      try {
        const r = await call('meta.apply', { workId: w.id, anilistId: m.id, genres: genres.checked });
        close();
        toast(`已套用 AniList 資料${r.linked.length ? `，連結了 ${r.linked.length} 部關聯作品` : ''}`);
        if (r.unlinked.length) relatedOffer(w, r.unlinked);
        router.refresh();
      } catch (e) { toastErr(e); search(); }
    }
    setTimeout(search, 50);
    return h('div', h('h2', '從 AniList 抓資料'),
      h('div.muted', { style: { marginBottom: '10px' } }, '會填入原文標題、別名、年份、簡介、封面、製作公司與原作者，並連結作品庫裡已有的前作、續作、原作。'),
      h('div.row', inp, h('button.btn', { onclick: search }, '搜尋')),
      h('label.check', { style: { marginTop: '10px' } }, genres, '把類型（Genres）加成 tag'),
      res);
  }, { wide: true });
}

function relatedOffer(w, items) {
  modal((close) => h('div.stack', h('h2', '還有這些關聯作品'),
    h('div.muted', '作品庫裡還沒有它們。要加進來嗎？加入後會自動抓資料並連結。'),
    h('div', items.map((it) => {
      const btn = h('button.btn.sm', { onclick: async () => {
        btn.disabled = true;
        try { await call('meta.addRelated', { workId: w.id, anilistId: it.anilistId, title: it.title, kind: it.kind, relation: it.relation }); btn.textContent = '已加入'; } catch (e) { toastErr(e); btn.disabled = false; }
      } }, '加入');
      return h('div.row', { style: { padding: '6px 0', borderBottom: '1px solid var(--border)' } }, h('span.badge', REL[it.relation] || it.relation), h('span.grow', it.title, h('span.muted', ` · ${KIND[it.kind]}${it.year ? ' · ' + it.year : ''}`)), btn);
    })),
    h('div.foot', h('button.btn.primary', { onclick: () => { close(); router.refresh(); } }, '完成'))), { wide: true });
}

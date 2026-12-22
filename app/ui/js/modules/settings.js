import { h, clear, toast, toastErr, confirmBox, readNumber, STATUS, KIND } from '../util.js';
import { call, app, bus, setSetting } from '../api.js';
import { icon } from '../icons.js';
import { router } from '../router.js';
import { ACTIONS, SCOPES, keysFor, prettyKey, keyOf, clashes, record } from '../shortcuts.js';
import { addFolderFlow } from './shelf.js';
import { applyTheme } from '../main.js';
import { renderShare } from './share.js';

const SECTIONS = [['library', '作品庫'], ['player', '播放'], ['reader', '閱讀'], ['tracker', '追蹤新集數'], ['share', '平板與區網分享'], ['look', '外觀'], ['keys', '快捷鍵'], ['sources', '片源與 Plugin'], ['about', '關於']];
let active = 'library';

let stopRecording = null;
/** Wait for one key or combination. Escape, a click, leaving the page or the window ends it. */
function recordKey(btn, onKey) {
  const text = btn.textContent;
  btn.textContent = '請按鍵…（Esc 取消）';
  const stop = () => {
    record(null);
    offRoute();
    window.removeEventListener('mousedown', stop, true);
    window.removeEventListener('blur', stop);
    btn.textContent = text;
    stopRecording = null;
  };
  stopRecording?.();
  stopRecording = stop;
  const offRoute = bus.on('route', stop);
  window.addEventListener('mousedown', stop, true);
  window.addEventListener('blur', stop);
  record((e) => {
    if (e.key === 'Escape') return stop();
    const k = e.repeat ? '' : keyOf(e);
    if (!k) return; // Shift, Ctrl or Alt so far: the rest of the combination follows
    stop();
    onKey(k);
  });
}

export async function renderSettings(page, params = {}) {
  if (params.section) active = params.section;
  const s = await call('settings.get');
  const info = app.info;
  const nav = h('div.settings-nav', SECTIONS.map(([k, l]) => h('button' + (active === k ? '.active' : ''), { onclick: () => { active = k; router.go('settings', { section: k }, { replace: true }); } }, l)));
  const body = h('div');
  page.append(h('h1', { style: { marginBottom: '22px' } }, '設定'), h('div.settings', nav, body));

  const toggle = (key) => { const i = h('input', { type: 'checkbox', checked: !!s[key], onchange: () => setSetting(key, i.checked) }); return h('label.switch', i, h('span')); };
  const number = (key, opts) => {
    let good = Math.min(opts.max, Math.max(opts.min, +s[key] || 0));
    const i = h('input.input', { type: 'number', step: 1, value: good, style: { width: '90px' }, ...opts, onchange: async () => {
      const v = readNumber(i.value, opts);
      if (v == null) toast(`請輸入 ${opts.min} 到 ${opts.max} 的數字`, { error: true });
      else try { await setSetting(key, v); good = v; } catch (e) { toastErr(e); }
      i.value = good;
    } });
    return i;
  };
  const select = (key, options) => { const el = h('select.select', { onchange: () => setSetting(key, el.value) }, options.map(([k, l]) => h('option', { value: k, selected: s[key] === k }, l))); return el; };
  const scanNow = async () => {
    try {
      const r = await call('library.scan', { markNew: true });
      toast(`掃描完成（${(r.millis / 1000).toFixed(1)} 秒）：新增 ${r.added} 個檔案${r.missing ? `，${r.missing} 個檔案不見了` : ''}${r.restored ? `，${r.restored} 個檔案回來了` : ''}`);
    } catch (e) { toastErr(e); }
  };
  const row = (label, desc, control) => h('div.setting', h('div.lbl', h('div', label), desc ? h('div.d', desc) : null), control);
  const group = (title, ...rows) => h('div.setting-group', h('h2', title), h('div', rows.filter(Boolean)));

  if (active === 'library') {
    const folders = s['library.folders'] || [];
    body.append(group('影片資料夾',
      ...folders.map((f) => row(f, null, h('div.row',
        h('button.btn.sm', { onclick: () => call('system.openPath', { path: f }) }, '開啟'),
        h('button.btn.sm.danger', { onclick: async () => { if (await confirmBox('從作品庫移除這個資料夾？', '不會刪除任何檔案，也不會刪除已建立的作品。', { ok: '移除' })) { await call('library.removeFolder', { path: f }); router.refresh(); } } }, '移除')))),
      row(folders.length ? '再加一個資料夾' : '還沒有資料夾', '我會依檔名整理成作品、季與集數。子資料夾名稱（如「Season 2」）也會參考。', h('button.btn.primary.sm', { onclick: () => addFolderFlow('anime'), html: icon('folder') + '加入資料夾' })),
      row('重新掃描', '已經認得的檔案不會重新分析，只找新增、刪除和移回來的檔案。', h('button.btn.sm', { onclick: () => scanNow() }, '立即掃描')),
    ), group('漫畫、小說、插畫資料夾',
      ...(s['reader.folders'] || []).map((f) => row(f.path, [KIND[f.kind], f.kind === 'illustration' ? (f.group === 'folder' ? '每個資料夾一組' : { artist: '子資料夾是繪師', tag: '子資料夾是 tag' }[f.sub] || '每張圖一件') : null].filter(Boolean).join(' · '), h('div.row',
        h('button.btn.sm', { onclick: () => call('system.openPath', { path: f.path }) }, '開啟'),
        h('button.btn.sm.danger', { onclick: async () => { if (await confirmBox('從作品庫移除這個資料夾？', '不會刪除任何檔案，也不會刪除已建立的作品。', { ok: '移除' })) { await call('read.removeFolder', { path: f.path }); router.refresh(); } } }, '移除')))),
      row((s['reader.folders'] || []).length ? '再加一個資料夾' : '還沒有資料夾', '漫畫壓縮檔或圖片資料夾、epub 與 txt 小說、插畫圖檔。', h('button.btn.primary.sm', { onclick: () => addFolderFlow('comic'), html: icon('folder') + '加入資料夾' })),
      row('找回移除過的項目', '從作品庫移除的漫畫、小說和插畫，掃描時不會再加回來。按這裡讓它們在下次掃描時回來。', h('button.btn.sm', { onclick: async () => { try { const n = await call('media.unhide'); toast(n ? `有 ${n} 個檔案會在下次掃描時回來` : '沒有移除過的項目'); } catch (e) { toastErr(e); } } }, '找回')),
    ), group('整理方式',
      row('新作品的觀看狀態', '掃描到新作品時先放在哪裡。「待整理」是還沒決定要不要看的收件匣。', select('library.newWorkStatus', Object.entries(STATUS))),
      row('自動清除找不到的檔案', '影片檔被刪除時：關閉（預設）只標成「檔案已刪除」，作品、評分、留言、看過紀錄都保留；開啟則在掃描時順便清掉沒看過也沒評分留言的那些集數。看過、評分過或留言過的集數一律保留。', toggle('library.autoCleanMissing')),
      row('自動更新觀看狀態', '開始看任何一集（片頭片尾曲不算）時，「待整理」「想看」會變成「觀看中」；作品庫裡的正篇與劇場版全部看完時變成「看完」（SP、OVA 不必看完）；還在追蹤新集數的作品會留在「觀看中」；看完後又出現新集數會回到「觀看中」。你手動設的「暫停」「棄坑」不會被改。', toggle('library.autoStatus')),
    ));
  }
  if (active === 'player') {
    const hw = h('select.select', { onchange: () => setSetting('player.hwdec', hw.value) }, [['auto-safe', '自動（建議）'], ['d3d11va', 'D3D11VA'], ['nvdec', 'NVIDIA NVDEC'], ['no', '關閉（用 CPU 解碼）']].map(([k, l]) => h('option', { value: k, selected: s['player.hwdec'] === k }, l)));
    const extra = h('input.input', { value: s['player.extraArgs'], placeholder: '例如 --deband=no --glsl-shaders=…', style: { width: '320px' }, onchange: () => setSetting('player.extraArgs', extra.value) });
    body.append(
      group('播放',
        row('從上次的位置繼續', '關閉時每次都從頭播放（進度一樣會記錄）。', toggle('player.resume')),
        row('播到幾 % 算看完', '看完的集數會打勾，下次從下一集開始。預設 92。', number('player.finishedPercent', { min: 50, max: 100, step: 1 })),
        row('片尾剩幾秒也算看完', '給片尾很長的影片用：剩下不到這個秒數、而且已經看過 80% 時也算看完。只對 3 分鐘以上的影片有效。設 0 就只看上面的百分比。預設 90。', number('player.finishedTailSeconds', { min: 0, max: 900, step: 5 })),
        row('自動播放下一集', '一集看完後倒數，再播下一集。關閉時只顯示「下一集」按鈕。', toggle('player.autoNext')),
        row('下一集倒數秒數', null, number('player.autoNextDelay', { min: 0, max: 30 })),
        row('自動跳過片頭', '有 OP 章節或你設定過片頭時間時。關閉時會顯示「跳過片頭」按鈕。', toggle('player.autoSkipIntro')),
        row('換集時保留播放速度', '關閉時每支影片都從預設速度開始。', toggle('player.rememberSpeed')),
        row('預設速度', '每次開啟程式時的速度；播放中可用 Shift+. / Shift+, 以 0.1× 調整。', number('player.defaultSpeed', { min: 0.1, max: 4, step: 0.1 })),
        row('速度上限', null, number('player.maxSpeed', { min: 1, max: 16, step: 0.5 })),
        row('方向鍵快進秒數', '← → 鍵', number('player.seekSmall', { min: 1, max: 60 })),
        row('J / L 快進秒數', null, number('player.seekLarge', { min: 1, max: 120 })),
      ),
      group('畫面與滑鼠',
        row('進度條顯示留言標記', '有 @時間 的留言會在進度條上顯示成小點或區段。', toggle('player.showMarks')),
        row('控制列自動隱藏', '滑鼠不動 2.5 秒後隱藏控制列。', toggle('player.autoHideControls')),
        row('單擊畫面暫停 / 播放', null, toggle('player.clickToPause')),
        row('雙擊畫面切換全螢幕', null, toggle('player.dblClickFullscreen')),
        row('滾輪調整音量', null, toggle('player.wheelVolume')),
      ),
      group('進階',
        row('影片嵌入主視窗', '關閉時影片會在獨立 mpv 視窗播放（相容模式）。重新開啟程式後生效。', toggle('player.embed')),
        row('硬體解碼', null, hw),
        row('額外 mpv 參數', '給進階使用者。重新開啟程式後生效。', extra),
      ));
  }
  if (active === 'reader') {
    const seg = (key, options) => { const el = h('div.seg', options.map(([v, l]) => h('button' + (s[key] === v ? '.active' : ''), { onclick: (e) => { s[key] = v; setSetting(key, v); [...el.children].forEach((b) => b.classList.toggle('active', b === e.target)); } }, l))); return el; };
    const size = h('span.muted', '計算中…');
    const mb = (n) => `${(n / 1048576).toFixed(n > 104857600 ? 0 : 1)} MB`;
    call('read.cacheSize').then((n) => { size.textContent = mb(n); }).catch(() => { size.textContent = ''; });
    body.append(
      group('一般',
        row('從上次的位置繼續', '關閉時每次都從第一頁開始（進度一樣會記錄）。', toggle('reader.resume')),
        row('看完後自動接下一卷', '關閉時看到最後一頁會先停下來，顯示評分和下一卷的按鈕。', toggle('reader.autoNext')),
        row('點左右兩側翻頁', '漫畫和插畫點畫面左右兩側；小說點文字以外的空白處。關閉時點哪裡都只是顯示或隱藏工具列。', toggle('reader.clickZones')),
        row('自動隱藏工具列', '關閉時上下工具列一直顯示，不會蓋到內容。', toggle('reader.autoHide')),
        row('翻頁動畫', null, toggle('reader.animate')),
        row('進度條顯示留言標記', '有 @p12 或 @段120 的留言會顯示成小點。', toggle('reader.showMarks'))),
      group('漫畫與插畫（每部作品可以另外設定版面與方向）',
        row('版面', '自動：視窗夠寬時雙頁，長條漫畫用捲動。', seg('reader.comicMode', [['auto', '自動'], ['single', '單頁'], ['double', '雙頁'], ['scroll', '捲動']])),
        row('翻頁方向', null, seg('reader.comicDir', [['rtl', '右到左（日漫）'], ['ltr', '左到右']])),
        row('縮放', null, seg('reader.comicFit', [['page', '整頁'], ['width', '滿寬'], ['height', '滿高'], ['original', '原寸']])),
        row('雙頁時封面單獨一頁', null, toggle('reader.coverAlone')),
        row('滾輪翻頁', '畫面放大時滾輪先移動畫面，到底才翻頁。Ctrl+滾輪是縮放。', toggle('reader.wheelTurns')),
        row('底色', null, seg('reader.background', [['black', '黑'], ['gray', '灰'], ['white', '白']]))),
      group('小說',
        row('有日文和中文時', '同一卷有兩種語言的檔案時預設怎麼顯示。', select('reader.bilingual', [['side', '並排'], ['stack', '上下對照'], ['tap', '點了才顯示譯文'], ['a', '只看原文'], ['b', '只看譯文']])),
        row('字級', null, number('reader.novelSize', { min: 12, max: 44 })),
        row('行距', null, number('reader.novelLine', { min: 1.2, max: 3, step: 0.1 })),
        row('字體', null, seg('reader.novelFont', [['serif', '明體'], ['sans', '黑體']])),
        row('配色', null, select('reader.novelTheme', [['app', '跟隨主題'], ['black', '全黑'], ['paper', '紙'], ['sepia', '米黃'], ['green', '護眼']])),
        row('直排', '每部作品可以另外設定。', toggle('reader.novelVertical')),
        row('顯示振假名', null, toggle('reader.novelRuby'))),
      group('暫存',
        row('縮圖與解壓縮的暫存', '清掉不影響作品庫，需要時會重新產生。', h('div.row', size, h('button.btn.sm', { onclick: async () => { try { size.textContent = mb(await call('read.clearCache')); toast('已清除'); } catch (e) { toastErr(e); } } }, '清除')))));
  }
  if (active === 'tracker') {
    const dir = h('input.input', { value: s['tracker.downloadDir'], style: { width: '360px' }, onchange: () => setSetting('tracker.downloadDir', dir.value) });
    body.append(group('自動抓新集數',
      row('什麼時候檢查', '檢查只在程式開著時進行，關掉程式後不會在背景執行、也不佔資源。', select('tracker.mode', [['startup', '每次開啟程式時檢查一次（建議）'], ['interval', '開啟時檢查，之後每隔一段時間再檢查'], ['manual', '只在我按「立即檢查」時']])),
      row('檢查間隔（分鐘）', '只在選「每隔一段時間」時使用，最少 5 分鐘。', number('tracker.intervalMinutes', { min: 5, max: 1440 })),
      row('檢查時重新掃描資料夾', '資料夾裡出現新檔案時標成「新集數」。', toggle('tracker.scanFolders')),
      row('系統通知', '找到新集數時跳出 Windows 通知。', toggle('tracker.notify')),
      row('預設下載資料夾', '「自動下載」的檔案放在這裡，每部作品一個子資料夾。', dir),
      row('立即檢查', null, h('button.btn.sm', { onclick: () => router.go('tracker') }, '前往追蹤頁')),
    ));
  }
  if (active === 'share') await renderShare(body, { row, group });
  if (active === 'look') {
    const theme = h('div.seg', [['dark', '深色'], ['light', '淺色']].map(([k, l]) => h('button' + ((s['ui.theme'] || 'dark') === k ? '.active' : ''), { onclick: async () => { await setSetting('ui.theme', k); applyTheme(); router.refresh(); } }, l)));
    const accents = ['#7c9cff', '#c79bff', '#ff8fb3', '#5fd3a2', '#ffc46b', '#4fd1e8', '#ff7a59'];
    const sw = h('div.swatches', accents.map((c) => h('span.swatch' + (s['ui.accent'] === c ? '.active' : ''), { '--c': c, onclick: async () => { await setSetting('ui.accent', c); applyTheme(); router.refresh(); } })));
    body.append(group('外觀', row('主題', null, theme), row('強調色', null, sw)));
  }
  if (active === 'keys') {
    const box = h('div.card', { style: { overflow: 'hidden' } });
    const over = { ...(s.shortcuts || {}) };
    /** `keys` null = back to the defaults. A key does one thing per scope, so it is taken from the action that had it. */
    const assign = async (id, keys) => {
      const [, label, defaults, scope] = ACTIONS.find((a) => a[0] === id);
      const want = keys || defaults;
      const found = clashes(id, want);
      const taken = found.filter((c) => c.same);
      const shared = keys ? found.filter((c) => !c.same) : []; // the defaults overlap on purpose
      if (taken.length || shared.length) {
        const names = (cs) => cs.map((c) => `「${c.label}」`).join('、');
        const text = [
          taken.length ? `${names(taken)}正在用這個鍵。改給「${label}」之後，原本的動作就不能再用它。` : '',
          shared.length ? (scope === 'global' ? `${shared.map((c) => `${SCOPES[c.scope]}的「${c.label}」`).join('、')}也用這個鍵，那時會以它為準。` : `全域的${names(shared)}也用這個鍵，${SCOPES[scope]}會以「${label}」為準。`) : '',
        ].filter(Boolean).join('');
        const which = keys && keys.length === 1 ? prettyKey(keys[0]) : '這些按鍵';
        if (!(await confirmBox(`${which} 已經有別的作用`, text, { ok: '還是要用' }))) return;
      }
      for (const c of taken) over[c.id] = keysFor(c.id).filter((k) => !want.includes(k));
      if (keys) over[id] = keys; else delete over[id];
      try { await setSetting('shortcuts', over); } catch (e) { toastErr(e); }
      router.refresh();
    };
    for (const [id, label, defaults, scope] of ACTIONS) {
      const ks = keysFor(id);
      const kbds = h('div.row', ks.length ? ks.map((k) => h('kbd', prettyKey(k))) : h('span.muted', '沒有按鍵'));
      const rec = h('button.btn.sm', { onclick: () => recordKey(rec, (k) => {
        if (id !== 'seekPercent') return assign(id, [k]);
        // One key per tenth: the digit pressed stands for all ten.
        if (!/(^|\+)\d$/.test(k)) return toast('這個功能要用數字鍵，可以加 Ctrl 或 Alt', { error: true });
        assign(id, defaults.map((n) => k.slice(0, -1) + n));
      }) }, '修改');
      const reset = over[id] ? h('button.btn.sm.ghost', { onclick: () => assign(id, null) }, '還原') : h('span');
      box.append(h('div.shortcut-row', h('div', label, h('span.muted', { style: { fontSize: '11.5px', marginLeft: '8px' } }, SCOPES[scope])), kbds, h('div.row', rec, reset)));
    }
    body.append(h('div.setting-group', h('div.row', h('h2.grow', '快捷鍵'), h('button.btn.sm', { onclick: async () => { await setSetting('shortcuts', {}); router.refresh(); } }, '全部還原')),
      h('div.muted', { style: { margin: '6px 0 12px', fontSize: '12.5px' } }, '預設參考 YouTube。Shift+. 就是 >，Shift+N 就是 N。按「修改」後按下按鍵或組合鍵，例如 Ctrl+Shift+N。'), box));
  }
  if (active === 'sources') {
    const ps = await call('providers.list');
    body.append(group('片源',
      ...ps.map((p) => row(p.name, [p.note, [p.canList && '可讀清單', p.canSearch && '可搜尋', p.canDownload && '可下載'].filter(Boolean).join('、')].filter(Boolean).join(' · '), h('span.badge', p.id)))),
      group('Plugin（接任意線上片源）',
        row('Plugin 資料夾', '把 plugin 放進下列任一資料夾，每個 plugin 一個子資料夾，含 plugin.json。格式見 docs/PLUGINS.md。', h('div', (info.pluginDirs || []).map((d) => h('div.row', { style: { fontSize: '12px' } }, h('span.grow.ellipsis', d), h('button.btn.sm', { onclick: () => call('system.openPath', { path: d }).catch(() => toast('資料夾還不存在，請先建立它')) }, '開啟'))))),
        row('更新 yt-dlp', 'YouTube 等網站常改版，播放失敗時先更新 yt-dlp。', h('button.btn.sm', { onclick: async (e) => { e.target.disabled = true; try { toast(await call('tools.updateYtdlp') || '已是最新版'); } catch (er) { toastErr(er); } e.target.disabled = false; } }, '檢查更新')),
        row('重新載入 plugin', null, h('button.btn.sm', { onclick: async () => { const r = await call('providers.reload'); toast(`載入了 ${r.length} 個片源`); router.refresh(); } }, '重新載入')),
      ));
  }
  if (active === 'about') {
    body.append(group('關於',
      row('ACGNM Hub', `版本 ${info.version} · ${info.platform}`, h('span')),
      row('資料位置', info.dataDir, h('button.btn.sm', { onclick: () => call('system.openPath', { path: info.dataDir }) }, '開啟')),
      row('播放核心', info.binDir ? `mpv / yt-dlp：${info.binDir}` : 'mpv / yt-dlp：使用系統 PATH', h('span')),
      row('授權', '本程式 MIT。mpv（GPL/LGPL）與 yt-dlp（Unlicense）各自授權，以獨立程式方式呼叫。', h('span')),
    ));
  }
}

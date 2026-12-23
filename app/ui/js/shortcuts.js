// Keyboard shortcuts. Defaults follow YouTube where it has an equivalent; everything can be remapped
// in Settings → 快捷鍵 (stored as settings.shortcuts = { action: ["Key", ...] }).
import { app } from './api.js';

export const ACTIONS = [
  // [id, label, default keys, scope]
  ['togglePause', '播放 / 暫停', [' ', 'k'], 'player'],
  ['seekBack', '倒退（小）', ['ArrowLeft'], 'player'],
  ['seekFwd', '快進（小）', ['ArrowRight'], 'player'],
  ['seekBackLarge', '倒退（大）', ['j'], 'player'],
  ['seekFwdLarge', '快進（大）', ['l'], 'player'],
  ['frameBack', '上一格（暫停時）', [','], 'player'],
  ['frameFwd', '下一格（暫停時）', ['.'], 'player'],
  ['seekStart', '跳到開頭', ['Home'], 'player'],
  ['seekEnd', '跳到結尾', ['End'], 'player'],
  ['seekPercent', '跳到 0%–90%', ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'], 'player'],
  ['volUp', '音量 +5%', ['ArrowUp'], 'player'],
  ['volDown', '音量 −5%', ['ArrowDown'], 'player'],
  ['volUpFine', '音量 +1%', ['Ctrl+ArrowUp'], 'player'],
  ['volDownFine', '音量 −1%', ['Ctrl+ArrowDown'], 'player'],
  ['mute', '靜音', ['m'], 'player'],
  ['speedUp', '速度 +0.1×', ['>', ']'], 'player'],
  ['speedDown', '速度 −0.1×', ['<', '['], 'player'],
  ['speedReset', '速度回到 1.0×', ['Backspace', '='], 'player'],
  ['fullscreen', '全螢幕', ['f'], 'player'],
  ['exit', '離開全螢幕 / 返回作品庫', ['Escape'], 'player'],
  ['nextEp', '下一集', ['N'], 'player'],
  ['prevEp', '上一集', ['P'], 'player'],
  ['chapterNext', '下一個章節', ['Ctrl+ArrowRight'], 'player'],
  ['chapterPrev', '上一個章節', ['Ctrl+ArrowLeft'], 'player'],
  ['skip', '跳過片頭 / 片尾', ['Enter'], 'player'],
  ['subCycle', '切換字幕', ['c'], 'player'],
  ['subToggle', '顯示 / 隱藏字幕', ['v'], 'player'],
  ['audioCycle', '切換音軌', ['a'], 'player'],
  ['subDelayMinus', '字幕提前 0.1 秒', ['z'], 'player'],
  ['subDelayPlus', '字幕延後 0.1 秒', ['x'], 'player'],
  ['abLoop', 'A-B 循環', ['\\'], 'player'],
  ['loopFile', '單集循環', ['r'], 'player'],
  ['screenshot', '截圖', ['s'], 'player'],
  ['comment', '在目前時間留言', ['n'], 'player'],
  ['panelEpisodes', '集數面板', ['e'], 'player'],
  ['panelComments', '留言面板', ['C'], 'player'],
  ['stats', '播放資訊', ['i'], 'player'],
  ['readFwd', '往後一頁 / 一個畫面（加 Shift 往前）', [' ', 'PageDown', 'j'], 'reader'],
  ['readBack', '往前一頁 / 一個畫面', ['PageUp', 'k', 'Backspace'], 'reader'],
  ['readLeft', '往左翻（小說橫排：上一章）', ['ArrowLeft', 'h'], 'reader'],
  ['readRight', '往右翻（小說橫排：下一章）', ['ArrowRight', 'l'], 'reader'],
  ['readDown', '往下捲 / 下一頁', ['ArrowDown'], 'reader'],
  ['readUp', '往上捲 / 上一頁', ['ArrowUp'], 'reader'],
  ['readStart', '第一頁', ['Home'], 'reader'],
  ['readEnd', '最後一頁', ['End'], 'reader'],
  ['readGoto', '跳到第幾頁 / 目錄', ['g'], 'reader'],
  ['readNextVol', '下一卷 / 下一張', ['N', ']'], 'reader'],
  ['readPrevVol', '上一卷 / 上一張', ['P', '['], 'reader'],
  ['readMode', '單頁 → 雙頁 → 捲動', ['m'], 'reader'],
  ['readDir', '翻頁方向 / 小說直排橫排', ['r'], 'reader'],
  ['readShift', '雙頁錯開一頁', ['s'], 'reader'],
  ['readFit', '縮放方式：整頁、滿寬、滿高、原寸', ['w'], 'reader'],
  ['readZoomIn', '放大 / 字變大', ['+', '=', 'Ctrl+='], 'reader'],
  ['readZoomOut', '縮小 / 字變小', ['-', 'Ctrl+-'], 'reader'],
  ['readZoomReset', '原來的大小', ['0', 'Ctrl+0'], 'reader'],
  ['readBilingual', '切換日中對照', ['v'], 'reader'],
  ['readRuby', '振假名開關', ['y'], 'reader'],
  ['readMark', '加 / 移除書籤', ['b'], 'reader'],
  ['readComment', '在這一頁留言', ['n'], 'reader'],
  ['readList', '頁面 / 目錄面板', ['e', 't'], 'reader'],
  ['readVolumes', '卷與話面板', ['E'], 'reader'],
  ['readComments', '評分與留言面板', ['C'], 'reader'],
  ['readSearch', '在小說裡搜尋', ['Ctrl+f', '/'], 'reader'],
  ['readSettings', '閱讀設定', ['o'], 'reader'],
  ['readBars', '顯示 / 隱藏工具列', ['Enter', 'i'], 'reader'],
  ['readFull', '全螢幕', ['f'], 'reader'],
  ['readExit', '關閉面板 / 離開', ['Escape'], 'reader'],
  ['help', '快捷鍵說明', ['?'], 'global'],
  ['palette', '搜尋與指令', ['Ctrl+k', 'Ctrl+p'], 'global'],
  ['openFiles', '開啟檔案', ['Ctrl+o'], 'global'],
  ['openUrl', '開啟網址', ['Ctrl+u'], 'global'],
  ['refresh', '重新整理', ['F5'], 'global'],
  ['navBack', '上一頁', ['Alt+ArrowLeft'], 'global'],
  ['focusSearch', '搜尋作品庫', ['Ctrl+f', '/'], 'global'],
];

/** Keys that are no shortcut by themselves: held with another one, or taken by an input method. */
const NOT_ALONE = ['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'CapsLock', 'NumLock', 'ScrollLock', 'Dead', 'Process', 'Unidentified'];

/** "Ctrl+Shift+n", ">" or "N"; '' while only Shift, Ctrl or Alt is held. */
export function keyOf(e) {
  if (NOT_ALONE.includes(e.key)) return '';
  const named = e.key.length > 1;
  const parts = [];
  if (e.ctrlKey || e.metaKey) parts.push('Ctrl');
  if (e.altKey) parts.push('Alt');
  // Without Ctrl or Alt the character itself says it: N, >.
  const letter = e.key.toLowerCase() !== e.key.toUpperCase();
  if (e.shiftKey && (named || (letter && (e.ctrlKey || e.metaKey || e.altKey)))) parts.push('Shift');
  let k = e.key;
  if (!named && parts.length) k = k.toLowerCase();
  parts.push(k);
  return parts.join('+');
}

/** The user's own keys for an action; [] = none on purpose. Older versions could store a lone Shift or Ctrl, which no key press matches. */
function own(id) {
  const all = app.settings?.shortcuts?.[id];
  const keys = all?.filter((k) => !NOT_ALONE.includes(k.split('+').pop()));
  return keys?.length || !all?.length ? keys : undefined;
}

/** Keys that count now. The same key may mean one thing in the player and another in the reader. */
export function bindings(scope) {
  const map = new Map();
  for (const s of ['global', scope]) for (const [id, , keys, sc] of ACTIONS) if (sc === s) for (const k of own(id) || keys) map.set(k, id);
  return map;
}

export function keysFor(id) {
  const a = ACTIONS.find((x) => x[0] === id);
  return own(id) || (a ? a[2] : []);
}

/** Other actions that use one of `keys` where `id` would: in its own scope, or in one that is active together with it. */
export function clashes(id, keys) {
  const scope = ACTIONS.find((a) => a[0] === id)[3];
  return ACTIONS.filter(([x, , , sc]) => x !== id && (sc === scope || sc === 'global' || scope === 'global') && keysFor(x).some((k) => keys.includes(k)))
    .map(([x, label, , sc]) => ({ id: x, label, scope: sc, same: sc === scope }));
}

export const prettyKey = (k) =>
  k === ' ' ? 'Space' : k.replace('Arrow', '').replace('Left', '←').replace('Right', '→').replace('Up', '↑').replace('Down', '↓').replace('Escape', 'Esc').replace('Backspace', '⌫');

export const SCOPES = { player: '播放時', reader: '閱讀時', global: '全域' };
const handlers = { global: new Map(), player: new Map(), reader: new Map() };
export function on(scope, id, fn) { handlers[scope].set(id, fn); }
export function run(scope, id) { handlers[scope].get(id)?.(); }

let playerActive = () => false;
export function setPlayerActive(fn) { playerActive = fn; }
let readerActive = () => false;
export function setReaderActive(fn) { readerActive = fn; }

let recorder = null;
/** Hand every key press to `fn` instead of the shortcuts, until called again with null. */
export function record(fn) { recorder = fn; }

// Controls that aren't for typing keep only the keys that move them; the rest stay shortcuts.
const OWN_KEYS = { range: /^(Arrow|Home|End|Page)/, checkbox: /^ $/ };

export function install() {
  // A slider or switch used with the mouse gives the keyboard back to the video or book.
  window.addEventListener('pointerup', () => setTimeout(() => {
    const a = document.activeElement;
    if (a?.tagName === 'INPUT' && OWN_KEYS[a.type] && (playerActive() || readerActive())) a.blur();
  }), true);
  window.addEventListener('keydown', (e) => {
    if (recorder) { e.preventDefault(); e.stopPropagation(); recorder(e); return; }
    const t = e.target;
    const typing = t && ((t.tagName === 'INPUT' && (OWN_KEYS[t.type]?.test(e.key) ?? true)) || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable);
    if (document.querySelector('#overlay-root .backdrop')) return; // dialogs handle their own keys
    if (e.key === 'Escape' && document.querySelector('#overlay-root .menu')) return; // closes the menu, not what's under it
    const combo = keyOf(e);
    const active = readerActive() ? 'reader' : playerActive() ? 'player' : 'global';
    const id = bindings(active).get(combo);
    if (!id) return;
    const def = ACTIONS.find((a) => a[0] === id);
    const scope = def[3];
    if (typing && !(scope === 'global' && combo.startsWith('Ctrl'))) return;
    const fn = handlers[scope].get(id);
    if (!fn) return;
    e.preventDefault();
    e.stopPropagation();
    fn(combo, e);
  }, true);
}

// What the desktop player and the tablet's player both need to know about chapters and speed.

// Chapter names are matched after NFKC, so ＯＰ１ counts as OP1. JavaScript's \b only knows ASCII letters:
// the ends of the names are spelled out instead, to keep "Operation" and 片頭痛 out.
const name = (latin, cjk) => new RegExp(`^[^\\p{L}\\p{N}]*(?:(?:${latin})\\s*\\d{0,2}(?![a-z0-9'’])|(?:${cjk})(?:(?!\\p{L})|(?=曲|歌|主題|主题|テーマ|ソング|映像|動畫|动画|アニメ|ムービー|クレジット)))`, 'iu');
const OP = name('(?:nc)?op|opening', 'オープニング|片頭|片头');
const ED = name('(?:nc)?ed|ending', 'エンディング|片尾');
const THEME = name('theme song', '主題歌|主題曲|主题歌|主题曲'); // doesn't say which of the two
const INTRO = name('intro', 'イントロ'); // often the scene before the OP, so only when nothing better is there
const OUTRO = name('outro', 'アウトロ');

function find(chapters, tests) {
  for (const test of tests) {
    const i = chapters.findIndex((c) => test((c.title || '').normalize('NFKC').trim(), c.time));
    if (i >= 0) return i;
  }
  return -1;
}
/** [start, end] of the opening by chapter names, or null. */
export function introChapter(chapters, duration) {
  const c = chapters || [];
  const i = find(c, [(t) => OP.test(t), (t, at) => THEME.test(t) && !(duration && at > duration / 2), (t) => INTRO.test(t)]);
  return i < 0 ? null : [c[i].time, c[i + 1]?.time ?? c[i].time + 90];
}
/** Start of the ending by chapter names, or null. */
export function outroChapter(chapters, duration) {
  const c = chapters || [];
  const i = find(c, [(t) => ED.test(t), (t, at) => THEME.test(t) && !!duration && at > duration / 2, (t) => OUTRO.test(t)]);
  return i < 0 ? null : c[i].time;
}

/** 1.0×, 1.3×, 1.25× */
export const fmtSpeed = (s) => (+s).toFixed(Math.round(s * 100) % 10 ? 2 : 1) + '×';

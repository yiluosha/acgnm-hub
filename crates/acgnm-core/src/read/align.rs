//! Pairs up the paragraphs of two language versions of a novel, so both can be shown side by side.
//!
//! No dictionary and no network: like the classic length-based aligners (Gale & Church), plus hints that
//! survive translation between Japanese and Chinese: shared kanji, numbers, dialogue brackets, final
//! punctuation, headings and pictures. One paragraph may match one, two or none. Chapters are paired
//! first, then paragraphs within them. Pairs set by hand ("pins") are always kept.

use super::text::{Block, Chapter, Kind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ops::Range;
use unicode_normalization::UnicodeNormalization;

/// What an alignment needs to know about one paragraph.
#[derive(Default)]
struct Feat {
    len: f64,
    /// Kanji folded to one form, sorted.
    han: Vec<char>,
    digits: String,
    /// Speech, by its opening bracket.
    talk: bool,
    end: char,
    kind: u8,
}

fn fold(c: char) -> char {
    static MAP: once_cell::sync::Lazy<HashMap<char, char>> = once_cell::sync::Lazy::new(|| {
        // Japanese, traditional and simplified forms of the commonest characters that differ.
        const SETS: &str = "国國国 会會会 学學学 気氣气 来來来 時時时 間間间 見見见 話話话 言言言 読讀读 書書书 声聲声 聞聞闻 関關关 開開开 門門门 車車车 電電电 話話话 長長长 東東东 馬馬马 鳥鳥鸟 魚魚鱼 龍龍龙 竜龍龙 剣劍剑 戦戰战 争爭争 王王王 姫姬姬 帰歸归 対對对 応應应 発發发 楽樂乐 薬藥药 歩步步 歳歲岁 黒黑黑 緑綠绿 紅紅红 銀銀银 鉄鐵铁 顔顏颜 頭頭头 体體体 腕腕腕 観觀观 覚覺觉 変變变 恋戀恋 愛愛爱 実實实 夢夢梦 静靜静 売賣卖 買買买 円圓圆 図圖图 団團团 広廣广 庁廳厅 県縣县 島島岛 芸藝艺 転轉转 軽輕轻 運運运 連連连 過過过 達達达 遠遠远 辺邊边 飛飛飞 風風风 雲雲云 霊靈灵 魔魔魔 術術术 師師师 歴歷历 残殘残 数數数 総總总 線線线 終終终 結結结 続續续 経經经 絵繪绘 給給给 約約约 紙紙纸 級級级 細細细 組組组 編編编 練練练 縁緣缘 織織织 絶絕绝 語語语 説說说 調調调 談談谈 論論论 許許许 証證证 訳譯译 議議议 護護护 誰誰谁 請請请 記記记 計計计 認認认 識識识 負負负 財財财 責責责 貴貴贵 費費费 質質质 頼賴赖 願願愿 類類类 題題题 額額额 顕顯显 験驗验 驚驚惊 駅驛驿 騎騎骑 傷傷伤 備備备 億億亿 価價价 仮假假 勝勝胜 勢勢势 勧勸劝 労勞劳 動動动 務務务 区區区 協協协 単單单 厳嚴严 参參参 双雙双 号號号 員員员 問問问 喫吃吃 営營营 噂噂噂 園園园 囲圍围 執執执 報報报 場場场 塩鹽盐 壊壞坏 夫夫夫 奪奪夺 嬢孃娘 孫孫孙 寝寢寝 将將将 専專专 尋尋寻 導導导 層層层 岩岩岩 嵐嵐岚 帯帶带 庫庫库 張張张 弾彈弹 強強强 従從从 復復复 悪惡恶 慣慣惯 懐懷怀 戸戶户 払拂拂 択擇择 拡擴扩 挙舉举 捜搜搜 揺搖摇 撃擊击 敵敵敌 断斷断 旧舊旧 昼晝昼 暁曉晓 書書书 権權权 条條条 様樣样 橋橋桥 機機机 歓歡欢 殺殺杀 決決决 況況况 沢澤泽 浄淨净 浅淺浅 済濟济 渋澀涩 満滿满 滅滅灭 潜潛潜 為為为 無無无 焼燒烧 熱熱热 猟獵猎 獣獸兽 現現现 環環环 異異异 痴癡痴 盗盜盗 着著着 瞳瞳瞳 祭祭祭 禍禍祸 礼禮礼 種種种 稲稻稻 穏穩稳 窓窗窗 競競竞 節節节 簡簡简 緊緊紧 罪罪罪 習習习 聖聖圣 職職职 脚腳脚 脳腦脑 荘莊庄 葉葉叶 蔵藏藏 蛍螢萤 衆眾众 裏裡里 補補补 製製制 複複复 規規规 覧覽览 親親亲 詩詩诗 試試试 誘誘诱 賢賢贤 贈贈赠 跡跡迹 踊踴踊 軍軍军 載載载 輝輝辉 農農农 迎迎迎 進進进 遅遲迟 選選选 遺遺遗 還還还 郵郵邮 醜醜丑 釈釋释 針針针 鋭銳锐 錬鍊炼 鎖鎖锁 鏡鏡镜 鐘鐘钟 閉閉闭 闘鬥斗 陰陰阴 陽陽阳 険險险 隊隊队 階階阶 随隨随 隠隱隐 雑雜杂 離離离 難難难 頂頂顶 順順顺 預預预 領領领 頬頰颊 飯飯饭 飲飲饮 館館馆 騒騷骚 髪髮发 髄髓髓 麗麗丽 黄黃黄 齢齡龄";
        let mut m = HashMap::new();
        for set in SETS.split(' ') {
            let mut c = set.chars();
            let first = c.next().unwrap();
            for x in c.filter(|x| *x != first) {
                m.entry(x).or_insert(first);
            }
        }
        m
    });
    *MAP.get(&c).unwrap_or(&c)
}

fn feat(b: &Block) -> Feat {
    let t: String = b.text().nfkc().collect();
    let mut han: Vec<char> = t.chars().filter(|c| matches!(*c as u32, 0x3400..=0x9fff | 0xf900..=0xfaff)).map(fold).collect();
    han.sort_unstable();
    Feat {
        len: t.chars().filter(|c| !c.is_whitespace()).count() as f64,
        han,
        digits: t.chars().filter(|c| c.is_ascii_digit()).collect(),
        talk: t.starts_with(['「', '『', '“', '"', '(', '〈', '《', '【', '‘', '«']),
        end: t.trim_end_matches(['」', '』', '”', '"', ')', '’']).chars().last().filter(|c| "?!…—".contains(*c)).unwrap_or(' '),
        kind: match b.kind {
            Kind::Para => 0,
            Kind::Heading(_) => 1,
            Kind::Image(_) => 2,
            Kind::Rule => 3,
        },
    }
}

fn shared(a: &[char], b: &[char]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            _ => (i, j, n) = (i + 1, j + 1, n + 1),
        }
    }
    n
}

/// Cost of matching these paragraphs; lower is better, below zero for a pair with good evidence.
/// `shared` counts the kanji of each paragraph pair that match.
fn cost(a: &[Feat], b: &[Feat], ratio: f64, mut shared: impl FnMut(usize, usize) -> usize) -> f64 {
    let (a0, b0) = (&a[0], &b[0]);
    if a.iter().chain(b).any(|f| f.kind != a0.kind) || (a0.kind > 1 && a.len() + b.len() > 2) {
        return 1e6;
    }
    if a0.kind >= 2 {
        return -4.0;
    }
    let la: f64 = a.iter().map(|f| f.len).sum::<f64>() * ratio;
    let lb: f64 = b.iter().map(|f| f.len).sum();
    let delta = (lb - la) / (6.8 * la.max(lb).max(1.0)).sqrt();
    let mut c = (delta * delta).min(16.0);
    // Shared kanji, against the shorter side.
    let (na, nb): (usize, usize) = (a.iter().map(|f| f.han.len()).sum(), b.iter().map(|f| f.han.len()).sum());
    if na > 0 && nb > 0 {
        let n: usize = (0..a.len()).flat_map(|x| (0..b.len()).map(move |y| (x, y))).map(|(x, y)| shared(x, y)).sum::<usize>().min(na).min(nb);
        let m = na.min(nb) as f64;
        let share = n as f64 / m;
        c -= share * 5.0 * (m / 4.0).min(1.0);
        if n == 0 && m >= 5.0 {
            c += 2.5;
        }
    }
    if a.iter().any(|f| !f.digits.is_empty()) && b.iter().any(|f| !f.digits.is_empty()) {
        let same = a.iter().flat_map(|f| f.digits.bytes()).eq(b.iter().flat_map(|f| f.digits.bytes()));
        c += if same { -2.5 } else { 1.5 };
    }
    c += if a0.talk == b0.talk { if a0.talk { -0.8 } else { 0.0 } } else { 2.0 };
    let (ea, eb) = (a[a.len() - 1].end, b[b.len() - 1].end);
    if ea != ' ' && ea == eb {
        c -= 0.8;
    } else if ea != eb && (ea == '?' || eb == '?') {
        c += 0.6;
    }
    if a0.kind == 1 {
        c -= 2.0;
    }
    c + match (a.len(), b.len()) {
        (1, 1) => 0.0,
        (2, 2) => 4.5,
        _ => 2.6,
    }
}

/// Leaving a paragraph without a partner.
const SKIP: f64 = 3.4;
/// How much worse than the best a path may look and still be followed: enough to cross a passage of a hundred
/// paragraphs that one version leaves out.
const BEAM: f64 = 400.0;
const MOVES: [(usize, usize); 8] = [(1, 1), (1, 2), (2, 1), (1, 0), (0, 1), (1, 3), (3, 1), (2, 2)];

/// Matching ranges covering all of `a` and `b`, in order.
fn pair_up(a: &[Feat], b: &[Feat]) -> Vec<(Range<usize>, Range<usize>)> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return if n + m == 0 { vec![] } else { (0..n).map(|i| (i..i + 1, 0..0)).chain((0..m).map(|j| (n..n, j..j + 1))).collect() };
    }
    let sum = |v: &[Feat]| v.iter().filter(|f| f.kind < 2).map(|f| f.len).sum::<f64>();
    let (sa, sb) = (sum(a), sum(b));
    // Chinese needs roughly 0.7 characters for 1 in Japanese; trust the texts when they look like a pair.
    let ratio = if sa > 0.0 && sb > 0.0 { (sb / sa).clamp(0.4, 2.2) } else { 1.0 };
    // Row by row; only cells close to the best of their row are followed, so long books stay fast and small.
    // Every move goes at most 3 rows ahead, so 4 rows of costs are enough.
    struct Line {
        best: Vec<f64>,
        from: Vec<u8>,
        /// Columns in use.
        lo: usize,
        hi: usize,
    }
    let mut lines: Vec<Line> = (0..4).map(|_| Line { best: vec![f64::INFINITY; m + 1], from: vec![u8::MAX; m + 1], lo: m, hi: 0 }).collect();
    let mut counts = vec![u16::MAX; 4 * m];
    let mut back: Vec<(usize, Vec<u8>)> = Vec::with_capacity(n + 1);
    (lines[0].best[0], lines[0].lo) = (0.0, 0);
    for i in 0..=n {
        let row = &lines[i % 4];
        let limit = if i == n { f64::INFINITY } else { row.best[row.lo..=row.hi].iter().copied().fold(f64::INFINITY, f64::min) + BEAM };
        let mut j = row.lo;
        while j <= lines[i % 4].hi {
            let c0 = lines[i % 4].best[j];
            if !c0.is_finite() || c0 > limit {
                j += 1;
                continue;
            }
            for (k, &(x, y)) in MOVES.iter().enumerate() {
                if i + x > n || j + y > m {
                    continue;
                }
                let c = c0
                    + if x == 0 || y == 0 {
                        let f = if x == 0 { &b[j] } else { &a[i] };
                        // Pictures and scene breaks are often left out of one version.
                        if f.kind >= 2 { 0.5 } else { SKIP }
                    } else {
                        cost(&a[i..i + x], &b[j..j + y], ratio, |p, q| {
                            let slot = &mut counts[(i + p) % 4 * m + j + q];
                            if *slot == u16::MAX {
                                *slot = shared(&a[i + p].han, &b[j + q].han).min(60_000) as u16;
                            }
                            *slot as usize
                        })
                    };
                let to = &mut lines[(i + x) % 4];
                if c < to.best[j + y] {
                    (to.best[j + y], to.from[j + y]) = (c, k as u8);
                    (to.lo, to.hi) = (to.lo.min(j + y), to.hi.max(j + y));
                }
            }
            j += 1;
        }
        // Done with this row: keep the way back, clear the rest for the row that comes 4 later.
        let row = &mut lines[i % 4];
        let (lo, hi) = (row.lo, row.hi);
        back.push((lo, row.from[lo..=hi].to_vec()));
        row.best[lo..=hi].fill(f64::INFINITY);
        row.from[lo..=hi].fill(u8::MAX);
        counts[i % 4 * m + lo.saturating_sub(8).min(m)..i % 4 * m + (hi + 4).min(m)].fill(u16::MAX);
        (row.lo, row.hi) = (m, 0);
    }
    let (mut i, mut j) = (n, m);
    let mut out = vec![];
    while i + j > 0 {
        let k = back.get(i).and_then(|(lo, v)| v.get(j.wrapping_sub(*lo))).copied().unwrap_or(u8::MAX);
        if k == u8::MAX {
            // Can't happen: every row can reach the next one and the last row its end.
            out.push((0..i, 0..j));
            break;
        }
        let (x, y) = MOVES[k as usize];
        out.push((i - x..i, j - y..j));
        (i, j) = (i - x, j - y);
    }
    out.reverse();
    out
}

/// Pairs set by hand: paragraph `a` of the main text belongs with paragraph `b` of the translation.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pins {
    /// uid of the media this is a translation of.
    pub with: String,
    pub pins: Vec<(usize, usize)>,
    /// The same for further versions of the volume.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<Pins>,
}

impl Pins {
    pub fn of(&self, with: &str) -> &[(usize, usize)] {
        std::iter::once(self).chain(&self.more).find(|p| p.with == with).map(|p| p.pins.as_slice()).unwrap_or_default()
    }
    /// Replace the pairs with one version.
    pub fn put(&mut self, with: &str, pins: Vec<(usize, usize)>) {
        let mut old = std::mem::take(self);
        let more = std::mem::take(&mut old.more);
        let kept = std::iter::once(old).chain(more).filter(|p| p.with != with);
        let mut all = std::iter::once(Pins { with: with.into(), pins, more: vec![] }).chain(kept).filter(|p| !p.pins.is_empty());
        if let Some(first) = all.next() {
            *self = Pins { more: all.collect(), ..first };
        }
    }
    /// Add a pair; older ones that would cross it are dropped.
    pub fn add(&mut self, a: usize, b: usize) {
        self.pins.retain(|&(x, y)| (x < a && y < b) || (x > a && y > b));
        self.pins.push((a, b));
        self.pins.sort_unstable();
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

/// Align two whole books. Rows cover every block of both, in order.
pub fn align(a: &[Block], ca: &[Chapter], b: &[Block], cb: &[Chapter], pins: &Pins) -> Vec<Row> {
    let (fa, fb): (Vec<Feat>, Vec<Feat>) = (a.iter().map(feat).collect(), b.iter().map(feat).collect());
    let mut rows = vec![];
    let mut done = (0, 0);
    let mut cuts: Vec<(usize, usize, bool)> = pins.pins.iter().filter(|p| p.0 < a.len() && p.1 < b.len()).map(|&(x, y)| (x, y, true)).collect();
    cuts.push((a.len(), b.len(), false));
    for (x, y, pinned) in cuts {
        if x < done.0 || y < done.1 {
            continue;
        }
        for (ra, rb) in chapter_pairs(&fa, ca, &fb, cb, done.0..x, done.1..y) {
            rows.extend(pair_up(&fa[ra.clone()], &fb[rb.clone()]).into_iter().map(|(p, q)| Row { a: p.start + ra.start..p.end + ra.start, b: q.start + rb.start..q.end + rb.start }));
        }
        done = (x, y);
        if pinned {
            rows.push(Row { a: x..x + 1, b: y..y + 1 });
            done = (x + 1, y + 1);
        }
    }
    rows
}

/// Which stretch of `b` belongs to which chapters of `a`, inside the given ranges.
fn chapter_pairs(fa: &[Feat], ca: &[Chapter], fb: &[Feat], cb: &[Chapter], ra: Range<usize>, rb: Range<usize>) -> Vec<(Range<usize>, Range<usize>)> {
    let cut = |c: &[Chapter], r: &Range<usize>| -> Vec<Range<usize>> {
        let mut v: Vec<Range<usize>> = c.iter().map(|c| c.start.max(r.start)..(c.start + c.len).min(r.end)).filter(|c| c.start < c.end).collect();
        if v.is_empty() && r.start < r.end {
            v.push(r.clone());
        }
        v
    };
    let (va, vb) = (cut(ca, &ra), cut(cb, &rb));
    if va.len() <= 1 || vb.len() <= 1 {
        return vec![(ra, rb)];
    }
    // The same method one level up: a chapter is one long "paragraph" whose number is its strongest hint.
    let whole = |f: &[Feat], r: &Range<usize>, c: &[Chapter]| {
        let title = c.iter().find(|x| x.start == r.start).map(|x| x.title.nfkc().collect::<String>()).unwrap_or_default();
        let len = f[r.clone()].iter().filter(|f| f.kind < 2).map(|f| f.len).sum::<f64>();
        let mut han: Vec<char> = title.chars().filter(|c| matches!(*c as u32, 0x4e00..=0x9fff) && !"第章話话回節节卷".contains(*c)).map(fold).collect();
        han.sort_unstable();
        (len, han, chapter_number(&title))
    };
    let xa: Vec<_> = va.iter().map(|r| whole(fa, r, ca)).collect();
    let xb: Vec<_> = vb.iter().map(|r| whole(fb, r, cb)).collect();
    let (sa, sb): (f64, f64) = (xa.iter().map(|x| x.0).sum(), xb.iter().map(|x| x.0).sum());
    let ratio = if sa > 0.0 { (sb / sa).clamp(0.3, 3.0) } else { 1.0 };
    let (n, m) = (va.len(), vb.len());
    let mean = (sb / m as f64).max(1.0);
    let mut best = vec![vec![(f64::INFINITY, (0usize, 0usize)); m + 1]; n + 1];
    best[0][0].0 = 0.0;
    for i in 0..=n {
        for j in 0..=m {
            let c0 = best[i][j].0;
            if !c0.is_finite() {
                continue;
            }
            for (x, y) in [(1, 1), (1, 0), (0, 1), (1, 2), (2, 1), (1, 3), (3, 1)] {
                if i + x > n || j + y > m {
                    continue;
                }
                let la: f64 = xa[i..i + x].iter().map(|c| c.0 * ratio).sum();
                let lb: f64 = xb[j..j + y].iter().map(|c| c.0).sum();
                let c = if x == 0 || y == 0 {
                    // Skipping an imprint page is cheap, skipping a real chapter isn't.
                    1.0 + 6.0 * ((la + lb) / mean).min(1.5)
                } else {
                    let d = (la - lb).abs() / la.max(lb).max(40.0);
                    let mut c = 8.0 * d * d + if x + y > 2 { 2.0 } else { 0.0 };
                    match (xa[i].2, xb[j].2) {
                        (Some(p), Some(q)) => c += if p == q { -3.0 } else { 4.0 },
                        (Some(_), None) | (None, Some(_)) => c += 1.0,
                        _ => {}
                    }
                    let k = xa[i].1.len().min(xb[j].1.len());
                    if k > 0 {
                        c -= 2.5 * shared(&xa[i].1, &xb[j].1) as f64 / k as f64;
                    }
                    c
                };
                if c0 + c < best[i + x][j + y].0 {
                    best[i + x][j + y] = (c0 + c, (x, y));
                }
            }
        }
    }
    let (mut i, mut j) = (n, m);
    let mut out = vec![];
    while i + j > 0 {
        let (x, y) = best[i][j].1;
        let (ea, eb) = (if i == 0 { ra.start } else { va[i - 1].end }, if j == 0 { rb.start } else { vb[j - 1].end });
        let (sa, sb) = (if i > x { va[i - x].start } else { ra.start }, if j > y { vb[j - y].start } else { rb.start });
        out.push((if x == 0 { ea..ea } else { sa..ea }, if y == 0 { eb..eb } else { sb..eb }));
        (i, j) = (i - x, j - y);
    }
    out.reverse();
    out
}

fn chapter_number(title: &str) -> Option<u32> {
    static RE: once_cell::sync::Lazy<regex::Regex> =
        once_cell::sync::Lazy::new(|| regex::Regex::new(r"(?i)第\s*([0-9零〇一二三四五六七八九十百千]+)|(?:chapter|ch\.?)\s*(\d+)|^\s*([0-9]{1,3}|[一二三四五六七八九十]{1,3})(?:$|[\s.、:])").unwrap());
    let c = RE.captures(title)?;
    let s = c.get(1).or(c.get(2)).or(c.get(3))?.as_str();
    s.parse().ok().or_else(|| crate::parse::cn_num(s))
}

/// Rows for one file that holds both languages: each Japanese paragraph with the Chinese one(s) after it,
/// or the other way round if the file starts with Chinese.
pub fn split_mixed(blocks: &[Block]) -> Vec<(Vec<usize>, Vec<usize>)> {
    let lang = |b: &Block| if b.kind == Kind::Para { super::text::para_lang(&b.text()) } else { None };
    let lead = blocks.iter().find_map(lang).unwrap_or("ja");
    let mut rows: Vec<(Vec<usize>, Vec<usize>)> = vec![];
    let mut side = "";
    for (i, b) in blocks.iter().enumerate() {
        let l = match (lang(b), &b.kind) {
            (Some(l), _) => l,
            // "……" and the like: whoever's turn it is.
            (None, Kind::Para) => if side == lead { if lead == "ja" { "zh" } else { "ja" } } else { lead },
            _ => {
                rows.push((vec![i], vec![]));
                side = "";
                continue;
            }
        };
        if side.is_empty() || (l == lead && side != lead) {
            rows.push(Default::default());
        } else if l == lead && side == lead {
            // Two of the first language in a row: a line that has no translation.
            rows.push(Default::default());
        }
        let r = rows.last_mut().unwrap();
        if l == "ja" { r.0.push(i) } else { r.1.push(i) }
        side = l;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::text::chapters_from;

    fn blocks(t: &str) -> Vec<Block> {
        t.lines().map(|l| match l.strip_prefix('#') {
            Some(h) => Block { kind: Kind::Heading(1), ..Block::para(h) },
            None => Block::para(l),
        }).collect()
    }
    fn chapters(b: &[Block]) -> Vec<Chapter> {
        chapters_from(super::super::text::heading_starts(b), b.len())
    }

    const JA: &str = "#第一章 旅立ち
その国は、平和国ロベッタと呼ばれていました。
「おかあさん、わたし、魔女になる！」
わたしは本を閉じて、そう言いました。
母は少し困ったように笑って、父と顔を見合わせました。それから長い沈黙のあと、静かに頷きます。
「そうか」
「三つ、約束してくれる？」
「うん」
#第二章 花の国
空には雲ひとつありませんでした。
一面の花畑が広がっています。1000本の花が風に揺れていました。
「あの……」
振り返ると、少年が立っていました。";
    // The second sentence is split, one line is missing, one is merged.
    const ZH: &str = "#譯者的話
感謝各位讀者的支持。
#第一章 啟程
那個國家被稱為和平國羅貝塔。
「媽媽，我要當魔女！」
我闔上書本，這麼說道。
母親有點困擾似地笑了，和父親互看一眼。
然後在漫長的沉默之後，靜靜地點了點頭。
「這樣啊。」
「可以答應我三個約定嗎？」
#第二章 花之國
天空中連一片雲都沒有。
眼前是一整片廣大的花田。1000朵花隨風搖曳。
「那個……」
回過頭，一名少年站在那裡。";

    #[test]
    fn follows_splits_gaps_and_extra_chapters() {
        let (a, b) = (blocks(JA), blocks(ZH));
        let rows = align(&a, &chapters(&a), &b, &chapters(&b), &Pins::default());
        // Every block exactly once, in order.
        assert_eq!(rows.iter().flat_map(|r| r.a.clone()).collect::<Vec<_>>(), (0..a.len()).collect::<Vec<_>>());
        assert_eq!(rows.iter().flat_map(|r| r.b.clone()).collect::<Vec<_>>(), (0..b.len()).collect::<Vec<_>>());
        let of = |i: usize| rows.iter().find(|r| r.a.contains(&i)).unwrap().b.clone();
        assert_eq!(of(0), 2..3, "chapter 1");
        assert_eq!(of(1), 3..4);
        assert_eq!(of(2), 4..5);
        assert_eq!(of(4), 6..8, "one paragraph translated as two");
        assert_eq!(of(6), 9..10);
        assert!(of(7).is_empty(), "「うん」 has no translation");
        assert_eq!(of(8), 10..11, "chapter 2");
        assert_eq!(of(12), 14..15);
    }

    #[test]
    fn pins_win() {
        let (a, b) = (blocks(JA), blocks(ZH));
        let mut p = Pins::default();
        p.add(7, 9);
        let rows = align(&a, &chapters(&a), &b, &chapters(&b), &p);
        assert!(rows.contains(&Row { a: 7..8, b: 9..10 }));
        assert_eq!(rows.iter().flat_map(|r| r.b.clone()).collect::<Vec<_>>(), (0..b.len()).collect::<Vec<_>>());
        p.add(3, 12); // crosses the first
        assert_eq!(p.pins, [(3, 12)]);
    }

    #[test]
    fn long_chapters_are_fast() {
        let a: Vec<Block> = (0..6000).map(|i| Block::para(&format!("これは{i}番目の段落で、旅人は静かに歩いていました。"))).collect();
        let b: Vec<Block> = (0..6000).filter(|i| i % 50 != 7).map(|i| Block::para(&format!("這是第{i}個段落，旅人靜靜地走著。"))).collect();
        let t = std::time::Instant::now();
        let rows = align(&a, &[], &b, &[], &Pins::default());
        let good = rows.iter().filter(|r| r.a.len() == 1 && r.b.len() == 1).filter(|r| b[r.b.start].text().contains(&format!("第{}個", r.a.start))).count();
        assert!(good > 5800, "{good}");
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
        // One side much shorter, or a long passage left out: still covers everything, in order.
        for b in [&b[..900], &[&b[..500], &b[580..1500]].concat()[..]] {
            let rows = align(&a[..1530], &[], b, &[], &Pins::default());
            assert_eq!(rows.iter().flat_map(|r| r.a.clone()).collect::<Vec<_>>(), (0..1530).collect::<Vec<_>>());
            assert_eq!(rows.iter().flat_map(|r| r.b.clone()).collect::<Vec<_>>(), (0..b.len()).collect::<Vec<_>>());
            let good = rows.iter().filter(|r| r.a.len() == 1 && r.b.len() == 1).filter(|r| b[r.b.start].text().contains(&format!("第{}個", r.a.start))).count();
            assert!(good > b.len() * 9 / 10, "{good} of {}", b.len());
        }
    }

    #[test]
    fn mixed_file() {
        let b = blocks("彼女は笑った。\n她笑了。\n「行こう」\n「走吧。」\n……\n……\n今日は晴れです。\n今天是晴天，\n風很涼。");
        let r = split_mixed(&b);
        assert_eq!(r, vec![(vec![0], vec![1]), (vec![2], vec![3]), (vec![4], vec![5]), (vec![6], vec![7, 8])]);
    }
}

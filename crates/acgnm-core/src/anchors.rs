//! Anchors inside comments. In videos `@12:34`, `@1:02:03`, `@12:34-13:05`, `@12:34~13:05`; in comics and
//! illustrations a page, `@p12` or `@p12-14`; in novels a paragraph, `@段120` or `@段120-125`.

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    /// Milliseconds, or the page / paragraph number (from 1), depending on `unit`.
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    /// "ms", "p" (page) or "s" (段, paragraph).
    pub unit: String,
}

static RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"@((?:\d{1,2}:)?\d{1,2}:\d{2}(?:\.\d{1,3})?)(?:\s?[-~～]\s?((?:\d{1,2}:)?\d{1,2}:\d{2}(?:\.\d{1,3})?))?").unwrap()
});

static PLACE: Lazy<Regex> = Lazy::new(|| Regex::new(r"@([pP]|頁|段)\s?(\d{1,7})(?:\s?[-~～]\s?(\d{1,7}))?").unwrap());

pub fn parse_time(t: &str) -> Option<i64> {
    let (main, frac) = match t.split_once('.') {
        Some((a, b)) => (a, format!("{b:0<3}")[..3].parse::<i64>().ok()?),
        None => (t, 0),
    };
    let parts: Vec<i64> = main.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [m, s] if *s < 60 => m * 60 + s,
        [h, m, s] if *s < 60 && *m < 60 => h * 3600 + m * 60 + s,
        _ => return None,
    };
    Some(secs * 1000 + frac)
}

pub fn format_time(ms: i64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn extract(body: &str) -> Vec<Anchor> {
    let times = RE.captures_iter(body).filter_map(|c| {
        let start = parse_time(&c[1])?;
        let end = c.get(2).and_then(|e| parse_time(e.as_str())).filter(|e| *e > start);
        Some(Anchor { start_ms: start, end_ms: end, unit: "ms".into() })
    });
    let places = PLACE.captures_iter(body).filter_map(|c| {
        let start: i64 = c[2].parse().ok().filter(|n| *n > 0)?;
        let end = c.get(3).and_then(|e| e.as_str().parse().ok()).filter(|e| *e > start);
        Some(Anchor { start_ms: start, end_ms: end, unit: if &c[1] == "段" { "s" } else { "p" }.into() })
    });
    times.chain(places).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchors() {
        let a = extract("OP 神作 @01:30-03:00，還有 @1:02:03 跟 @12:34.5");
        assert_eq!(a.len(), 3);
        assert_eq!(a[0], Anchor { start_ms: 90_000, end_ms: Some(180_000), unit: "ms".into() });
        assert_eq!(a[1].start_ms, 3_723_000);
        assert_eq!(a[2].start_ms, 754_500);
        assert!(extract("email@example.com 12:34").is_empty());
        assert_eq!(format_time(754_500), "12:34");
        let a = extract("跨頁超帥 @p12-13，伏筆在 @段120，@P5");
        let got: Vec<_> = a.iter().map(|a| (a.unit.as_str(), a.start_ms, a.end_ms)).collect();
        assert_eq!(got, [("p", 12, Some(13)), ("s", 120, None), ("p", 5, None)]);
        assert!(extract("me@p.com @p0").is_empty());
    }
}

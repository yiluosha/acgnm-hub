//! Stored settings laid over the defaults. What is stored came from a form or a paired device and may be
//! anything, so a value the app can't use counts as "not set" for everyone who reads settings.

use serde_json::{json, Map, Value};

/// Numbers and the range that makes sense. 0 is only a choice where the range starts at 0; elsewhere it is
/// what an emptied field was saved as.
const RANGES: &[(&str, f64, f64)] = &[
    ("player.finishedPercent", 50.0, 100.0),
    ("player.finishedTailSeconds", 0.0, 900.0),
    ("player.autoNextDelay", 0.0, 3600.0),
    ("player.defaultSpeed", 0.1, 16.0),
    ("player.maxSpeed", 1.0, 16.0),
    ("player.volume", 0.0, 100.0),
    ("player.seekSmall", 1.0, 3600.0),
    ("player.seekLarge", 1.0, 3600.0),
    ("tracker.intervalMinutes", 5.0, 525_600.0),
    ("reader.gap", 0.0, 1000.0),
    ("reader.novelSize", 8.0, 100.0),
    ("reader.novelLine", 1.0, 5.0),
    ("reader.novelWidth", 200.0, 10_000.0),
    ("share.port", 1024.0, 65_535.0),
];

/// Defaults of the settings that decide what the library does, with or without the app's window.
pub fn library_defaults() -> Value {
    json!({
        "library.folders": [],
        "library.newWorkStatus": "inbox",
        "library.autoCleanMissing": false,
        "library.autoStatus": true,
        "player.finishedPercent": 92,
        "player.finishedTailSeconds": 90,
        "reader.folders": [],
    })
}

/// When something counts as watched, from settings.
pub fn rules(s: &Value) -> crate::library::Rules {
    let d = crate::library::Rules::default();
    crate::library::Rules {
        finish_percent: s["player.finishedPercent"].as_f64().unwrap_or(d.finish_percent).clamp(50.0, 100.0),
        finish_tail_secs: s["player.finishedTailSeconds"].as_f64().unwrap_or(d.finish_tail_secs).clamp(0.0, 900.0),
        auto_status: s["library.autoStatus"].as_bool().unwrap_or(d.auto_status),
    }
}

pub fn merge(defaults: Value, stored: Map<String, Value>) -> Value {
    let Value::Object(mut out) = defaults else { return defaults };
    for (k, v) in stored {
        let v = match out.get(&k) {
            Some(d) => usable(&k, d, v),
            None => Some(v),
        };
        if let Some(v) = v {
            out.insert(k, v);
        }
    }
    Value::Object(out)
}

fn usable(key: &str, default: &Value, v: Value) -> Option<Value> {
    if std::mem::discriminant(default) != std::mem::discriminant(&v) {
        return None;
    }
    let (Some(n), Some((_, min, max))) = (v.as_f64(), RANGES.iter().find(|r| r.0 == key)) else { return Some(v) };
    if !n.is_finite() || n < 0.0 || (n == 0.0 && *min > 0.0) {
        return None;
    }
    let c = n.clamp(*min, *max);
    Some(if c == n {
        v
    } else if c.fract() == 0.0 {
        json!(c as i64)
    } else {
        json!(c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(key: &str, default: Value, stored: Value) -> Value {
        let m = [(key.to_string(), stored)].into_iter().collect();
        merge(json!({ key: default }), m)[key].clone()
    }

    #[test]
    fn unusable_values_fall_back_to_the_default() {
        for bad in [json!(0), json!(0.0), json!(-3), json!(null), json!(f64::NAN), json!("8"), json!(""), json!([])] {
            assert_eq!(one("player.maxSpeed", json!(4.0), bad.clone()), json!(4.0), "{bad}");
            assert_eq!(one("player.finishedPercent", json!(92), bad.clone()), json!(92), "{bad}");
        }
        assert_eq!(one("player.maxSpeed", json!(4.0), json!(8)), json!(8));
        assert_eq!(one("player.maxSpeed", json!(4.0), json!(0.5)), json!(1));
        assert_eq!(one("tracker.intervalMinutes", json!(60), json!(1e19)), json!(525_600));
        // 0 seconds switches the rule off.
        assert_eq!(one("player.finishedTailSeconds", json!(90), json!(0)), json!(0));
        assert_eq!(one("player.finishedTailSeconds", json!(90), json!(-1)), json!(90));
    }

    #[test]
    fn other_values_are_kept() {
        assert_eq!(one("player.resume", json!(true), json!(false)), json!(false));
        assert_eq!(one("player.resume", json!(true), json!(null)), json!(true));
        assert_eq!(one("library.folders", json!([]), json!(["D:\\Anime"])), json!(["D:\\Anime"]));
        assert_eq!(merge(json!({}), [("ui.new".to_string(), json!(null))].into_iter().collect()), json!({ "ui.new": null }));
    }
}

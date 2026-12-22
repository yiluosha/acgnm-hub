//! Pairing and paired devices. A device proves itself with a random token kept in a cookie; only the
//! token's hash is stored here, so the library file never contains a usable login.

use acgnm_core::db::now;
use acgnm_core::Store;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PAIR_TIME: Duration = Duration::from_secs(300);
pub const MAX_TRIES: u32 = 5;

pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::fill(&mut b).expect("system random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|x| format!("{x:02x}")).collect()
}

/// One pairing window, opened on the laptop. Ends after 5 minutes, one device or 5 wrong codes.
pub struct Pairing {
    pub code: String,
    /// Long one-time secret inside the QR code.
    pub secret: String,
    pub until: Instant,
    tries: u32,
}

impl Pairing {
    pub fn new() -> Self {
        // Rejection sampling keeps all codes equally likely.
        let code = loop {
            let mut b = [0u8; 4];
            getrandom::fill(&mut b).expect("system random source");
            let n = u32::from_le_bytes(b);
            if n < 4_294_000_000 {
                break format!("{:06}", n % 1_000_000);
            }
        };
        Pairing { code, secret: random_hex(16), until: Instant::now() + PAIR_TIME, tries: 0 }
    }

    /// Ok(true) = right. Err = this window is over.
    pub fn check(&mut self, given: &str) -> Result<bool> {
        if Instant::now() > self.until || self.tries >= MAX_TRIES {
            bail!("配對碼已失效，請在筆電上重新產生");
        }
        let given: String = given.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        // Comparing hashes: how long it takes says nothing about how many characters were right.
        if hash(&given) == hash(&self.code) || hash(&given) == hash(&self.secret) {
            return Ok(true);
        }
        self.tries += 1;
        if self.tries >= MAX_TRIES {
            bail!("輸入錯誤太多次，請在筆電上重新產生配對碼");
        }
        Ok(false)
    }
}

pub struct Device {
    pub id: i64,
    pub name: Mutex<String>,
    /// Cleared on revoke: running streams look at it and stop.
    pub alive: AtomicBool,
    pub last_seen: AtomicI64,
}

impl Device {
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }
    /// True when the stored "last seen" should be refreshed (at most once a minute).
    pub fn touch(&self) -> bool {
        let t = now();
        let old = self.last_seen.load(Ordering::Relaxed);
        t - old > 60 && self.last_seen.compare_exchange(old, t, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }
}

#[derive(Default)]
pub struct Devices(HashMap<String, Arc<Device>>);

impl Devices {
    pub fn load(s: &Store) -> Result<Self> {
        let mut st = s.conn.prepare("SELECT token_hash, id, name, COALESCE(last_seen, 0) FROM share_devices")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, Arc::new(Device { id: r.get(1)?, name: Mutex::new(r.get(2)?), alive: AtomicBool::new(true), last_seen: AtomicI64::new(r.get(3)?) })))
        })?;
        Ok(Devices(rows.collect::<Result<_, _>>()?))
    }

    pub fn by_token(&self, token: &str) -> Option<Arc<Device>> {
        self.0.get(&hash(token)).cloned()
    }

    /// Returns the new device's token; this is the only time it exists on this side.
    pub fn add(&mut self, s: &Store, name: &str) -> Result<(String, Arc<Device>)> {
        let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
        let name = if name.trim().is_empty() { "平板".to_string() } else { name.trim().to_string() };
        let token = random_hex(32);
        let t = now();
        s.conn.execute("INSERT INTO share_devices (name, token_hash, created_at, last_seen) VALUES (?1, ?2, ?3, ?3)", (&name, hash(&token), t))?;
        let d = Arc::new(Device { id: s.conn.last_insert_rowid(), name: Mutex::new(name), alive: AtomicBool::new(true), last_seen: AtomicI64::new(t) });
        self.0.insert(hash(&token), d.clone());
        Ok((token, d))
    }

    pub fn rename(&self, s: &Store, id: i64, name: &str) -> Result<()> {
        s.conn.execute("UPDATE share_devices SET name=?2 WHERE id=?1", (id, name))?;
        if let Some(d) = self.0.values().find(|d| d.id == id) {
            *crate::lock(&d.name) = name.to_string();
        }
        Ok(())
    }

    pub fn revoke(&mut self, s: &Store, id: i64) -> Result<()> {
        s.conn.execute("DELETE FROM share_devices WHERE id=?1", [id])?;
        self.0.retain(|_, d| {
            if d.id == id {
                d.alive.store(false, Ordering::Relaxed);
            }
            d.id != id
        });
        Ok(())
    }
}

pub fn list(s: &Store) -> Result<Value> {
    let mut st = s.conn.prepare("SELECT id, name, created_at, last_seen FROM share_devices ORDER BY COALESCE(last_seen, 0) DESC")?;
    let rows = st.query_map([], |r| Ok(json!({ "id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "createdAt": r.get::<_, i64>(2)?, "lastSeen": r.get::<_, Option<i64>>(3)? })))?;
    Ok(Value::Array(rows.collect::<Result<_, _>>()?))
}

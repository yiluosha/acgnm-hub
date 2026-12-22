//! Command-line scan, handy for testing: `cargo run --example scan -- <library.db> <folder>...`
use acgnm_core::{db, scan::scan_folders, Store};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let db_path = PathBuf::from(args.next().expect("usage: scan <library.db> <folder>..."));
    let folders: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let store = Store::new(db::open(&db_path)?);
    let mut all: Vec<PathBuf> = store
        .get_setting("library.folders")?
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    for f in &folders {
        if !all.contains(f) {
            all.push(f.clone());
        }
    }
    store.set_setting("library.folders", &serde_json::json!(all))?;
    let rep = scan_folders(&store, &folders, false)?;
    println!("{}", serde_json::to_string_pretty(&rep)?);
    for w in store.list_works(&Default::default())? {
        println!("{:>4}  {:<8} {}  ({} eps)", w.id, w.kind, w.title, w.episode_count);
    }
    Ok(())
}

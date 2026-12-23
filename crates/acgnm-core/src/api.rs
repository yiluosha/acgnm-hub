//! Library methods of the UI API: everything that only needs the database. The desktop app offers all of
//! them through `invoke('api')`; LAN sharing offers a short list of them over HTTP (see `acgnm-share`).

use crate::library::Store;
use crate::meta;
use crate::model::{SeasonPatch, WorkFilter, WorkPatch};
use crate::provider::Providers;
use crate::read::{ask, links, WithStore};
use crate::tracker::{self, source_url, Subscription};
use anyhow::{anyhow, bail, Result};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::path::Path;

pub fn arg<T: DeserializeOwned>(a: &Value, k: &str) -> Result<T> {
    serde_json::from_value(a.get(k).cloned().unwrap_or(Value::Null)).map_err(|e| anyhow!("參數 {k} 錯誤：{e}"))
}
pub fn opt<T: DeserializeOwned>(a: &Value, k: &str) -> Result<Option<T>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(serde_json::from_value(v.clone()).map_err(|e| anyhow!("參數 {k} 錯誤：{e}"))?)),
    }
}
pub fn v<T: serde::Serialize>(x: T) -> Result<Value> {
    Ok(serde_json::to_value(x)?)
}

/// `None`: not a library method.
pub fn dispatch(s: &Store, method: &str, a: &Value) -> Option<Result<Value>> {
    if let Some(r) = crate::read::library(s, method, a) {
        return Some(r);
    }
    let mut known = true;
    let r = run(s, method, a, &mut known);
    known.then_some(r)
}

fn run(s: &Store, method: &str, a: &Value, known: &mut bool) -> Result<Value> {
    let ok = || Ok(Value::Null);
    match method {
        "home" => {
            // Illustrations have their own row: a folder of thousands would push out everything else.
            let art = || vec!["illustration".to_string()];
            let cont = s.continue_watching(12)?;
            let new_works = s.list_works(&WorkFilter { sort: Some("updated".into()), limit: Some(200), not_kinds: art(), ..Default::default() })?;
            let new_eps: Vec<_> = new_works.iter().filter(|w| w.new_count > 0).take(12).cloned().collect();
            let recent = s.list_works(&WorkFilter { sort: Some("added".into()), limit: Some(18), not_kinds: art(), ..Default::default() })?;
            let watching = s.list_works(&WorkFilter { watch_status: Some("watching".into()), limit: Some(24), ..Default::default() })?;
            let inbox_works = s.list_works(&WorkFilter { watch_status: Some("inbox".into()), sort: Some("added".into()), limit: Some(60), not_kinds: art(), ..Default::default() })?;
            let pictures = s.list_works(&WorkFilter { kind: Some("illustration".into()), sort: Some("added".into()), limit: Some(24), ..Default::default() })?;
            let inbox = s.list_feed_items(Some("new"), 30)?;
            let count: i64 = s.conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get(0))?;
            v(json!({ "continue": cont, "newEpisodes": new_eps, "recent": recent, "watching": watching, "inboxWorks": inbox_works, "illustrations": pictures, "inbox": inbox, "workCount": count }))
        }
        "search" => v(s.search(&arg::<String>(a, "q")?)?),
        "works.list" => v(s.list_works(&opt::<WorkFilter>(a, "filter")?.unwrap_or_default())?),
        "works.get" => v(s.work_detail(arg(a, "id")?)?),
        "works.create" => v(s.create_work(&opt::<String>(a, "kind")?.unwrap_or("anime".into()), &arg::<String>(a, "title")?)?),
        "works.update" => v(s.update_work(arg(a, "id")?, &arg::<WorkPatch>(a, "patch")?)?),
        "works.delete" => {
            s.delete_work(arg(a, "id")?)?;
            ok()
        }
        "works.merge" => {
            s.merge_works(arg(a, "into")?, arg(a, "from")?)?;
            ok()
        }
        "works.cleanMissing" => {
            let (files, episodes) = s.clean_missing(opt(a, "id")?)?;
            v(json!({ "files": files, "episodes": episodes }))
        }
        "works.clearNew" => {
            s.clear_new(arg(a, "id")?)?;
            ok()
        }
        "works.addTag" => v(s.add_work_tag(arg(a, "workId")?, &arg::<String>(a, "name")?)?),
        "works.removeTag" => v(s.remove_work_tag(arg(a, "workId")?, arg(a, "tagId")?)?),
        "works.addCreator" => v(s.add_work_creator(arg(a, "workId")?, &arg::<String>(a, "name")?, &opt::<String>(a, "role")?.unwrap_or_default())?),
        "works.removeCreator" => v(s.remove_work_creator(arg(a, "workId")?, arg(a, "creatorId")?, &arg::<String>(a, "role")?)?),
        "works.setUniverse" => {
            let id: i64 = arg(a, "id")?;
            let uid = match opt::<String>(a, "name")? {
                Some(n) if !n.trim().is_empty() => Some(s.create_universe(&n)?.id),
                _ => None,
            };
            v(s.update_work(id, &WorkPatch { universe_id: Some(uid), ..Default::default() })?)
        }
        "seasons.add" => v(s.add_season(arg(a, "workId")?, opt(a, "number")?, &opt::<String>(a, "title")?.unwrap_or_default(), &opt::<String>(a, "kind")?.unwrap_or_default())?),
        "seasons.update" => v(s.update_season(arg(a, "id")?, &arg::<SeasonPatch>(a, "patch")?)?),
        "seasons.delete" => {
            s.delete_season(arg(a, "id")?)?;
            ok()
        }
        "episodes.add" => v(s.add_episode(arg(a, "seasonId")?, opt(a, "number")?, &opt::<String>(a, "title")?.unwrap_or_default(), &opt::<String>(a, "kind")?.unwrap_or_default())?),
        "episodes.update" => {
            let number = if a.get("number").is_some() { Some(opt::<f64>(a, "number")?) } else { None };
            v(s.update_episode(arg(a, "id")?, number, opt(a, "title")?, opt(a, "kind")?, opt(a, "seasonId")?)?)
        }
        "episodes.delete" => {
            s.delete_episode(arg(a, "id")?)?;
            ok()
        }
        "media.delete" => {
            s.delete_media(arg(a, "id")?)?;
            ok()
        }
        "media.detach" => {
            s.attach_media(arg(a, "id")?, None)?;
            ok()
        }
        "media.attach" => {
            // To another episode, also of another work. What is empty after the move goes.
            s.add_version(arg(a, "episodeId")?, arg(a, "id")?)?;
            ok()
        }
        "watched.set" => {
            s.set_watched(&arg::<String>(a, "type")?, arg(a, "id")?, arg(a, "watched")?)?;
            ok()
        }
        "progress.reset" => {
            s.conn.execute("DELETE FROM progress WHERE media_id=?1", [arg::<i64>(a, "mediaId")?])?;
            ok()
        }
        "tags.list" => v(s.list_tags()?),
        "tags.create" => v(s.create_tag(&arg::<String>(a, "name")?, &opt::<String>(a, "color")?.unwrap_or_default(), &opt::<String>(a, "group")?.unwrap_or_default())?),
        "tags.update" => v(s.update_tag(arg(a, "id")?, opt::<String>(a, "name")?.as_deref(), opt::<String>(a, "color")?.as_deref(), opt::<String>(a, "group")?.as_deref())?),
        "tags.delete" => {
            s.delete_tag(arg(a, "id")?)?;
            ok()
        }
        "tags.merge" => {
            s.merge_tags(arg(a, "into")?, arg(a, "from")?)?;
            ok()
        }
        "ratings.set" => v(s.set_rating(&arg::<String>(a, "type")?, arg(a, "id")?, opt(a, "score")?)?),
        "ratings.get" => v(s.get_rating(&arg::<String>(a, "type")?, arg(a, "id")?)?),
        "comments.list" => v(s.list_comments(&arg::<String>(a, "type")?, arg(a, "id")?, opt::<bool>(a, "children")?.unwrap_or(false))?),
        "comments.add" => v(s.add_comment(&arg::<String>(a, "type")?, arg(a, "id")?, &arg::<String>(a, "body")?, opt(a, "parentId")?)?),
        "comments.update" => v(s.update_comment(arg(a, "id")?, &arg::<String>(a, "body")?)?),
        "comments.delete" => {
            s.delete_comment(arg(a, "id")?)?;
            ok()
        }
        "timeline.marks" => v(s.timeline_marks(arg(a, "mediaId")?)?),
        "creators.list" => v(s.list_creators(opt::<String>(a, "q")?.as_deref())?),
        "creators.get" => {
            let id: i64 = arg(a, "id")?;
            let works: Vec<Value> = s.creator_works(id)?.into_iter().map(|(role, w)| json!({ "role": role, "work": w })).collect();
            v(json!({ "creator": s.get_creator(id)?, "works": works, "score": s.get_rating("creator", id)?, "commentCount": s.comment_count("creator", id)? }))
        }
        "creators.update" => v(s.update_creator(
            arg(a, "id")?,
            opt::<String>(a, "name")?.as_deref(),
            opt::<String>(a, "nameNative")?.as_deref(),
            opt::<String>(a, "kind")?.as_deref(),
            opt::<String>(a, "note")?.as_deref(),
        )?),
        "creators.delete" => {
            s.delete_creator(arg(a, "id")?)?;
            ok()
        }
        "relations.set" => {
            s.set_relation(arg(a, "from")?, arg(a, "to")?, &arg::<String>(a, "kind")?)?;
            ok()
        }
        "relations.remove" => {
            s.remove_relation(arg(a, "a")?, arg(a, "b")?)?;
            ok()
        }
        "universes.list" => v(s.list_universes()?),
        "universes.rename" => {
            s.rename_universe(arg(a, "id")?, &arg::<String>(a, "name")?)?;
            ok()
        }
        "universes.delete" => {
            s.delete_universe(arg(a, "id")?)?;
            ok()
        }
        "tracker.list" => v(s.list_subscriptions(opt(a, "workId")?)?),
        "tracker.save" => v(s.save_subscription(&arg::<Subscription>(a, "sub")?)?),
        "tracker.delete" => {
            s.delete_subscription(arg(a, "id")?)?;
            ok()
        }
        "tracker.items" => v(s.list_feed_items(opt::<String>(a, "status")?.as_deref(), opt(a, "limit")?.unwrap_or(200))?),
        "player.context" => v(s.play_context(arg(a, "mediaId")?)?),

        // ── 同人 ──
        "doujin.set" => {
            s.set_doujin(arg(a, "id")?, arg(a, "on")?)?;
            ok()
        }
        "doujin.add" => {
            // One of: originId (a work), universeId, name.
            v(s.add_origin(arg(a, "workId")?, opt(a, "originId")?, opt(a, "universeId")?, &opt::<String>(a, "name")?.unwrap_or_default())?)
        }
        "doujin.link" => {
            s.link_origin(arg(a, "id")?, arg(a, "originId")?)?;
            ok()
        }
        "doujin.remove" => {
            s.remove_origin(arg(a, "id")?)?;
            ok()
        }
        _ => {
            *known = false;
            ok()
        }
    }
}

/// Methods that ask the network first: online sources and AniList. The library is locked only afterwards.
/// `None`: not one of them.
pub fn dispatch_online(store: WithStore, providers: &Providers, covers_dir: &Path, method: &str, a: &Value) -> Option<Result<Value>> {
    let mut known = true;
    let r = online(store, providers, covers_dir, method, a, &mut known);
    known.then_some(r)
}

fn online(store: WithStore, providers: &Providers, covers_dir: &Path, method: &str, a: &Value, known: &mut bool) -> Result<Value> {
    // The provider may be named; otherwise the address tells.
    let list = || {
        let id = opt::<String>(a, "provider")?.unwrap_or_default();
        let url = source_url(&id, &arg::<String>(a, "url")?)?;
        let p = if id.is_empty() { providers.for_url(&url)? } else { providers.get(&id)? };
        p.list(&url)
    };
    match method {
        "providers.list" => v(providers.infos()),
        "online.list" => v(list()?),
        "online.search" => v(providers.get(&arg::<String>(a, "provider")?)?.search(&arg::<String>(a, "query")?)?),
        "online.import" => {
            // Import a playlist / series URL as a work with streamed episodes.
            let url = source_url("", &arg::<String>(a, "url")?)?;
            if links::is_reading_site(&url) {
                return ask(store, |s| links::add(s, &json!({ "url": url, "title": a["title"], "kind": a["kind"] })));
            }
            let p = providers.for_url(&url)?;
            let items = p.list(&url)?;
            let count = items.len();
            let title = opt::<String>(a, "title")?.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "未命名播放清單".into());
            let kind = opt::<String>(a, "kind")?.unwrap_or("anime".into());
            let id = ask(store, |s| tracker::import(s, &p.info().id, &url, &kind, &title, items))?;
            v(json!({ "workId": id, "count": count }))
        }
        "tracker.preview" => v(list()?.into_iter().take(50).collect::<Vec<_>>()),
        "meta.search" => meta::search(&arg::<String>(a, "q")?, &opt::<String>(a, "kind")?.unwrap_or("anime".into())),
        "meta.apply" => {
            let work_id: i64 = arg(a, "workId")?;
            let genres = opt::<bool>(a, "genres")?.unwrap_or(true);
            ask(store, |s| s.get_work(work_id))?;
            let (m, cover) = meta::fetch_for_apply(arg(a, "anilistId")?, covers_dir, &format!("w{work_id}"))?;
            ask(store, |s| meta::apply(s, work_id, &m, cover, genres))
        }
        "meta.addRelated" => {
            // Create a work for a related AniList entry and link it. The network comes first: it is what fails.
            let work_id: i64 = arg(a, "workId")?;
            let (title, relation) = (arg::<String>(a, "title")?, arg::<String>(a, "relation")?);
            let kind = opt::<String>(a, "kind")?.unwrap_or("anime".into());
            ask(store, |s| s.get_work(work_id))?;
            let (m, cover) = meta::fetch_for_apply(arg(a, "anilistId")?, covers_dir, &format!("w{work_id}-rel"))?;
            v(ask(store, |s| meta::add_related(s, work_id, &kind, &title, &relation, &m, cover))?)
        }
        "works.setCoverUrl" => {
            let id: i64 = arg(a, "id")?;
            let url: String = arg(a, "url")?;
            if !(url.starts_with("https://") || url.starts_with("http://")) {
                bail!("只能用 http(s) 網址");
            }
            let file = meta::download_cover(&url, covers_dir, &format!("w{id}-{}", crate::db::now()))?;
            v(ask(store, |s| s.update_work(id, &WorkPatch { cover: Some(format!("cover/{file}")), ..Default::default() }))?)
        }
        _ => {
            *known = false;
            Ok(Value::Null)
        }
    }
}

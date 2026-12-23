//! Optional metadata from AniList (public GraphQL API): titles, year, synopsis, cover, genres,
//! studio / original creator, and related works (sequel, prequel, source...).

use crate::model::WorkPatch;
use crate::Store;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::path::Path;

const ENDPOINT: &str = "https://graphql.anilist.co";

const FIELDS: &str = r#"
  id type format seasonYear startDate { year } episodes chapters
  title { romaji english native }
  synonyms
  description(asHtml: false)
  coverImage { extraLarge large }
  genres
  studios(isMain: true) { nodes { name } }
  staff(perPage: 8, sort: RELEVANCE) { edges { role node { name { full native } } } }
  relations { edges { relationType(version: 2) node { id type format title { romaji native } seasonYear startDate { year } } } }
"#;

/// AniList allows only so many requests a minute. Seconds to wait before the next one.
#[derive(Debug)]
pub struct RateLimited(pub u64);
impl std::error::Error for RateLimited {}
impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "AniList 請求太頻繁，請等 {} 秒再試", self.0)
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().try_proxy_from_env(true).timeout(std::time::Duration::from_secs(20)).build()
}

fn gql(query: &str, vars: Value) -> Result<Value> {
    let resp: Value = agent()
        .post(ENDPOINT)
        .set("Accept", "application/json")
        .send_json(json!({ "query": query, "variables": vars }))
        .map_err(|e| match e {
            ureq::Error::Status(429, r) => RateLimited(r.header("Retry-After").and_then(|s| s.parse().ok()).unwrap_or(60)).into(),
            e => anyhow!("AniList 連線失敗：{e}"),
        })?
        .into_json()?;
    if let Some(errs) = resp.get("errors") {
        return Err(anyhow!("AniList：{}", errs));
    }
    Ok(resp["data"].clone())
}

pub fn search(q: &str, kind: &str) -> Result<Value> {
    let t = if matches!(kind, "comic" | "novel") { "MANGA" } else { "ANIME" };
    let query = format!("query($q:String,$t:MediaType){{ Page(perPage:12){{ media(search:$q,type:$t){{ {FIELDS} }} }} }}");
    let data = gql(&query, json!({ "q": q, "t": t }))?;
    Ok(data["Page"]["media"].clone())
}

fn fetch(id: i64) -> Result<Value> {
    let query = format!("query($id:Int){{ Media(id:$id){{ {FIELDS} }} }}");
    Ok(gql(&query, json!({ "id": id }))?["Media"].clone())
}

fn kind_of(m: &Value) -> &'static str {
    match (m["type"].as_str(), m["format"].as_str()) {
        (Some("MANGA"), Some("NOVEL")) => "novel",
        (Some("MANGA"), _) => "comic",
        (_, Some("MOVIE")) => "movie",
        _ => "anime",
    }
}

fn relation_kind(rt: &str) -> Option<&'static str> {
    Some(match rt {
        "SEQUEL" => "sequel",
        "PREQUEL" => "prequel",
        "SIDE_STORY" => "side_story",
        "SPIN_OFF" => "spin_off",
        "PARENT" => "parent",
        "SOURCE" => "source",
        "ADAPTATION" => "adaptation",
        "ALTERNATIVE" => "alternative",
        "SUMMARY" => "summary",
        "COMPILATION" => "summary",
        "CONTAINS" => "parent",
        "OTHER" | "CHARACTER" => "other",
        _ => return None,
    })
}

fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&quot;", "\"").replace("&amp;", "&").replace("&#039;", "'").trim().to_string()
}

pub fn download_cover(url: &str, covers_dir: &Path, name: &str) -> Result<String> {
    let resp = agent().get(url).call().map_err(|e| anyhow!("下載封面失敗：{e}"))?;
    let ext = url.rsplit('.').next().filter(|e| e.len() <= 4).unwrap_or("jpg");
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut bytes)?;
    let file = format!("{name}.{ext}");
    std::fs::write(covers_dir.join(&file), bytes)?;
    Ok(file)
}

/// Fill a work from an AniList entry. Fetching happens before the store is locked.
pub fn fetch_for_apply(anilist_id: i64, covers_dir: &Path, cover_name: &str) -> Result<(Value, Option<String>)> {
    let m = fetch(anilist_id)?;
    let cover_url = m["coverImage"]["extraLarge"].as_str().or(m["coverImage"]["large"].as_str());
    let cover = match cover_url {
        Some(u) => download_cover(u, covers_dir, &format!("{cover_name}-al{anilist_id}")).ok(),
        None => None,
    };
    Ok((m, cover))
}

/// Create a work from a fetched entry and link it to `work_id`. Leaves nothing behind when it fails.
pub fn add_related(store: &Store, work_id: i64, kind: &str, title: &str, relation: &str, m: &Value, cover: Option<String>) -> Result<i64> {
    let id = store.create_work(kind, title)?.id;
    if let Err(e) = store.set_relation(work_id, id, relation).and_then(|_| apply(store, id, m, cover, true)) {
        let _ = store.delete_work(id);
        return Err(e);
    }
    Ok(id)
}

/// AniList staff roles, which may end in a note like "(Novel)" or "(eps 1-12)".
fn staff_role(role: &str) -> Option<&'static str> {
    match role {
        "Story" => Some("original"),
        "Director" => Some("director"),
        _ => ["Original Creator", "Original Story", "Story & Art"].iter().any(|r| role.starts_with(r)).then_some("original"),
    }
}

pub fn apply(store: &Store, work_id: i64, m: &Value, cover: Option<String>, add_genres: bool) -> Result<Value> {
    let romaji = m["title"]["romaji"].as_str().unwrap_or("").to_string();
    let native = m["title"]["native"].as_str().unwrap_or("").to_string();
    let english = m["title"]["english"].as_str().unwrap_or("").to_string();
    let w = store.get_work(work_id)?;
    let mut alt: Vec<String> = w.title_alt.clone();
    for t in [romaji.clone(), english.clone()].into_iter().chain(m["synonyms"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from))) {
        if !t.is_empty() && t != w.title && !alt.contains(&t) {
            alt.push(t);
        }
    }
    let mut ext = w.external_ids.clone();
    ext["anilist"] = json!(m["id"]);
    let patch = WorkPatch {
        kind: Some(kind_of(m).to_string()),
        title_native: if native.is_empty() { None } else { Some(native) },
        title_alt: Some(alt),
        year: Some(m["seasonYear"].as_i64().or(m["startDate"]["year"].as_i64()).or(w.year)),
        synopsis: m["description"].as_str().map(strip_html).filter(|s| w.synopsis.is_empty() && !s.is_empty()),
        cover: cover.map(|c| format!("cover/{c}")),
        external_ids: Some(ext),
        ..Default::default()
    };
    store.update_work(work_id, &patch)?;
    if add_genres {
        for g in m["genres"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            store.add_work_tag(work_id, g)?;
        }
    }
    for s in m["studios"]["nodes"].as_array().into_iter().flatten().filter_map(|n| n["name"].as_str()) {
        store.add_work_creator(work_id, s, "studio")?;
    }
    for e in m["staff"]["edges"].as_array().into_iter().flatten() {
        let name = e["node"]["name"]["native"].as_str().filter(|s| !s.is_empty()).or(e["node"]["name"]["full"].as_str()).unwrap_or("");
        let Some(r) = e["role"].as_str().and_then(staff_role) else { continue };
        if !name.is_empty() {
            store.add_work_creator(work_id, name, r)?;
        }
    }
    // Link relations to works already in the library; report the rest so the UI can offer to add them.
    let mut linked = vec![];
    let mut unlinked = vec![];
    for e in m["relations"]["edges"].as_array().into_iter().flatten() {
        let Some(kind) = e["relationType"].as_str().and_then(relation_kind) else { continue };
        let n = &e["node"];
        let titles = [n["title"]["romaji"].as_str().unwrap_or(""), n["title"]["native"].as_str().unwrap_or("")];
        let existing = titles.iter().filter(|t| !t.is_empty()).find_map(|t| store.find_work_of_kind(t, kind_of(n)).ok().flatten());
        let by_ext: Option<i64> = store
            .conn
            .query_row("SELECT id FROM works WHERE json_extract(external_ids, '$.anilist') = ?1", [n["id"].as_i64().unwrap_or(-1)], |r| r.get(0))
            .ok();
        match by_ext.or(existing).filter(|id| *id != work_id) {
            Some(other) => {
                store.set_relation(work_id, other, kind)?;
                linked.push(json!({ "workId": other, "relation": kind }));
            }
            None => unlinked.push(json!({
                "anilistId": n["id"], "relation": kind, "kind": kind_of(n),
                "title": titles[1].is_empty().then_some(titles[0]).unwrap_or(titles[1]), "romaji": titles[0],
                "year": n["seasonYear"].as_i64().or(n["startDate"]["year"].as_i64()),
            })),
        }
    }
    Ok(json!({ "linked": linked, "unlinked": unlinked }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> (Store, i64) {
        let store = Store::new(crate::db::open_memory().unwrap());
        let id = store.create_work("anime", "Show").unwrap().id;
        (store, id)
    }

    #[test]
    fn original_story_is_the_original_author() {
        let (store, id) = library();
        let staff = |role: &str, name: &str| json!({ "role": role, "node": { "name": { "full": name } } });
        let m = json!({ "id": 1, "staff": { "edges": [staff("Original Story", "A"), staff("Original Character Design", "B"), staff("Director", "C")] } });
        apply(&store, id, &m, None, true).unwrap();
        let mut got: Vec<_> = store.work_creators(id).unwrap().into_iter().map(|c| (c.creator.name, c.role)).collect();
        got.sort();
        assert_eq!(got, [("A".to_string(), "original".to_string()), ("C".to_string(), "director".to_string())]);
    }

    #[test]
    fn failed_related_work_leaves_nothing() {
        let (store, id) = library();
        let works = || store.conn.query_row("SELECT COUNT(*) FROM works", [], |r| r.get::<_, i64>(0)).unwrap();
        assert!(add_related(&store, id, "comic", "Manga", "no such relation", &json!({ "id": 2 }), None).is_err());
        assert_eq!(works(), 1);
        let new = add_related(&store, id, "comic", "Manga", "source", &json!({ "id": 2, "type": "MANGA" }), None).unwrap();
        assert_eq!(store.related_works(id).unwrap()[0].relation, "source");
        assert_eq!((works(), store.get_work(new).unwrap().kind.as_str()), (2, "comic"));
    }

    #[test]
    fn relations_link_to_the_right_kind() {
        let (store, id) = library();
        let node = json!({ "id": 5, "type": "MANGA", "format": "MANGA", "title": { "romaji": "Show" } });
        let m = json!({ "relations": { "edges": [{ "relationType": "SOURCE", "node": node }] } });
        assert_eq!(apply(&store, id, &m, None, false).unwrap()["unlinked"][0]["anilistId"], 5);
        let comic = store.create_work("comic", "Show").unwrap().id;
        assert_eq!(apply(&store, id, &m, None, false).unwrap()["linked"][0]["workId"], comic);
    }
}

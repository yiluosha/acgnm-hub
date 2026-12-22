use crate::anchors::Anchor;
use serde::{Deserialize, Deserializer, Serialize};

pub const WORK_KINDS: &[&str] = &["anime", "movie", "comic", "novel", "illustration", "game", "other"];
/// `inbox` (待整理) = arrived in the library, not decided yet. `plan` (想看) = decided to watch.
pub const WATCH_STATUSES: &[&str] = &["none", "inbox", "plan", "watching", "completed", "on_hold", "dropped"];
pub const TARGET_TYPES: &[&str] = &["media", "episode", "season", "work", "creator", "universe", "tag"];

/// Relation kinds. A row (a, b, kind) reads "b is a's <kind>".
pub const RELATION_KINDS: &[(&str, &str)] = &[
    ("sequel", "prequel"),
    ("prequel", "sequel"),
    ("side_story", "parent"),
    ("spin_off", "parent"),
    ("parent", "side_story"),
    ("source", "adaptation"),
    ("adaptation", "source"),
    ("alternative", "alternative"),
    ("same_universe", "same_universe"),
    ("summary", "full_story"),
    ("full_story", "summary"),
    ("other", "other"),
];

pub fn inverse_relation(kind: &str) -> &'static str {
    RELATION_KINDS.iter().find(|(k, _)| *k == kind).map(|(_, inv)| *inv).unwrap_or("other")
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Work {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub title_native: String,
    pub title_alt: Vec<String>,
    pub year: Option<i64>,
    pub synopsis: String,
    pub cover: String,
    pub watch_status: String,
    pub favorite: bool,
    pub universe_id: Option<i64>,
    pub external_ids: serde_json::Value,
    /// 同人作品 (fan work). Its originals are in `WorkDetail::origins`.
    pub doujin: bool,
    /// Reader choices for this work only (JSON object: mode, dir, coverAlone).
    pub reader: serde_json::Value,
    pub created_at: i64,
    pub updated_at: i64,
}

/// For patch fields that can be emptied: null is `Some(None)` (clear it), an absent field stays `None`
/// (leave it alone). Serde alone reads both as `None`.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkPatch {
    pub kind: Option<String>,
    pub title: Option<String>,
    pub title_native: Option<String>,
    pub title_alt: Option<Vec<String>>,
    #[serde(deserialize_with = "nullable")]
    pub year: Option<Option<i64>>,
    pub synopsis: Option<String>,
    pub cover: Option<String>,
    pub watch_status: Option<String>,
    pub favorite: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    pub universe_id: Option<Option<i64>>,
    pub external_ids: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkSummary {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub title_native: String,
    pub year: Option<i64>,
    pub cover: String,
    pub watch_status: String,
    pub favorite: bool,
    pub doujin: bool,
    /// First media, so a one-picture work can be opened straight from a list.
    pub media_id: Option<i64>,
    pub score: Option<f64>,
    pub tags: Vec<TagRef>,
    pub episode_count: i64,
    pub watched_count: i64,
    pub new_count: i64,
    /// Episodes whose only sources are local files that are no longer there.
    pub missing_count: i64,
    pub last_played_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkFilter {
    pub kind: Option<String>,
    /// Leave these kinds out (illustrations would drown everything else in "all").
    pub not_kinds: Vec<String>,
    pub watch_status: Option<String>,
    pub tag_ids: Vec<i64>,
    /// "all" (default): work must have every tag; "any": at least one.
    pub tag_mode: Option<String>,
    pub query: Option<String>,
    pub min_score: Option<f64>,
    pub favorite: Option<bool>,
    /// Only fan works (true), or none of them (false).
    pub doujin: Option<bool>,
    pub creator_id: Option<i64>,
    /// title | year | score | recent | added | updated
    pub sort: Option<String>,
    pub desc: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Season {
    pub id: i64,
    pub work_id: i64,
    pub number: i64,
    pub title: String,
    pub kind: String,
    pub year: Option<i64>,
    pub sort_order: i64,
    pub skip_intro_start: Option<f64>,
    pub skip_intro_end: Option<f64>,
    pub skip_outro_start: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SeasonPatch {
    pub number: Option<i64>,
    pub title: Option<String>,
    pub kind: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub year: Option<Option<i64>>,
    pub sort_order: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    pub skip_intro_start: Option<Option<f64>>,
    #[serde(deserialize_with = "nullable")]
    pub skip_intro_end: Option<Option<f64>>,
    #[serde(deserialize_with = "nullable")]
    pub skip_outro_start: Option<Option<f64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub id: i64,
    pub season_id: i64,
    pub number: Option<f64>,
    pub title: String,
    pub kind: String,
    pub is_new: bool,
    /// Marked as watched while it had no source. Otherwise the progress of its media says it.
    pub watched: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub id: i64,
    pub episode_id: Option<i64>,
    pub source: String,
    pub uri: String,
    pub title: String,
    /// Seconds, or pages / paragraphs for reading formats.
    pub duration: Option<f64>,
    pub missing: bool,
    pub added_at: i64,
    /// '' = video, "pages", "text" or "image" (see db.rs, migration 6).
    pub format: String,
    /// "ja", "zh-Hant", "zh-Hans", "en"… for texts.
    pub lang: String,
    pub uid: String,
}

impl Media {
    /// Opened by the Reader, not by the player.
    pub fn is_reading(&self) -> bool {
        !self.format.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub media_id: i64,
    pub position: f64,
    pub duration: Option<f64>,
    pub finished: bool,
    pub play_count: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeView {
    #[serde(flatten)]
    pub episode: Episode,
    pub media: Vec<Media>,
    pub progress: Option<Progress>,
    pub score: Option<f64>,
    pub comment_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SeasonView {
    pub season: Season,
    pub episodes: Vec<EpisodeView>,
    pub score: Option<f64>,
    pub comment_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TagRef {
    pub id: i64,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub group: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Creator {
    pub id: i64,
    pub name: String,
    pub name_native: String,
    pub kind: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreatorRole {
    #[serde(flatten)]
    pub creator: Creator,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Universe {
    pub id: i64,
    pub name: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RelatedWork {
    pub relation: String,
    /// true if stored on this work, false if derived from the other side.
    pub direct: bool,
    pub work: WorkSummary,
}

/// What a fan work is based on: a work in the library, a whole universe, or only a name so far.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DoujinOrigin {
    pub id: i64,
    pub name: String,
    pub work: Option<WorkSummary>,
    pub universe: Option<Universe>,
    /// Works in the library with this name, to link with one click while only a name is stored.
    pub candidates: Vec<WorkSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreatorWorks {
    pub creator: Creator,
    pub roles: Vec<String>,
    pub works: Vec<WorkSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorkDetail {
    pub work: Work,
    pub seasons: Vec<SeasonView>,
    pub tags: Vec<TagRef>,
    pub score: Option<f64>,
    pub creators: Vec<CreatorRole>,
    pub related: Vec<RelatedWork>,
    pub universe: Option<Universe>,
    pub same_universe: Vec<WorkSummary>,
    /// 同人原作, if this is a fan work.
    pub origins: Vec<DoujinOrigin>,
    /// Fan works based on this work, or on its universe.
    pub doujins: Vec<WorkSummary>,
    /// Same name, other medium, not linked yet.
    pub same_title: Vec<WorkSummary>,
    pub same_creator: Vec<CreatorWorks>,
    pub comment_count: i64,
    pub next_up: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: i64,
    pub target_type: String,
    pub target_id: i64,
    pub parent_id: Option<i64>,
    pub body: String,
    pub anchors: Vec<Anchor>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Human label of the target ("S2 E05", "第二季", work title...) when listing across scopes.
    pub target_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TimelineMark {
    pub comment_id: i64,
    /// Milliseconds in a video; for reading formats a page or paragraph number, counted from 1.
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub text: String,
}

/// Everything the player needs about the thing being played.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlayContext {
    pub media: Media,
    pub progress: Option<Progress>,
    /// Where playback should start (seconds).
    pub resume_at: f64,
    pub episode: Option<Episode>,
    pub season: Option<Season>,
    pub work: Option<WorkSummary>,
    pub prev_media_id: Option<i64>,
    pub next_media_id: Option<i64>,
    pub display_title: String,
    pub display_subtitle: String,
    pub marks: Vec<TimelineMark>,
    pub score: Option<f64>,
    /// Comment/rating target for "this video": episode if any, else media.
    pub target_type: String,
    pub target_id: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ContinueItem {
    pub media_id: i64,
    pub work_id: Option<i64>,
    pub format: String,
    pub title: String,
    pub subtitle: String,
    pub cover: String,
    pub position: f64,
    pub duration: Option<f64>,
    pub finished: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub works: Vec<WorkSummary>,
    pub creators: Vec<Creator>,
    pub tags: Vec<Tag>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Bookmark {
    pub id: i64,
    pub media_id: i64,
    pub position: f64,
    pub label: String,
    pub created_at: i64,
}

//! Online lookups, done once and stored locally so the app works offline:
//! * AniList (GraphQL, no API key): cover, banner, description, episode count, genres, MAL id.
//! * Jikan (unofficial MyAnimeList API, no key): per-episode titles, with Kitsu as a fallback.

use crate::db::Db;
use crate::mal::{self, MalEntry};
use crate::model::{Entry, Kind, Media};
use crate::parse::{self, normalize};
use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio::time::{Instant, sleep_until};

const ANILIST: &str = "https://graphql.anilist.co";
const JIKAN: &str = "https://api.jikan.moe/v4";
const KITSU: &str = "https://kitsu.io/api/edge";
const USER_AGENT: &str = concat!("Kuro/", env!("CARGO_PKG_VERSION"), " (offline anime library)");
const MEDIA_FIELDS: &str = "id idMal title { romaji english } synonyms format status episodes duration \
    seasonYear startDate { year month day } description(asHtml: false) genres averageScore \
    coverImage { extraLarge large color } bannerImage";

/// AniList relations that stay inside one series: seasons, side stories, recaps and
/// retellings. Spin-offs and cameo shorts count as separate shows.
const SERIES_LINKS: &[&str] = &["SEQUEL", "PREQUEL", "PARENT", "SIDE_STORY", "SUMMARY", "ALTERNATIVE"];
/// How many extra titles one linking pass may look up beyond the ones it was asked about.
const SERIES_WALK_LIMIT: usize = 250;

#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchReport {
    pub matched: usize,
    pub unmatched: Vec<String>,
    pub errors: Vec<String>,
    /// We could not reach the internet; nothing is lost, try again later.
    pub offline: bool,
}

pub struct Metadata {
    http: reqwest::Client,
    images_dir: PathBuf,
    anilist_next: AsyncMutex<Instant>,
    jikan_next: AsyncMutex<Instant>,
    jikan_down: AtomicBool,
    mal_covers_busy: AtomicBool,
}

impl Metadata {
    pub fn new(images_dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&images_dir)?;
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            http,
            images_dir,
            anilist_next: AsyncMutex::new(Instant::now()),
            jikan_next: AsyncMutex::new(Instant::now()),
            jikan_down: AtomicBool::new(false),
            mal_covers_busy: AtomicBool::new(false),
        })
    }

    // ---- AniList ---------------------------------------------------------

    pub async fn search(&self, query: &str) -> Result<Vec<Media>> {
        let q = format!(
            "query ($search: String) {{ Page(perPage: 10) {{ media(search: $search, type: ANIME, sort: SEARCH_MATCH) {{ {MEDIA_FIELDS} }} }} }}"
        );
        let data = self.anilist(&q, json!({ "search": query })).await?;
        let raw: Vec<RawMedia> = serde_json::from_value(data["Page"]["media"].clone())?;
        Ok(raw.into_iter().map(Media::from).collect())
    }

    pub async fn by_id(&self, id: i64) -> Result<Media> {
        let q = format!("query ($id: Int) {{ Media(id: $id, type: ANIME) {{ {MEDIA_FIELDS} }} }}");
        let data = self.anilist(&q, json!({ "id": id })).await?;
        let raw: RawMedia = serde_json::from_value(data["Media"].clone())?;
        Ok(raw.into())
    }

    /// For each of `ids`, the AniList ids of the same series it links to directly.
    async fn linked_titles(&self, ids: &[i64]) -> Result<HashMap<i64, Vec<i64>>> {
        let q = "query ($ids: [Int]) { Page(perPage: 50) { media(id_in: $ids, type: ANIME) { id \
                 relations { edges { relationType node { id type format } } } } } }";
        let data = self.anilist(q, json!({ "ids": ids })).await?;
        let mut out = HashMap::new();
        for m in data["Page"]["media"].as_array().into_iter().flatten() {
            let Some(id) = m["id"].as_i64() else { continue };
            let linked = m["relations"]["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["relationType"].as_str().is_some_and(|t| SERIES_LINKS.contains(&t)))
                .filter(|e| e["node"]["type"] == "ANIME" && e["node"]["format"] != "MUSIC")
                .filter_map(|e| e["node"]["id"].as_i64())
                .collect();
            out.insert(id, linked);
        }
        Ok(out)
    }

    /// Learn which seasons, movies and specials belong together, so the library can show
    /// one tile per series. Walks AniList's links outward from `ids` (skipping titles
    /// already looked up), so two seasons on your list still join up when the season
    /// between them isn't on it. Up to 50 titles per request.
    pub async fn link_series(&self, db: &Mutex<Db>, ids: &[i64]) -> Result<()> {
        let mut known = db.lock().expect("db lock").series_links()?;
        let mut queue: VecDeque<i64> = ids.iter().copied().filter(|id| !known.contains_key(id)).collect();
        let mut budget = queue.len() + SERIES_WALK_LIMIT;
        while !queue.is_empty() && budget > 0 {
            let mut batch = Vec::new();
            while batch.len() < 50.min(budget) {
                let Some(id) = queue.pop_front() else { break };
                if !known.contains_key(&id) && !batch.contains(&id) {
                    batch.push(id);
                }
            }
            if batch.is_empty() {
                continue;
            }
            budget -= batch.len();
            let found = self.linked_titles(&batch).await?;
            let db = db.lock().expect("db lock");
            for id in batch {
                let linked = found.get(&id).cloned().unwrap_or_default();
                db.save_series_links(id, &linked)?;
                queue.extend(linked.iter().copied().filter(|l| !known.contains_key(l)));
                known.insert(id, linked);
            }
        }
        Ok(())
    }

    async fn anilist(&self, query: &str, variables: Value) -> Result<Value> {
        for _ in 0..4 {
            // One request at a time, spaced out: AniList allows roughly 30–90 a minute.
            let mut next = self.anilist_next.lock().await;
            sleep_until(*next).await;
            let resp = self
                .http
                .post(ANILIST)
                .json(&json!({ "query": query, "variables": variables }))
                .send()
                .await?;
            let remaining = header_num(&resp, "x-ratelimit-remaining").unwrap_or(30);
            let gap = if remaining < 5 { 2500 } else { 700 };
            *next = Instant::now() + Duration::from_millis(gap);
            if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                let wait = header_num(&resp, "retry-after").unwrap_or(30).clamp(1, 120);
                *next = Instant::now() + Duration::from_secs(wait as u64);
                continue;
            }
            let status = resp.status();
            let body: Value = resp.json().await?;
            if let Some(err) = body["errors"].get(0) {
                bail!("AniList: {}", err["message"].as_str().unwrap_or("request failed"));
            }
            if !status.is_success() {
                bail!("AniList returned {status}");
            }
            return Ok(body["data"].clone());
        }
        bail!("AniList is rate-limiting requests; try again in a minute")
    }

    // ---- episode titles: Jikan (MyAnimeList), falling back to Kitsu ---------

    /// Episode number → title for a MyAnimeList id.
    pub async fn episode_titles(&self, mal_id: i64) -> Result<Vec<(u32, String)>> {
        if !self.jikan_down.load(Ordering::Relaxed) {
            match self.jikan_titles(mal_id).await {
                Ok(t) if !t.is_empty() => return Ok(t),
                Ok(_) => {}
                // Unreachable or timing out: skip it for the rest of this session.
                Err(_) => self.jikan_down.store(true, Ordering::Relaxed),
            }
        }
        self.kitsu_titles(mal_id).await
    }

    async fn jikan_titles(&self, mal_id: i64) -> Result<Vec<(u32, String)>> {
        let mut out = Vec::new();
        for page in 1..=20 {
            let body = self.jikan(&format!("{JIKAN}/anime/{mal_id}/episodes?page={page}")).await?;
            let parsed: JikanEpisodes = serde_json::from_value(body)?;
            out.extend(parsed.data.into_iter().filter_map(|e| Some((e.mal_id, e.title?))));
            if !parsed.pagination.has_next_page {
                break;
            }
        }
        Ok(out)
    }

    async fn kitsu_titles(&self, mal_id: i64) -> Result<Vec<(u32, String)>> {
        let mapping = self
            .kitsu(&format!(
                "{KITSU}/mappings?filter[externalSite]=myanimelist/anime&filter[externalId]={mal_id}&include=item"
            ))
            .await?;
        let Some(id) = mapping["data"][0]["relationships"]["item"]["data"]["id"].as_str() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut next = Some(format!(
            "{KITSU}/anime/{id}/episodes?page[limit]=20&page[offset]=0&sort=number&fields[episodes]=number,canonicalTitle,titles"
        ));
        for _ in 0..60 {
            let Some(url) = next.take() else { break };
            let page = self.kitsu(&url).await?;
            for ep in page["data"].as_array().into_iter().flatten() {
                let a = &ep["attributes"];
                let Some(n) = a["number"].as_u64() else { continue };
                let title = [&a["titles"]["en_us"], &a["titles"]["en"], &a["canonicalTitle"]]
                    .into_iter()
                    .filter_map(|v| v.as_str())
                    .map(str::trim)
                    .find(|t| !t.is_empty() && !t.to_lowercase().starts_with("episode "));
                if let Some(t) = title {
                    out.push((n as u32, t.to_string()));
                }
            }
            next = page["links"]["next"].as_str().map(str::to_string);
        }
        Ok(out)
    }

    async fn kitsu(&self, url: &str) -> Result<Value> {
        let resp = self
            .http
            .get(url)
            .header("Accept", "application/vnd.api+json")
            .send()
            .await?;
        Ok(resp.error_for_status()?.json().await?)
    }

    async fn jikan(&self, url: &str) -> Result<Value> {
        for _ in 0..4 {
            // Jikan allows 3 requests/second; one per second is polite.
            let mut next = self.jikan_next.lock().await;
            sleep_until(*next).await;
            let resp = self.http.get(url).timeout(Duration::from_secs(8)).send().await?;
            *next = Instant::now() + Duration::from_millis(1100);
            if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                *next = Instant::now() + Duration::from_secs(3);
                continue;
            }
            return Ok(resp.error_for_status()?.json().await?);
        }
        bail!("Jikan is rate-limiting requests")
    }

    // ---- images --------------------------------------------------------------

    /// Download cover and banner next to the database so they show offline.
    pub async fn cache_images(&self, media: &mut Media) {
        if let Some(url) = media.cover_url.clone() {
            if let Ok(p) = self.download(&url, &format!("cover-{}", media.id)).await {
                media.cover_path = Some(p);
            }
        }
        if let Some(url) = media.banner_url.clone() {
            if let Ok(p) = self.download(&url, &format!("banner-{}", media.id)).await {
                media.banner_path = Some(p);
            }
        }
    }

    async fn download(&self, url: &str, name: &str) -> Result<String> {
        let ext = url
            .rsplit('.')
            .next()
            .filter(|e| e.len() <= 4 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("jpg");
        let path = self.images_dir.join(format!("{name}.{ext}"));
        if !path.exists() {
            let bytes = self.http.get(url).send().await?.error_for_status()?.bytes().await?;
            std::fs::write(&path, &bytes)?;
        }
        Ok(path.to_string_lossy().into_owned())
    }

    // ---- MyAnimeList list ------------------------------------------------------

    pub async fn mal_list(&self, username: &str) -> Result<Vec<MalEntry>> {
        mal::fetch(&self.http, username).await
    }

    /// Where the cover of a MyAnimeList entry is kept.
    pub fn mal_cover_path(&self, mal_id: i64) -> PathBuf {
        self.images_dir.join(format!("mal-{mal_id}.jpg"))
    }

    /// Download the covers not saved yet, six at a time. Best effort: a cover that fails
    /// is tried again after the next refresh.
    pub async fn cache_mal_covers(&self, entries: &[MalEntry]) {
        if self.mal_covers_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut tasks = tokio::task::JoinSet::new();
        for e in entries {
            let path = self.mal_cover_path(e.id);
            let Some(url) = e.cover_url.clone().filter(|_| !path.exists()) else { continue };
            while tasks.len() >= 6 {
                tasks.join_next().await;
            }
            let http = self.http.clone();
            tasks.spawn(async move {
                let _ = save_url(&http, &url, &path).await;
            });
        }
        while tasks.join_next().await.is_some() {}
        self.mal_covers_busy.store(false, Ordering::SeqCst);
    }

    // ---- workflows used by the app -------------------------------------------

    /// Look up every entry that has never been matched (or every auto-matched one when `force`).
    pub async fn fetch_missing(
        &self,
        db: &Mutex<Db>,
        entries: &[Entry],
        force: bool,
        mut on_step: impl FnMut(usize, usize, &Entry, Option<&Media>) + Send,
    ) -> Result<FetchReport> {
        let matches = db.lock().expect("db lock").matches()?;
        let todo: Vec<&Entry> = entries
            .iter()
            .filter(|e| match matches.get(&e.key) {
                None => true,
                Some(m) => force && !m.locked,
            })
            .collect();

        let mut report = FetchReport::default();
        for (i, entry) in todo.iter().enumerate() {
            match self.find(entry).await {
                Ok(found) => match found {
                    Some(mut media) => {
                        self.cache_images(&mut media).await;
                        {
                            let db = db.lock().expect("db lock");
                            db.save_media(&media)?;
                            db.set_match(&entry.key, Some(media.id), false)?;
                        }
                        self.store_episode_titles(db, &media).await;
                        report.matched += 1;
                        on_step(i + 1, todo.len(), entry, Some(&media));
                    }
                    None => {
                        db.lock().expect("db lock").set_match(&entry.key, None, false)?;
                        report.unmatched.push(entry.title.clone());
                        on_step(i + 1, todo.len(), entry, None);
                    }
                },
                Err(e) if is_offline(&e) => {
                    report.offline = true;
                    break;
                }
                Err(e) => {
                    report.errors.push(format!("{}: {e:#}", entry.title));
                    on_step(i + 1, todo.len(), entry, None);
                }
            }
        }

        // Series matched earlier but still without episode titles (the title sources
        // were down, or had none yet): try again.
        if !report.offline {
            let (matches, media) = {
                let db = db.lock().expect("db lock");
                (db.matches()?, db.media_all()?)
            };
            let mut seen = std::collections::HashSet::new();
            for entry in entries {
                let Some(id) = matches.get(&entry.key).and_then(|m| m.anilist_id) else { continue };
                let Some(m) = media.get(&id) else { continue };
                if seen.insert(id) && matches!(m.format.as_deref(), Some("TV" | "TV_SHORT" | "ONA")) {
                    self.store_episode_titles(db, m).await;
                }
            }
        }

        // Shows on my list not linked to their series yet (added before this existed, or offline).
        if !report.offline {
            let list: Vec<i64> = db.lock().expect("db lock").list()?.iter().map(|r| r.anilist_id).collect();
            match self.link_series(db, &list).await {
                Ok(()) => {}
                Err(e) if is_offline(&e) => report.offline = true,
                Err(e) => report.errors.push(format!("Grouping seasons: {e:#}")),
            }
        }
        Ok(report)
    }

    /// Search AniList for an entry, falling back to looser queries. A result found by a
    /// fallback query must share a distinctive word with the entry title, so a shortened
    /// "Haikyuu!! VS" search cannot pick some other season.
    pub async fn find(&self, entry: &Entry) -> Result<Option<Media>> {
        let wanted = parse::distinctive_words(&entry.search_title);
        for (attempt, query) in parse::query_variants(&entry.search_title).iter().enumerate() {
            let results = self.search(query).await?;
            let Some(best) = best_match(entry, &results) else { continue };
            if attempt == 0 || wanted.is_empty() {
                return Ok(Some(best.clone()));
            }
            let has = |m: &Media| {
                let words: Vec<String> = m.all_titles().flat_map(parse::words).collect();
                wanted.iter().any(|w| words.contains(w))
            };
            // The top pick may be off; any result carrying a distinctive word will do.
            if has(best) {
                return Ok(Some(best.clone()));
            }
            if let Some(m) = results.iter().find(|m| has(m)) {
                return Ok(Some(m.clone()));
            }
        }
        Ok(None)
    }

    /// The user picked the right AniList entry by hand ("Fix match").
    pub async fn apply_match(&self, db: &Mutex<Db>, entry_key: &str, anilist_id: i64) -> Result<Media> {
        let mut media = self.by_id(anilist_id).await?;
        self.cache_images(&mut media).await;
        {
            let db = db.lock().expect("db lock");
            db.save_media(&media)?;
            db.set_match(entry_key, Some(media.id), true)?;
        }
        self.store_episode_titles(db, &media).await;
        Ok(media)
    }

    /// Add a show you have not downloaded to "my list".
    pub async fn add_to_list(&self, db: &Mutex<Db>, anilist_id: i64) -> Result<Media> {
        let mut media = self.by_id(anilist_id).await?;
        self.cache_images(&mut media).await;
        {
            let db = db.lock().expect("db lock");
            db.save_media(&media)?;
            db.add_to_list(media.id)?;
        }
        // Best effort: if this fails it shows as its own tile until the next info fetch.
        let _ = self.link_series(db, &[media.id]).await;
        Ok(media)
    }

    /// Best effort: episode titles make the list nicer but are not required.
    async fn store_episode_titles(&self, db: &Mutex<Db>, media: &Media) {
        let Some(mal) = media.id_mal else { return };
        if media.format.as_deref() == Some("MOVIE") {
            return;
        }
        if db.lock().expect("db lock").has_episode_titles(media.id).unwrap_or(false) {
            return;
        }
        if let Ok(titles) = self.episode_titles(mal).await {
            if !titles.is_empty() {
                let _ = db.lock().expect("db lock").save_episode_titles(media.id, &titles);
            }
        }
    }
}

/// Pick the AniList result that best fits a local entry.
pub fn best_match<'a>(entry: &Entry, results: &'a [Media]) -> Option<&'a Media> {
    let want = normalize(&entry.search_title);
    results
        .iter()
        .enumerate()
        .map(|(rank, m)| {
            let mut score = 100 - 8 * rank as i32;
            score += match (entry.kind, m.format.as_deref().unwrap_or("")) {
                (_, "MUSIC") => -80,
                (Kind::Movie, "MOVIE") => 40,
                (Kind::Movie, _) | (_, "MOVIE") => -30,
                (Kind::Series, "TV" | "TV_SHORT" | "ONA") => 20,
                (Kind::Special, "OVA" | "SPECIAL" | "ONA") => 20,
                _ => 0,
            };
            if let (Some(y), Some(my)) = (entry.year, m.season_year) {
                score += match y.abs_diff(my) {
                    0 => 25,
                    1 => 5,
                    _ => -15,
                };
            }
            if m.all_titles().any(|t| normalize(t) == want) {
                score += 50;
            }
            (score, m)
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m)
}

/// The request failed because we couldn't reach the server (no internet), not because
/// it answered with an error.
pub fn is_offline(e: &anyhow::Error) -> bool {
    e.downcast_ref::<reqwest::Error>()
        .is_some_and(|e| e.is_connect() || e.is_timeout())
}

/// Download to a temporary name first, so a cut-off download never looks finished.
async fn save_url(http: &reqwest::Client, url: &str, path: &Path) -> Result<()> {
    let bytes = http.get(url).send().await?.error_for_status()?.bytes().await?;
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn header_num(resp: &reqwest::Response, name: &str) -> Option<i64> {
    resp.headers().get(name)?.to_str().ok()?.trim().parse().ok()
}

/// AniList descriptions contain a little HTML; keep plain text with line breaks.
fn clean_description(s: &str) -> String {
    let s = s.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut text = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&nbsp;", " ")
        .replace('\r', "");
    let mut out = String::with_capacity(text.len());
    let mut newlines = 0;
    for c in text.trim().chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 2 {
                out.push(c);
            }
        } else {
            newlines = 0;
            out.push(c);
        }
    }
    out
}

// ---- wire formats --------------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMedia {
    id: i64,
    id_mal: Option<i64>,
    title: RawTitle,
    synonyms: Option<Vec<String>>,
    format: Option<String>,
    status: Option<String>,
    episodes: Option<u32>,
    duration: Option<u32>,
    season_year: Option<u32>,
    start_date: Option<RawDate>,
    description: Option<String>,
    genres: Option<Vec<String>>,
    average_score: Option<u32>,
    cover_image: Option<RawCover>,
    banner_image: Option<String>,
}

#[derive(Deserialize)]
struct RawTitle {
    romaji: Option<String>,
    english: Option<String>,
}

#[derive(Deserialize)]
struct RawDate {
    year: Option<u32>,
    month: Option<u32>,
    day: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCover {
    extra_large: Option<String>,
    large: Option<String>,
    color: Option<String>,
}

impl From<RawMedia> for Media {
    fn from(r: RawMedia) -> Self {
        let start_date = r.start_date.and_then(|d| {
            Some(d.year? * 10000 + d.month.unwrap_or(1) * 100 + d.day.unwrap_or(1))
        });
        let cover = r.cover_image;
        Media {
            id: r.id,
            id_mal: r.id_mal,
            title: r
                .title
                .english
                .clone()
                .or_else(|| r.title.romaji.clone())
                .unwrap_or_default(),
            title_romaji: r.title.romaji,
            title_english: r.title.english,
            synonyms: r.synonyms.unwrap_or_default(),
            format: r.format,
            status: r.status,
            episodes: r.episodes,
            duration: r.duration,
            season_year: r.season_year.or(start_date.map(|d| d / 10000)),
            start_date,
            description: r.description.as_deref().map(clean_description),
            genres: r.genres.unwrap_or_default(),
            score: r.average_score,
            cover_url: cover.as_ref().and_then(|c| c.extra_large.clone().or_else(|| c.large.clone())),
            color: cover.and_then(|c| c.color),
            banner_url: r.banner_image,
            cover_path: None,
            banner_path: None,
        }
    }
}

#[derive(Deserialize)]
struct JikanEpisodes {
    data: Vec<JikanEpisode>,
    pagination: JikanPagination,
}

#[derive(Deserialize)]
struct JikanEpisode {
    mal_id: u32,
    title: Option<String>,
}

#[derive(Deserialize)]
struct JikanPagination {
    has_next_page: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn description_is_plain_text() {
        let d = clean_description("Line one<br><br><br>Line <i>two</i> &amp; more<br>\n(Source: X)");
        assert_eq!(d, "Line one\n\nLine two & more\n\n(Source: X)");
    }
}

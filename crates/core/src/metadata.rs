//! Online lookups, done once and stored locally so the app works offline:
//! * AniList (GraphQL, no API key): cover, banner, description, episode count, genres, MAL id.
//! * Jikan (unofficial MyAnimeList API, no key): per-episode titles, with Kitsu as a fallback.

use crate::db::Db;
use crate::mal::{self, MalEntry};
use crate::model::{Entry, Franchise, Kind, Media, path_key, split_link_key, split_part_key};
use crate::parse::{self, normalize};
use anyhow::{Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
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

    /// Several AniList entries by id.
    pub async fn by_ids(&self, ids: &[i64]) -> Result<Vec<Media>> {
        let q = format!(
            "query ($ids: [Int]) {{ Page(perPage: 50) {{ media(id_in: $ids, type: ANIME) {{ {MEDIA_FIELDS} }} }} }}"
        );
        let mut out = Vec::new();
        for chunk in ids.chunks(50) {
            let data = self.anilist(&q, json!({ "ids": chunk })).await?;
            let raw: Vec<RawMedia> = serde_json::from_value(data["Page"]["media"].clone())?;
            out.extend(raw.into_iter().map(Media::from));
        }
        Ok(out)
    }

    /// The TV entry that continues `id` ("Season 3" → "Season 3 Part 2"), if any.
    async fn next_part(&self, id: i64) -> Result<Option<Media>> {
        let q = format!(
            "query ($id: Int) {{ Media(id: $id, type: ANIME) {{ relations {{ edges {{ relationType node {{ type {MEDIA_FIELDS} }} }} }} }} }}"
        );
        let data = self.anilist(&q, json!({ "id": id })).await?;
        let mut sequels: Vec<Media> = Vec::new();
        for e in data["Media"]["relations"]["edges"].as_array().into_iter().flatten() {
            let node = &e["node"];
            if e["relationType"] == "SEQUEL"
                && node["type"] == "ANIME"
                && matches!(node["format"].as_str(), Some("TV" | "TV_SHORT" | "ONA"))
            {
                let raw: RawMedia = serde_json::from_value(node.clone())?;
                sequels.push(raw.into());
            }
        }
        Ok(sequels.into_iter().min_by_key(|m| m.start_date.unwrap_or(u32::MAX)))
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
    ///
    /// Seasons and movies are searched by name. Specials are matched after them, among the
    /// OVAs and specials AniList links to the rest of their show, file by file, since one
    /// folder often holds several ("OADs": the OVA, No Regrets, Lost Girls). A season with
    /// more files than its AniList entry has episodes continues into the sequel AniList
    /// splits off ("Season 3" → "Season 3 Part 2").
    pub async fn fetch_missing(
        &self,
        db: &Mutex<Db>,
        franchises: &[Franchise],
        force: bool,
        mut on_step: impl FnMut(usize, usize, &Entry, Option<&Media>) + Send,
    ) -> Result<FetchReport> {
        let matches = db.lock().expect("db lock").matches()?;
        let mut todo: Vec<(&Franchise, &Entry)> = franchises
            .iter()
            .flat_map(|f| f.entries.iter().map(move |e| (f, e)))
            .filter(|(_, e)| match matches.get(&e.key) {
                None => true,
                Some(m) => force && !m.locked,
            })
            .collect();
        todo.sort_by_key(|(_, e)| e.kind == Kind::Special);

        let mut report = FetchReport::default();
        let mut specials: HashMap<String, Vec<Media>> = HashMap::new();
        for (i, (franchise, entry)) in todo.iter().enumerate() {
            match self.match_entry(db, franchise, entry, &mut specials).await {
                Ok(Some((media, placed))) => {
                    self.save_match(db, entry, &media, &placed).await?;
                    report.matched += 1;
                    on_step(i + 1, todo.len(), entry, Some(&media));
                }
                Ok(None) => {
                    db.lock().expect("db lock").set_match(&entry.key, None, false)?;
                    report.unmatched.push(entry.title.clone());
                    on_step(i + 1, todo.len(), entry, None);
                }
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

        // Seasons matched earlier that run past the end of their AniList entry.
        if !report.offline {
            let (matches, media, placed) = {
                let db = db.lock().expect("db lock");
                (db.matches()?, db.media_all()?, db.episode_matches()?)
            };
            let split: HashSet<&str> = placed.values().map(|p| p.entry_key.as_str()).collect();
            for entry in franchises.iter().flat_map(|f| f.entries.iter()) {
                let Some(m) = matches.get(&entry.key).filter(|m| !m.locked) else { continue };
                let Some(main) = m.anilist_id.and_then(|id| media.get(&id)) else { continue };
                if entry.kind != Kind::Series || split.contains(entry.key.as_str()) || !runs_past(entry, main) {
                    continue;
                }
                match self.later_parts(entry, main).await {
                    Ok(parts) if !parts.is_empty() => self.save_match(db, entry, main, &parts).await?,
                    Ok(_) => {}
                    Err(e) if is_offline(&e) => {
                        report.offline = true;
                        break;
                    }
                    Err(e) => report.errors.push(format!("{}: {e:#}", entry.title)),
                }
            }
        }

        // Series matched earlier but still without episode titles (the title sources
        // were down, or had none yet): try again.
        if !report.offline {
            let (matches, media, placed, links) = {
                let db = db.lock().expect("db lock");
                (db.matches()?, db.media_all()?, db.episode_matches()?, db.links()?)
            };
            let ids = franchises
                .iter()
                .flat_map(|f| f.entries.iter())
                .filter_map(|e| matches.get(&e.key).and_then(|m| m.anilist_id))
                .chain(placed.values().map(|p| p.anilist_id))
                .chain(links.iter().map(|l| l.anilist_id));
            let mut seen = HashSet::new();
            for id in ids {
                let Some(m) = media.get(&id) else { continue };
                if seen.insert(id) && matches!(m.format.as_deref(), Some("TV" | "TV_SHORT" | "ONA" | "OVA" | "SPECIAL")) {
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

    /// The AniList entry for an entry, and the files of it that belong to other entries
    /// (path, AniList entry, episode number there).
    async fn match_entry(
        &self,
        db: &Mutex<Db>,
        franchise: &Franchise,
        entry: &Entry,
        specials: &mut HashMap<String, Vec<Media>>,
    ) -> Result<Option<(Media, Vec<(Media, Vec<(PathBuf, f32)>)>)>> {
        if entry.kind == Kind::Special {
            if !specials.contains_key(&franchise.key) {
                let matches = db.lock().expect("db lock").matches()?;
                let siblings: Vec<i64> = franchise
                    .entries
                    .iter()
                    .filter(|e| e.key != entry.key)
                    .filter_map(|e| matches.get(&e.key)?.anilist_id)
                    .collect();
                let found = if siblings.is_empty() { Vec::new() } else { self.series_specials(db, &siblings).await? };
                specials.insert(franchise.key.clone(), found);
            }
            let candidates = &specials[&franchise.key];
            let picks = assign_specials(entry, candidates);
            if let Some((first, _)) = picks.iter().flatten().next() {
                let main = candidates[*first].clone();
                // A lone movie-like file simply is that special.
                if entry.episodes.iter().all(|e| e.number.is_none()) {
                    return Ok(Some((main, Vec::new())));
                }
                let mut parts: Vec<(Media, Vec<(PathBuf, f32)>)> = Vec::new();
                for (ep, pick) in entry.episodes.iter().zip(&picks) {
                    let Some((c, n)) = pick else { continue };
                    let m = &candidates[*c];
                    match parts.iter_mut().find(|(p, _)| p.id == m.id) {
                        Some((_, files)) => files.push((ep.path.clone(), *n)),
                        None => parts.push((m.clone(), vec![(ep.path.clone(), *n)])),
                    }
                }
                return Ok(Some((main, parts)));
            }
        }
        let Some(main) = self.find(entry).await? else { return Ok(None) };
        let parts = if entry.kind == Kind::Series && runs_past(entry, &main) {
            self.later_parts(entry, &main).await?
        } else {
            Vec::new()
        };
        Ok(Some((main, parts)))
    }

    /// Store a match: the entry's AniList entry, plus where its other files belong.
    async fn save_match(
        &self,
        db: &Mutex<Db>,
        entry: &Entry,
        main: &Media,
        parts: &[(Media, Vec<(PathBuf, f32)>)],
    ) -> Result<()> {
        let mut all: Vec<Media> = std::iter::once(main.clone()).chain(parts.iter().map(|(m, _)| m.clone())).collect();
        for m in &mut all {
            if m.cover_path.is_none() {
                self.cache_images(m).await;
            }
        }
        {
            let db = db.lock().expect("db lock");
            for m in &all {
                db.save_media(m)?;
            }
            db.set_match(&entry.key, Some(main.id), false)?;
            if !db.has_locked_episode_matches(&entry.key)? {
                let files: Vec<(String, i64, Option<f32>)> = parts
                    .iter()
                    .flat_map(|(m, files)| files.iter().map(move |(p, n)| (path_key(p), m.id, Some(*n))))
                    .collect();
                db.set_episode_matches(&entry.key, &files)?;
            }
        }
        for m in &all {
            self.store_episode_titles(db, m).await;
        }
        Ok(())
    }

    /// The OVAs, specials and ONAs of the series `siblings` belong to, oldest first.
    async fn series_specials(&self, db: &Mutex<Db>, siblings: &[i64]) -> Result<Vec<Media>> {
        self.link_series(db, siblings).await?;
        let (links, cached) = {
            let db = db.lock().expect("db lock");
            (db.series_links()?, db.media_all()?)
        };
        let mut seen: HashSet<i64> = siblings.iter().copied().collect();
        let mut queue: VecDeque<i64> = siblings.iter().copied().collect();
        while let Some(id) = queue.pop_front() {
            for l in links.get(&id).into_iter().flatten() {
                if seen.insert(*l) {
                    queue.push_back(*l);
                }
            }
        }
        let missing: Vec<i64> = seen.iter().copied().filter(|id| !cached.contains_key(id)).collect();
        let mut all: Vec<Media> = seen.iter().filter_map(|id| cached.get(id).cloned()).collect();
        if !missing.is_empty() {
            all.extend(self.by_ids(&missing).await?);
        }
        all.retain(|m| matches!(m.format.as_deref(), Some("OVA" | "SPECIAL" | "ONA" | "TV_SHORT")));
        all.sort_by_key(|m| (m.start_date.unwrap_or(u32::MAX), m.id));
        Ok(all)
    }

    /// For a season with more files than its AniList entry has episodes: the files of
    /// each sequel part AniList splits off, numbered from 1 within it.
    async fn later_parts(&self, entry: &Entry, main: &Media) -> Result<Vec<(Media, Vec<(PathBuf, f32)>)>> {
        let mut out = Vec::new();
        let Some(mut end) = main.episodes.map(|n| n as f32) else { return Ok(out) };
        let last = entry.episodes.iter().filter_map(|e| e.number).fold(0.0, f32::max);
        let mut current = main.id;
        for _ in 0..8 {
            if last <= end {
                break;
            }
            let Some(next) = self.next_part(current).await? else { break };
            let start = end;
            let stop = next.episodes.map_or(f32::MAX, |n| start + n as f32);
            let files: Vec<(PathBuf, f32)> = entry
                .episodes
                .iter()
                .filter_map(|e| {
                    let n = e.number?;
                    (n > start && n <= stop).then(|| (e.path.clone(), n - start))
                })
                .collect();
            current = next.id;
            end = stop;
            if !files.is_empty() {
                out.push((next, files));
            }
        }
        Ok(out)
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

    /// The user picked the right AniList entry by hand ("Fix match"). On a part of a folder
    /// (see [`part_key`]) only that part's files move; on linked files (see [`link_key`])
    /// the links move.
    pub async fn apply_match(&self, db: &Mutex<Db>, entry_key: &str, anilist_id: i64) -> Result<Media> {
        let mut media = self.by_id(anilist_id).await?;
        self.cache_images(&mut media).await;
        {
            let db = db.lock().expect("db lock");
            db.save_media(&media)?;
            match (split_part_key(entry_key), split_link_key(entry_key)) {
                (Some((key, from)), _) => db.move_episode_matches(key, from, Some(media.id))?,
                (None, Some(from)) => db.move_links(from, Some(media.id))?,
                (None, None) => db.set_match(entry_key, Some(media.id), true)?,
            }
        }
        self.store_episode_titles(db, &media).await;
        Ok(media)
    }

    /// An AniList entry's info: the saved copy, or fetched (and saved) when there is none.
    pub async fn media(&self, db: &Mutex<Db>, anilist_id: i64) -> Result<Media> {
        if let Some(m) = db.lock().expect("db lock").media(anilist_id)? {
            return Ok(m);
        }
        let mut media = self.by_id(anilist_id).await?;
        self.cache_images(&mut media).await;
        db.lock().expect("db lock").save_media(&media)?;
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
    let want_season = entry.season.filter(|s| *s > 0 && entry.kind == Kind::Series);
    let want_part = parse::part_in(&entry.title).unwrap_or(1);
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
                (Kind::Series, "OVA" | "SPECIAL") => -30,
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
            // "Season 1" must not pick "Season 2", nor "Season 3" pick "Season 3 Part 2".
            let names = [m.title_romaji.as_deref(), m.title_english.as_deref()];
            if let Some(want) = want_season {
                let says = names.iter().flatten().filter_map(|t| parse::season_in(t)).max();
                score += match says {
                    Some(s) if s == want => 30,
                    Some(_) => -60,
                    None if want == 1 => 10,
                    None if m.synonyms.iter().any(|t| parse::season_in(t) == Some(want)) => 20,
                    None => 0,
                };
            }
            let part = names.iter().flatten().filter_map(|t| parse::part_in(t)).max().unwrap_or(1);
            if part != want_part {
                score -= 40;
            }
            (score, m)
        })
        .max_by_key(|(score, _)| *score)
        .map(|(_, m)| m)
}

/// A season whose files run past the end of the AniList entry it matched.
fn runs_past(entry: &Entry, m: &Media) -> bool {
    let Some(count) = m.episodes else { return false };
    let numbers = entry.episodes.iter().filter_map(|e| e.number);
    let first = numbers.clone().fold(f32::MAX, f32::min);
    let last = numbers.fold(0.0, f32::max);
    matches!(m.format.as_deref(), Some("TV" | "TV_SHORT" | "ONA")) && first <= 1.0 && last > count as f32
}

/// Which special each file of a specials entry is: the candidate whose titles share the
/// most words with the file's title ("No Regrets Part 1" → "Attack on Titan: No Regrets"),
/// and its episode number there. A file no title fits ("Distress") goes with a neighbour
/// whose special still has episodes left. `None`: no idea.
pub fn assign_specials(entry: &Entry, candidates: &[Media]) -> Vec<Option<(usize, f32)>> {
    let known: Vec<HashSet<String>> =
        candidates.iter().map(|m| m.all_titles().flat_map(parse::special_words).collect()).collect();
    let mut picks: Vec<Option<usize>> = entry
        .episodes
        .iter()
        .map(|ep| {
            let words = parse::special_words(ep.title.as_deref().unwrap_or(&entry.title));
            let score = |c: usize| -> i32 {
                words
                    .iter()
                    .filter(|w| known[c].contains(*w))
                    .map(|w| if w.chars().all(|c| c.is_ascii_digit()) { 1 } else { 2 })
                    .sum()
            };
            // Highest score; on a tie the older special.
            (0..candidates.len())
                .map(|c| (score(c), std::cmp::Reverse(c)))
                .max()
                .filter(|(s, _)| *s >= 2)
                .map(|(_, c)| c.0)
        })
        .collect();
    for k in 0..picks.len() {
        if picks[k].is_some() {
            continue;
        }
        let before = picks[..k].iter().rev().find_map(|p| *p);
        let after = picks[k + 1..].iter().find_map(|p| *p);
        for c in [before, after].into_iter().flatten() {
            let used = picks.iter().filter(|p| **p == Some(c)).count() as u32;
            if candidates[c].episodes.is_some_and(|n| used < n) {
                picks[k] = Some(c);
                break;
            }
        }
    }
    let mut counts = vec![0.0f32; candidates.len()];
    picks
        .into_iter()
        .map(|p| {
            p.map(|c| {
                counts[c] += 1.0;
                (c, counts[c])
            })
        })
        .collect()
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
    fn media(id: i64, romaji: &str, english: &str, synonyms: &[&str], format: &str, episodes: u32) -> Media {
        Media {
            id,
            title: english.into(),
            title_romaji: Some(romaji.into()),
            title_english: Some(english.into()),
            synonyms: synonyms.iter().map(|s| s.to_string()).collect(),
            format: Some(format.into()),
            episodes: Some(episodes),
            ..Default::default()
        }
    }

    fn entry(title: &str, search: &str, kind: Kind, season: Option<u32>, eps: &[&str]) -> Entry {
        Entry {
            key: title.into(),
            title: title.into(),
            search_title: search.into(),
            kind,
            season,
            year: None,
            audio: crate::model::Audio::Unknown,
            path: PathBuf::from("D:/x"),
            episodes: eps
                .iter()
                .enumerate()
                .map(|(i, t)| crate::model::Episode {
                    number: Some(i as f32 + 1.0),
                    title: Some(t.to_string()),
                    path: PathBuf::from(format!("D:/x/{i}.mkv")),
                })
                .collect(),
            extras: vec![],
            media_id: None,
        }
    }

    #[test]
    fn picks_the_right_season_and_part() {
        let tv = media(16498, "Shingeki no Kyojin", "Attack on Titan", &["AoT"], "TV", 25);
        let s2 = media(20958, "Shingeki no Kyojin Season 2", "Attack on Titan Season 2", &[], "TV", 12);
        let s3 = media(99147, "Shingeki no Kyojin Season 3", "Attack on Titan Season 3", &[], "TV", 12);
        let s3p2 = media(104578, "Shingeki no Kyojin Season 3 Part 2", "Attack on Titan Season 3 Part 2", &[], "TV", 10);
        let fin = media(110277, "Shingeki no Kyojin: The Final Season", "Attack on Titan Final Season", &["Attack on Titan Season 4"], "TV", 16);
        let chapters = media(146984, "Shingeki no Kyojin: The Final Season - Kanketsu-hen Zenpen", "Attack on Titan Final Season THE FINAL CHAPTERS Special 1", &[], "SPECIAL", 1);

        let s1 = entry("Shingeki no Kyojin Season 1", "Shingeki no Kyojin", Kind::Series, Some(1), &[]);
        assert_eq!(best_match(&s1, &[s2.clone(), s3.clone(), tv.clone()]).unwrap().id, 16498);
        let third = entry("Shingeki no Kyojin Season 3", "Shingeki no Kyojin Season 3", Kind::Series, Some(3), &[]);
        assert_eq!(best_match(&third, &[s3p2.clone(), s3.clone()]).unwrap().id, 99147);
        let four = entry("The Final Season - Season 4", "Shingeki no Kyojin The Final Season", Kind::Series, Some(4), &[]);
        assert_eq!(best_match(&four, &[chapters, fin]).unwrap().id, 110277);
    }

    #[test]
    fn oads_are_sorted_into_their_ovas() {
        let candidates = [
            media(18397, "Shingeki no Kyojin OVA", "Attack on Titan OVA", &["Attack on Titan: Ilse's Journal", "Attack on Titan: A Sudden Visitor"], "OVA", 3),
            media(20811, "Shingeki no Kyojin: Kuinaki Sentaku", "Attack on Titan: No Regrets", &[], "OVA", 2),
            media(99634, "Shingeki no Kyojin: Lost Girls", "Attack on Titan: Lost Girls", &["Episode 16.5A: Wall Sina. Goodbye"], "OVA", 3),
        ];
        let oads = entry("Shingeki no Kyojin OADs", "Shingeki no Kyojin", Kind::Special, None, &[
            "Ilse's Notebook Memoirs of a Scout Regiment Member",
            "The Sudden Visitor The Torturous Curse of Youth",
            "Distress",
            "No Regrets Part 1",
            "No Regrets Part 2",
            "Lost Girls Wall Sina, Goodbye Part 1",
            "Lost Girls Wall Sina, Goodbye Part 2",
            "Lost Girls Lost in the Cruel World",
        ]);
        let picks: Vec<(usize, f32)> = assign_specials(&oads, &candidates).into_iter().map(Option::unwrap).collect();
        assert_eq!(picks, vec![(0, 1.0), (0, 2.0), (0, 3.0), (1, 1.0), (1, 2.0), (2, 1.0), (2, 2.0), (2, 3.0)]);

        let strong = [media(21339, "Charlotte: Tsuyoi Monotachi", "Charlotte: Strong People", &["Charlotte Special"], "OVA", 1)];
        let charlotte = entry("Charlotte Specials", "Charlotte", Kind::Special, Some(0), &["The Strong Ones"]);
        assert_eq!(assign_specials(&charlotte, &strong), vec![Some((0, 1.0))]);
    }
}

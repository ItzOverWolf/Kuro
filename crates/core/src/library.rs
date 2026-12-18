//! Joins what is on disk ([`scan`](crate::scan)) with what is in the database
//! (progress, metadata, my list) into the view model the UI renders.

use crate::db::{Db, Progress};
use crate::model::*;
use anyhow::Result;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    pub franchises: Vec<FranchiseView>,
    pub continue_watching: Vec<ContinueItem>,
    /// Shows on "my list" that have no files on disk.
    pub list: Vec<ListItemView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FranchiseView {
    pub key: String,
    pub title: String,
    pub path: String,
    pub entries: Vec<EntryView>,
    pub cover_path: Option<String>,
    pub cover_url: Option<String>,
    pub banner_path: Option<String>,
    pub banner_url: Option<String>,
    pub color: Option<String>,
    pub year: Option<u32>,
    pub episode_count: usize,
    pub watched_count: usize,
    pub last_watched_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    pub key: String,
    pub title: String,
    pub kind: Kind,
    pub season: Option<u32>,
    pub audio: Audio,
    pub path: String,
    pub media: Option<Media>,
    /// We already asked AniList about this entry (matched or not).
    pub match_checked: bool,
    /// The match was picked by hand.
    pub match_locked: bool,
    pub episodes: Vec<EpisodeView>,
    pub extras: Vec<EpisodeView>,
    pub watched_count: usize,
    pub last_watched_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeView {
    pub number: Option<f32>,
    pub title: Option<String>,
    pub path: String,
    pub file_name: String,
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinueItem {
    pub franchise_key: String,
    pub entry_key: String,
    pub path: String,
    pub entry_title: String,
    pub episode_number: Option<f32>,
    pub episode_title: Option<String>,
    pub position: f64,
    pub duration: f64,
    pub last_watched_at: i64,
    /// true: resume a half-watched episode; false: start the next one.
    pub resume: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListItemView {
    pub media: Media,
    pub status: String,
    pub added_at: i64,
}

pub fn build(franchises: &[Franchise], db: &Db) -> Result<LibraryView> {
    let progress = db.progress_all()?;
    let matches = db.matches()?;
    let media = db.media_all()?;
    let titles = db.episode_titles()?;

    let mut views = Vec::with_capacity(franchises.len());
    let mut on_disk: HashSet<i64> = HashSet::new();

    for f in franchises {
        let mut entries: Vec<EntryView> = f
            .entries
            .iter()
            .map(|e| {
                let m = matches.get(&e.key);
                let media = m.and_then(|m| m.anilist_id).and_then(|id| media.get(&id)).cloned();
                if let Some(m) = &media {
                    on_disk.insert(m.id);
                }
                let ep_titles = media.as_ref().and_then(|m| titles.get(&m.id));
                let to_view = |ep: &Episode| {
                    let key = path_key(&ep.path);
                    let title = ep.title.clone().or_else(|| {
                        let n = ep.number?;
                        (n.fract() == 0.0).then(|| ep_titles?.get(&(n as u32)).cloned()).flatten()
                    });
                    EpisodeView {
                        number: ep.number,
                        title,
                        file_name: ep
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        progress: progress.get(&key).cloned(),
                        path: key,
                    }
                };
                let episodes: Vec<EpisodeView> = e.episodes.iter().map(to_view).collect();
                let extras: Vec<EpisodeView> = e.extras.iter().map(to_view).collect();
                let watched_count = episodes
                    .iter()
                    .filter(|ep| ep.progress.as_ref().is_some_and(|p| p.watched))
                    .count();
                let last_watched_at = episodes
                    .iter()
                    .chain(extras.iter())
                    .filter_map(|ep| ep.progress.as_ref()?.last_watched_at)
                    .max();
                EntryView {
                    key: e.key.clone(),
                    title: e.title.clone(),
                    kind: e.kind,
                    season: e.season,
                    audio: e.audio,
                    path: path_key(&e.path),
                    media,
                    match_checked: m.is_some(),
                    match_locked: m.is_some_and(|m| m.locked),
                    episodes,
                    extras,
                    watched_count,
                    last_watched_at,
                }
            })
            .collect();

        // Series first, then movies, then specials; each in release order.
        // AniList's format wins over our guess from the folder name (an "OVA" folder of
        // numbered files is still a special).
        entries.sort_by_cached_key(|e| {
            let format = e.media.as_ref().and_then(|m| m.format.as_deref());
            let rank = match (format, e.kind) {
                (Some("TV" | "TV_SHORT" | "ONA"), _) => 0,
                (Some("MOVIE"), _) => 1,
                (Some(_), _) => 2,
                (None, Kind::Series) => 0,
                (None, Kind::Movie) => 1,
                (None, Kind::Special) => 2,
            };
            (
                rank,
                e.media.as_ref().and_then(|m| m.start_date).unwrap_or(u32::MAX),
                e.season.unwrap_or(u32::MAX),
                e.title.to_lowercase(),
            )
        });

        let with_cover = entries.iter().find_map(|e| e.media.as_ref().filter(|m| m.cover_url.is_some()));
        let with_banner = entries.iter().find_map(|e| e.media.as_ref().filter(|m| m.banner_url.is_some()));

        views.push(FranchiseView {
            key: f.key.clone(),
            title: f.title.clone(),
            path: path_key(&f.path),
            cover_path: with_cover.and_then(|m| m.cover_path.clone()),
            cover_url: with_cover.and_then(|m| m.cover_url.clone()),
            banner_path: with_banner.and_then(|m| m.banner_path.clone()),
            banner_url: with_banner.and_then(|m| m.banner_url.clone()),
            color: with_cover.and_then(|m| m.color.clone()),
            year: entries
                .iter()
                .find_map(|e| e.media.as_ref().and_then(|m| m.season_year)),
            episode_count: entries.iter().map(|e| e.episodes.len()).sum(),
            watched_count: entries.iter().map(|e| e.watched_count).sum(),
            last_watched_at: entries.iter().filter_map(|e| e.last_watched_at).max(),
            entries,
        });
    }

    let mut continue_watching: Vec<ContinueItem> = views.iter().filter_map(next_up).collect();
    continue_watching.sort_by_key(|c| std::cmp::Reverse(c.last_watched_at));
    continue_watching.truncate(12);

    let list = db
        .list()?
        .into_iter()
        .filter(|row| !on_disk.contains(&row.anilist_id))
        .filter_map(|row| {
            Some(ListItemView {
                media: media.get(&row.anilist_id)?.clone(),
                status: row.status,
                added_at: row.added_at,
            })
        })
        .collect();

    Ok(LibraryView {
        franchises: views,
        continue_watching,
        list,
    })
}

/// What to play next in a franchise: the half-watched episode you last touched,
/// or the episode after the one you finished.
fn next_up(f: &FranchiseView) -> Option<ContinueItem> {
    let (ei, xi, p) = f
        .entries
        .iter()
        .enumerate()
        .flat_map(|(ei, e)| {
            e.episodes
                .iter()
                .enumerate()
                .filter_map(move |(xi, ep)| Some((ei, xi, ep.progress.as_ref()?)))
        })
        .filter(|(_, _, p)| p.last_watched_at.is_some())
        .max_by_key(|(_, _, p)| p.last_watched_at)?;
    let last_at = p.last_watched_at.unwrap_or_default();

    let item = |ei: usize, xi: usize, resume: bool| {
        let e = &f.entries[ei];
        let ep = &e.episodes[xi];
        let (position, duration) = ep.progress.as_ref().map_or((0.0, 0.0), |p| (p.position, p.duration));
        ContinueItem {
            franchise_key: f.key.clone(),
            entry_key: e.key.clone(),
            path: ep.path.clone(),
            entry_title: e.media.as_ref().map_or_else(|| e.title.clone(), |m| m.title.clone()),
            episode_number: ep.number,
            episode_title: ep.title.clone(),
            position,
            duration,
            last_watched_at: last_at,
            resume,
        }
    };

    if !p.watched {
        return Some(item(ei, xi, true));
    }
    let unwatched = |ep: &EpisodeView| !ep.progress.as_ref().is_some_and(|p| p.watched);
    // Next episode in the same entry…
    if let Some(next) = f.entries[ei].episodes.iter().skip(xi + 1).position(unwatched) {
        return Some(item(ei, xi + 1 + next, false));
    }
    // …or the first unwatched episode of the next series entry.
    for (nei, e) in f.entries.iter().enumerate().skip(ei + 1) {
        if e.kind != Kind::Series {
            continue;
        }
        if let Some(nxi) = e.episodes.iter().position(unwatched) {
            return Some(item(nei, nxi, false));
        }
    }
    None
}

/// Lookup helper for the app: find an entry by key across all franchises.
pub fn find_entry<'a>(franchises: &'a [Franchise], key: &str) -> Option<&'a Entry> {
    franchises.iter().flat_map(|f| f.entries.iter()).find(|e| e.key == key)
}

/// Every entry, for bulk metadata fetching.
pub fn all_entries(franchises: &[Franchise]) -> Vec<Entry> {
    franchises.iter().flat_map(|f| f.entries.iter().cloned()).collect()
}

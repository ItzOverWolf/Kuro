//! Joins what is on disk ([`scan`](crate::scan)) with what is in the database
//! (progress, metadata, my list) into the view model the UI renders.

use crate::db::{Db, EpisodeMatch, Progress};
use crate::links::{self, LINKED};
use crate::model::*;
use crate::parse::normalize;
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    /// One tile each. Shows on "my list" that aren't downloaded join the tile of their
    /// series, or share a tile with the rest of their series that is on the list.
    pub franchises: Vec<FranchiseView>,
    pub continue_watching: Vec<ContinueItem>,
    /// Shows on my list not yet linked to their series (fetching info links them).
    pub unlinked_list: usize,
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
    /// Nothing of it is downloaded: every entry is a show on my list.
    pub list_only: bool,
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
    /// A show on my list, not downloaded (no episodes).
    pub on_list: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpisodeView {
    pub number: Option<f32>,
    pub title: Option<String>,
    pub path: String,
    pub file_name: String,
    pub progress: Option<Progress>,
    /// The folder or file you linked that brought this file in ("Link folder" / "Link file").
    pub link: Option<String>,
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

/// Moves files that belong to another AniList entry than the rest of their folder into
/// entries of their own (see [`part_key`]), numbered as AniList numbers them.
pub fn resolve(franchises: &[Franchise], placed: &HashMap<String, EpisodeMatch>) -> Vec<Franchise> {
    if placed.is_empty() {
        return franchises.to_vec();
    }
    franchises
        .iter()
        .map(|f| {
            let mut entries = Vec::with_capacity(f.entries.len());
            for e in &f.entries {
                let mut rest = Entry { episodes: Vec::new(), ..e.clone() };
                let mut parts: Vec<Entry> = Vec::new();
                for ep in &e.episodes {
                    let Some(m) = placed.get(&path_key(&ep.path)).filter(|m| m.entry_key == e.key) else {
                        rest.episodes.push(ep.clone());
                        continue;
                    };
                    let i = match parts.iter().position(|p| p.media_id == Some(m.anilist_id)) {
                        Some(i) => i,
                        None => {
                            parts.push(Entry {
                                key: part_key(&e.key, m.anilist_id),
                                media_id: Some(m.anilist_id),
                                episodes: Vec::new(),
                                extras: Vec::new(),
                                ..e.clone()
                            });
                            parts.len() - 1
                        }
                    };
                    parts[i].episodes.push(Episode { number: m.number.or(ep.number), ..ep.clone() });
                }
                if rest.episodes.is_empty() {
                    // Every file moved: the folder's extras go with its first part.
                    if let Some(first) = parts.first_mut() {
                        first.extras = std::mem::take(&mut rest.extras);
                    }
                } else {
                    entries.push(rest);
                }
                for p in &mut parts {
                    p.episodes.sort_by(|a, b| a.number.unwrap_or(f32::MAX).total_cmp(&b.number.unwrap_or(f32::MAX)));
                }
                entries.extend(parts);
            }
            Franchise { entries, ..f.clone() }
        })
        .collect()
}

/// What the scan found with your fixes applied: files moved to the AniList entry they
/// belong to ([`resolve`]), and the folders and files you linked by hand ([`links`]).
pub struct Arranged {
    pub franchises: Vec<Franchise>,
    /// Linked file → the folder or file you linked that brought it in.
    pub linked: HashMap<String, String>,
}

pub fn arrange(scanned: &[Franchise], db: &Db) -> Result<Arranged> {
    let media = db.media_all()?;
    let found = links::gather(&db.links()?, &media);
    let linked = found
        .iter()
        .flat_map(|l| l.episodes.iter().chain(&l.extras).map(|e| (path_key(&e.path), l.link.clone())))
        .collect();
    let franchises = resolve(&links::strip(scanned, &found), &db.episode_matches()?);
    let franchises = links::attach(franchises, found, &db.matches()?, &media);
    Ok(Arranged { franchises, linked })
}

/// The scan without the files you linked elsewhere: what info is looked up for.
pub fn unlinked(scanned: &[Franchise], db: &Db) -> Result<Vec<Franchise>> {
    let found = links::gather(&db.links()?, &db.media_all()?);
    Ok(links::strip(scanned, &found))
}

/// A title in the language picked in Settings, like the UI's `mediaTitle`.
fn title_in(m: &Media, lang: &str) -> String {
    let t = if lang == "romaji" { m.title_romaji.as_deref() } else { m.title_english.as_deref() };
    t.filter(|t| !t.is_empty()).unwrap_or(&m.title).to_string()
}

pub fn build(scanned: &[Franchise], db: &Db) -> Result<LibraryView> {
    let Arranged { franchises, linked } = arrange(scanned, db)?;
    let lang = db.settings()?.title_language;
    let progress = db.progress_all()?;
    let matches = db.matches()?;
    let media = db.media_all()?;
    let titles = db.episode_titles()?;
    let links = db.series_links()?;

    let mut tiles: Vec<Tile> = Vec::with_capacity(franchises.len());
    let mut on_disk: HashSet<i64> = HashSet::new();
    // Linked seasons that no scanned season took in; they join their series' tile below.
    let mut linked_only: Vec<EntryView> = Vec::new();

    for f in &franchises {
        let entries: Vec<EntryView> = f
            .entries
            .iter()
            .map(|e| {
                let m = matches.get(&e.key);
                let media = e
                    .media_id
                    .or_else(|| m.and_then(|m| m.anilist_id))
                    .and_then(|id| media.get(&id))
                    .cloned();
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
                        link: linked.get(&key).cloned(),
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
                    match_checked: m.is_some() || e.media_id.is_some(),
                    match_locked: m.is_some_and(|m| m.locked),
                    episodes,
                    extras,
                    watched_count,
                    last_watched_at,
                    on_list: false,
                }
            })
            .collect();
        if f.key == LINKED {
            linked_only = entries;
            continue;
        }
        tiles.push(Tile {
            key: f.key.clone(),
            title: f.title.clone(),
            path: path_key(&f.path),
            entries,
            list_only: false,
        });
    }

    // Which tile each series lives in: the first downloaded show with a title of it.
    let mut series = Series::new(&links);
    let mut tile_of: HashMap<i64, usize> = HashMap::new();
    for (i, t) in tiles.iter().enumerate() {
        for m in t.entries.iter().filter_map(|e| e.media.as_ref()) {
            tile_of.entry(series.root(m.id)).or_insert(i);
        }
    }

    // Linked seasons join their series' tile too, or get one of their own.
    for e in linked_only {
        let Some(m) = e.media.clone() else { continue };
        let root = series.root(m.id);
        let i = *tile_of.entry(root).or_insert_with(|| {
            tiles.push(Tile {
                key: link_key(root),
                title: title_in(&m, &lang),
                path: e.path.clone(),
                entries: Vec::new(),
                list_only: false,
            });
            tiles.len() - 1
        });
        tiles[i].entries.push(e);
    }

    // Shows on my list that aren't downloaded join that tile, or share one per series.
    let mut unlinked_list = 0;
    for row in db.list()? {
        if on_disk.contains(&row.anilist_id) {
            continue;
        }
        let Some(m) = media.get(&row.anilist_id) else { continue };
        if !links.contains_key(&m.id) {
            unlinked_list += 1;
        }
        let root = series.root(m.id);
        let i = *tile_of.entry(root).or_insert_with(|| {
            tiles.push(Tile {
                key: format!("list:{root}"),
                title: String::new(),
                path: String::new(),
                entries: Vec::new(),
                list_only: true,
            });
            tiles.len() - 1
        });
        tiles[i].entries.push(list_entry(m, &lang));
    }

    let views: Vec<FranchiseView> = tiles.into_iter().map(|t| franchise_view(t, &lang)).collect();

    let mut continue_watching: Vec<ContinueItem> = views.iter().filter_map(next_up).collect();
    continue_watching.sort_by_key(|c| std::cmp::Reverse(c.last_watched_at));
    continue_watching.truncate(12);

    Ok(LibraryView {
        franchises: views,
        continue_watching,
        unlinked_list,
    })
}

/// A tile before its summary (cover, counts) is worked out.
struct Tile {
    key: String,
    title: String,
    path: String,
    entries: Vec<EntryView>,
    list_only: bool,
}

fn franchise_view(t: Tile, lang: &str) -> FranchiseView {
    let mut entries = t.entries;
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
    // A tile of list shows is named after its first season. A folder named after the show
    // ("Shingeki no Kyojin") shows the show's title in the language picked in Settings
    // ("Attack on Titan"); other folder names ("Rascal Does Not Dream Series") stay.
    let title = if t.list_only {
        entries.first().map(|e| e.title.clone()).unwrap_or_default()
    } else {
        let folder = normalize(&t.title);
        entries
            .iter()
            .filter_map(|e| e.media.as_ref())
            .find(|m| m.all_titles().any(|x| normalize(x) == folder))
            .map_or(t.title, |m| title_in(m, lang))
    };

    FranchiseView {
        key: t.key,
        title,
        path: t.path,
        cover_path: with_cover.and_then(|m| m.cover_path.clone()),
        cover_url: with_cover.and_then(|m| m.cover_url.clone()),
        banner_path: with_banner.and_then(|m| m.banner_path.clone()),
        banner_url: with_banner.and_then(|m| m.banner_url.clone()),
        color: with_cover.and_then(|m| m.color.clone()),
        year: entries.iter().find_map(|e| e.media.as_ref().and_then(|m| m.season_year)),
        episode_count: entries.iter().map(|e| e.episodes.len()).sum(),
        watched_count: entries.iter().map(|e| e.watched_count).sum(),
        last_watched_at: entries.iter().filter_map(|e| e.last_watched_at).max(),
        list_only: t.list_only,
        entries,
    }
}

/// A show on my list, shown as an entry with no episodes.
fn list_entry(m: &Media, lang: &str) -> EntryView {
    EntryView {
        key: format!("list:{}", m.id),
        title: title_in(m, lang),
        kind: Kind::from_format(m.format.as_deref()),
        season: None,
        audio: Audio::Unknown,
        path: String::new(),
        media: Some(m.clone()),
        match_checked: true,
        match_locked: true,
        episodes: Vec::new(),
        extras: Vec::new(),
        watched_count: 0,
        last_watched_at: None,
        on_list: true,
    }
}

/// Sorts AniList ids into series using the stored links. A series is named by its
/// lowest id, so the name doesn't depend on which title was looked up first.
struct Series {
    parent: HashMap<i64, i64>,
}

impl Series {
    fn new(links: &HashMap<i64, Vec<i64>>) -> Self {
        let mut s = Self { parent: HashMap::new() };
        for (&a, linked) in links {
            for &b in linked {
                s.join(a, b);
            }
        }
        s
    }

    fn root(&mut self, id: i64) -> i64 {
        let mut r = id;
        while let Some(&p) = self.parent.get(&r) {
            if p == r {
                break;
            }
            r = p;
        }
        // Point everything on the way straight at the root, for next time.
        let mut cur = id;
        while cur != r {
            let next = self.parent.insert(cur, r).unwrap_or(r);
            cur = next;
        }
        r
    }

    fn join(&mut self, a: i64, b: i64) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra != rb {
            self.parent.insert(ra.max(rb), ra.min(rb));
        }
    }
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


#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn media(id: i64, title: &str, format: &str, start: u32) -> Media {
        Media {
            id,
            title: title.into(),
            format: Some(format.into()),
            start_date: Some(start),
            ..Default::default()
        }
    }

    #[test]
    fn list_shows_group_by_series() {
        let db = Db::open_in_memory().unwrap();
        for m in [
            media(1, "Titan", "TV", 20130407),
            media(2, "Titan S2", "TV", 20170401),
            media(3, "Titan S3", "TV", 20180723),
            media(10, "Loner", "TV", 20150101),
            media(20, "Rascal", "TV", 20181004),
            media(21, "Rascal Movie", "MOVIE", 20190615),
        ] {
            db.save_media(&m).unwrap();
        }
        // Season 2 isn't on the list, but both neighbours link to it.
        db.save_series_links(1, &[2]).unwrap();
        db.save_series_links(3, &[2]).unwrap();
        db.save_series_links(21, &[20]).unwrap();
        for id in [3, 1, 10, 21] {
            db.add_to_list(id).unwrap();
        }
        db.set_match("rascal-s1", Some(20), false).unwrap();
        let on_disk = Franchise {
            key: "rascal".into(),
            title: "Rascal Does Not Dream Series".into(),
            path: PathBuf::from("D:/Anime/Rascal"),
            entries: vec![Entry {
                key: "rascal-s1".into(),
                title: "Rascal".into(),
                search_title: "Rascal".into(),
                kind: Kind::Series,
                season: Some(1),
                year: None,
                audio: Audio::Sub,
                path: PathBuf::from("D:/Anime/Rascal/S1"),
                episodes: vec![Episode { number: Some(1.0), title: None, path: PathBuf::from("D:/Anime/Rascal/S1/01.mkv") }],
                extras: vec![],
                media_id: None,
            }],
        };

        let lib = build(&[on_disk], &db).unwrap();
        let tiles: Vec<(&str, bool, Vec<&str>)> = lib
            .franchises
            .iter()
            .map(|f| (f.key.as_str(), f.list_only, f.entries.iter().map(|e| e.title.as_str()).collect()))
            .collect();
        assert_eq!(
            tiles,
            vec![
                ("rascal", false, vec!["Rascal", "Rascal Movie"]),
                ("list:1", true, vec!["Titan", "Titan S3"]),
                ("list:10", true, vec!["Loner"]),
            ]
        );
        assert_eq!(lib.franchises[1].title, "Titan");
        assert!(lib.franchises[0].entries[1].on_list);
        // Loner was never looked up.
        assert_eq!(lib.unlinked_list, 1);
    }
}

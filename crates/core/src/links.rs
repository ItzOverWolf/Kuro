//! Folders and files you link to a season or an episode by hand ("Link folder…" and
//! "Link file…" on the show page): for downloads the scan sorted wrong, and for ones
//! that live outside your library folders.
//!
//! A linked folder is read again on every scan, so episodes still downloading into it
//! show up as they finish. Its episode numbers come from the file names:
//! * when the folder mixes seasons (`S01E..` and `S02E..`, or `Season 1` and `Season 2`
//!   sub-folders), only the files of the linked season are taken;
//! * numbering carried on from earlier seasons (`26`–`37` in a 12-episode season) is
//!   counted from 1;
//! * files with no number at all are taken in name order;
//! * creditless OP/ED, menus and, in a TV season, specials are kept as extras.

use crate::db::{LinkRow, Match};
use crate::model::*;
use crate::parse::{self, Parsed};
use crate::scan;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Key of the franchise holding linked seasons that no scanned season took in. The
/// library puts each into the tile of its series.
pub const LINKED: &str = "link:";

/// The files one link brings in.
#[derive(Debug, Clone)]
pub struct Linked {
    pub anilist_id: i64,
    /// The folder or file you linked.
    pub link: String,
    /// The folder they are in.
    pub path: PathBuf,
    pub audio: Audio,
    pub episodes: Vec<Episode>,
    pub extras: Vec<Episode>,
}

/// What [`detect`] makes of a folder's videos for one AniList entry.
#[derive(Debug, Clone, Default)]
pub struct Detected {
    pub episodes: Vec<Episode>,
    pub extras: Vec<Episode>,
    pub audio: Audio,
}

/// Read every link (oldest first): what linked folders hold now, and linked files that
/// still exist. A file linked on its own wins over a linked folder it sits in, and a
/// folder linked later wins over an earlier one for files they share.
pub fn gather(rows: &[LinkRow], media: &HashMap<i64, Media>) -> Vec<Linked> {
    let files: HashSet<String> = rows.iter().filter(|r| !r.folder).map(|r| same(&r.path)).collect();
    let mut taken: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for row in rows.iter().rev() {
        let path = PathBuf::from(&row.path);
        if row.folder {
            let videos: Vec<PathBuf> = scan::all_videos(&path)
                .into_iter()
                .filter(|f| {
                    let k = same(&path_key(f));
                    !files.contains(&k) && !taken.contains(&k)
                })
                .collect();
            let mut found = detect(&videos, media.get(&row.anilist_id));
            if found.episodes.is_empty() && found.extras.is_empty() {
                continue;
            }
            taken.extend(found.episodes.iter().chain(&found.extras).map(|e| same(&path_key(&e.path))));
            if found.audio == Audio::Unknown {
                found.audio = parse::parse_name(&file_name(&path), false).audio;
            }
            out.push(Linked {
                anilist_id: row.anilist_id,
                link: row.path.clone(),
                path,
                audio: found.audio,
                episodes: found.episodes,
                extras: found.extras,
            });
        } else if path.is_file() {
            let p = parse::parse_name(&stem(&path), true);
            out.push(Linked {
                anilist_id: row.anilist_id,
                link: row.path.clone(),
                path: path.parent().map(Path::to_path_buf).unwrap_or_default(),
                audio: p.audio,
                episodes: vec![Episode { number: row.number.or(p.episode), title: p.episode_title, path }],
                extras: Vec::new(),
            });
        }
    }
    out.reverse();
    out
}

/// Sort a folder's videos into the episodes and extras of AniList entry `media`. Files
/// of other seasons are left out (see the module notes).
pub fn detect(files: &[PathBuf], media: Option<&Media>) -> Detected {
    let tv = media.is_some_and(|m| Kind::from_format(m.format.as_deref()) == Kind::Series);
    let parsed: Vec<(&PathBuf, Parsed, Option<u32>)> = files
        .iter()
        .map(|f| {
            let p = parse::parse_name(&stem(f), true);
            // `Season 2\Episode 01.mkv`: the season is in the folder name.
            let season = p
                .season
                .or_else(|| f.parent().and_then(|d| parse::parse_name(&file_name(d), false).season));
            (f, p, season)
        })
        .collect();

    // Which season the entry is ("Season 3 Part 2" → 3, nothing said → 1), and whether
    // the folder holds others too.
    let want = media.filter(|_| tv).map(season_of);
    let seasons: HashSet<Option<u32>> = parsed.iter().filter(|(_, p, _)| !p.extra).map(|(_, _, s)| *s).collect();
    let only = want.filter(|w| seasons.len() > 1 && seasons.contains(&Some(*w)));

    let mut out = Detected::default();
    let mut numbered = Vec::new();
    let mut loose = Vec::new();
    let mut audio: HashMap<Audio, usize> = HashMap::new();
    for (f, p, season) in &parsed {
        if only.is_some_and(|w| *season != Some(w)) {
            continue;
        }
        let ep = Episode { number: p.episode, title: p.episode_title.clone(), path: (*f).clone() };
        if p.extra || (tv && p.kind == Some(Kind::Special)) {
            out.extras.push(Episode { number: None, ..ep });
            continue;
        }
        if p.audio != Audio::Unknown {
            *audio.entry(p.audio).or_default() += 1;
        }
        if ep.number.is_some() { numbered.push(ep) } else { loose.push(ep) }
    }

    if numbered.is_empty() {
        // No numbers at all: the files in name order.
        loose.sort_by_cached_key(|e| file_name(&e.path).to_lowercase());
        for (i, ep) in loose.into_iter().enumerate() {
            numbered.push(Episode { number: Some(i as f32 + 1.0), ..ep });
        }
    } else {
        out.extras.extend(loose);
        // Numbering carried on from the seasons before: 26–37 in a 12-episode season.
        if let Some(total) = media.and_then(|m| m.episodes).map(|n| n as f32) {
            let first = numbered.iter().filter_map(|e| e.number).fold(f32::MAX, f32::min).floor();
            let last = numbered.iter().filter_map(|e| e.number).fold(0.0, f32::max);
            if first > 1.0 && last > total && last - first < total {
                for ep in &mut numbered {
                    ep.number = ep.number.map(|n| n - (first - 1.0));
                }
            }
        }
    }
    numbered.sort_by(|a, b| {
        a.number
            .unwrap_or(f32::MAX)
            .total_cmp(&b.number.unwrap_or(f32::MAX))
            .then_with(|| a.path.cmp(&b.path))
    });
    out.episodes = numbered;
    out.audio = audio.into_iter().max_by_key(|(_, n)| *n).map_or(Audio::Unknown, |(a, _)| a);
    out
}

/// The season an AniList entry is, by its titles: "Season 3 Part 2" → 3. The synonyms
/// count when the titles don't say ("The Final Season" → "Season 4"); else season 1.
fn season_of(m: &Media) -> u32 {
    [m.title_romaji.as_deref(), m.title_english.as_deref()]
        .into_iter()
        .flatten()
        .filter_map(parse::season_in)
        .max()
        .or_else(|| m.synonyms.iter().filter_map(|t| parse::season_in(t)).max())
        .unwrap_or(1)
}

/// The scan without the linked files, which show where you linked them instead. A
/// season left with no episodes is dropped, and so is a show left with no seasons.
pub fn strip(franchises: &[Franchise], linked: &[Linked]) -> Vec<Franchise> {
    let paths: HashSet<String> = linked
        .iter()
        .flat_map(|l| l.episodes.iter().chain(&l.extras))
        .map(|e| same(&path_key(&e.path)))
        .collect();
    if paths.is_empty() {
        return franchises.to_vec();
    }
    let keep = |e: &&Episode| !paths.contains(&same(&path_key(&e.path)));
    franchises
        .iter()
        .filter_map(|f| {
            let entries: Vec<Entry> = f
                .entries
                .iter()
                .filter_map(|e| {
                    let episodes: Vec<Episode> = e.episodes.iter().filter(keep).cloned().collect();
                    (!episodes.is_empty()).then(|| Entry {
                        episodes,
                        extras: e.extras.iter().filter(keep).cloned().collect(),
                        ..e.clone()
                    })
                })
                .collect();
            (!entries.is_empty()).then(|| Franchise { entries, ..f.clone() })
        })
        .collect()
}

/// Put linked files where they belong: with the season already matched to their AniList
/// entry (a linked file replaces the one numbered the same, which becomes an extra), or
/// in a season of their own in the [`LINKED`] franchise. A sub copy and a dub copy stay
/// apart, as two copies of the season.
pub fn attach(
    mut franchises: Vec<Franchise>,
    linked: Vec<Linked>,
    matches: &HashMap<String, Match>,
    media: &HashMap<i64, Media>,
) -> Vec<Franchise> {
    let mut own: Vec<Entry> = Vec::new();
    for l in linked {
        let id = l.anilist_id;
        let fits = |e: &Entry| {
            e.media_id.or_else(|| matches.get(&e.key).and_then(|m| m.anilist_id)) == Some(id)
                && (e.audio == l.audio || e.audio == Audio::Unknown || l.audio == Audio::Unknown)
        };
        let entry = match franchises.iter_mut().flat_map(|f| f.entries.iter_mut()).find(|e| fits(e)) {
            Some(e) => e,
            None => match own.iter().position(|e| e.media_id == Some(id)) {
                Some(i) => &mut own[i],
                None => {
                    own.push(own_entry(&l, media.get(&id)));
                    own.last_mut().expect("just pushed")
                }
            },
        };
        for ep in l.episodes {
            if ep.number.is_some() {
                while let Some(i) = entry.episodes.iter().position(|x| x.number == ep.number) {
                    let old = entry.episodes.remove(i);
                    entry.extras.push(Episode { number: None, ..old });
                }
            }
            entry.episodes.push(ep);
        }
        entry.extras.extend(l.extras);
        entry.episodes.sort_by(|a, b| {
            a.number
                .unwrap_or(f32::MAX)
                .total_cmp(&b.number.unwrap_or(f32::MAX))
                .then_with(|| a.path.cmp(&b.path))
        });
    }
    if !own.is_empty() {
        franchises.push(Franchise { key: LINKED.into(), title: String::new(), path: PathBuf::new(), entries: own });
    }
    franchises
}

/// A season made of linked files only.
fn own_entry(l: &Linked, m: Option<&Media>) -> Entry {
    let title = m.map_or_else(|| file_name(&l.path), |m| m.title.clone());
    Entry {
        key: link_key(l.anilist_id),
        search_title: title.clone(),
        title,
        kind: Kind::from_format(m.and_then(|m| m.format.as_deref())),
        season: None,
        year: None,
        audio: l.audio,
        path: l.path.clone(),
        episodes: Vec::new(),
        extras: Vec::new(),
        media_id: Some(l.anilist_id),
    }
}

/// Paths compared the way Windows does: `D:\Anime` and `d:/anime` are the same folder.
fn same(path: &str) -> String {
    path.replace('/', "\\").to_lowercase()
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(id: i64, title: &str, format: &str, episodes: u32) -> Media {
        Media {
            id,
            title: title.into(),
            title_romaji: Some(title.into()),
            format: Some(format.into()),
            episodes: Some(episodes),
            ..Default::default()
        }
    }

    fn files(dir: &str, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| Path::new(dir).join(n)).collect()
    }

    fn numbers(d: &Detected) -> Vec<(f32, String)> {
        d.episodes.iter().map(|e| (e.number.unwrap_or(-1.0), file_name(&e.path))).collect()
    }

    #[test]
    fn numbering_carried_on_from_earlier_seasons_starts_at_one() {
        let s2 = media(2, "Show Season 2", "TV", 12);
        let names: Vec<String> = (26..=37).map(|n| format!("[Group] Show - {n} [1080p].mkv")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let d = detect(&files("D:/dl/Show S2", &names), Some(&s2));
        assert_eq!(d.episodes.len(), 12);
        assert_eq!(d.episodes[0].number, Some(1.0));
        assert_eq!(d.episodes[11].number, Some(12.0));
    }

    #[test]
    fn a_folder_of_several_seasons_gives_only_the_linked_one() {
        let s2 = media(2, "Show Season 2", "TV", 2);
        let mut all = files("D:/dl/Show/Season 1", &["Show - 01.mkv", "Show - 02.mkv"]);
        all.extend(files("D:/dl/Show/Season 2", &["Show - 01.mkv", "Show - 02.mkv", "Show - NCOP.mkv"]));
        let d = detect(&all, Some(&s2));
        assert_eq!(
            d.episodes.iter().map(|e| path_key(&e.path).replace('\\', "/")).collect::<Vec<_>>(),
            vec!["D:/dl/Show/Season 2/Show - 01.mkv", "D:/dl/Show/Season 2/Show - 02.mkv"]
        );
        assert_eq!(d.extras.len(), 1);

        // SxxEyy names in one folder work the same way.
        let s1 = media(1, "Show", "TV", 2);
        let d = detect(&files("D:/dl/Show", &["Show S01E01.mkv", "Show S01E02.mkv", "Show S02E01.mkv"]), Some(&s1));
        assert_eq!(numbers(&d), vec![(1.0, "Show S01E01.mkv".into()), (2.0, "Show S01E02.mkv".into())]);
    }

    #[test]
    fn unnumbered_files_go_in_name_order_and_specials_are_extras() {
        let ova = media(3, "Show OVA", "OVA", 2);
        let d = detect(&files("D:/dl/OVA", &["Show - The Lost Girl.mkv", "Show - A Visitor.mkv"]), Some(&ova));
        assert_eq!(
            numbers(&d),
            vec![(1.0, "Show - A Visitor.mkv".into()), (2.0, "Show - The Lost Girl.mkv".into())]
        );

        let tv = media(1, "Show", "TV", 2);
        let d = detect(&files("D:/dl/S1", &["Show - 01.mkv", "Show - 02.mkv", "Show S01P01 - Recap.mkv"]), Some(&tv));
        assert_eq!(d.episodes.len(), 2);
        assert_eq!(d.extras.len(), 1);
    }

    #[test]
    fn linked_files_join_their_season_or_make_one() {
        let s1 = media(1, "Show", "TV", 3);
        let s2 = media(2, "Show Season 2", "TV", 2);
        let all: HashMap<i64, Media> = [(1, s1), (2, s2)].into();
        let scanned = vec![Franchise {
            key: "D:/Anime/Show".into(),
            title: "Show".into(),
            path: "D:/Anime/Show".into(),
            entries: vec![Entry {
                key: "D:/Anime/Show".into(),
                title: "Show".into(),
                search_title: "Show".into(),
                kind: Kind::Series,
                season: None,
                year: None,
                audio: Audio::Unknown,
                path: "D:/Anime/Show".into(),
                episodes: files("D:/Anime/Show", &["Show - 01.mkv", "Show - 02 (bad).mkv", "Show - 07.mkv"])
                    .into_iter()
                    .zip([1.0, 2.0, 7.0])
                    .map(|(path, n)| Episode { number: Some(n), title: None, path })
                    .collect(),
                extras: Vec::new(),
                media_id: None,
            }],
        }];
        let matches: HashMap<String, Match> =
            [("D:/Anime/Show".to_string(), Match { anilist_id: Some(1), locked: false })].into();
        let ep = |path: &str, n: f32| Episode { number: Some(n), title: None, path: path.into() };
        let linked = vec![
            // Episode 2, fixed by hand; and "07", which is season 2's first episode.
            Linked {
                anilist_id: 1,
                link: "D:/dl/Show - 02.mkv".into(),
                path: "D:/dl".into(),
                audio: Audio::Unknown,
                episodes: vec![ep("D:/dl/Show - 02.mkv", 2.0)],
                extras: Vec::new(),
            },
            Linked {
                anilist_id: 2,
                link: "D:/Anime/Show/Show - 07.mkv".into(),
                path: "D:/Anime/Show".into(),
                audio: Audio::Unknown,
                episodes: vec![ep("D:/Anime/Show/Show - 07.mkv", 1.0)],
                extras: Vec::new(),
            },
        ];

        let out = attach(strip(&scanned, &linked), linked, &matches, &all);
        let show = &out[0].entries[0];
        let names = |eps: &[Episode]| eps.iter().map(|e| file_name(&e.path)).collect::<Vec<_>>();
        assert_eq!(names(&show.episodes), vec!["Show - 01.mkv", "Show - 02.mkv"]);
        assert_eq!(names(&show.extras), vec!["Show - 02 (bad).mkv"]);
        assert_eq!(out[1].key, LINKED);
        assert_eq!(out[1].entries[0].key, link_key(2));
        assert_eq!(out[1].entries[0].media_id, Some(2));
        assert_eq!(names(&out[1].entries[0].episodes), vec!["Show - 07.mkv"]);
    }
}

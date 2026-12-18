//! Turns folders on disk into franchises → entries (seasons/movies/specials) → episodes.
//!
//! Rules, in short:
//! * In a *library* folder, every sub-folder or loose video is one franchise (one tile).
//! * Inside a franchise, any folder holding numbered videos becomes one entry
//!   (split per season if it mixes `S01E..` and `S02E..`).
//! * Videos without an episode number become their own entry (movies, OVAs, OADs).
//! * Creditless OP/ED, menus and previews are kept as extras, not episodes.
//! * Audio (sub/dub/dual) is taken from file names first, then the folder, then the parent.

use crate::model::*;
use crate::parse::{self, Parsed};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 6;

pub fn scan(folders: &[LibraryFolder]) -> Vec<Franchise> {
    let mut out = Vec::new();
    for folder in folders {
        match folder.kind {
            FolderKind::Show => out.extend(scan_franchise(&folder.path)),
            FolderKind::Library => {
                let (files, dirs) = list_dir(&folder.path);
                for path in dirs.iter().chain(files.iter()) {
                    out.extend(scan_franchise(path));
                }
            }
        }
    }
    out.sort_by_cached_key(|f| f.title.to_lowercase());
    out
}

/// Scan one franchise: a folder (with seasons inside) or a single loose video.
pub fn scan_franchise(path: &Path) -> Option<Franchise> {
    if path.is_file() {
        let parsed = parse::parse_name(&stem(path), true);
        let entry = single_file_entry(path, &parsed, Audio::Unknown, None);
        return Some(Franchise {
            key: path_key(path),
            title: entry.title.clone(),
            path: path.to_path_buf(),
            entries: vec![entry],
        });
    }

    let parsed = parse::parse_name(&file_name(path), false);
    let ctx = Context {
        franchise_title: parsed.title.clone(),
        audio: parsed.audio,
    };
    let mut entries = Vec::new();
    collect(path, &ctx, 0, &mut entries);
    if entries.is_empty() {
        return None;
    }
    Some(Franchise {
        key: path_key(path),
        title: parsed.title,
        path: path.to_path_buf(),
        entries,
    })
}

struct Context {
    franchise_title: String,
    audio: Audio,
}

fn collect(dir: &Path, ctx: &Context, depth: usize, out: &mut Vec<Entry>) {
    if depth > MAX_DEPTH {
        return;
    }
    let (files, dirs) = list_dir(dir);
    let folder = parse::parse_name(&file_name(dir), false);
    let folder_audio = if folder.audio != Audio::Unknown { folder.audio } else { ctx.audio };

    let mut folder_title = folder.title.clone();
    if depth == 0 || parse::is_generic_folder(&folder_title) {
        folder_title = if depth == 0 || folder_title.is_empty() {
            ctx.franchise_title.clone()
        } else {
            format!("{} {}", ctx.franchise_title, folder_title)
        };
    }

    let parsed: Vec<(PathBuf, Parsed)> = files
        .into_iter()
        .map(|f| {
            let p = parse::parse_name(&stem(&f), true);
            (f, p)
        })
        .collect();

    let numbered: Vec<&(PathBuf, Parsed)> =
        parsed.iter().filter(|(_, p)| p.episode.is_some() && !p.extra).collect();

    if numbered.is_empty() {
        // Movies / OVAs / OADs: every video is its own entry. Extras stay extras.
        for (path, p) in parsed.iter().filter(|(_, p)| !p.extra) {
            out.push(single_file_entry(path, p, folder_audio, folder.kind));
        }
    } else {
        // Group numbered files by season (most folders hold exactly one).
        let mut by_season: BTreeMap<Option<u32>, Vec<&(PathBuf, Parsed)>> = BTreeMap::new();
        for item in &numbered {
            by_season.entry(item.1.season.or(folder.season)).or_default().push(item);
        }
        let split = by_season.len() > 1;
        let extras: Vec<Episode> = parsed
            .iter()
            .filter(|(_, p)| p.extra || p.episode.is_none())
            .map(|(path, p)| episode(path, p))
            .collect();

        for (i, (season, items)) in by_season.into_iter().enumerate() {
            let mut episodes: Vec<Episode> = items.iter().map(|(path, p)| episode(path, p)).collect();
            episodes.sort_by(|a, b| {
                a.number
                    .unwrap_or(f32::MAX)
                    .total_cmp(&b.number.unwrap_or(f32::MAX))
                    .then_with(|| a.path.cmp(&b.path))
            });
            let title = match (split, season) {
                (true, Some(s)) => format!("{folder_title} Season {s}"),
                _ => folder_title.clone(),
            };
            let kind = match folder.kind {
                Some(Kind::Special) => Kind::Special,
                _ => Kind::Series,
            };
            let audio = majority_audio(items.iter().map(|(_, p)| p.audio)).unwrap_or(folder_audio);
            let year = folder.year.or_else(|| items.iter().find_map(|(_, p)| p.year));
            let key = match (split, season) {
                (true, Some(s)) => format!("{}#s{s}", path_key(dir)),
                _ => path_key(dir),
            };
            out.push(Entry {
                key,
                search_title: parse::search_title(&title, kind),
                title,
                kind,
                season,
                year,
                audio,
                path: dir.to_path_buf(),
                episodes,
                extras: if i == 0 { extras.clone() } else { Vec::new() },
            });
        }
    }

    let child_ctx = Context {
        franchise_title: ctx.franchise_title.clone(),
        audio: folder_audio,
    };
    for sub in dirs {
        if parse::is_extras_folder(&file_name(&sub)) {
            // `NC`, `Extras`, `Menus`…: bonus videos of the season in this folder.
            if let Some(entry) = out.iter_mut().rev().find(|e| e.path == dir) {
                entry.extras.extend(all_videos(&sub).iter().map(|f| {
                    let p = parse::parse_name(&stem(f), true);
                    Episode {
                        number: None,
                        title: Some(p.episode_title.unwrap_or(p.title)),
                        path: f.clone(),
                    }
                }));
            }
            continue;
        }
        collect(&sub, &child_ctx, depth + 1, out);
    }
}

/// Every video below a folder (for extras folders, which may nest).
fn all_videos(dir: &Path) -> Vec<PathBuf> {
    let (mut files, dirs) = list_dir(dir);
    for d in dirs {
        files.extend(all_videos(&d));
    }
    files
}

fn single_file_entry(path: &Path, p: &Parsed, inherited: Audio, folder_kind: Option<Kind>) -> Entry {
    let kind = p.kind.or(folder_kind).unwrap_or(Kind::Movie);
    let title = match &p.episode_title {
        Some(t) if p.episode.is_some() => format!("{} - {t}", p.title),
        _ => p.title.clone(),
    };
    Entry {
        key: path_key(path),
        search_title: parse::search_title(&title, kind),
        title,
        kind,
        season: p.season,
        year: p.year,
        audio: if p.audio != Audio::Unknown { p.audio } else { inherited },
        path: path.to_path_buf(),
        episodes: vec![Episode {
            number: None,
            title: None,
            path: path.to_path_buf(),
        }],
        extras: Vec::new(),
    }
}

fn episode(path: &Path, p: &Parsed) -> Episode {
    Episode {
        number: p.episode,
        title: p.episode_title.clone(),
        path: path.to_path_buf(),
    }
}

fn majority_audio(it: impl Iterator<Item = Audio>) -> Option<Audio> {
    let mut counts: HashMap<Audio, usize> = HashMap::new();
    for a in it.filter(|a| *a != Audio::Unknown) {
        *counts.entry(a).or_default() += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(a, _)| a)
}

/// Video files and visible sub-folders, sorted by name.
fn list_dir(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let Ok(read) = fs::read_dir(dir) else {
        return (files, dirs);
    };
    for entry in read.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('$') || name == "System Volume Information" {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_dir() => dirs.push(path),
            Ok(_) if is_video(&path) => files.push(path),
            _ => {}
        }
    }
    files.sort_by_cached_key(|p| file_name(p).to_lowercase());
    dirs.sort_by_cached_key(|p| file_name(p).to_lowercase());
    (files, dirs)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

//! Tauri commands: the bridge between the Svelte UI and `kuro-core`.

use crate::player::{SavedWindow, Session};
use kuro_core::library::{self, LibraryView};
use kuro_core::links;
use kuro_core::mal::{self, MalList};
use kuro_core::metadata::{self, FetchReport, Metadata};
use kuro_core::mpv;
use kuro_core::{Db, Franchise, Media, Settings};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

pub struct AppState {
    pub db: Mutex<Db>,
    pub meta: Metadata,
    pub data_dir: PathBuf,
    /// The mpv helper script (PiP, Sub/Dub toggle), written to the data folder at startup.
    pub script: PathBuf,
    /// Last scan of the library folders.
    pub scan: Mutex<Vec<Franchise>>,
    pub player: Mutex<Option<Session>>,
    /// Set while the window is shrunk to picture-in-picture.
    pub pip: Mutex<Option<SavedWindow>>,
    pub fetching: AtomicBool,
}

pub type CmdResult<T> = Result<T, String>;

pub fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

impl AppState {
    pub fn settings(&self) -> CmdResult<Settings> {
        self.db.lock().map_err(err)?.settings().map_err(err)
    }

    fn rescan(&self) -> CmdResult<Vec<Franchise>> {
        let settings = self.settings()?;
        let franchises = kuro_core::scan::scan(&settings.folders);
        *self.scan.lock().map_err(err)? = franchises.clone();
        Ok(franchises)
    }

    pub fn scanned(&self) -> CmdResult<Vec<Franchise>> {
        let cached = self.scan.lock().map_err(err)?.clone();
        if cached.is_empty() { self.rescan() } else { Ok(cached) }
    }
}

pub fn find_mpv(settings: &Settings) -> Option<PathBuf> {
    let exe_dir: Vec<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .into_iter()
        .collect();
    mpv::find_mpv(settings.mpv_path.as_deref(), &exe_dir)
}

// ---- library ----------------------------------------------------------------

/// Scan the folders (off the main thread) and join with progress + metadata.
#[tauri::command]
pub async fn get_library(app: AppHandle) -> CmdResult<LibraryView> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let franchises = state.rescan()?;
        let db = state.db.lock().map_err(err)?;
        library::build(&franchises, &db).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
pub fn set_watched(state: State<'_, AppState>, paths: Vec<String>, watched: bool) -> CmdResult<()> {
    let db = state.db.lock().map_err(err)?;
    for p in &paths {
        db.set_watched(p, watched).map_err(err)?;
    }
    Ok(())
}

/// Open Explorer with the file or folder selected.
#[tauri::command]
pub fn reveal(path: String) -> CmdResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer")
            .raw_arg(format!("/select,\"{path}\""))
            .spawn()
            .map_err(err)?;
    }
    #[cfg(not(windows))]
    {
        let p = PathBuf::from(&path);
        let dir = if p.is_dir() { p } else { p.parent().map(Path::to_path_buf).unwrap_or(p) };
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(opener).arg(dir).spawn().map_err(err)?;
    }
    Ok(())
}

// ---- settings ---------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    #[serde(flatten)]
    settings: Settings,
    mpv_found: Option<String>,
    data_dir: String,
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> CmdResult<SettingsView> {
    let settings = state.settings()?;
    Ok(SettingsView {
        mpv_found: find_mpv(&settings).map(|p| p.display().to_string()),
        data_dir: state.data_dir.display().to_string(),
        settings,
    })
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    state.db.lock().map_err(err)?.save_settings(&settings).map_err(err)?;
    state.scan.lock().map_err(err)?.clear();
    Ok(())
}

// ---- metadata ---------------------------------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FetchProgress {
    done: usize,
    total: usize,
    title: String,
    matched: Option<String>,
}

/// Look up every entry not matched yet (or every auto-matched one with `force`).
/// Emits `metadata-progress` after each entry.
#[tauri::command]
pub async fn fetch_metadata(app: AppHandle, force: bool) -> CmdResult<FetchReport> {
    let state = app.state::<AppState>();
    if state.fetching.swap(true, Ordering::SeqCst) {
        return Err("Already fetching info".into());
    }
    struct Reset<'a>(&'a AtomicBool);
    impl Drop for Reset<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _reset = Reset(&state.fetching);

    let scanned = state.scanned()?;
    let franchises = {
        let db = state.db.lock().map_err(err)?;
        library::unlinked(&scanned, &db).map_err(err)?
    };
    let emitter = app.clone();
    let report = state
        .meta
        .fetch_missing(&state.db, &franchises, force, move |done, total, entry, media| {
            let _ = emitter.emit(
                "metadata-progress",
                FetchProgress {
                    done,
                    total,
                    title: entry.title.clone(),
                    matched: media.map(|m| m.title.clone()),
                },
            );
        })
        .await
        .map_err(err)?;
    Ok(report)
}

#[tauri::command]
pub async fn search_anime(state: State<'_, AppState>, query: String) -> CmdResult<Vec<Media>> {
    state.meta.search(&query).await.map_err(err)
}

/// Fix a match by hand. `None` means "this is not on AniList, stop guessing"; on a part
/// of a folder (a season's Part 2, one OVA of several) it puts the files back with the
/// rest of their folder, and on linked files it unlinks them.
#[tauri::command]
pub async fn set_match(state: State<'_, AppState>, entry_key: String, anilist_id: Option<i64>) -> CmdResult<()> {
    if let Some(id) = anilist_id {
        return state.meta.apply_match(&state.db, &entry_key, id).await.map(drop).map_err(err);
    }
    let db = state.db.lock().map_err(err)?;
    match (kuro_core::split_part_key(&entry_key), kuro_core::split_link_key(&entry_key)) {
        (Some((key, from)), _) => db.move_episode_matches(key, from, None),
        (None, Some(from)) => db.move_links(from, None),
        (None, None) => db.set_match(&entry_key, None, true),
    }
    .map_err(err)
}

// ---- linking folders and files by hand --------------------------------------

/// What "Link folder" found, for the message the UI shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkReport {
    episodes: usize,
    extras: usize,
    first: Option<f32>,
    last: Option<f32>,
}

/// "Link folder…": the episodes in `path` (and sub-folders) are AniList entry
/// `anilist_id`, numbered from their file names. Kept up to date as files arrive.
#[tauri::command]
pub async fn link_folder(state: State<'_, AppState>, anilist_id: i64, path: String) -> CmdResult<LinkReport> {
    let dir = PathBuf::from(&path);
    if !dir.is_dir() {
        return Err("That folder doesn't exist anymore".into());
    }
    let media = state.meta.media(&state.db, anilist_id).await.map_err(err)?;
    let found = links::detect(&kuro_core::scan::all_videos(&dir), Some(&media));
    if found.episodes.is_empty() {
        return Err(if found.extras.is_empty() {
            "There are no videos in that folder".into()
        } else {
            "That folder only has extras (openings, endings, menus), no episodes".into()
        });
    }
    state.db.lock().map_err(err)?.add_link(&path, anilist_id, None, true).map_err(err)?;
    let numbers = found.episodes.iter().filter_map(|e| e.number);
    Ok(LinkReport {
        episodes: found.episodes.len(),
        extras: found.extras.len(),
        first: numbers.clone().reduce(f32::min),
        last: numbers.reduce(f32::max),
    })
}

/// "Link file…": `path` is episode `number` of AniList entry `anilist_id` (without a
/// number, the one in its file name). Replaces the file linked to that episode before.
#[tauri::command]
pub async fn link_file(state: State<'_, AppState>, anilist_id: i64, path: String, number: Option<f32>) -> CmdResult<()> {
    let file = PathBuf::from(&path);
    if !file.is_file() || !kuro_core::is_video(&file) {
        return Err("Pick a video file".into());
    }
    state.meta.media(&state.db, anilist_id).await.map_err(err)?;
    state.db.lock().map_err(err)?.add_link(&path, anilist_id, number, false).map_err(err)
}

/// Undo "Link folder" or "Link file": the files go back to where the scan puts them.
#[tauri::command]
pub fn unlink(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    state.db.lock().map_err(err)?.remove_link(&path).map_err(err)
}

#[tauri::command]
pub async fn add_to_list(state: State<'_, AppState>, anilist_id: i64) -> CmdResult<()> {
    state.meta.add_to_list(&state.db, anilist_id).await.map(drop).map_err(err)
}

#[tauri::command]
pub fn remove_from_list(state: State<'_, AppState>, anilist_id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.remove_from_list(anilist_id).map_err(err)
}

// ---- MyAnimeList ------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MalView {
    /// Your MyAnimeList username, when one is set.
    username: Option<String>,
    /// The newest copy we have: from this call when it reached MyAnimeList, else the saved one.
    list: Option<MalList>,
    /// This call downloaded a fresh copy.
    online: bool,
    /// This call couldn't reach MyAnimeList (no internet).
    offline: bool,
    /// Any other problem: no such user, a private list…
    error: Option<String>,
}

/// Your MyAnimeList list. With `refresh` it is downloaded first; when that fails, the
/// saved copy comes back with the reason.
#[tauri::command]
pub async fn mal_list(app: AppHandle, refresh: bool) -> CmdResult<MalView> {
    let state = app.state::<AppState>();
    let username = state.settings()?.mal_username.filter(|u| !u.is_empty());
    let mut view = MalView { username: username.clone(), list: None, online: false, offline: false, error: None };
    let Some(user) = username else { return Ok(view) };

    if refresh {
        match state.meta.mal_list(&user).await {
            Ok(entries) => {
                let list = MalList { username: user.clone(), fetched_at: kuro_core::db::now(), entries };
                state.db.lock().map_err(err)?.save_mal_list(&list).map_err(err)?;
                view.online = true;
                // Covers download in the background; until then they load from MyAnimeList.
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    app.state::<AppState>().meta.cache_mal_covers(&list.entries).await;
                });
            }
            Err(e) if metadata::is_offline(&e) => view.offline = true,
            Err(e) => view.error = Some(err(e)),
        }
    }

    let mut list = state.db.lock().map_err(err)?.mal_list(&user).map_err(err)?;
    for e in list.iter_mut().flat_map(|l| l.entries.iter_mut()) {
        let path = state.meta.mal_cover_path(e.id);
        if path.exists() {
            e.cover_path = Some(path.display().to_string());
        }
    }
    view.list = list;
    Ok(view)
}

/// Set your MyAnimeList username (a profile or list link works too), or clear it with "".
#[tauri::command]
pub fn set_mal_user(state: State<'_, AppState>, input: String) -> CmdResult<Option<String>> {
    let name = match input.trim() {
        "" => None,
        s => Some(mal::username(s).ok_or("That doesn't look like a MyAnimeList username or list link")?),
    };
    let db = state.db.lock().map_err(err)?;
    let mut settings = db.settings().map_err(err)?;
    settings.mal_username = name.clone();
    db.save_settings(&settings).map_err(err)?;
    Ok(name)
}

/// Open an anime's page on MyAnimeList in your browser.
#[tauri::command]
pub fn open_mal(app: AppHandle, id: i64) -> CmdResult<()> {
    app.opener()
        .open_url(format!("https://myanimelist.net/anime/{id}"), None::<&str>)
        .map_err(err)
}

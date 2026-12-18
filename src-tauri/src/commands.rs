//! Tauri commands: the bridge between the Svelte UI and `kuro-core`.

use crate::player::{SavedWindow, Session};
use kuro_core::library::{self, LibraryView};
use kuro_core::metadata::{FetchReport, Metadata};
use kuro_core::mpv;
use kuro_core::{Db, Franchise, Media, Settings};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, State};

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

    let entries = library::all_entries(&state.scanned()?);
    let emitter = app.clone();
    let report = state
        .meta
        .fetch_missing(&state.db, &entries, force, move |done, total, entry, media| {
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

/// Fix a match by hand. `None` means "this is not on AniList, stop guessing".
#[tauri::command]
pub async fn set_match(state: State<'_, AppState>, entry_key: String, anilist_id: Option<i64>) -> CmdResult<()> {
    match anilist_id {
        Some(id) => state.meta.apply_match(&state.db, &entry_key, id).await.map(drop).map_err(err),
        None => state.db.lock().map_err(err)?.set_match(&entry_key, None, true).map_err(err),
    }
}

#[tauri::command]
pub async fn add_to_list(state: State<'_, AppState>, anilist_id: i64) -> CmdResult<()> {
    state.meta.add_to_list(&state.db, anilist_id).await.map(drop).map_err(err)
}

#[tauri::command]
pub fn remove_from_list(state: State<'_, AppState>, anilist_id: i64) -> CmdResult<()> {
    state.db.lock().map_err(err)?.remove_from_list(anilist_id).map_err(err)
}

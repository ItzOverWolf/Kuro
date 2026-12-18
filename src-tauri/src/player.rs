//! Playback. mpv plays a whole season as a playlist and progress is saved as it plays.
//!
//! By default mpv draws inside Kuro's window (see `host`): the UI shows a player bar and
//! leaves a hole for the video, whose position it reports with `player_bounds`.
//! Fullscreen and picture-in-picture then apply to Kuro's own window. With the
//! "Play inside Kuro" setting off, mpv opens its own window instead.

use crate::commands::{AppState, CmdResult, err, find_mpv};
use crate::host::{self, Bounds};
use kuro_core::db::Progress;
use kuro_core::library;
use kuro_core::mpv::{self, PlayRequest, PlayerEvent, PlayerHandle};
use kuro_core::path_key;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Size, State, WebviewWindow};

/// Height of the UI's picture-in-picture title strip, in CSS pixels (see Player.svelte).
const PIP_BAR: f64 = 30.0;
/// Kuro's normal minimum window size (tauri.conf.json), lifted while in picture-in-picture.
const MIN_SIZE: (f64, f64) = (960.0, 600.0);

/// The running player.
pub struct Session {
    id: u64,
    handle: PlayerHandle,
    /// The native surface mpv draws into, when playing inside Kuro.
    surface: Option<isize>,
}

/// Where the window was before picture-in-picture shrank it.
pub struct SavedWindow {
    size: PhysicalSize<u32>,
    position: PhysicalPosition<i32>,
    maximized: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    path: String,
    progress: Progress,
}

/// Play an episode with the rest of its season queued after it. `bounds` is where the
/// UI wants the video (physical pixels in the window); without it mpv gets its own window.
/// Emits `progress` while playing, `player-fullscreen` / `player-pip` when the window
/// changes mode, and `player-closed` when playback ends.
#[tauri::command]
pub async fn play(app: AppHandle, entry_key: String, path: String, dub: bool, bounds: Option<Bounds>) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let settings = state.settings()?;
    let mpv_path = find_mpv(&settings).ok_or(
        "mpv was not found. Install it (winget install shinchiro.mpv) or set its location in Settings.",
    )?;

    let scanned = state.scanned()?;
    let franchises = {
        let db = state.db.lock().map_err(err)?;
        library::arrange(&scanned, &db).map_err(err)?.franchises
    };
    let season: Vec<PathBuf> = library::find_entry(&franchises, &entry_key)
        .map(|e| e.episodes.iter().map(|x| x.path.clone()).collect())
        .unwrap_or_default();
    let (files, start_index) = match season.iter().position(|f| path_key(f) == path) {
        Some(i) => (season, i),
        None => (vec![PathBuf::from(&path)], 0), // extras, or a file the scan has not seen
    };

    let start_at = {
        let db = state.db.lock().map_err(err)?;
        db.progress(&path)
            .map_err(err)?
            .filter(|p| !p.watched && p.position > 15.0 && (p.duration <= 0.0 || p.position < p.duration - 30.0))
            .map_or(0.0, |p| p.position)
    };

    // One player at a time.
    let previous = state.player.lock().map_err(err)?.take();
    close_session(&app, previous);

    let surface = match bounds.filter(|_| settings.embedded_player) {
        Some(b) => {
            let parent = parent_window(&app)?;
            Some(on_main(&app, move || host::create(parent, b))?.ok_or("Could not create the player surface")?)
        }
        None => None,
    };

    let started = mpv::play(PlayRequest {
        mpv: mpv_path,
        files,
        start_index,
        start_at,
        prefer_dub: dub,
        fullscreen: settings.fullscreen,
        script: Some(state.script.clone()),
        wid: surface.map(|s| s as i64),
    })
    .await;
    let (handle, mut events) = match started {
        Ok(started) => started,
        Err(e) => {
            if let Some(s) = surface {
                let _ = on_main(&app, move || host::destroy(s));
            }
            return Err(err(e));
        }
    };

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    *state.player.lock().map_err(err)? = Some(Session { id, handle, surface });

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = events.recv().await {
            if !handle_event(&app, id, event) {
                break;
            }
        }
    });
    Ok(())
}

/// Returns false once the player has closed.
fn handle_event(app: &AppHandle, id: u64, event: PlayerEvent) -> bool {
    let state = app.state::<AppState>();
    let current = state.player.lock().ok().and_then(|p| p.as_ref().map(|s| (s.id, s.surface.is_some())));
    let is_current = current.is_some_and(|(sid, _)| sid == id);
    let embedded = is_current && current.is_some_and(|(_, e)| e);

    match event {
        PlayerEvent::Progress { path, position, duration } => save_progress(app, &path, position, duration, false),
        PlayerEvent::Finished { path, duration } => save_progress(app, &path, duration, duration, true),
        PlayerEvent::Fullscreen(fullscreen) if embedded => {
            if fullscreen {
                let _ = set_pip(app, false);
            }
            if let Ok(w) = main_window(app) {
                let _ = w.set_fullscreen(fullscreen);
            }
            let _ = app.emit("player-fullscreen", fullscreen);
        }
        // Pause, position, volume, tracks…: the player controls follow mpv.
        PlayerEvent::Property(name, value) if is_current => {
            let _ = app.emit("player-prop", serde_json::json!({ "name": name, "value": value }));
        }
        PlayerEvent::Request(request) if embedded && request == "pip" => {
            let on = state.pip.lock().map(|p| p.is_none()).unwrap_or(false);
            let _ = set_pip(app, on);
        }
        PlayerEvent::Closed => {
            // A player replaced by a newer one was already cleaned up by `play`.
            if is_current {
                let session = state.player.lock().ok().and_then(|mut p| p.take());
                close_session(app, session);
                let _ = app.emit("player-closed", ());
            }
            return false;
        }
        _ => {}
    }
    true
}

fn save_progress(app: &AppHandle, path: &str, position: f64, duration: f64, finished: bool) {
    let state = app.state::<AppState>();
    let saved = state
        .db
        .lock()
        .ok()
        .and_then(|db| db.save_progress(path, position, duration, finished).ok());
    if let Some(progress) = saved {
        let _ = app.emit("progress", ProgressEvent { path: path.to_string(), progress });
    }
}

/// Stop a player and give the window back. Not for the UI thread (it waits on it).
fn close_session(app: &AppHandle, session: Option<Session>) {
    let Some(session) = session else { return };
    session.handle.quit();
    if let Some(surface) = session.surface {
        let _ = set_pip(app, false);
        if let Ok(w) = main_window(app) {
            let _ = w.set_fullscreen(false);
        }
        let _ = on_main(app, move || host::destroy(surface));
    }
}

/// Shrink Kuro into a small always-on-top player in the bottom-right corner, or restore it.
fn set_pip(app: &AppHandle, on: bool) -> CmdResult<()> {
    let state = app.state::<AppState>();
    let win = main_window(app)?;
    let mut pip = state.pip.lock().map_err(err)?;
    if on == pip.is_some() {
        return Ok(());
    }
    if on {
        if win.is_fullscreen().map_err(err)? {
            win.set_fullscreen(false).map_err(err)?;
            if let Some(s) = state.player.lock().map_err(err)?.as_ref() {
                s.handle.command(json!(["set_property", "fullscreen", false]));
            }
        }
        let saved = SavedWindow {
            size: win.inner_size().map_err(err)?,
            position: win.outer_position().map_err(err)?,
            maximized: win.is_maximized().map_err(err)?,
        };
        if saved.maximized {
            win.unmaximize().map_err(err)?;
        }
        let monitor = win.current_monitor().map_err(err)?.ok_or("No monitor found")?;
        let area = monitor.work_area();
        let scale = win.scale_factor().map_err(err)?;
        let width = (f64::from(area.size.width) * 0.28).round() as u32;
        let height = width * 9 / 16 + (PIP_BAR * scale).round() as u32;
        let margin = (20.0 * scale).round() as i32;
        win.set_min_size(None::<Size>).map_err(err)?;
        win.set_decorations(false).map_err(err)?;
        win.set_always_on_top(true).map_err(err)?;
        win.set_size(PhysicalSize::new(width, height)).map_err(err)?;
        win.set_position(PhysicalPosition::new(
            area.position.x + area.size.width as i32 - width as i32 - margin,
            area.position.y + area.size.height as i32 - height as i32 - margin,
        ))
        .map_err(err)?;
        *pip = Some(saved);
    } else if let Some(saved) = pip.take() {
        win.set_always_on_top(false).map_err(err)?;
        win.set_decorations(true).map_err(err)?;
        win.set_min_size(Some(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))).map_err(err)?;
        win.set_size(saved.size).map_err(err)?;
        win.set_position(saved.position).map_err(err)?;
        if saved.maximized {
            win.maximize().map_err(err)?;
        }
    }
    drop(pip);
    app.emit("player-pip", on).map_err(err)
}

// ---- commands for the player bar ---------------------------------------------
// The sync ones run on the UI thread, which owns the player surface.

/// Move the player surface to where the UI's video area is now.
#[tauri::command]
pub fn player_bounds(state: State<'_, AppState>, bounds: Bounds) -> CmdResult<()> {
    if let Some(surface) = current_surface(&state)? {
        host::set_bounds(surface, bounds);
    }
    Ok(())
}

/// Send an mpv command, e.g. `["cycle", "pause"]` or `["script-message", "kuro-dub-toggle"]`.
#[tauri::command]
pub fn player_command(state: State<'_, AppState>, args: Value) -> CmdResult<()> {
    match state.player.lock().map_err(err)?.as_ref() {
        Some(s) if s.handle.command(args) => Ok(()),
        _ => Err("Nothing is playing".into()),
    }
}

#[tauri::command]
pub async fn player_pip(app: AppHandle, on: bool) -> CmdResult<()> {
    set_pip(&app, on)
}

/// Quit mpv when Kuro closes, so it doesn't keep playing without a window.
pub fn quit_player(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(session) = state.player.lock().ok().and_then(|mut p| p.take()) {
        session.handle.quit();
    }
}

// ---- helpers ------------------------------------------------------------------

fn current_surface(state: &State<'_, AppState>) -> CmdResult<Option<isize>> {
    Ok(state.player.lock().map_err(err)?.as_ref().and_then(|s| s.surface))
}

fn main_window(app: &AppHandle) -> CmdResult<WebviewWindow> {
    app.get_webview_window("main").ok_or_else(|| "Main window not found".to_string())
}

#[cfg(windows)]
fn parent_window(app: &AppHandle) -> CmdResult<isize> {
    Ok(main_window(app)?.hwnd().map_err(err)?.0 as isize)
}

#[cfg(not(windows))]
fn parent_window(_app: &AppHandle) -> CmdResult<isize> {
    Err("Playing inside Kuro is only supported on Windows so far; turn it off in Settings.".into())
}

/// Run `f` on the UI thread and wait for its result. Never call this from the UI thread.
fn on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(err)?;
    rx.recv_timeout(Duration::from_secs(5)).map_err(err)
}

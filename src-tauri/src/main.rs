// A GUI app: no console window behind it, in dev builds too. When started from a
// terminal (`npm run tauri dev`), its output still goes to that terminal.
#![windows_subsystem = "windows"]

mod commands;
mod host;
mod player;

use commands::AppState;
use kuro_core::{Db, metadata::Metadata, mpv};
use std::sync::{Mutex, atomic::AtomicBool};
use tauri::{Manager, WindowEvent};

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if let WindowEvent::Destroyed = event {
                player::quit_player(window.app_handle());
            }
        })
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db = Db::open(&data_dir.join("kuro.db"))?;
            // Written on every start so the script always matches this version of the app.
            let script = data_dir.join("kuro.lua");
            std::fs::write(&script, mpv::SCRIPT)?;
            let meta = Metadata::new(data_dir.join("images"))?;
            app.manage(AppState {
                db: Mutex::new(db),
                meta,
                data_dir,
                script,
                scan: Mutex::new(Vec::new()),
                player: Mutex::new(None),
                pip: Mutex::new(None),
                fetching: AtomicBool::new(false),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_library,
            commands::mal_list,
            commands::set_mal_user,
            commands::open_mal,
            commands::get_settings,
            commands::save_settings,
            commands::fetch_metadata,
            commands::search_anime,
            commands::set_match,
            commands::link_folder,
            commands::link_file,
            commands::unlink,
            commands::add_to_list,
            commands::remove_from_list,
            commands::set_watched,
            commands::reveal,
            player::play,
            player::player_bounds,
            player::player_command,
            player::player_pip,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Kuro");
}

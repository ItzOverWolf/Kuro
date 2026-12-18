//! Dev tool: see how Kuro reads a folder, without the UI.
//!
//!   cargo run -p kuro-core --example scan -- "D:\Movies\Anime"
//!   cargo run -p kuro-core --example scan -- "D:\Movies\Anime" --fetch
//!   cargo run -p kuro-core --example scan -- "D:\Some\Show" --show
//!
//! Flags:
//!   --show         treat the folder as one show instead of a library of shows
//!   --fetch        look entries up on AniList (prints what each one matched)
//!   --force        with --fetch, re-match entries that were matched before
//!   --data <dir>   use the database in <dir> (e.g. the app's data folder) instead of a temporary one
//!   --json <file>  write the view model the UI receives

use anyhow::{Result, anyhow};
use kuro_core::{Db, FolderKind, Kind, LibraryFolder, library, metadata::Metadata, scan};
use std::path::PathBuf;
use std::sync::Mutex;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .ok_or_else(|| anyhow!("usage: scan <folder> [--show] [--fetch] [--force] [--data <dir>] [--json <file>]"))?;
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };

    let folders = vec![LibraryFolder {
        path: PathBuf::from(folder),
        kind: if flag("--show") { FolderKind::Show } else { FolderKind::Library },
    }];
    let franchises = scan::scan(&folders);

    for f in &franchises {
        let eps: usize = f.entries.iter().map(|e| e.episodes.len()).sum();
        println!("\n{}  ({} entries, {} files)", f.title, f.entries.len(), eps);
        for e in &f.entries {
            let kind = match e.kind {
                Kind::Series => "series",
                Kind::Movie => "movie",
                Kind::Special => "special",
            };
            let season = e.season.map(|s| format!(" S{s}")).unwrap_or_default();
            let numbers: Vec<f32> = e.episodes.iter().filter_map(|x| x.number).collect();
            let range = match (numbers.first(), numbers.last()) {
                (Some(a), Some(b)) => format!(" eps {a}-{b}"),
                _ => String::new(),
            };
            let extras = if e.extras.is_empty() { String::new() } else { format!(", {} extras", e.extras.len()) };
            println!(
                "  [{kind}{season} {:?}] {}  — {} file(s){range}{extras}   search: \"{}\"",
                e.audio,
                e.title,
                e.episodes.len(),
                e.search_title
            );
        }
    }

    let data_dir = value("--data").map(PathBuf::from);
    let db = match &data_dir {
        Some(dir) => Db::open(&dir.join("kuro.db"))?,
        None => Db::open_in_memory()?,
    };
    if data_dir.is_some() {
        // Make the app pick this folder up on first launch.
        let mut settings = db.settings()?;
        if !settings.folders.iter().any(|f| f.path == folders[0].path) {
            settings.folders.push(folders[0].clone());
            db.save_settings(&settings)?;
        }
    }
    let db = Mutex::new(db);

    if flag("--fetch") {
        let images = data_dir
            .as_ref()
            .map(|d| d.join("images"))
            .unwrap_or_else(|| std::env::temp_dir().join("kuro-images"));
        let meta = Metadata::new(images)?;
        println!("\nFetching metadata from AniList…");
        let report = meta
            .fetch_missing(&db, &library::all_entries(&franchises), flag("--force"), |i, n, e, m| {
                let found = m.map_or("no match".to_string(), |m| {
                    format!(
                        "{} [{} {}] id {}",
                        m.title,
                        m.format.as_deref().unwrap_or("?"),
                        m.season_year.map(|y| y.to_string()).unwrap_or_default(),
                        m.id
                    )
                });
                println!("  [{i}/{n}] {}  ->  {found}", e.search_title);
            })
            .await?;
        println!(
            "Done: {} matched, {} unmatched, {} errors{}",
            report.matched,
            report.unmatched.len(),
            report.errors.len(),
            if report.offline { " (offline)" } else { "" }
        );
        for e in &report.errors {
            println!("  error: {e}");
        }
    }

    if let Some(out) = value("--json") {
        let view = library::build(&franchises, &db.lock().expect("db lock"))?;
        std::fs::write(&out, serde_json::to_string_pretty(&view)?)?;
        println!("\nWrote {out}");
    }
    Ok(())
}

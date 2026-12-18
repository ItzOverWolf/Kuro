//! SQLite storage: settings, watch progress, AniList matches, cached metadata, "my list"
//! and the last copy of your MyAnimeList list.
//!
//! Episodes and entries are keyed by their absolute path, so renaming or moving
//! a folder loses its progress (a content hash would fix that later).

use crate::mal::MalList;
use crate::model::{Media, Settings};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// An episode counts as watched once you pass this fraction of it.
pub const WATCHED_THRESHOLD: f64 = 0.9;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS progress (
    path            TEXT PRIMARY KEY,
    position        REAL NOT NULL DEFAULT 0,
    duration        REAL NOT NULL DEFAULT 0,
    watched         INTEGER NOT NULL DEFAULT 0,
    last_watched_at INTEGER
);
CREATE TABLE IF NOT EXISTS matches (
    entry_key   TEXT PRIMARY KEY,
    anilist_id  INTEGER,             -- NULL: searched, nothing found
    locked      INTEGER NOT NULL DEFAULT 0, -- picked by hand, never auto-replaced
    checked_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS media (
    anilist_id  INTEGER PRIMARY KEY,
    json        TEXT NOT NULL,
    fetched_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS episode_titles (
    anilist_id  INTEGER NOT NULL,
    number      INTEGER NOT NULL,
    title       TEXT NOT NULL,
    PRIMARY KEY (anilist_id, number)
);
CREATE TABLE IF NOT EXISTS list (
    anilist_id  INTEGER PRIMARY KEY,
    status      TEXT NOT NULL DEFAULT 'planning',
    added_at    INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS series_links (
    anilist_id  INTEGER PRIMARY KEY,  -- looked up on AniList
    linked      TEXT NOT NULL,        -- JSON array: AniList ids of the same series
    checked_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS mal_list (
    username    TEXT PRIMARY KEY COLLATE NOCASE,
    json        TEXT NOT NULL,
    fetched_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS episode_matches (
    path        TEXT PRIMARY KEY,    -- a file that belongs to another AniList entry than its folder
    entry_key   TEXT NOT NULL,       -- the folder (entry) it was scanned into
    anilist_id  INTEGER NOT NULL,    -- the AniList entry it belongs to
    number      REAL,                -- its episode number there
    locked      INTEGER NOT NULL DEFAULT 0  -- picked by hand
);
CREATE TABLE IF NOT EXISTS links (
    path        TEXT PRIMARY KEY,    -- a folder or video file you linked by hand
    anilist_id  INTEGER NOT NULL,    -- the season, movie or special it is
    number      REAL,                -- a file's episode number (a folder's are read from the file names)
    is_folder   INTEGER NOT NULL DEFAULT 0,
    added_at    INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub position: f64,
    pub duration: f64,
    pub watched: bool,
    pub last_watched_at: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub struct Match {
    pub anilist_id: Option<i64>,
    pub locked: bool,
}

/// A file filed under another AniList entry than the rest of its folder: the second
/// part of a season AniList splits in two, or one OVA in a folder of several.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeMatch {
    pub entry_key: String,
    pub anilist_id: i64,
    pub number: Option<f32>,
    pub locked: bool,
}

/// A folder or file you linked to an AniList entry with "Link folder" / "Link file".
#[derive(Debug, Clone, PartialEq)]
pub struct LinkRow {
    pub path: String,
    pub anilist_id: i64,
    pub number: Option<f32>,
    pub folder: bool,
}

#[derive(Debug, Clone)]
pub struct ListRow {
    pub anilist_id: i64,
    pub status: String,
    pub added_at: i64,
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    // ---- settings -------------------------------------------------------

    pub fn settings(&self) -> Result<Settings> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![serde_json::to_string(settings)?],
        )?;
        Ok(())
    }

    // ---- progress -------------------------------------------------------

    pub fn progress_all(&self) -> Result<HashMap<String, Progress>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, position, duration, watched, last_watched_at FROM progress")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Progress {
                    position: r.get(1)?,
                    duration: r.get(2)?,
                    watched: r.get::<_, i64>(3)? != 0,
                    last_watched_at: r.get(4)?,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn progress(&self, path: &str) -> Result<Option<Progress>> {
        Ok(self
            .conn
            .query_row(
                "SELECT position, duration, watched, last_watched_at FROM progress WHERE path = ?1",
                params![path],
                |r| {
                    Ok(Progress {
                        position: r.get(0)?,
                        duration: r.get(1)?,
                        watched: r.get::<_, i64>(2)? != 0,
                        last_watched_at: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    /// Record a playback position. `finished` marks the episode watched regardless of position.
    pub fn save_progress(&self, path: &str, position: f64, duration: f64, finished: bool) -> Result<Progress> {
        let watched = finished || (duration > 0.0 && position / duration >= WATCHED_THRESHOLD);
        self.conn.execute(
            "INSERT INTO progress (path, position, duration, watched, last_watched_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET
                position = excluded.position,
                duration = CASE WHEN excluded.duration > 0 THEN excluded.duration ELSE progress.duration END,
                watched = MAX(progress.watched, excluded.watched),
                last_watched_at = excluded.last_watched_at",
            params![path, position, duration, watched as i64, now()],
        )?;
        Ok(self.progress(path)?.unwrap_or_default())
    }

    /// Manually tick / untick an episode. Unticking forgets the episode entirely, so it
    /// doesn't come back in "Continue watching".
    pub fn set_watched(&self, path: &str, watched: bool) -> Result<()> {
        if watched {
            self.conn.execute(
                "INSERT INTO progress (path, watched, last_watched_at) VALUES (?1, 1, ?2)
                 ON CONFLICT(path) DO UPDATE SET watched = 1, last_watched_at = excluded.last_watched_at",
                params![path, now()],
            )?;
        } else {
            self.conn.execute("DELETE FROM progress WHERE path = ?1", params![path])?;
        }
        Ok(())
    }

    // ---- AniList matches & media ---------------------------------------

    pub fn matches(&self) -> Result<HashMap<String, Match>> {
        let mut stmt = self.conn.prepare("SELECT entry_key, anilist_id, locked FROM matches")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Match {
                    anilist_id: r.get(1)?,
                    locked: r.get::<_, i64>(2)? != 0,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_match(&self, entry_key: &str, anilist_id: Option<i64>, locked: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO matches (entry_key, anilist_id, locked, checked_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(entry_key) DO UPDATE SET
                anilist_id = excluded.anilist_id, locked = excluded.locked, checked_at = excluded.checked_at",
            params![entry_key, anilist_id, locked as i64, now()],
        )?;
        Ok(())
    }

    pub fn save_media(&self, media: &Media) -> Result<()> {
        self.conn.execute(
            "INSERT INTO media (anilist_id, json, fetched_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(anilist_id) DO UPDATE SET json = excluded.json, fetched_at = excluded.fetched_at",
            params![media.id, serde_json::to_string(media)?, now()],
        )?;
        Ok(())
    }

    pub fn media(&self, id: i64) -> Result<Option<Media>> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT json FROM media WHERE anilist_id = ?1", params![id], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn media_all(&self) -> Result<HashMap<i64, Media>> {
        let mut stmt = self.conn.prepare("SELECT json FROM media")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = HashMap::new();
        for json in rows {
            if let Ok(m) = serde_json::from_str::<Media>(&json?) {
                out.insert(m.id, m);
            }
        }
        Ok(out)
    }

    pub fn save_episode_titles(&self, anilist_id: i64, titles: &[(u32, String)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (n, t) in titles {
            tx.execute(
                "INSERT OR REPLACE INTO episode_titles (anilist_id, number, title) VALUES (?1, ?2, ?3)",
                params![anilist_id, n, t],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn has_episode_titles(&self, anilist_id: i64) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM episode_titles WHERE anilist_id = ?1 LIMIT 1",
                params![anilist_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn episode_titles(&self) -> Result<HashMap<i64, HashMap<u32, String>>> {
        let mut stmt = self.conn.prepare("SELECT anilist_id, number, title FROM episode_titles")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?, r.get::<_, String>(2)?)))?;
        let mut out: HashMap<i64, HashMap<u32, String>> = HashMap::new();
        for row in rows {
            let (id, n, t) = row?;
            out.entry(id).or_default().insert(n, t);
        }
        Ok(out)
    }

    // ---- my list (shows you track but have not downloaded) ---------------

    pub fn list(&self) -> Result<Vec<ListRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT anilist_id, status, added_at FROM list ORDER BY added_at DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(ListRow {
                anilist_id: r.get(0)?,
                status: r.get(1)?,
                added_at: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn add_to_list(&self, anilist_id: i64) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO list (anilist_id, added_at) VALUES (?1, ?2)",
            params![anilist_id, now()],
        )?;
        Ok(())
    }

    pub fn remove_from_list(&self, anilist_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM list WHERE anilist_id = ?1", params![anilist_id])?;
        Ok(())
    }

    // ---- files of one folder that belong to other AniList entries ---------

    /// Path → where that file belongs.
    pub fn episode_matches(&self) -> Result<HashMap<String, EpisodeMatch>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, entry_key, anilist_id, number, locked FROM episode_matches")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                EpisodeMatch {
                    entry_key: r.get(1)?,
                    anilist_id: r.get(2)?,
                    number: r.get::<_, Option<f64>>(3)?.map(|n| n as f32),
                    locked: r.get::<_, i64>(4)? != 0,
                },
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Replace where the files of an entry belong (`files`: path, AniList id, number).
    pub fn set_episode_matches(&self, entry_key: &str, files: &[(String, i64, Option<f32>)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM episode_matches WHERE entry_key = ?1", params![entry_key])?;
        for (path, id, number) in files {
            tx.execute(
                "INSERT OR REPLACE INTO episode_matches (path, entry_key, anilist_id, number, locked)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![path, entry_key, id, number.map(f64::from)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether you moved any of this entry's files by hand (then it is left alone).
    pub fn has_locked_episode_matches(&self, entry_key: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM episode_matches WHERE entry_key = ?1 AND locked = 1)",
            params![entry_key],
            |r| r.get(0),
        )?)
    }

    /// "Fix match" on a part: its files now belong to `to`, or (`None`) back to their folder.
    pub fn move_episode_matches(&self, entry_key: &str, from: i64, to: Option<i64>) -> Result<()> {
        match to {
            Some(to) => self.conn.execute(
                "UPDATE episode_matches SET anilist_id = ?3, locked = 1 WHERE entry_key = ?1 AND anilist_id = ?2",
                params![entry_key, from, to],
            )?,
            None => self.conn.execute(
                "DELETE FROM episode_matches WHERE entry_key = ?1 AND anilist_id = ?2",
                params![entry_key, from],
            )?,
        };
        Ok(())
    }

    // ---- folders and files linked by hand --------------------------------

    /// Oldest first, so a later link wins where two cover the same file.
    pub fn links(&self) -> Result<Vec<LinkRow>> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, anilist_id, number, is_folder FROM links ORDER BY added_at, rowid")?;
        let rows = stmt.query_map([], |r| {
            Ok(LinkRow {
                path: r.get(0)?,
                anilist_id: r.get(1)?,
                number: r.get::<_, Option<f64>>(2)?.map(|n| n as f32),
                folder: r.get::<_, i64>(3)? != 0,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Link a folder (all its episodes) or one file (episode `number`) to an AniList entry.
    /// A file replaces the file linked to the same episode before.
    pub fn add_link(&self, path: &str, anilist_id: i64, number: Option<f32>, folder: bool) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        if !folder {
            if let Some(n) = number {
                tx.execute(
                    "DELETE FROM links WHERE anilist_id = ?1 AND number = ?2 AND is_folder = 0",
                    params![anilist_id, f64::from(n)],
                )?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO links (path, anilist_id, number, is_folder, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![path, anilist_id, number.map(f64::from), folder as i64, now()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_link(&self, path: &str) -> Result<()> {
        self.conn.execute("DELETE FROM links WHERE path = ?1", params![path])?;
        Ok(())
    }

    /// "Fix match" on linked files: they belong to `to` now, or (`None`) are unlinked.
    pub fn move_links(&self, from: i64, to: Option<i64>) -> Result<()> {
        match to {
            Some(to) => self.conn.execute("UPDATE links SET anilist_id = ?2 WHERE anilist_id = ?1", params![from, to])?,
            None => self.conn.execute("DELETE FROM links WHERE anilist_id = ?1", params![from])?,
        };
        Ok(())
    }

    // ---- which seasons, movies and specials belong to one series ---------

    /// Every title looked up so far → the titles AniList links it to.
    pub fn series_links(&self) -> Result<HashMap<i64, Vec<i64>>> {
        let mut stmt = self.conn.prepare("SELECT anilist_id, linked FROM series_links")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, json) = row?;
            out.insert(id, serde_json::from_str(&json).unwrap_or_default());
        }
        Ok(out)
    }

    pub fn save_series_links(&self, anilist_id: i64, linked: &[i64]) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO series_links (anilist_id, linked, checked_at) VALUES (?1, ?2, ?3)",
            params![anilist_id, serde_json::to_string(linked)?, now()],
        )?;
        Ok(())
    }

    // ---- MyAnimeList: the last copy of your list, for offline use --------

    pub fn mal_list(&self, username: &str) -> Result<Option<MalList>> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT json FROM mal_list WHERE username = ?1", params![username], |r| r.get(0))
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn save_mal_list(&self, list: &MalList) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO mal_list (username, json, fetched_at) VALUES (?1, ?2, ?3)",
            params![list.username, serde_json::to_string(list)?, list.fetched_at],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_marks_watched_past_threshold_and_stays_watched() {
        let db = Db::open_in_memory().unwrap();
        let p = db.save_progress("a.mkv", 300.0, 1400.0, false).unwrap();
        assert!(!p.watched);
        let p = db.save_progress("a.mkv", 1300.0, 1400.0, false).unwrap();
        assert!(p.watched);
        // Rewatching from the start keeps it ticked.
        let p = db.save_progress("a.mkv", 10.0, 0.0, false).unwrap();
        assert!(p.watched);
        assert_eq!(p.duration, 1400.0);
        db.set_watched("a.mkv", false).unwrap();
        assert!(db.progress("a.mkv").unwrap().is_none());
    }

    #[test]
    fn settings_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.settings().unwrap().folders.is_empty());
        let mut s = Settings::default();
        s.prefer_dub = true;
        db.save_settings(&s).unwrap();
        assert!(db.settings().unwrap().prefer_dub);
    }
}

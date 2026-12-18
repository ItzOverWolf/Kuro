use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// File extensions treated as playable video.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "avi", "webm", "mov", "wmv", "ts", "m2ts", "flv", "ogm",
];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO_EXTENSIONS.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

/// Stable string key for a path (used as the database key for entries and episodes).
pub fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Which audio a release carries, as far as its name tells us.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Audio {
    #[default]
    Unknown,
    Sub,
    Dub,
    Dual,
}

/// What kind of thing an entry is. Each entry maps to one AniList entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Series,
    Movie,
    Special,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderKind {
    /// Every sub-folder (or loose video) inside is its own show, like `D:\Movies\Anime`.
    Library,
    /// The folder itself is one show (seasons may be in sub-folders).
    Show,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryFolder {
    pub path: PathBuf,
    pub kind: FolderKind,
}

/// User settings, stored as JSON in the database.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub folders: Vec<LibraryFolder>,
    /// Explicit mpv.exe location; when empty Kuro looks next to the app and on PATH.
    pub mpv_path: Option<PathBuf>,
    pub prefer_dub: bool,
    pub fullscreen: bool,
    /// Play inside Kuro's window (mpv draws into it) rather than in a separate mpv window.
    pub embedded_player: bool,
    /// "english" or "romaji"
    pub title_language: String,
    /// Shown in the MyAnimeList tab (the list must be public).
    pub mal_username: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            mpv_path: None,
            prefer_dub: false,
            fullscreen: true,
            embedded_player: true,
            title_language: "english".into(),
            mal_username: None,
        }
    }
}

/// A top-level item in a library folder: one tile in the grid (e.g. "Haikyuu!!").
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Franchise {
    pub key: String,
    pub title: String,
    pub path: PathBuf,
    pub entries: Vec<Entry>,
}

/// One season, movie or special inside a franchise: the unit matched against AniList.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub key: String,
    /// Title derived from the folder/file name (shown until metadata is fetched).
    pub title: String,
    /// What we send to the AniList search.
    pub search_title: String,
    pub kind: Kind,
    pub season: Option<u32>,
    pub year: Option<u32>,
    pub audio: Audio,
    pub path: PathBuf,
    pub episodes: Vec<Episode>,
    /// Creditless OP/ED, menus, previews and other files that are not episodes.
    pub extras: Vec<Episode>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Episode {
    pub number: Option<f32>,
    pub title: Option<String>,
    pub path: PathBuf,
}

/// Everything we keep about an AniList entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Media {
    pub id: i64,
    pub id_mal: Option<i64>,
    pub title: String,
    pub title_romaji: Option<String>,
    pub title_english: Option<String>,
    pub synonyms: Vec<String>,
    pub format: Option<String>,
    pub status: Option<String>,
    pub episodes: Option<u32>,
    /// Minutes per episode.
    pub duration: Option<u32>,
    pub season_year: Option<u32>,
    /// yyyymmdd, for sorting seasons chronologically.
    pub start_date: Option<u32>,
    pub description: Option<String>,
    pub genres: Vec<String>,
    pub score: Option<u32>,
    pub cover_url: Option<String>,
    pub banner_url: Option<String>,
    pub color: Option<String>,
    /// Local copies, so the app works offline.
    pub cover_path: Option<String>,
    pub banner_path: Option<String>,
}

impl Media {
    pub fn all_titles(&self) -> impl Iterator<Item = &str> {
        [self.title_romaji.as_deref(), self.title_english.as_deref()]
            .into_iter()
            .flatten()
            .chain(self.synonyms.iter().map(String::as_str))
    }
}

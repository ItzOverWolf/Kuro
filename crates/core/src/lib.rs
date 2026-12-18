//! Kuro core: everything that is not UI.
//!
//! * [`scan`] walks your anime folders and groups files into shows, seasons and episodes.
//! * [`parse`] understands fansub-style file and folder names.
//! * [`db`] keeps watch progress, metadata matches and settings in SQLite.
//! * [`metadata`] fetches covers, banners and info from AniList (and episode titles from Jikan).
//! * [`mpv`] launches mpv and follows playback over its IPC pipe.
//! * [`links`] adds the folders and files you linked to a season or episode by hand.
//! * [`library`] joins all of the above into the view the UI renders.

pub mod db;
pub mod library;
pub mod links;
pub mod mal;
pub mod metadata;
pub mod model;
pub mod mpv;
pub mod parse;
pub mod scan;

pub use db::Db;
pub use model::*;

# Kuro 黒

An offline anime library and player for your desktop: point it at the folder where you keep
your downloads and it shows them as a poster grid, with banners, descriptions, episode lists,
watch progress and a real player (sub/dub, subtitles, speed, picture-in-picture).

Kuro goes online only to fetch artwork and info the first time it sees a show. Everything is
cached locally, so the library and player work without internet.

## Features

- **Poster grid.** Every show in your anime folder appears as a cover tile, with a *Continue
  watching* row, search, filters (watching / not started / completed / my list) and sorting.
- **Automatic matching.** Folder and file names like `[Group] Show - 05 [1080p]`,
  `Show (2018) - S01E05 - Title`, `Show 2nd Season`, `[DUB S1] Show` and `Movie 1 - Title` are
  understood. Each season, movie or OVA is matched to its AniList entry. A wrong match can be
  fixed by hand (pencil icon on the details page).
- **Details page.** Banner, cover, description, genres and score. Seasons, movies and OVAs of a
  series appear as tabs. The episode list shows titles (from MyAnimeList), progress, when you
  last watched, and greyed-out rows for episodes you haven't downloaded.
- **Watch tracking.** Progress is saved every few seconds while you watch. An episode counts as
  watched once you pass 90%. Playback resumes where you left off, and the next episode plays
  automatically.
- **Sub / Dub.**
  - Dual-audio files: the toggle picks Japanese audio with full subtitles, or English audio.
  - Separate dub and sub folders of the same season: Kuro pairs them and the toggle switches
    between them.
- **Player.** Episodes play inside Kuro's window. [mpv](https://mpv.io) draws the video, so
  MKV, HEVC 10-bit and styled ASS subtitles play without trouble. A bar above the video has
  Back, Sub/Dub, mini player and fullscreen buttons. Fullscreen and the mini player apply to
  the whole Kuro window. To use a separate mpv window instead, turn off *Play inside Kuro* in
  Settings. Shortcuts:

  | Keys | Action |
  |---|---|
  | `Ctrl+P` | Mini player (picture-in-picture): Kuro shrinks to a small always-on-top window in the corner. Drag it by its top strip. |
  | `Ctrl+D` | Switch Sub/Dub inside a dual-audio file |
  | `J` | Next subtitle track |
  | `#` | Next audio track |
  | `[` `]` | Speed down / up |
  | `Space` | Pause |
  | `←` `→` | Seek |
  | `F` or double-click | Fullscreen |
  | `Q` | Stop and go back to the library |

- **My list.** Track shows you haven't downloaded yet (*Add anime*). They show as dimmed tiles.

## Stack

| Part | Choice |
|---|---|
| App shell | [Tauri 2](https://tauri.app): Rust backend with the system WebView2 for the UI |
| UI | Svelte 5 + TypeScript, built with Vite |
| Core logic | `crates/core`: plain Rust, no UI code, unit-tested |
| Storage | SQLite (`rusqlite`), plus cached images in the app data folder |
| Metadata | [AniList GraphQL API](https://docs.anilist.co) and [Jikan](https://jikan.moe) (MyAnimeList). Neither needs an API key. |
| Playback | mpv, drawing into a native area of Kuro's window (`--wid`) and controlled over its JSON IPC pipe. `crates/core/player/kuro.lua` picks audio and subtitles and handles Sub/Dub and the mini player. |

```
crates/core/        scanner, filename parser, SQLite, AniList/Jikan, mpv control
  examples/scan.rs  dev tool: see how a folder is read, without the UI
  player/kuro.lua   mpv script (audio/subtitle picking, Sub/Dub, picture-in-picture)
src-tauri/          Tauri app: commands that connect the UI to the core
  src/player.rs     playback, fullscreen and mini player for the in-window player
  src/host.rs       the native window area mpv draws into
ui/                 Svelte UI (library grid, details page, player bar, settings)
```

The HTML UI can't draw over mpv's video, so the player bar sits above the video instead of
on top of it. Keyboard focus stays in the UI, which passes keys on to mpv.

## Getting started (Windows)

1. Install the prerequisites:
   - [Rust](https://rustup.rs)
   - [Node.js](https://nodejs.org) 20 or newer
   - Visual Studio (or Build Tools) with the **Desktop development with C++** workload, which
     includes the MSVC x64 libraries Rust links against
   - mpv: `winget install shinchiro.mpv`. Kuro finds it in `C:\Program Files\MPV Player`, and
     also checks next to its own exe, your PATH, Scoop and Chocolatey. You can also set a
     location in Settings.
2. Install the frontend packages and start the app in dev mode:
   ```powershell
   npm install
   npm run tauri dev
   ```
3. On first launch, click **Add library folder** and pick your anime folder (for example
   `D:\Movies\Anime`). Kuro fetches covers and info once, which takes a few seconds per show.

To build an installer, run `npm run tauri build`. The installer goes in `target/release/bundle/`.

### Folder layout Kuro understands

```
D:\Movies\Anime\                      ← library folder: every sub-folder is one tile
  Show A\                             ← a show folder with episodes directly inside
  Show B\
    Season 1\  Season 2\              ← seasons as sub-folders (any naming)
    [DUB S1] Show B\                  ← a dub copy of season 1 (paired with the sub copy)
    Movies\  OVA\  OADs\              ← each unnumbered file becomes its own entry
    Show B Season 1\NC\               ← NC / Extras / Menus folders are kept as extras
  Some Movie (2019).mkv               ← loose files become movies
```

### Dev tool

See how Kuro reads a folder and what it matches on AniList, without starting the UI:

```powershell
cargo run -p kuro-core --example scan -- "D:\Movies\Anime" --fetch
```

Run the tests with `cargo test -p kuro-core`.

## Data and privacy

The database (`kuro.db`) and cached images live in `%APPDATA%\dev.kuro.library\`. The only
network requests go to AniList, Jikan and the AniList image CDN, and they send show titles
only.

## Ideas for later

- Player controls drawn by Kuro over the video (render through libmpv's render API instead
  of `--wid`), plus in-window playback on macOS and Linux
- Watch folders with the `notify` crate, so new downloads appear without a restart
- Episode thumbnails generated locally with ffmpeg
- Read audio and subtitle tracks with ffprobe instead of guessing from names
- Optional AniList account sync for your watch list
- Keep progress when files move, by identifying episodes with a file hash instead of the path

# Kuro 黒

**Your own anime library, like Plex or Jellyfin, rebuilt in Rust as a desktop app.**

Point Kuro at the folder where you keep your anime and it turns it into a poster grid with
banners, descriptions, episode lists, watch progress and a real player (sub/dub, subtitles,
speed, picture-in-picture).

![Kuro's library: a Continue watching row and a poster grid of shows](docs/screenshots/library.png)

Like Plex and Jellyfin, Kuro organizes video files you already have and fetches artwork and
info for them. Unlike them, there is no server to run and no account to make, and it is built
for anime: every season, movie, OVA and special is matched to its own AniList entry, dub and
sub copies of a season are paired, and episode titles come from MyAnimeList.

| | Kuro | Plex / Jellyfin |
|---|---|---|
| Runs as | A desktop app (Rust + Tauri) | A media server you watch through apps or a browser |
| Made for | Anime: seasons, cours, OVAs, sub/dub | Movies, TV, music, photos |
| Info from | AniList and MyAnimeList | TMDB, TheTVDB and others |
| Player | mpv inside the window: MKV, HEVC 10-bit and styled ASS subtitles play as they are | Server transcoding, or the client's own player |
| Account | None | A Plex account, or Jellyfin users on your server |

Kuro goes online only to fetch artwork and info the first time it sees a show. Everything is
cached locally, so the library and player work without internet.

> Kuro plays files that are already on your computer. It does not download, stream or share
> anime. See the [disclaimer](#disclaimer).

## Screenshots

| Show page | Episode list |
|---|---|
| ![A show's page: banner, cover, description, Resume button, Sub/Dub toggle and a strip of every season](docs/screenshots/detail-top.png) | ![The episode list: episode titles, watch progress, and a missing episode marked Not downloaded with a Link file button](docs/screenshots/detail-episodes.png) |
| Banner, info and genres from AniList, Resume, Sub/Dub, and every season, movie and OVA of the series in one strip. | Episode titles, progress per episode, and episodes you don't have yet, ready to link to a file. |

## Features

- **Poster grid.** Every show in your anime folder appears as a cover tile, with a *Continue
  watching* row, search, filters (watching / not started / completed / my list) and sorting.
- **Automatic matching.** Folder and file names like `[Group] Show - 05 [1080p]`,
  `Show (2018) - S01E05 - Title`, `Show 2nd Season`, `[DUB S1] Show` and `Movie 1 - Title` are
  understood. Each season, movie or OVA is matched to its AniList entry:
  - "Season 1" never picks "Season 2", and "Season 3" never picks "Season 3 Part 2".
  - A season folder named on its own ("The Final Season") is searched with the show's name.
  - A folder with more episodes than its AniList entry continues into the part AniList splits
    off ("Season 3" with 22 files → Season 3 and Season 3 Part 2).
  - Specials (`OADE01`, `S04P03 - Special 1`) are matched one by one among the show's OVAs,
    by their titles, so one "OADs" folder can hold several OVAs.
  - A show tile named after the show uses your title language ("Shingeki no Kyojin" →
    "Attack on Titan").
- **Fixing things by hand**, on the details page:
  - *Fix match* (pencil icon): pick the right AniList entry for a season, or for one part of it.
  - *Link folder* (chain icon, or the button on a season you haven't downloaded): pick the
    folder a season's episodes are in, inside your library or anywhere else. Kuro reads the
    episode numbers from the file names: it takes only that season's files from a folder of
    several seasons, counts numbering carried on from earlier seasons (`26`–`37`) from 1, and
    keeps openings, endings and menus as extras. Files still downloading into a linked folder
    show up as they finish.
  - *Link file* (chain icon on an episode row): pick the video for that one episode. It
    replaces the file there, which stays playable under extras.
  - Unlink a folder under the season's title, or a file with its chain icon.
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
  MKV, HEVC 10-bit and styled ASS subtitles play without trouble. The control bar under the
  video has play/pause, a seek bar (with chapter marks), previous/next episode, back/forward
  10 seconds, volume and mute, the time, **Skip intro / Skip outro**, Sub/Dub, and dropdowns
  for speed, audio track and subtitles, plus mini player and fullscreen. The Skip button
  appears only while the opening or ending plays, and jumps to its end; skipping an ending
  that runs to the end of the file goes on to the next episode. Kuro finds them by the file's
  chapter names (*OP*, *Opening*, *ED*, *Ending*, *Credits*...); a chapter called *Intro*
  counts only when it's as long as an opening song, since it's often the cold open. Files
  without such chapters get no Skip button. Fullscreen and the mini player apply to the whole
  Kuro window; in fullscreen, mpv's own controls appear when you move the mouse. To use a
  separate mpv window instead, turn off *Play inside Kuro* in Settings. Shortcuts:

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

- **My list.** Track shows you haven't downloaded yet (*Add anime*). They show as dimmed tiles,
  one per series: AniList's links (sequel, side story, recap) put every season, movie and OVA of
  a series on one tile, like a downloaded show. A list show that belongs to a series you've
  downloaded joins that series' tile, marked *not downloaded*. Spin-offs stay separate.
- **MyAnimeList tab.** Shows your MyAnimeList anime list (it has to be public) as a poster grid
  with status filters, your scores and episode progress. Shows you have in Kuro are marked and
  open in Kuro; the rest open on MyAnimeList. The list is downloaded each time you open the tab
  and saved with its covers, so offline you see the last copy. A pop-up says which one you're
  looking at.

## Stack

| Part | Choice |
|---|---|
| App shell | [Tauri 2](https://tauri.app): Rust backend with the system WebView2 for the UI |
| UI | Svelte 5 + TypeScript, built with Vite |
| Core logic | `crates/core`: plain Rust, no UI code, unit-tested |
| Storage | SQLite (`rusqlite`), plus cached images in the app data folder |
| Metadata | [AniList GraphQL API](https://docs.anilist.co) and [Jikan](https://jikan.moe) (MyAnimeList). Neither needs an API key. |
| MyAnimeList tab | The JSON behind your public list page (`myanimelist.net/animelist/<name>/load.json`): no login or API key. |
| Playback | mpv, drawing into a native area of Kuro's window (`--wid`) and controlled over its JSON IPC pipe. `crates/core/player/kuro.lua` picks audio and subtitles and handles Sub/Dub and the mini player. |

```
crates/core/        scanner, filename parser, SQLite, AniList/Jikan, MyAnimeList list, mpv control
  examples/scan.rs  dev tool: see how a folder is read, without the UI
  player/kuro.lua   mpv script (audio/subtitle picking, Sub/Dub, picture-in-picture)
src-tauri/          Tauri app: commands that connect the UI to the core
  src/player.rs     playback, fullscreen and mini player for the in-window player
  src/host.rs       the native window area mpv draws into
ui/                 Svelte UI (library grid, details page, player, MyAnimeList tab, settings)
```

The HTML UI can't draw over mpv's video, so the title bar sits above the video and the
control bar below it, instead of on top. Their state comes from mpv's property changes over
the IPC pipe. Keyboard focus stays in the UI, which passes keys on to mpv.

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
network requests go to AniList, Jikan and Kitsu (show titles and ids, to look up info and
episode titles), their image servers (covers and banners), and MyAnimeList (the public list
of the username you enter in the MyAnimeList tab). There is no telemetry.

## Ideas for later

- Player controls drawn by Kuro over the video (render through libmpv's render API instead
  of `--wid`), plus in-window playback on macOS and Linux
- Watch folders with the `notify` crate, so new downloads appear without a restart
- Episode thumbnails generated locally with ffmpeg
- Read audio and subtitle tracks with ffprobe instead of guessing from names
- Optional AniList account sync for your watch list
- Keep progress when files move, by identifying episodes with a file hash instead of the path

## Disclaimer

- **Your own files only.** Kuro organizes and plays video files that are already on your
  computer. It does not download, host, stream or share any anime, and it contains no links to
  such content. Make sure you have the right to the files you add to it.
- **Not affiliated.** Kuro is an independent hobby project. It is not affiliated with,
  endorsed by or sponsored by Plex, Jellyfin, AniList, MyAnimeList, Jikan, Kitsu, mpv, or any
  anime studio or publisher. Their names are used only to describe what Kuro works with or is
  like, and their trademarks belong to their owners.
- **Show info and artwork** (titles, descriptions, covers, banners, episode titles) come from
  AniList, MyAnimeList (through Jikan) and Kitsu, and belong to their owners. Kuro keeps a copy
  on your computer for your own use, and looks each show up once. Using those services is
  subject to their own terms.
- **MyAnimeList tab.** It reads the public list of the username you enter. It never logs in or
  changes anything on MyAnimeList.
- **No warranty.** Kuro is early software (version 0.1), provided as is, without warranty of
  any kind. Back up `%APPDATA%\dev.kuro.library\` if your watch history matters to you.

## License

Kuro is open source under the [MIT License](LICENSE): you can use, change and share it, including
in your own projects, as long as you keep the copyright notice. It comes with no warranty.

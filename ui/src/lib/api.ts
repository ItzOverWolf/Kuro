// Typed wrappers around the Rust commands in src-tauri/src/commands.rs.
import { invoke as tauriInvoke, convertFileSrc, isTauri } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

export const inTauri = isTauri();

export type Audio = "unknown" | "sub" | "dub" | "dual";
export type Kind = "series" | "movie" | "special";

export interface Media {
  id: number;
  idMal: number | null;
  title: string;
  titleRomaji: string | null;
  titleEnglish: string | null;
  synonyms: string[];
  format: string | null;
  status: string | null;
  episodes: number | null;
  duration: number | null;
  seasonYear: number | null;
  startDate: number | null;
  description: string | null;
  genres: string[];
  score: number | null;
  coverUrl: string | null;
  bannerUrl: string | null;
  color: string | null;
  coverPath: string | null;
  bannerPath: string | null;
}

export interface Progress {
  position: number;
  duration: number;
  watched: boolean;
  lastWatchedAt: number | null;
}

export interface EpisodeView {
  number: number | null;
  title: string | null;
  path: string;
  fileName: string;
  progress: Progress | null;
}

export interface EntryView {
  key: string;
  title: string;
  kind: Kind;
  season: number | null;
  audio: Audio;
  path: string;
  media: Media | null;
  matchChecked: boolean;
  matchLocked: boolean;
  episodes: EpisodeView[];
  extras: EpisodeView[];
  watchedCount: number;
  lastWatchedAt: number | null;
  /** A show on my list, not downloaded (no episodes). */
  onList: boolean;
}

export interface FranchiseView {
  key: string;
  title: string;
  path: string;
  entries: EntryView[];
  coverPath: string | null;
  coverUrl: string | null;
  bannerPath: string | null;
  bannerUrl: string | null;
  color: string | null;
  year: number | null;
  episodeCount: number;
  watchedCount: number;
  lastWatchedAt: number | null;
  /** Nothing of it is downloaded: every entry is a show on my list. */
  listOnly: boolean;
}

export interface ContinueItem {
  franchiseKey: string;
  entryKey: string;
  path: string;
  entryTitle: string;
  episodeNumber: number | null;
  episodeTitle: string | null;
  position: number;
  duration: number;
  lastWatchedAt: number;
  resume: boolean;
}

export interface LibraryView {
  /** One tile each; shows on my list are grouped by series (and join a downloaded series). */
  franchises: FranchiseView[];
  continueWatching: ContinueItem[];
  /** Shows on my list not linked to their series yet; fetching info links them. */
  unlinkedList: number;
}

export interface LibraryFolder {
  path: string;
  kind: "library" | "show";
}

export interface Settings {
  folders: LibraryFolder[];
  mpvPath: string | null;
  preferDub: boolean;
  fullscreen: boolean;
  /** Play inside Kuro's window; off = a separate mpv window. */
  embeddedPlayer: boolean;
  titleLanguage: "english" | "romaji";
  /** Shown in the MyAnimeList tab. */
  malUsername: string | null;
}

/** One anime on your MyAnimeList list. */
export interface MalEntry {
  id: number;
  title: string;
  titleEnglish: string | null;
  /** 1 watching, 2 completed, 3 on hold, 4 dropped, 6 plan to watch */
  status: number;
  /** 0 = not scored */
  score: number;
  watched: number;
  /** 0 = not known yet */
  episodes: number;
  format: string;
  /** 1 airing, 2 finished, 3 not yet aired */
  airing: number;
  year: number | null;
  rewatching: boolean;
  updatedAt: number;
  coverUrl: string | null;
  coverPath: string | null;
}

export interface MalList {
  username: string;
  fetchedAt: number;
  entries: MalEntry[];
}

export interface MalView {
  username: string | null;
  /** Fresh when `online`, otherwise the saved copy (if any). */
  list: MalList | null;
  online: boolean;
  offline: boolean;
  error: string | null;
}

/** Physical pixels inside the window, for the in-window player. */
export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface SettingsView extends Settings {
  mpvFound: string | null;
  dataDir: string;
}

export interface FetchReport {
  matched: number;
  unmatched: string[];
  errors: string[];
  offline: boolean;
}

export interface FetchProgress {
  done: number;
  total: number;
  title: string;
  matched: string | null;
}

async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  return inTauri ? tauriInvoke<T>(cmd, args) : browserPreview<T>(cmd);
}

/** `npm run dev` in a plain browser: no Rust side, so serve demo data (window.__KURO_MOCK__) or nothing. */
function browserPreview<T>(cmd: string): Promise<T> {
  const mock = (window as any).__KURO_MOCK__ ?? {};
  const empty: Record<string, unknown> = {
    get_library: mock.library ?? { franchises: [], continueWatching: [], unlinkedList: 0 },
    get_settings: mock.settings ?? {
      folders: [],
      mpvPath: null,
      preferDub: false,
      fullscreen: true,
      embeddedPlayer: true,
      titleLanguage: "english",
      malUsername: null,
      mpvFound: null,
      dataDir: "(browser preview)",
    },
    search_anime: [],
    mal_list: mock.mal ?? { username: null, list: null, online: false, offline: false, error: null },
    fetch_metadata: { matched: 0, unmatched: [], errors: [], offline: false },
  };
  return Promise.resolve(empty[cmd] as T);
}

export const api = {
  library: () => invoke<LibraryView>("get_library"),
  settings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  fetchMetadata: (force = false) => invoke<FetchReport>("fetch_metadata", { force }),
  search: (query: string) => invoke<Media[]>("search_anime", { query }),
  setMatch: (entryKey: string, anilistId: number | null) => invoke<void>("set_match", { entryKey, anilistId }),
  addToList: (anilistId: number) => invoke<void>("add_to_list", { anilistId }),
  removeFromList: (anilistId: number) => invoke<void>("remove_from_list", { anilistId }),
  setWatched: (paths: string[], watched: boolean) => invoke<void>("set_watched", { paths, watched }),
  /** With `bounds`, mpv draws into that part of Kuro's window; without, it opens its own window. */
  play: (entryKey: string, path: string, dub: boolean, bounds?: Bounds) =>
    invoke<void>("play", { entryKey, path, dub, bounds: bounds ?? null }),
  playerBounds: (bounds: Bounds) => invoke<void>("player_bounds", { bounds }),
  playerCommand: (args: unknown[]) => invoke<void>("player_command", { args }),
  playerPip: (on: boolean) => invoke<void>("player_pip", { on }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  /** Your MyAnimeList list: with `refresh`, downloaded first (falls back to the saved copy). */
  malList: (refresh: boolean) => invoke<MalView>("mal_list", { refresh }),
  /** Username or list link; "" clears it. Returns the cleaned-up username. */
  setMalUser: (input: string) => invoke<string | null>("set_mal_user", { input }),
  openMal: (id: number) => invoke<void>("open_mal", { id }),
  pickFolder: async (): Promise<string | null> =>
    inTauri ? ((await open({ directory: true, multiple: false })) as string | null) : null,
  pickMpv: async (): Promise<string | null> =>
    inTauri
      ? ((await open({ multiple: false, filters: [{ name: "mpv", extensions: ["exe"] }] })) as string | null)
      : null,
};

/** Like `on`, but resolves once the listener is registered, so no early event is missed. */
export async function onReady<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  if (!inTauri) return () => {};
  const off = await listen<T>(event, (e) => handler(e.payload));
  return off;
}

/** Subscribe to an event from Rust; returns an unsubscribe function. */
export function on<T>(event: string, handler: (payload: T) => void): () => void {
  if (!inTauri) return () => {};
  let off: UnlistenFn | null = null;
  let closed = false;
  listen<T>(event, (e) => handler(e.payload)).then((f) => (closed ? f() : (off = f)));
  return () => {
    closed = true;
    off?.();
  };
}

/** Local cached image when we have one, otherwise the online URL. */
export function img(path: string | null | undefined, url: string | null | undefined): string | null {
  if (path && inTauri) return convertFileSrc(path);
  return url ?? null;
}

export function mediaTitle(m: Media | null | undefined, lang: string, fallback = ""): string {
  if (!m) return fallback;
  return (lang === "romaji" ? m.titleRomaji ?? m.title : m.titleEnglish ?? m.title) || fallback;
}

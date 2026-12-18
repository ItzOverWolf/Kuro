<script lang="ts">
  // The in-window player. mpv draws into a native surface that Rust places over
  // `.stage`; HTML can't be drawn on top of it, so the title sits in a bar above the
  // video and the controls in a bar below it. Their state comes from mpv
  // ("player-prop" events). Fullscreen hides both bars (mpv's own on-screen controls
  // take over there); picture-in-picture shrinks the whole window and leaves a small
  // strip you can drag the mini player by. Dropdowns are native popups, so they open
  // over the video.
  import { onMount, tick } from "svelte";
  import { api, on, onReady, type Bounds } from "./api";
  import { fade } from "svelte/transition";
  import { clock, skipPartAt, skipParts, type Chapter } from "./util";

  let {
    entryKey,
    path,
    dub,
    describe,
    onFailed,
  }: {
    entryKey: string;
    path: string;
    dub: boolean;
    describe: (path: string) => { show: string; episode: string };
    onFailed: (message: string) => void;
  } = $props();

  type Track = {
    id: number;
    type: "video" | "audio" | "sub";
    title?: string;
    lang?: string;
    forced?: boolean;
    external?: boolean;
  };

  let stage: HTMLDivElement;
  let current = $state(path);
  let started = $state(false);
  let fullscreen = $state(false);
  let pip = $state(false);
  const info = $derived(describe(current));

  // What mpv reports.
  let paused = $state(false);
  let time = $state(0);
  let duration = $state(0);
  let volume = $state(100);
  let muted = $state(false);
  let speed = $state(1);
  let aid = $state<number | false>(false);
  let sid = $state<number | false>(false);
  let tracks = $state<Track[]>([]);
  let chapters = $state<Chapter[]>([]);
  let playlistPos = $state(0);
  let playlistCount = $state(1);
  /** Position under the seek bar while you drag it. */
  let dragging = $state<number | null>(null);

  function onProp({ name, value }: { name: string; value: any }) {
    const id = (v: any) => (typeof v === "number" ? v : false);
    switch (name) {
      case "path": if (typeof value === "string") current = value; break;
      case "pause": paused = !!value; break;
      case "time-pos": if (typeof value === "number") time = value; break;
      case "duration": duration = typeof value === "number" ? value : 0; break;
      case "volume": if (typeof value === "number") volume = value; break;
      case "mute": muted = !!value; break;
      case "speed": if (typeof value === "number") speed = value; break;
      case "aid": aid = id(value); break;
      case "sid": sid = id(value); break;
      case "track-list": tracks = Array.isArray(value) ? value : []; break;
      case "chapter-list": chapters = Array.isArray(value) ? value : []; break;
      case "playlist-pos": if (typeof value === "number") playlistPos = value; break;
      case "playlist-count": if (typeof value === "number") playlistCount = value; break;
    }
  }

  const audioTracks = $derived(tracks.filter((t) => t.type === "audio"));
  const subTracks = $derived(tracks.filter((t) => t.type === "sub"));
  const shownTime = $derived(dragging ?? time);

  /** The opening and ending, from the file's chapter names; the Skip button shows only
   *  while one of them plays. */
  const parts = $derived(skipParts(chapters, duration));
  const skipping = $derived(skipPartAt(parts, time));

  function bounds(): Bounds {
    const r = stage.getBoundingClientRect();
    const k = window.devicePixelRatio || 1;
    return {
      x: Math.round(r.left * k),
      y: Math.round(r.top * k),
      width: Math.round(r.width * k),
      height: Math.round(r.height * k),
    };
  }

  // One placement in flight at a time, always ending with the latest layout: two
  // concurrent calls can reach Rust out of order and leave the video at a stale size.
  let placing = false;
  let again = false;
  async function place() {
    if (!started) return;
    if (placing) {
      again = true;
      return;
    }
    placing = true;
    do {
      again = false;
      await api.playerBounds(bounds()).catch(() => {});
    } while (again);
    placing = false;
  }

  function command(...args: unknown[]) {
    api.playerCommand(args).catch(() => {});
  }

  function stop() {
    api.playerCommand(["quit"]).catch(() => onFailed("")); // nothing playing: just close
  }

  /** Jump to the end of the opening or ending playing now. An ending that runs to the end
   *  of the file finishes it: the episode counts as watched and the next one starts (mpv
   *  only finishes a file while playing, so this also unpauses).
   *  Button seeks are exact; mpv's default seek lands on the nearest keyframe. */
  function skip() {
    if (!skipping) return;
    if (skipping.end >= duration - 1) {
      command("set_property", "pause", false);
      command("seek", 100, "absolute-percent+exact");
    } else command("seek", skipping.end, "absolute+exact");
  }

  // Seek bar: preview while dragging (keyframe seeks are fast), exact seek on release.
  let seekQueued = false;
  function seekInput(v: number) {
    dragging = v;
    if (seekQueued) return;
    seekQueued = true;
    requestAnimationFrame(() => {
      seekQueued = false;
      if (dragging != null) command("seek", dragging, "absolute+keyframes");
    });
  }
  function seekDone(v: number) {
    command("seek", v, "absolute");
    time = v;
    dragging = null;
  }

  function setVolume(v: number) {
    volume = v;
    command("set_property", "volume", v);
    if (muted && v > 0) command("set_property", "mute", false);
  }

  function setTrack(prop: "aid" | "sid", value: string) {
    command("set_property", prop, value === "no" ? "no" : Number(value));
  }

  const SPEEDS = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
  const speeds = $derived(
    SPEEDS.some((s) => Math.abs(s - speed) < 0.001) ? SPEEDS : [...SPEEDS, Math.round(speed * 100) / 100].sort((a, b) => a - b)
  );

  const LANGS: Record<string, string> = {
    ja: "Japanese", jp: "Japanese", jpn: "Japanese", jap: "Japanese",
    en: "English", eng: "English", enm: "English",
    es: "Spanish", spa: "Spanish", pt: "Portuguese", por: "Portuguese",
    fr: "French", fre: "French", fra: "French", de: "German", ger: "German", deu: "German",
    it: "Italian", ita: "Italian", ru: "Russian", rus: "Russian", ar: "Arabic", ara: "Arabic",
    zh: "Chinese", chi: "Chinese", zho: "Chinese", ko: "Korean", kor: "Korean", und: "",
  };
  function trackLabel(t: Track): string {
    const lang = t.lang ? (LANGS[t.lang.toLowerCase()] ?? t.lang.toUpperCase()) : "";
    const title = t.title?.trim() ?? "";
    const parts = [title, lang && !title.toLowerCase().includes(lang.toLowerCase().slice(0, 3)) ? lang : ""];
    let label = parts.filter(Boolean).join(" · ") || `Track ${t.id}`;
    if (t.forced && !/forced|sign/i.test(label)) label += " (forced)";
    return label;
  }

  // Keyboard focus stays with this page (not mpv's native window), so pass keys on to
  // mpv: its shortcuts (and kuro.lua's Ctrl+P / Ctrl+D) work as in a normal mpv window.
  const NAMES: Record<string, string> = {
    " ": "SPACE",
    ArrowLeft: "LEFT",
    ArrowRight: "RIGHT",
    ArrowUp: "UP",
    ArrowDown: "DOWN",
    Escape: "ESC",
    Enter: "ENTER",
    PageUp: "PGUP",
    PageDown: "PGDWN",
    Home: "HOME",
    End: "END",
    Backspace: "BS",
    Delete: "DEL",
  };
  function onKey(e: KeyboardEvent) {
    // A focused dropdown keeps its keys, so it can be used from the keyboard.
    if (e.target instanceof HTMLSelectElement) return;
    const name = NAMES[e.key] ?? (e.key.length === 1 ? e.key : null);
    if (!name || !started) return;
    const mods = (e.ctrlKey ? "ctrl+" : "") + (e.altKey ? "alt+" : "") + (e.shiftKey && name.length > 1 ? "shift+" : "");
    e.preventDefault();
    e.stopPropagation();
    command("keypress", mods + (e.ctrlKey || e.altKey ? name.toLowerCase() : name));
  }

  $effect(() => {
    fullscreen;
    pip;
    tick().then(place);
  });

  onMount(() => {
    const offs = [
      on<{ path: string }>("progress", (p) => (current = p.path)),
      on<boolean>("player-fullscreen", (v) => (fullscreen = v)),
      on<boolean>("player-pip", (v) => (pip = v)),
    ];
    const resize = new ResizeObserver(place);
    resize.observe(stage);
    window.addEventListener("keydown", onKey, true);
    // The library underneath would show scrollbars in the small picture-in-picture window.
    document.documentElement.style.overflow = "hidden";
    let offProps: (() => void) | null = null;
    let closed = false;
    (async () => {
      // Listen first: mpv reports its whole state the moment it starts.
      const off = await onReady<{ name: string; value: unknown }>("player-prop", onProp);
      if (closed) return off();
      offProps = off;
      await tick();
      try {
        await api.play(entryKey, path, dub, bounds());
        started = true;
        place();
      } catch (e) {
        onFailed(String(e));
      }
    })();
    return () => {
      closed = true;
      offProps?.();
      offs.forEach((off) => off());
      resize.disconnect();
      window.removeEventListener("keydown", onKey, true);
      document.documentElement.style.overflow = "";
    };
  });
</script>

{#snippet playIcon()}
  {#if paused}
    <svg viewBox="0 0 24 24"><path d="M7 4.5v15l13-7.5z" fill="currentColor" /></svg>
  {:else}
    <svg viewBox="0 0 24 24"><path d="M6.5 4.5h4v15h-4zM13.5 4.5h4v15h-4z" fill="currentColor" /></svg>
  {/if}
{/snippet}

<div class="player" class:pip class:fullscreen>
  {#if pip}
    <div class="strip" data-tauri-drag-region>
      <button class="mini" title={paused ? "Play (Space)" : "Pause (Space)"} onclick={() => command("cycle", "pause")}>
        {@render playIcon()}
      </button>
      <span class="strip-title" data-tauri-drag-region>{info.show}{info.episode ? ` · ${info.episode}` : ""}</span>
      <button class="mini" title="Back to full size (Ctrl+P)" onclick={() => api.playerPip(false)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" /></svg>
      </button>
      <button class="mini" title="Stop" onclick={stop}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 6l12 12M18 6 6 18" /></svg>
      </button>
    </div>
  {:else if !fullscreen}
    <div class="top">
      <button class="icon-btn" title="Back (stops playback)" onclick={stop}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M15 18l-6-6 6-6" /></svg>
      </button>
      <div class="titles">
        <div class="show">{info.show}</div>
        {#if info.episode}<div class="episode">{info.episode}</div>{/if}
      </div>
    </div>
  {/if}

  <div class="stage" bind:this={stage}>
    {#if !started}<span class="spinner"></span>{/if}
  </div>

  {#if !pip && !fullscreen}
    <div class="controls">
      <div class="seek" style="--p: {duration ? (shownTime / duration) * 100 : 0}%">
        <input
          type="range"
          min="0"
          max={duration || 1}
          step="0.1"
          value={shownTime}
          disabled={!duration}
          aria-label="Seek"
          oninput={(e) => seekInput(Number(e.currentTarget.value))}
          onchange={(e) => seekDone(Number(e.currentTarget.value))}
        />
        {#each chapters as c}
          {#if duration && c.time > 0.5}<i class="tick" style="left: {(c.time / duration) * 100}%" title={c.title}></i>{/if}
        {/each}
      </div>

      <div class="row">
        <button class="icon-btn play" title={paused ? "Play (Space)" : "Pause (Space)"} onclick={() => command("cycle", "pause")}>
          {@render playIcon()}
        </button>
        {#if playlistCount > 1}
          <button class="icon-btn" title="Previous episode" disabled={playlistPos <= 0} onclick={() => command("playlist-prev")}>
            <svg viewBox="0 0 24 24"><path d="M6 5h2.5v14H6zM19 5v14L9 12z" fill="currentColor" /></svg>
          </button>
          <button class="icon-btn" title="Next episode" disabled={playlistPos >= playlistCount - 1} onclick={() => command("playlist-next")}>
            <svg viewBox="0 0 24 24"><path d="M15.5 5H18v14h-2.5zM5 5v14l10-7z" fill="currentColor" /></svg>
          </button>
        {/if}
        <button class="icon-btn" title="Back 10 seconds" onclick={() => command("seek", -10, "relative+exact")}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 12a8 8 0 1 0 2.4-5.7" /><path d="M4 4v4h4" /><text x="12" y="15.5" text-anchor="middle" font-size="7.5" font-weight="700" fill="currentColor" stroke="none">10</text></svg>
        </button>
        <button class="icon-btn" title="Forward 10 seconds" onclick={() => command("seek", 10, "relative+exact")}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M20 12a8 8 0 1 1-2.4-5.7" /><path d="M20 4v4h-4" /><text x="12" y="15.5" text-anchor="middle" font-size="7.5" font-weight="700" fill="currentColor" stroke="none">10</text></svg>
        </button>

        <div class="volume">
          <button class="icon-btn" title={muted ? "Unmute (M)" : "Mute (M)"} onclick={() => command("cycle", "mute")}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
              <path d="M4 9h4l5-4v14l-5-4H4z" fill="currentColor" stroke="none" />
              {#if muted || volume === 0}
                <path d="M16 9.5l5 5M21 9.5l-5 5" />
              {:else}
                <path d="M16 9a4 4 0 0 1 0 6" />{#if volume > 50}<path d="M18.5 6.5a7.5 7.5 0 0 1 0 11" />{/if}
              {/if}
            </svg>
          </button>
          <input
            class="vol"
            type="range"
            min="0"
            max="100"
            step="1"
            value={muted ? 0 : Math.min(100, volume)}
            style="--p: {muted ? 0 : Math.min(100, volume)}%"
            aria-label="Volume"
            title="Volume {Math.round(volume)}%"
            oninput={(e) => setVolume(Number(e.currentTarget.value))}
          />
        </div>

        <span class="time">{clock(shownTime)} <span class="faint">/ {clock(duration)}</span></span>

        <div class="grow"></div>

        {#if skipping}
          <button
            class="btn primary skip"
            title={skipping.kind === "intro" ? "Skip the opening" : "Skip the ending"}
            onclick={skip}
            transition:fade={{ duration: 150 }}
          >
            {skipping.kind === "intro" ? "Skip intro" : "Skip outro"}
            <svg viewBox="0 0 24 24"><path d="M4 5v14l9-7zM13 5v14l9-7z" fill="currentColor" /></svg>
          </button>
        {/if}

        <button class="btn ghost" title="Switch Sub / Dub (Ctrl+D)" onclick={() => command("script-message", "kuro-dub-toggle")}>Sub / Dub</button>

        <label class="pick" title="Playback speed">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 13l4-4" /><path d="M3.5 17a9 9 0 1 1 17 0" /></svg>
          <select value={String(speeds.find((s) => Math.abs(s - speed) < 0.001) ?? speed)} onchange={(e) => command("set_property", "speed", Number(e.currentTarget.value))}>
            {#each speeds as s}<option value={String(s)}>{s === 1 ? "Normal" : `${s}×`}</option>{/each}
          </select>
        </label>

        {#if audioTracks.length > 1}
          <label class="pick" title="Audio">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 14v-2a9 9 0 0 1 18 0v2" /><rect x="3" y="14" width="4" height="6" rx="1.5" /><rect x="17" y="14" width="4" height="6" rx="1.5" /></svg>
            <select value={aid === false ? "no" : String(aid)} onchange={(e) => setTrack("aid", e.currentTarget.value)}>
              {#each audioTracks as t (t.id)}<option value={String(t.id)}>{trackLabel(t)}</option>{/each}
            </select>
          </label>
        {/if}

        {#if subTracks.length}
          <label class="pick" title="Subtitles">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="5" width="18" height="14" rx="2" /><path d="M7 15h4M13 15h4M7 11h10" /></svg>
            <select value={sid === false ? "no" : String(sid)} onchange={(e) => setTrack("sid", e.currentTarget.value)}>
              <option value="no">Off</option>
              {#each subTracks as t (t.id)}<option value={String(t.id)}>{trackLabel(t)}</option>{/each}
            </select>
          </label>
        {/if}

        <button class="icon-btn" title="Mini player (Ctrl+P)" onclick={() => api.playerPip(true)}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="4" width="20" height="16" rx="2" /><rect x="12" y="11" width="7" height="6" rx="1" fill="currentColor" /></svg>
        </button>
        <button class="icon-btn" title="Fullscreen (F)" onclick={() => command("cycle", "fullscreen")}>
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></svg>
        </button>
      </div>
    </div>
  {/if}
</div>

<style>
  .player {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    flex-direction: column;
    background: #000;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 16px;
    border-bottom: 1px solid var(--line);
    flex: none;
  }
  .titles {
    flex: 1;
    min-width: 0;
    line-height: 1.25;
  }
  .show {
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .episode {
    color: var(--text-dim);
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ---- control bar under the video ---- */
  .controls {
    flex: none;
    padding: 4px 14px 8px;
    border-top: 1px solid var(--line);
    background: #050506;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 44px;
  }
  .row .icon-btn:disabled {
    opacity: 0.35;
  }
  .play {
    color: var(--text);
  }
  .play svg {
    width: 20px;
    height: 20px;
  }
  .grow {
    flex: 1;
  }
  .time {
    margin-left: 10px;
    font-size: 13px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* seek bar */
  .seek {
    position: relative;
    height: 18px;
    display: flex;
    align-items: center;
  }
  input[type="range"] {
    appearance: none;
    background: transparent;
    margin: 0;
    cursor: pointer;
    height: 18px;
  }
  .seek input {
    width: 100%;
  }
  input[type="range"]::-webkit-slider-runnable-track {
    height: 5px;
    border-radius: 3px;
    background: linear-gradient(to right, var(--accent) var(--p), rgba(255, 255, 255, 0.16) var(--p));
  }
  input[type="range"]::-webkit-slider-thumb {
    appearance: none;
    width: 13px;
    height: 13px;
    margin-top: -4px;
    border-radius: 50%;
    background: #fff;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .seek:hover input::-webkit-slider-thumb,
  .volume:hover input::-webkit-slider-thumb,
  input[type="range"]:focus-visible::-webkit-slider-thumb {
    opacity: 1;
  }
  .seek input:disabled {
    cursor: default;
  }
  .tick {
    position: absolute;
    top: 50%;
    width: 2px;
    height: 5px;
    transform: translate(-1px, -50%);
    background: rgba(0, 0, 0, 0.75);
    pointer-events: none;
  }

  /* volume */
  .volume {
    display: flex;
    align-items: center;
    margin-left: 6px;
  }
  .vol {
    width: 90px;
  }

  .skip {
    height: 32px;
    padding: 0 12px;
    margin-right: 4px;
  }
  .skip svg {
    width: 14px;
    height: 14px;
  }
  .row .btn.ghost {
    height: 32px;
    padding: 0 12px;
  }

  /* dropdowns: speed, audio, subtitles */
  .pick {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 4px 0 10px;
    margin-left: 4px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--line);
    color: var(--text-dim);
  }
  .pick:hover {
    border-color: var(--surface-3);
    color: var(--text);
  }
  .pick svg {
    width: 16px;
    height: 16px;
    flex: none;
  }
  .pick select {
    max-width: 170px;
    height: 30px;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
    font-size: 13px;
    text-overflow: ellipsis;
    cursor: pointer;
  }
  .pick select option {
    background: var(--surface-2);
  }
  @media (max-width: 1180px) {
    .vol,
    .time .faint {
      display: none;
    }
    .pick select {
      max-width: 110px;
    }
  }

  /* Must match PIP_BAR in src-tauri/src/player.rs. */
  .strip {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 30px;
    padding: 0 4px;
    background: #0b0b0d;
    flex: none;
    cursor: grab;
  }
  .strip-title {
    flex: 1;
    min-width: 0;
    padding-left: 4px;
    font-size: 12px;
    color: var(--text-dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mini {
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    border-radius: 6px;
    color: var(--text-dim);
  }
  .mini:hover {
    color: var(--text);
    background: var(--surface-2);
  }
  .mini svg {
    width: 14px;
    height: 14px;
  }
  .stage {
    flex: 1;
    min-height: 0;
    display: grid;
    place-items: center;
    background: #000;
  }
</style>

<script lang="ts">
  // The in-window player. mpv draws into a native surface that Rust places over
  // `.stage`; HTML can't be drawn on top of it, so the controls live in the bar above.
  // Fullscreen hides the bar; picture-in-picture shrinks the whole window and turns the
  // bar into a small strip you can drag the mini player by.
  import { onMount, tick } from "svelte";
  import { api, on, type Bounds } from "./api";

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

  let stage: HTMLDivElement;
  let current = $state(path);
  let started = $state(false);
  let fullscreen = $state(false);
  let pip = $state(false);
  const info = $derived(describe(current));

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
    (async () => {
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
      offs.forEach((off) => off());
      resize.disconnect();
      window.removeEventListener("keydown", onKey, true);
      document.documentElement.style.overflow = "";
    };
  });
</script>

<div class="player" class:pip class:fullscreen>
  {#if pip}
    <div class="strip" data-tauri-drag-region>
      <span class="strip-title" data-tauri-drag-region>{info.show}{info.episode ? ` · ${info.episode}` : ""}</span>
      <button class="mini" title="Back to full size (Ctrl+P)" onclick={() => api.playerPip(false)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" /></svg>
      </button>
      <button class="mini" title="Stop" onclick={stop}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M6 6l12 12M18 6 6 18" /></svg>
      </button>
    </div>
  {:else if !fullscreen}
    <div class="controls">
      <button class="icon-btn" title="Back (stops playback)" onclick={stop}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M15 18l-6-6 6-6" /></svg>
      </button>
      <div class="titles">
        <div class="show">{info.show}</div>
        {#if info.episode}<div class="episode">{info.episode}</div>{/if}
      </div>
      <div class="hint faint">Space pause · ←/→ seek · J subtitles · [ ] speed</div>
      <button class="btn ghost" title="Switch Sub / Dub (Ctrl+D)" onclick={() => command("script-message", "kuro-dub-toggle")}>
        Sub / Dub
      </button>
      <button class="icon-btn" title="Mini player (Ctrl+P)" onclick={() => api.playerPip(true)}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="2" y="4" width="20" height="16" rx="2" /><rect x="12" y="11" width="7" height="6" rx="1" fill="currentColor" /></svg>
      </button>
      <button class="icon-btn" title="Fullscreen (F)" onclick={() => command("cycle", "fullscreen")}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></svg>
      </button>
    </div>
  {/if}
  <div class="stage" bind:this={stage}>
    {#if !started}<span class="spinner"></span>{/if}
  </div>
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
  .controls {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 56px;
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
  .hint {
    font-size: 12px;
    white-space: nowrap;
    margin-right: 6px;
  }
  @media (max-width: 1100px) {
    .hint {
      display: none;
    }
  }
  /* Must match PIP_BAR in src-tauri/src/player.rs. */
  .strip {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 30px;
    padding: 0 4px 0 10px;
    background: #0b0b0d;
    flex: none;
    cursor: grab;
  }
  .strip-title {
    flex: 1;
    min-width: 0;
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

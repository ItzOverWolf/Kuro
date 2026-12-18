<script lang="ts">
  import { onMount } from "svelte";
  import {
    api,
    on,
    inTauri,
    mediaTitle,
    type FetchProgress,
    type FranchiseView,
    type LibraryView,
    type Media,
    type Progress,
    type SettingsView,
  } from "./lib/api";
  import Library from "./lib/Library.svelte";
  import Detail from "./lib/Detail.svelte";
  import SettingsPage from "./lib/Settings.svelte";
  import SearchModal from "./lib/SearchModal.svelte";
  import Player from "./lib/Player.svelte";
  import MalList from "./lib/MalList.svelte";

  type View = { name: "library" } | { name: "detail"; key: string } | { name: "mal" } | { name: "settings" };
  type Playing = { entryKey: string; path: string; dub: boolean };

  let lib = $state<LibraryView | null>(null);
  let settings = $state<SettingsView | null>(null);
  let view = $state<View>({ name: "library" });
  let query = $state("");
  let fetching = $state<FetchProgress | null>(null);
  let toast = $state<{ text: string; error: boolean } | null>(null);
  let adding = $state(false);
  /** Set while the in-window player is open. */
  let playing = $state<Playing | null>(null);
  let toastTimer: number | undefined;
  let mainEl: HTMLElement | undefined = $state();

  // Every page change starts at the top.
  $effect(() => {
    view;
    mainEl?.scrollTo(0, 0);
  });

  const tiles = $derived<FranchiseView[]>(lib?.franchises ?? []);
  const current = $derived(
    view.name === "detail" ? tiles.find((t) => t.key === (view as { key: string }).key) ?? null : null
  );
  const lang = $derived(settings?.titleLanguage ?? "english");

  function notify(text: string, error = false) {
    toast = { text, error };
    clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => (toast = null), error ? 7000 : 3500);
  }

  async function reload() {
    try {
      lib = await api.library();
    } catch (e) {
      notify(String(e), true);
    }
  }

  async function fetchInfo(force = false) {
    if (fetching) return;
    fetching = { done: 0, total: 0, title: "", matched: null };
    try {
      const r = await api.fetchMetadata(force);
      if (r.offline) notify("You're offline. Info will be fetched next time you're connected.");
      else if (r.errors.length) notify(r.errors[0], true);
      else if (r.matched || r.unmatched.length)
        notify(
          `Found info for ${r.matched} ${r.matched === 1 ? "title" : "titles"}` +
            (r.unmatched.length ? ` · ${r.unmatched.length} need a manual match` : "")
        );
    } catch (e) {
      notify(String(e), true);
    }
    fetching = null;
    await reload();
  }

  async function play(entryKey: string, path: string, dub: boolean) {
    // Inside Kuro: the Player opens, measures where the video goes, then starts mpv.
    if (inTauri && settings?.embeddedPlayer !== false) {
      playing = { entryKey, path, dub };
      return;
    }
    try {
      await api.play(entryKey, path, dub);
    } catch (e) {
      notify(String(e), true);
    }
  }

  /** Show and episode names for the player bar. */
  function describe(path: string): { show: string; episode: string } {
    for (const f of lib?.franchises ?? [])
      for (const e of f.entries) {
        const ep = e.episodes.find((x) => x.path === path) ?? e.extras.find((x) => x.path === path);
        if (!ep) continue;
        const show = mediaTitle(e.media, lang, e.title);
        const parts = [ep.number != null ? `Episode ${ep.number}` : null, ep.title && ep.title !== show ? ep.title : null];
        return { show, episode: parts.filter(Boolean).join(" · ") };
      }
    return { show: path.split(/[\\/]/).pop() ?? "", episode: "" };
  }

  async function addFolder(kind: "library" | "show") {
    if (!settings) return;
    const path = await api.pickFolder();
    if (!path) return;
    if (settings.folders.some((f) => f.path === path)) return notify("That folder is already in your library");
    settings.folders = [...settings.folders, { path, kind }];
    await api.saveSettings(settings);
    await reload();
    fetchInfo();
  }

  async function addToList(m: Media) {
    adding = false;
    try {
      await api.addToList(m.id);
      notify(`Added ${m.title} to your list`);
      await reload();
    } catch (e) {
      notify(String(e), true);
    }
  }

  function patchProgress(path: string, progress: Progress) {
    if (!lib) return;
    for (const f of lib.franchises)
      for (const e of f.entries)
        for (const ep of e.episodes) if (ep.path === path) ep.progress = progress;
  }

  onMount(() => {
    const offs = [
      on<{ path: string; progress: Progress }>("progress", (p) => patchProgress(p.path, p.progress)),
      on("player-closed", () => {
        playing = null;
        reload();
      }),
      on<FetchProgress>("metadata-progress", (p) => (fetching = p)),
    ];
    (async () => {
      settings = await api.settings();
      await reload();
      // Anything never looked up (first run, new downloads, list shows not grouped yet) gets its info now.
      if (lib?.unlinkedList || lib?.franchises.some((f) => f.entries.some((e) => !e.matchChecked))) fetchInfo();
    })();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && view.name === "detail" && !adding && !playing) view = { name: "library" };
    };
    window.addEventListener("keydown", onKey);
    return () => {
      offs.forEach((off) => off());
      window.removeEventListener("keydown", onKey);
    };
  });
</script>

<header class="topbar">
  <button class="brand" onclick={() => (view = { name: "library" })} title="Library">
    <span class="mark">黒</span>
    <span class="word">KURO</span>
  </button>
  <nav>
    <button class:on={view.name === "library" || view.name === "detail"} onclick={() => (view = { name: "library" })}>Library</button>
    <button class:on={view.name === "mal"} onclick={() => (view = { name: "mal" })}>MyAnimeList</button>
    <button class:on={view.name === "settings"} onclick={() => (view = { name: "settings" })}>Settings</button>
  </nav>

  <div class="grow"></div>

  {#if fetching}
    <div class="fetching" title={fetching.title}>
      <span class="spinner"></span>
      {fetching.total ? `Fetching info ${fetching.done}/${fetching.total}` : "Fetching info…"}
    </div>
  {/if}

  <label class="search">
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg>
    <input
      placeholder="Search your library"
      bind:value={query}
      onfocus={() => view.name !== "library" && (view = { name: "library" })}
    />
  </label>
  <button class="icon-btn" title="Fetch missing info" onclick={() => fetchInfo(false)} disabled={!!fetching}>
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 12a9 9 0 1 1-2.64-6.36" /><path d="M21 3v6h-6" /></svg>
  </button>
  <button class="btn" onclick={() => (adding = true)}>
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4"><path d="M12 5v14M5 12h14" /></svg>
    Add anime
  </button>
</header>

<main bind:this={mainEl}>
  {#if view.name === "settings" && settings}
    <SettingsPage
      bind:settings
      onChanged={reload}
      onAddFolder={addFolder}
      onRefetch={() => fetchInfo(true)}
    />
  {:else if view.name === "mal"}
    <MalList
      {lang}
      {tiles}
      onOpen={(key) => (view = { name: "detail", key })}
      onUserChanged={async () => (settings = await api.settings())}
      {notify}
    />
  {:else if view.name === "detail" && current}
    {#key current.key}
      <Detail
        franchise={current}
        {lang}
        preferDub={settings?.preferDub ?? false}
        onBack={() => (view = { name: "library" })}
        onPlay={play}
        onChanged={reload}
        {notify}
      />
    {/key}
  {:else if lib}
    <Library
      {lib}
      {tiles}
      {query}
      hasFolders={(settings?.folders.length ?? 0) > 0}
      onOpen={(key) => (view = { name: "detail", key })}
      onPlay={play}
      onAddFolder={addFolder}
    />
  {/if}
</main>

{#if adding}
  <SearchModal heading="Add to my list" hint="Shows you track but haven't downloaded yet." onPick={addToList} onClose={() => (adding = false)} />
{/if}

{#if playing}
  <Player
    {...playing}
    {describe}
    onFailed={(message) => {
      playing = null;
      if (message) notify(message, true);
    }}
  />
{/if}

{#if toast}
  <div class="toast" class:error={toast.error}>{toast.text}</div>
{/if}

<style>
  .topbar {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 60px;
    padding: 0 24px;
    border-bottom: 1px solid var(--line);
    background: rgba(0, 0, 0, 0.85);
    backdrop-filter: blur(16px);
    position: relative;
    z-index: 5;
    flex: none;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-right: 18px;
  }
  .mark {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: 8px;
    background: var(--text);
    color: #000;
    font-weight: 800;
    font-size: 17px;
  }
  .word {
    font-family: var(--font-display);
    font-weight: 800;
    letter-spacing: 0.22em;
    font-size: 14px;
  }
  nav {
    display: flex;
    gap: 4px;
  }
  nav button {
    height: 34px;
    padding: 0 14px;
    border-radius: var(--radius-sm);
    color: var(--text-dim);
    font-weight: 600;
  }
  nav button:hover {
    color: var(--text);
  }
  nav button.on {
    color: var(--text);
    background: var(--surface);
  }
  .grow {
    flex: 1;
  }
  .fetching {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-dim);
    font-size: 13px;
    margin-right: 6px;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 280px;
    height: 36px;
    padding: 0 12px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
    color: var(--text-faint);
    transition: border-color 0.15s;
  }
  .search:focus-within {
    border-color: var(--surface-3);
    color: var(--text-dim);
  }
  .search svg {
    width: 16px;
    height: 16px;
    flex: none;
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--text);
  }
  main {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    position: relative;
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 28px;
    transform: translateX(-50%);
    max-width: min(640px, 90vw);
    padding: 11px 18px;
    border-radius: var(--radius);
    background: var(--surface-2);
    border: 1px solid var(--surface-3);
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.6);
    z-index: 50;
    animation: rise 0.2s ease-out;
  }
  .toast.error {
    border-color: rgba(255, 107, 107, 0.5);
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translate(-50%, 8px);
    }
  }
</style>

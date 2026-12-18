<script lang="ts">
  import { onMount } from "svelte";
  import { api, img, type FranchiseView, type MalEntry, type MalView } from "./api";
  import { hue, timeAgo } from "./util";

  let {
    lang,
    tiles,
    onOpen,
    onUserChanged,
    notify,
  }: {
    lang: string;
    /** Library tiles, to link list entries to shows you have in Kuro. */
    tiles: FranchiseView[];
    onOpen: (key: string) => void;
    onUserChanged: () => void;
    notify: (text: string, error?: boolean) => void;
  } = $props();

  const STATUSES: [number, string, string][] = [
    [1, "Watching", "#4ade80"],
    [2, "Completed", "#60a5fa"],
    [3, "On hold", "#facc15"],
    [4, "Dropped", "#f87171"],
    [6, "Plan to watch", "#a1a1aa"],
  ];
  const statusName = (s: number) => STATUSES.find(([id]) => id === s)?.[1] ?? "";
  const statusColor = (s: number) => STATUSES.find(([id]) => id === s)?.[2] ?? "#a1a1aa";

  type Sort = "updated" | "title" | "score";
  let view = $state<MalView | null>(null);
  let refreshing = $state(false);
  let status = $state<number>(Number(localStorage.getItem("kuro.mal.status") ?? 0));
  let sort = $state<Sort>((localStorage.getItem("kuro.mal.sort") as Sort) ?? "updated");
  let filter = $state("");
  let userInput = $state("");
  let userError = $state("");
  let broken = $state<Record<number, boolean>>({});
  $effect(() => {
    localStorage.setItem("kuro.mal.status", String(status));
    localStorage.setItem("kuro.mal.sort", sort);
  });

  const entries = $derived(view?.list?.entries ?? []);
  const title = (e: MalEntry) => (lang === "english" && e.titleEnglish) || e.title;

  /** MyAnimeList id → the library tile that has it. */
  const inKuro = $derived.by(() => {
    const out = new Map<number, { key: string; downloaded: boolean }>();
    for (const t of tiles)
      for (const e of t.entries) {
        const id = e.media?.idMal;
        if (!id) continue;
        const seen = out.get(id);
        if (!seen || (!seen.downloaded && !e.onList)) out.set(id, { key: t.key, downloaded: !e.onList });
      }
    return out;
  });

  const counts = $derived.by(() => {
    const c = new Map<number, number>();
    for (const e of entries) c.set(e.status, (c.get(e.status) ?? 0) + 1);
    return c;
  });

  const shown = $derived.by(() => {
    const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
    const list = entries.filter(
      (e) =>
        (!status || e.status === status) &&
        words.every((w) => `${e.title} ${e.titleEnglish ?? ""}`.toLowerCase().includes(w))
    );
    const byTitle = (a: MalEntry, b: MalEntry) => title(a).localeCompare(title(b));
    if (sort === "title") return list.sort(byTitle);
    if (sort === "score") return list.sort((a, b) => b.score - a.score || byTitle(a, b));
    return list.sort((a, b) => b.updatedAt - a.updatedAt || byTitle(a, b));
  });

  function progress(e: MalEntry): string {
    if (e.status === 2 && !e.rewatching) return e.episodes > 1 ? `${e.episodes} eps` : e.format;
    if (e.status === 6) return e.episodes ? `${e.episodes} ${e.episodes === 1 ? "ep" : "eps"}` : e.airing === 3 ? "Not aired yet" : "Airing";
    return `${e.watched} / ${e.episodes || "?"} eps`;
  }

  async function load(refresh: boolean) {
    if (refresh) refreshing = true;
    try {
      const v = await api.malList(refresh);
      view = v;
      if (refresh && v.username) {
        // The pop-up: did we reach MyAnimeList?
        if (v.online) notify(`Online · your MyAnimeList list is up to date (${v.list?.entries.length ?? 0} anime)`);
        else if (v.offline)
          notify(
            v.list
              ? `Offline · showing your list as saved ${timeAgo(v.list.fetchedAt)}`
              : "Offline · connect to the internet once to download your list"
          );
        else if (v.error) notify(v.error, true);
      }
    } catch (e) {
      notify(String(e), true);
    }
    refreshing = false;
  }

  async function setUser(e?: SubmitEvent) {
    e?.preventDefault();
    userError = "";
    try {
      await api.setMalUser(userInput);
      onUserChanged();
      broken = {};
      view = null;
      await load(true);
    } catch (err) {
      userError = String(err);
    }
  }

  async function changeUser() {
    userInput = view?.username ?? "";
    await api.setMalUser("");
    onUserChanged();
    view = { username: null, list: null, online: false, offline: false, error: null };
  }

  function open(e: MalEntry) {
    const k = inKuro.get(e.id);
    if (k) onOpen(k.key);
    else api.openMal(e.id).catch((err) => notify(String(err), true));
  }

  onMount(async () => {
    await load(false); // the saved copy, instantly
    if (view?.username) load(true);
  });
</script>

<div class="page">
  {#if view && !view.username}
    <section class="setup">
      <div class="mark">MAL</div>
      <h1>Your MyAnimeList list</h1>
      <p class="muted">
        Enter your username, or paste the link to your list. Kuro downloads it whenever you're online and keeps the last
        copy, so it still shows offline. Your list has to be public.
      </p>
      <form onsubmit={setUser}>
        <input bind:value={userInput} placeholder="Username or https://myanimelist.net/animelist/…" spellcheck="false" />
        <button class="btn primary" disabled={!userInput.trim()}>Show my list</button>
      </form>
      {#if userError}<p class="error">{userError}</p>{/if}
    </section>
  {:else if view}
    <div class="head">
      <div>
        <h1>MyAnimeList</h1>
        <div class="who muted">
          {view.username}
          <span class="dot">·</span>
          <button class="link" onclick={changeUser}>Change</button>
        </div>
      </div>
      <div class="grow"></div>
      {#if refreshing}
        <span class="conn"><span class="spinner"></span>Checking MyAnimeList…</span>
      {:else if view.online}
        <span class="conn on"><i></i>Online · updated {timeAgo(view.list?.fetchedAt)}</span>
      {:else if view.list}
        <span class="conn"><i></i>{view.offline ? "Offline" : "Saved copy"} · from {timeAgo(view.list.fetchedAt)}</span>
      {/if}
      <button class="icon-btn" title="Download the list again" onclick={() => load(true)} disabled={refreshing}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 12a9 9 0 1 1-2.64-6.36" /><path d="M21 3v6h-6" /></svg>
      </button>
    </div>

    {#if !view.list}
      <div class="empty">
        {#if refreshing}
          <p class="muted">Downloading your list…</p>
        {:else if view.error}
          <p class="error">{view.error}</p>
          <div class="row">
            <button class="btn" onclick={() => load(true)}>Try again</button>
            <button class="btn ghost" onclick={changeUser}>Change username</button>
          </div>
        {:else}
          <p class="muted">You're offline. Kuro will download your list the first time you're connected.</p>
          <button class="btn" onclick={() => load(true)}>Try again</button>
        {/if}
      </div>
    {:else}
      <div class="toolbar">
        <div class="chips">
          <button class="chip" class:on={status === 0} onclick={() => (status = 0)}>All <span class="n">{entries.length}</span></button>
          {#each STATUSES as [id, label, color]}
            {#if counts.get(id)}
              <button class="chip" class:on={status === id} onclick={() => (status = id)}>
                <i style="background: {color}"></i>{label} <span class="n">{counts.get(id)}</span>
              </button>
            {/if}
          {/each}
        </div>
        <div class="grow"></div>
        <input class="filter" bind:value={filter} placeholder="Filter" spellcheck="false" />
        <select bind:value={sort} title="Sort">
          <option value="updated">Recently updated</option>
          <option value="title">Title</option>
          <option value="score">Your score</option>
        </select>
      </div>

      {#if shown.length}
        <div class="grid">
          {#each shown as e (e.id)}
            {@const k = inKuro.get(e.id)}
            {@const cover = img(e.coverPath, e.coverUrl)}
            {@const t = title(e)}
            <button class="item" onclick={() => open(e)} title={k ? `${t}: open in Kuro` : `${t}: open on MyAnimeList`}>
              <div class="poster" style="--h: {hue(t)}">
                {#if cover && !broken[e.id]}
                  <img src={cover} alt="" loading="lazy" onerror={() => (broken[e.id] = true)} />
                {:else}
                  <div class="ph"><span>{t}</span></div>
                {/if}
                {#if k}<span class="pill tag">{k.downloaded ? "In Kuro" : "My list"}</span>{/if}
                {#if e.score}<span class="score">★ {e.score}</span>{/if}
                <div class="bar edge" style="--c: {statusColor(e.status)}">
                  <i style="width: {e.status === 2 ? 100 : e.episodes ? Math.min(100, (e.watched / e.episodes) * 100) : 0}%"></i>
                </div>
              </div>
              <div class="t">{t}</div>
              <div class="s">
                <i style="background: {statusColor(e.status)}"></i>
                {e.rewatching ? "Rewatching" : statusName(e.status)} · {progress(e)}
              </div>
            </button>
          {/each}
        </div>
      {:else}
        <p class="nothing muted">Nothing here{filter ? " matches that filter" : ""}.</p>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .page {
    padding: 26px 32px 60px;
    max-width: 2200px;
    margin: 0 auto;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 22px;
  }
  h1 {
    font-size: 26px;
  }
  .who {
    margin-top: 4px;
    font-size: 13px;
  }
  .dot {
    margin: 0 4px;
  }
  .link {
    color: var(--text-dim);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .link:hover {
    color: var(--text);
  }
  .grow {
    flex: 1;
  }
  .conn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 12px;
    border-radius: 999px;
    border: 1px solid var(--line);
    font-size: 12.5px;
    color: var(--text-dim);
  }
  .conn i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--text-faint);
  }
  .conn.on i {
    background: var(--good);
    box-shadow: 0 0 8px var(--good);
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 22px;
    flex-wrap: wrap;
  }
  .chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
  .chip i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
  }
  .chip .n {
    opacity: 0.6;
    font-size: 12px;
  }
  .filter,
  select {
    height: 30px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
    outline: 0;
  }
  .filter {
    width: 180px;
  }
  .filter:focus {
    border-color: var(--surface-3);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
    gap: 26px 20px;
  }
  .item {
    /* A button centres its content vertically; keep covers lined up at the top. */
    display: flex;
    flex-direction: column;
    justify-content: flex-start;
    text-align: left;
    min-width: 0;
  }
  .poster {
    position: relative;
    aspect-ratio: 2 / 3;
    border-radius: 6px;
    overflow: hidden;
    background: var(--surface);
    box-shadow: 0 4px 18px rgba(0, 0, 0, 0.5);
    transition: transform 0.18s ease, box-shadow 0.18s ease;
  }
  .item:hover .poster,
  .item:focus-visible .poster {
    transform: translateY(-4px) scale(1.025);
    box-shadow:
      0 0 0 2px rgba(255, 255, 255, 0.85),
      0 18px 40px rgba(0, 0, 0, 0.8);
  }
  .poster img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .ph {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: flex-end;
    padding: 14px;
    background:
      radial-gradient(120% 80% at 20% 10%, hsl(var(--h) 55% 32%) 0%, transparent 60%),
      linear-gradient(160deg, hsl(var(--h) 35% 14%), #050506);
  }
  .ph span {
    font-family: var(--font-display);
    font-weight: 800;
    font-size: 19px;
    line-height: 1.12;
  }
  .tag {
    position: absolute;
    top: 8px;
    left: 8px;
    background: rgba(0, 0, 0, 0.75);
    color: var(--text);
  }
  .score {
    position: absolute;
    top: 8px;
    right: 8px;
    padding: 2px 7px;
    border-radius: 5px;
    background: rgba(0, 0, 0, 0.75);
    font-size: 12px;
    font-weight: 700;
  }
  .edge {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 4px;
    border-radius: 0;
    background: rgba(0, 0, 0, 0.55);
  }
  .edge i {
    background: var(--c);
  }
  .t {
    margin-top: 10px;
    font-weight: 700;
    font-size: 13.5px;
    line-height: 1.25;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .item:hover .t {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .s {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 3px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .s i {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
  }
  .nothing,
  .empty {
    padding: 40px 0;
  }
  .empty .row {
    display: flex;
    gap: 10px;
    margin-top: 14px;
  }
  .error {
    color: #ff8a8a;
  }

  /* first visit: ask for the username */
  .setup {
    max-width: 560px;
    margin: 10vh auto 0;
    text-align: center;
  }
  .setup .mark {
    width: 64px;
    height: 64px;
    margin: 0 auto 24px;
    display: grid;
    place-items: center;
    border-radius: 16px;
    background: #2e51a2;
    color: #fff;
    font-weight: 800;
    font-size: 17px;
    letter-spacing: 0.04em;
  }
  .setup h1 {
    font-size: 28px;
    margin-bottom: 12px;
  }
  .setup p {
    line-height: 1.6;
  }
  .setup form {
    display: flex;
    gap: 10px;
    margin-top: 24px;
  }
  .setup input {
    flex: 1;
    min-width: 0;
    height: 40px;
    padding: 0 14px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
    outline: 0;
  }
  .setup input:focus {
    border-color: var(--surface-3);
  }
  .setup .btn {
    height: 40px;
  }
</style>

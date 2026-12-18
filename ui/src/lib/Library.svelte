<script lang="ts">
  import { img, type FranchiseView, type LibraryView } from "./api";
  import Tile from "./Tile.svelte";
  import { clock, epLabel, hue, timeAgo } from "./util";

  let {
    lib,
    tiles,
    query,
    hasFolders,
    onOpen,
    onPlay,
    onAddFolder,
  }: {
    lib: LibraryView;
    tiles: FranchiseView[];
    query: string;
    hasFolders: boolean;
    onOpen: (key: string) => void;
    onPlay: (entryKey: string, path: string, dub: boolean) => void;
    onAddFolder: (kind: "library" | "show") => void;
  } = $props();

  type Filter = "all" | "watching" | "new" | "done" | "list";
  type Sort = "recent" | "az" | "year";
  let filter = $state<Filter>((localStorage.getItem("kuro.filter") as Filter) ?? "all");
  let sort = $state<Sort>((localStorage.getItem("kuro.sort") as Sort) ?? "recent");
  $effect(() => {
    localStorage.setItem("kuro.filter", filter);
    localStorage.setItem("kuro.sort", sort);
  });

  const byKey = $derived(new Map(tiles.map((t) => [t.key, t])));

  function matches(t: FranchiseView, q: string): boolean {
    if (!q) return true;
    const hay = [t.title, ...t.entries.flatMap((e) => [e.title, e.media?.titleRomaji, e.media?.titleEnglish, ...(e.media?.synonyms ?? [])])]
      .filter(Boolean)
      .join(" ")
      .toLowerCase();
    return q
      .toLowerCase()
      .split(/\s+/)
      .every((w) => hay.includes(w));
  }

  const shown = $derived.by(() => {
    const q = query.trim();
    const list = tiles.filter((t) => {
      if (!matches(t, q)) return false;
      switch (filter) {
        case "watching":
          return !t.listOnly && t.watchedCount > 0 && t.watchedCount < t.episodeCount;
        case "new":
          return !t.listOnly && t.watchedCount === 0;
        case "done":
          return !t.listOnly && t.episodeCount > 0 && t.watchedCount >= t.episodeCount;
        case "list":
          return t.listOnly;
        default:
          return true;
      }
    });
    const az = (a: FranchiseView, b: FranchiseView) => a.title.localeCompare(b.title);
    if (sort === "az") return list.sort(az);
    if (sort === "year") return list.sort((a, b) => (b.year ?? 0) - (a.year ?? 0) || az(a, b));
    return list.sort((a, b) => (b.lastWatchedAt ?? 0) - (a.lastWatchedAt ?? 0) || az(a, b));
  });

  const filters: [Filter, string][] = [
    ["all", "All"],
    ["watching", "Watching"],
    ["new", "Not started"],
    ["done", "Completed"],
    ["list", "My list"],
  ];
</script>

<div class="page">
  {#if !hasFolders && tiles.length === 0}
    <section class="empty">
      <div class="mark">黒</div>
      <h1>Point Kuro at your anime</h1>
      <p class="muted">
        Pick the folder where you keep your downloads, for example <code>D:\Movies\Anime</code>.
        Every folder inside becomes a show. Covers and info are fetched once, then everything works offline.
      </p>
      <div class="row">
        <button class="btn primary big" onclick={() => onAddFolder("library")}>Add library folder</button>
        <button class="btn big ghost" onclick={() => onAddFolder("show")}>Add a single show folder</button>
      </div>
    </section>
  {:else}
    {#if lib.continueWatching.length && !query && filter === "all"}
      <section>
        <h2 class="section-title">Continue watching</h2>
        <div class="rail">
          {#each lib.continueWatching as c (c.franchiseKey)}
            {@const f = byKey.get(c.franchiseKey)}
            {@const art = f ? img(f.bannerPath, f.bannerUrl) ?? img(f.coverPath, f.coverUrl) : null}
            <div class="card" style="--h: {hue(c.entryTitle)}">
              <button class="art" onclick={() => onPlay(c.entryKey, c.path, localStorage.getItem(`kuro.dub.${c.franchiseKey}`) === "1")} title="Play">
                {#if art}<img src={art} alt="" loading="lazy" />{:else}<div class="ph"></div>{/if}
                <div class="play">
                  <svg viewBox="0 0 24 24"><path d="M8 5.5v13l11-6.5z" fill="currentColor" /></svg>
                </div>
                {#if c.resume && c.duration > 0}
                  <div class="bar edge"><i style="width: {(c.position / c.duration) * 100}%"></i></div>
                {/if}
              </button>
              <button class="meta" onclick={() => onOpen(c.franchiseKey)}>
                <div class="t">{c.entryTitle}</div>
                <div class="s">
                  {c.resume ? "Resume" : "Up next"} · Episode {epLabel(c.episodeNumber)}
                  {#if c.resume && c.duration > 0}<span class="faint"> · {clock(c.duration - c.position)} left</span>{/if}
                </div>
                <div class="w faint">{timeAgo(c.lastWatchedAt)}</div>
              </button>
            </div>
          {/each}
        </div>
      </section>
    {/if}

    <section>
      <div class="toolbar">
        <h2 class="section-title">
          {query ? `Results for “${query}”` : "Library"}
          <span class="count">{shown.length}</span>
        </h2>
        <div class="grow"></div>
        <div class="chips">
          {#each filters as [id, label]}
            <button class="chip" class:on={filter === id} onclick={() => (filter = id)}>{label}</button>
          {/each}
        </div>
        <select bind:value={sort} title="Sort">
          <option value="recent">Recently watched</option>
          <option value="az">A–Z</option>
          <option value="year">Release year</option>
        </select>
      </div>

      {#if shown.length}
        <div class="grid">
          {#each shown as t (t.key)}
            <Tile f={t} onclick={() => onOpen(t.key)} />
          {/each}
        </div>
      {:else}
        <p class="nothing muted">Nothing here{query ? " matches your search" : " yet"}.</p>
      {/if}
    </section>
  {/if}
</div>

<style>
  .page {
    padding: 26px 32px 60px;
    max-width: 2200px;
    margin: 0 auto;
  }
  section + section {
    margin-top: 34px;
  }
  .section-title {
    font-size: 15px;
    font-weight: 700;
    color: var(--text-dim);
    text-transform: uppercase;
    letter-spacing: 0.08em;
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .count {
    font-size: 12px;
    color: var(--text-faint);
    letter-spacing: 0;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-bottom: 20px;
    flex-wrap: wrap;
  }
  .grow {
    flex: 1;
  }
  .chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  select {
    height: 30px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(172px, 1fr));
    gap: 26px 22px;
  }

  /* continue watching */
  .rail {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(300px, 340px);
    gap: 18px;
    overflow-x: auto;
    padding: 14px 4px 10px;
    margin: 0 -4px;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .art {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: 8px;
    overflow: hidden;
    background: var(--surface);
    transition: transform 0.18s, box-shadow 0.18s;
  }
  .art:hover {
    transform: translateY(-3px);
    box-shadow:
      0 0 0 2px rgba(255, 255, 255, 0.85),
      0 14px 34px rgba(0, 0, 0, 0.7);
  }
  .art img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .art .ph {
    width: 100%;
    height: 100%;
    background: linear-gradient(135deg, hsl(var(--h) 40% 22%), #050506);
  }
  .play {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.35);
    opacity: 0;
    transition: opacity 0.18s;
  }
  .play svg {
    width: 52px;
    height: 52px;
    padding: 13px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.95);
    color: #000;
  }
  .art:hover .play {
    opacity: 1;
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
  .meta {
    text-align: left;
  }
  .meta .t {
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .meta:hover .t {
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .meta .s {
    font-size: 13px;
    color: var(--text-dim);
  }
  .meta .w {
    font-size: 12px;
  }

  /* first run */
  .empty {
    max-width: 620px;
    margin: 12vh auto 0;
    text-align: center;
  }
  .empty .mark {
    width: 64px;
    height: 64px;
    margin: 0 auto 24px;
    display: grid;
    place-items: center;
    border-radius: 16px;
    background: var(--text);
    color: #000;
    font-size: 36px;
    font-weight: 800;
  }
  .empty h1 {
    font-size: 30px;
    margin-bottom: 12px;
  }
  .empty p {
    font-size: 15px;
    line-height: 1.6;
  }
  .empty code {
    padding: 2px 6px;
    border-radius: 5px;
    background: var(--surface-2);
    color: var(--text);
  }
  .empty .row {
    display: flex;
    gap: 10px;
    justify-content: center;
    margin-top: 26px;
  }
  .nothing {
    padding: 40px 0;
  }
</style>

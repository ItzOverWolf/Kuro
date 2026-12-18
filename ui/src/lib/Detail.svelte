<script lang="ts">
  import {
    api,
    img,
    mediaTitle,
    type EntryView,
    type EpisodeView,
    type FranchiseView,
    type Media,
    type Progress,
  } from "./api";
  import SearchModal from "./SearchModal.svelte";
  import { clock, epLabel, formatLabel, fraction, hue, inProgress, timeAgo } from "./util";

  let {
    franchise,
    lang,
    preferDub,
    onBack,
    onPlay,
    onChanged,
    notify,
  }: {
    franchise: FranchiseView;
    lang: string;
    preferDub: boolean;
    onBack: () => void;
    onPlay: (entryKey: string, path: string, dub: boolean) => void;
    onChanged: () => void;
    notify: (text: string, error?: boolean) => void;
  } = $props();

  /** One season/movie: entries matched to the same AniList id are dub/sub copies of it. */
  type Group = { id: string; media: Media | null; sources: EntryView[]; title: string };
  type Row = { ep: EpisodeView | null; number: number | null; progress: Progress | null };

  const groups = $derived.by<Group[]>(() => {
    const out: Group[] = [];
    const index = new Map<string, Group>();
    for (const e of franchise.entries) {
      const id = e.media ? `m${e.media.id}` : e.key;
      let g = index.get(id);
      if (!g) {
        g = { id, media: e.media, sources: [], title: mediaTitle(e.media, lang, e.title) };
        index.set(id, g);
        out.push(g);
      }
      g.sources.push(e);
    }
    return out;
  });

  // Open on the season you watched most recently.
  const lastGroupId = $derived.by(() => {
    let best: { id: string; at: number } | null = null;
    for (const g of groups)
      for (const s of g.sources)
        for (const ep of s.episodes) {
          const at = ep.progress?.lastWatchedAt ?? 0;
          if (at && (!best || at > best.at)) best = { id: g.id, at };
        }
    return best?.id ?? groups[0]?.id;
  });
  let pickedId = $state<string | null>(null);
  const group = $derived(groups.find((g) => g.id === pickedId) ?? groups.find((g) => g.id === lastGroupId) ?? groups[0]);

  // Sub / Dub, remembered per show.
  const dubKey = $derived(`kuro.dub.${franchise.key}`);
  let dubPicked = $state<boolean | null>(null);
  const dub = $derived(dubPicked ?? (localStorage.getItem(dubKey) != null ? localStorage.getItem(dubKey) === "1" : preferDub));
  function setDub(v: boolean) {
    dubPicked = v;
    localStorage.setItem(dubKey, v ? "1" : "0");
  }

  const source = $derived.by(() => {
    const s = group?.sources ?? [];
    if (s.length <= 1) return s[0];
    const want = dub ? ["dub", "dual"] : ["sub", "dual", "unknown"];
    return s.find((e) => want.includes(e.audio)) ?? s[0];
  });

  /** How the Sub/Dub control behaves for this season. */
  const audioMode = $derived.by(() => {
    const s = group?.sources ?? [];
    if (s.some((e) => e.audio === "dub") && s.some((e) => e.audio !== "dub")) return "sources";
    if (!source || !source.episodes.length) return "none";
    if (source.audio === "dub") return "dub-only";
    if (source.audio === "sub") return "sub-only";
    return "tracks"; // dual audio (or unknown): mpv picks the audio language
  });
  const playDub = $derived(audioMode === "dub-only" ? true : audioMode === "sub-only" ? false : dub);

  function mergedProgress(ep: EpisodeView): Progress | null {
    if (ep.number == null || !group || group.sources.length < 2) return ep.progress;
    let best = ep.progress;
    let watched = !!ep.progress?.watched;
    for (const s of group.sources)
      for (const o of s.episodes)
        if (o.number === ep.number && o.progress) {
          watched ||= o.progress.watched;
          if (!best || (o.progress.lastWatchedAt ?? 0) > (best.lastWatchedAt ?? 0)) best = o.progress;
        }
    return best ? { ...best, watched } : null;
  }

  const rows = $derived.by<Row[]>(() => {
    if (!source) return [];
    const out: Row[] = source.episodes.map((ep) => ({ ep, number: ep.number, progress: mergedProgress(ep) }));
    // Episodes AniList knows about that are not on disk.
    const total = group?.media?.episodes ?? 0;
    const have = new Set(source.episodes.filter((e) => e.number != null).map((e) => Math.floor(e.number!)));
    if (have.size || !source.episodes.length)
      for (let n = 1; n <= total; n++) if (!have.has(n)) out.push({ ep: null, number: n, progress: null });
    return out.sort((a, b) => (a.number ?? 1e9) - (b.number ?? 1e9));
  });
  const playable = $derived(rows.filter((r) => r.ep));
  const watchedCount = $derived(playable.filter((r) => r.progress?.watched).length);
  const lastWatched = $derived(Math.max(0, ...playable.map((r) => r.progress?.lastWatchedAt ?? 0)));

  const next = $derived.by(() => {
    if (!playable.length) return null;
    let last: Row | null = null;
    for (const r of playable)
      if (r.progress?.lastWatchedAt && (!last || r.progress.lastWatchedAt > (last.progress?.lastWatchedAt ?? 0))) last = r;
    if (last && inProgress(last.progress)) return { row: last, label: "Resume" };
    if (last) {
      const after = playable.slice(playable.indexOf(last) + 1).find((r) => !r.progress?.watched);
      if (after) return { row: after, label: "Play next" };
    }
    const first = playable.find((r) => !r.progress?.watched);
    if (first) return { row: first, label: last ? "Play" : "Start watching" };
    return { row: playable[0], label: "Watch again" };
  });

  const media = $derived(group?.media ?? null);
  /** The picked season is on your list but not downloaded. */
  const listGroup = $derived(!!group && group.sources.every((s) => s.onList));
  const banner = $derived(img(media?.bannerPath, media?.bannerUrl) ?? img(franchise.bannerPath, franchise.bannerUrl));
  const cover = $derived(img(media?.coverPath, media?.coverUrl) ?? img(franchise.coverPath, franchise.coverUrl));
  const isMovie = $derived(media?.format === "MOVIE" || (source?.kind === "movie" && rows.length <= 1));

  // ---- Link folder / Link file ----------------------------------------------
  const mediaId = $derived(group?.media?.id ?? null);
  /** Folders you linked to this season. */
  const linkedFolders = $derived.by(() => {
    const out = new Set<string>();
    for (const s of group?.sources ?? [])
      for (const e of [...s.episodes, ...s.extras]) if (e.link && e.link !== e.path) out.add(e.link);
    return [...out];
  });
  const folderOf = (path: string) => path.replace(/[\\/][^\\/]*$/, "");
  const baseName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  /** Where the file and folder pickers open: next to this season's files, or in the show's folder. */
  const startDir = $derived(source?.episodes[0] ? folderOf(source.episodes[0].path) : franchise.path || undefined);

  async function linkFolder() {
    if (mediaId == null || !group) return;
    const title = group.title;
    const path = await api.pickFolder(franchise.path || startDir);
    if (!path) return;
    try {
      const r = await api.linkFolder(mediaId, path);
      const range = r.episodes > 1 && r.first != null && r.last != null ? ` (${epLabel(r.first)}–${epLabel(r.last)})` : "";
      notify(`Linked ${r.episodes} episode${r.episodes === 1 ? "" : "s"}${range} from “${baseName(path)}” to ${title}`);
      onChanged();
    } catch (e) {
      notify(String(e), true);
    }
  }

  async function linkFile(row: Row) {
    if (mediaId == null || !group) return;
    const title = group.title;
    const path = await api.pickVideo(row.ep ? folderOf(row.ep.path) : startDir);
    if (!path) return;
    try {
      await api.linkFile(mediaId, path, row.number);
      notify(
        isMovie || row.number == null
          ? `Linked “${baseName(path)}” to ${title}`
          : `Linked “${baseName(path)}” as episode ${epLabel(row.number)} of ${title}`
      );
      onChanged();
    } catch (e) {
      notify(String(e), true);
    }
  }

  async function unlink(path: string) {
    try {
      await api.unlink(path);
      notify(`Unlinked “${baseName(path)}”`);
      onChanged();
    } catch (e) {
      notify(String(e), true);
    }
  }

  let descOpen = $state(false);
  let extrasOpen = $state(false);
  let fixing = $state(false);

  function play(row: Row) {
    if (row.ep && source) onPlay(source.key, row.ep.path, playDub);
  }

  /** Paths of this episode in every copy (dub + sub) so they tick together. */
  function pathsFor(row: Row): string[] {
    if (!row.ep) return [];
    if (row.number == null || !group) return [row.ep.path];
    return group.sources.flatMap((s) => s.episodes.filter((e) => e.number === row.number).map((e) => e.path));
  }

  async function toggleWatched(row: Row) {
    await api.setWatched(pathsFor(row), !row.progress?.watched);
    onChanged();
  }

  async function markAll(watched: boolean) {
    await api.setWatched(playable.flatMap(pathsFor), watched);
    onChanged();
  }

  async function applyMatch(m: Media) {
    fixing = false;
    if (!group) return;
    try {
      for (const s of group.sources) await api.setMatch(s.key, m.id);
      pickedId = `m${m.id}`;
      notify(`Matched to ${m.title}`);
      onChanged();
    } catch (e) {
      notify(String(e), true);
    }
  }

  async function removeFromList() {
    const id = group?.media?.id;
    if (!listGroup || id == null) return;
    await api.removeFromList(id);
    notify(`Removed ${group!.title} from your list`);
    pickedId = null;
    // The last list show of a tile with nothing downloaded: the tile is gone.
    if (franchise.listOnly && groups.length <= 1) onBack();
    onChanged();
  }

  // A chain link icon, in two strokes.
  const LINK_A = "M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7";
  const LINK_B = "M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7";

  const facts = $derived(
    [
      media?.seasonYear,
      formatLabel(media?.format),
      media?.episodes && !isMovie ? `${media.episodes} episodes` : null,
      media?.duration && isMovie ? `${media.duration} min` : null,
      media?.score ? `★ ${(media.score / 10).toFixed(1)}` : null,
    ].filter(Boolean)
  );
</script>

<div class="detail" style="--h: {hue(franchise.title)}">
  <div class="hero">
    {#if banner}
      <img class="banner" src={banner} alt="" />
    {:else if cover}
      <img class="banner blur" src={cover} alt="" />
    {:else}
      <div class="banner ph"></div>
    {/if}
    <div class="fade"></div>
    <button class="btn ghost back" onclick={onBack}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M15 18l-6-6 6-6" /></svg>
      Library
    </button>
  </div>

  <div class="head">
    <div class="poster">
      {#if cover}<img src={cover} alt="" />{:else}<div class="ph"><span>{franchise.title}</span></div>{/if}
    </div>
    <div class="headinfo">
      {#if franchise.title !== group?.title}<div class="over">{franchise.title}</div>{/if}
      <h1>{group?.title ?? franchise.title}</h1>
      <div class="facts">
        {#each facts as f, i}{#if i}<span class="dot">·</span>{/if}<span>{f}</span>{/each}
        {#each media?.genres.slice(0, 3) ?? [] as g}<span class="pill">{g}</span>{/each}
      </div>

      <div class="actions">
        {#if next}
          <button class="btn primary big" onclick={() => play(next.row)}>
            <svg viewBox="0 0 24 24"><path d="M7 4.5v15l13-7.5z" fill="currentColor" /></svg>
            {next.label}{#if !isMovie && next.row.number != null}&nbsp;· E{epLabel(next.row.number)}{/if}
          </button>
        {/if}

        {#if audioMode === "sources" || audioMode === "tracks"}
          <div class="seg" title={audioMode === "tracks" ? "Picks the audio track in dual-audio files (Ctrl+D switches in the player)" : "Switches between your sub and dub copies"}>
            <button class:on={!dub} onclick={() => setDub(false)}>Sub</button>
            <button class:on={dub} onclick={() => setDub(true)}>Dub</button>
          </div>
        {:else if audioMode === "dub-only"}
          <span class="pill">Dub</span>
        {:else if audioMode === "sub-only"}
          <span class="pill">Sub</span>
        {/if}

        {#if listGroup}
          <button class="btn" title="Already downloaded somewhere? Pick the folder its episodes are in" onclick={linkFolder}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d={LINK_A} /><path d={LINK_B} /></svg>
            Link folder…
          </button>
          <button class="btn" onclick={removeFromList}>Remove from my list</button>
        {:else}
          {#if source}
            <button class="icon-btn" title="Show in Explorer" onclick={() => api.reveal(source!.path)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" /></svg>
            </button>
          {/if}
          {#if mediaId != null}
            <button class="icon-btn" title="Link folder… (pick the folder this season's episodes are in)" onclick={linkFolder}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d={LINK_A} /><path d={LINK_B} /></svg>
            </button>
          {/if}
          <button class="icon-btn" title="Fix match (wrong cover or info?)" onclick={() => (fixing = true)}>
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 20h9" /><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z" /></svg>
          </button>
          {#if playable.length > 1}
            <button
              class="icon-btn"
              title={watchedCount === playable.length ? "Mark all unwatched" : "Mark all watched"}
              onclick={() => markAll(watchedCount !== playable.length)}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M2 12l5 5L18 6" /><path d="M12 16l1 1 9-11" /></svg>
            </button>
          {/if}
        {/if}
      </div>

      <div class="stats muted">
        {#if listGroup}
          On your list · not downloaded yet
        {:else if !media && source && !source.matchChecked}
          Looking up info…
        {:else if !media}
          No info found. Use <button class="link" onclick={() => (fixing = true)}>Fix match</button> to pick it by hand.
        {:else if playable.length}
          {watchedCount} of {playable.length} watched{#if lastWatched}&nbsp;· last watched {timeAgo(lastWatched)}{/if}
          {#if media.episodes && playable.length < media.episodes && !isMovie}
            <span class="faint">&nbsp;· {media.episodes - playable.length} not downloaded</span>
          {/if}
        {/if}
      </div>
      {#if linkedFolders.length}
        <div class="linked muted">
          {#each linkedFolders as f (f)}
            <span title={f}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d={LINK_A} /><path d={LINK_B} /></svg>
              Linked folder: {baseName(f)}
              <button class="link" onclick={() => unlink(f)}>Unlink</button>
            </span>
          {/each}
        </div>
      {/if}
    </div>
  </div>

  {#if media?.description}
    <p class="desc" class:open={descOpen}>{media.description}</p>
    {#if media.description.length > 280}
      <button class="link more" onclick={() => (descOpen = !descOpen)}>{descOpen ? "Less" : "More"}</button>
    {/if}
  {/if}

  {#if groups.length > 1}
    <div class="seasons">
      {#each groups as g (g.id)}
        {@const c = img(g.media?.coverPath, g.media?.coverUrl)}
        {@const eps = g.sources[0]?.episodes ?? []}
        {@const w = eps.filter((e) => e.progress?.watched).length}
        {@const missing = !franchise.listOnly && g.sources.every((s) => s.onList)}
        <button class="season" class:on={g.id === group?.id} class:missing onclick={() => (pickedId = g.id)}>
          <div class="thumb">{#if c}<img src={c} alt="" loading="lazy" />{/if}</div>
          <div class="sinfo">
            <div class="st">{g.title}</div>
            <div class="ss">
              {[formatLabel(g.media?.format) || (g.sources[0]?.kind === "movie" ? "Movie" : ""), g.media?.seasonYear].filter(Boolean).join(" · ")}
              {#if missing}<span class="faint">&nbsp;· not downloaded</span>{/if}
            </div>
            {#if eps.length > 1}
              <div class="bar"><i style="width: {(w / eps.length) * 100}%"></i></div>
            {/if}
          </div>
        </button>
      {/each}
    </div>
  {/if}

  {#if rows.length}
    <div class="episodes">
      {#each rows as row (row.ep?.path ?? `ghost-${row.number}`)}
        {@const p = row.progress}
        {#if row.ep}
          <div class="ep" class:watched={p?.watched} role="button" tabindex="0" onclick={() => play(row)} onkeydown={(e) => e.key === "Enter" && play(row)}>
            <div class="num">{isMovie ? "▶" : epLabel(row.number)}</div>
            <div class="body">
              <div class="et">{row.ep.title ?? (isMovie || row.number == null ? group?.title : `Episode ${epLabel(row.number)}`)}</div>
              <div class="ef faint">{row.ep.fileName}</div>
            </div>
            <div class="prog">
              {#if inProgress(p)}
                <div class="bar"><i style="width: {fraction(p) * 100}%"></i></div>
                <span class="faint">{clock(p!.position) + (p!.duration ? ` / ${clock(p!.duration)}` : "")}</span>
              {/if}
            </div>
            <div class="when faint">{timeAgo(p?.lastWatchedAt)}</div>
            {#if mediaId != null}
              {@const own = row.ep.link === row.ep.path}
              <button
                class="lnk"
                class:on={!!row.ep.link}
                title={own
                  ? "You linked this file. Click to unlink it"
                  : row.ep.link
                    ? `From the linked folder “${baseName(row.ep.link)}”. Click to link a different file`
                    : "Link a different file for this episode"}
                onclick={(e) => {
                  e.stopPropagation();
                  if (own) unlink(row.ep!.path);
                  else linkFile(row);
                }}
              >
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d={LINK_A} /><path d={LINK_B} /></svg>
              </button>
            {:else}
              <div></div>
            {/if}
            <button
              class="check"
              class:on={p?.watched}
              title={p?.watched ? "Mark unwatched" : "Mark watched"}
              onclick={(e) => {
                e.stopPropagation();
                toggleWatched(row);
              }}
            >
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6"><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>
            </button>
          </div>
        {:else}
          <div class="ep ghost">
            <div class="num">{epLabel(row.number)}</div>
            <div class="body"><div class="et">Episode {epLabel(row.number)}</div></div>
            <div class="prog"></div>
            <div class="when faint">Not downloaded</div>
            {#if mediaId != null}
              <button class="lnk" title="Link the file for this episode" onclick={() => linkFile(row)}>
                <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d={LINK_A} /><path d={LINK_B} /></svg>
              </button>
            {:else}
              <div></div>
            {/if}
            <div class="check-space"></div>
          </div>
        {/if}
      {/each}
    </div>
  {/if}

  {#if source?.extras.length}
    <button class="link extras-toggle" onclick={() => (extrasOpen = !extrasOpen)}>
      {extrasOpen ? "Hide" : "Show"} extras ({source.extras.length})
    </button>
    {#if extrasOpen}
      <div class="episodes extras">
        {#each source.extras as x (x.path)}
          <div class="ep" role="button" tabindex="0" onclick={() => source && onPlay(source.key, x.path, playDub)} onkeydown={(e) => e.key === "Enter" && source && onPlay(source.key, x.path, playDub)}>
            <div class="num">★</div>
            <div class="body">
              <div class="et">{x.title ?? x.fileName}</div>
              <div class="ef faint">{x.fileName}</div>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  {/if}
</div>

{#if fixing}
  <SearchModal
    heading="Fix match"
    hint={`Pick the right AniList entry for “${source?.title ?? franchise.title}”.`}
    initial={source?.title ?? franchise.title}
    onPick={applyMatch}
    onClose={() => (fixing = false)}
  />
{/if}

<style>
  .detail {
    padding-bottom: 80px;
  }
  .hero {
    position: relative;
    height: 340px;
    overflow: hidden;
  }
  .banner {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .banner.blur {
    filter: blur(40px) saturate(1.3) brightness(0.6);
    transform: scale(1.2);
  }
  .banner.ph {
    background:
      radial-gradient(80% 120% at 20% 0%, hsl(var(--h) 50% 24%), transparent 70%),
      #050506;
  }
  .fade {
    position: absolute;
    inset: 0;
    background:
      linear-gradient(to top, var(--bg) 0%, rgba(0, 0, 0, 0.55) 45%, rgba(0, 0, 0, 0.15) 100%),
      linear-gradient(to right, rgba(0, 0, 0, 0.6), transparent 60%);
  }
  .back {
    position: absolute;
    top: 18px;
    left: 24px;
    background: rgba(0, 0, 0, 0.45);
    border-color: rgba(255, 255, 255, 0.08);
    backdrop-filter: blur(10px);
  }
  .head {
    position: relative;
    display: flex;
    gap: 32px;
    padding: 0 48px;
    margin-top: -170px;
    align-items: flex-end;
  }
  .poster {
    width: 210px;
    flex: none;
    aspect-ratio: 2 / 3;
    border-radius: 8px;
    overflow: hidden;
    background: var(--surface);
    box-shadow: 0 20px 60px rgba(0, 0, 0, 0.8);
  }
  .poster img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .poster .ph {
    width: 100%;
    height: 100%;
    padding: 16px;
    display: flex;
    align-items: flex-end;
    background: linear-gradient(160deg, hsl(var(--h) 35% 18%), #050506);
    font-weight: 800;
    font-size: 20px;
  }
  .headinfo {
    flex: 1;
    min-width: 0;
    padding-bottom: 6px;
  }
  .over {
    color: var(--text-dim);
    font-weight: 600;
    font-size: 13px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    margin-bottom: 6px;
  }
  h1 {
    font-size: 40px;
    line-height: 1.08;
    font-weight: 800;
    text-shadow: 0 2px 20px rgba(0, 0, 0, 0.6);
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 12px;
    color: var(--text-dim);
  }
  .dot {
    color: var(--text-faint);
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 20px;
    flex-wrap: wrap;
  }
  .actions .btn.primary svg {
    width: 18px;
    height: 18px;
  }
  .stats {
    margin-top: 14px;
    font-size: 13px;
  }
  .link {
    color: var(--accent-strong);
    font-weight: 600;
  }
  .link:hover {
    text-decoration: underline;
  }
  .desc {
    margin: 28px 48px 0;
    max-width: 920px;
    color: var(--text-dim);
    line-height: 1.65;
    white-space: pre-line;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    user-select: text;
  }
  .desc.open {
    display: block;
  }
  .more {
    margin: 6px 48px 0;
    font-size: 13px;
  }

  .seasons {
    display: flex;
    gap: 12px;
    margin: 32px 0 0;
    padding: 4px 48px 8px;
    overflow-x: auto;
  }
  .season {
    display: flex;
    gap: 12px;
    align-items: center;
    width: 270px;
    flex: none;
    padding: 8px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
    text-align: left;
    transition: border-color 0.15s, background 0.15s;
  }
  .season:hover {
    background: var(--surface-2);
  }
  .season.on {
    border-color: var(--text);
    background: var(--surface-2);
  }
  .thumb {
    width: 44px;
    height: 64px;
    flex: none;
    border-radius: 5px;
    overflow: hidden;
    background: var(--surface-3);
  }
  .season.missing .thumb img {
    filter: grayscale(0.85) brightness(0.55);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .sinfo {
    flex: 1;
    min-width: 0;
  }
  .st {
    font-weight: 700;
    font-size: 13px;
    line-height: 1.25;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .ss {
    font-size: 12px;
    color: var(--text-faint);
    margin: 2px 0 6px;
  }

  .episodes {
    margin: 24px 48px 0;
    border-top: 1px solid var(--line);
  }
  .ep {
    display: grid;
    grid-template-columns: 52px 1fr 190px 120px 32px 40px;
    align-items: center;
    gap: 14px;
    min-height: 62px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--line);
    cursor: pointer;
    transition: background 0.12s;
  }
  .ep:hover {
    background: var(--surface);
  }
  .ep.watched .num,
  .ep.watched .et {
    color: var(--text-faint);
  }
  .ep.ghost {
    cursor: default;
    opacity: 0.4;
    transition: opacity 0.12s;
  }
  .ep.ghost:hover {
    background: none;
    opacity: 0.85;
  }
  .lnk {
    width: 30px;
    height: 30px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: transparent;
    transition: color 0.15s, background 0.15s;
  }
  .lnk svg {
    width: 16px;
    height: 16px;
  }
  .ep:hover .lnk,
  .ep.ghost .lnk {
    color: var(--text-faint);
  }
  .lnk.on {
    color: var(--accent-strong);
  }
  .lnk:hover {
    color: var(--text) !important;
    background: var(--surface-3);
  }
  .linked {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    margin-top: 6px;
    font-size: 12px;
  }
  .linked span {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  .linked svg {
    width: 13px;
    height: 13px;
  }
  .actions .btn svg {
    width: 16px;
    height: 16px;
  }
  .num {
    font-family: var(--font-display);
    font-size: 20px;
    font-weight: 700;
    color: var(--text-dim);
    text-align: center;
  }
  .body {
    min-width: 0;
  }
  .et {
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ef {
    font-size: 12px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .prog {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 12px;
  }
  .when {
    font-size: 12px;
    text-align: right;
  }
  .check {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    border: 1.5px solid var(--surface-3);
    color: transparent;
    transition: all 0.15s;
  }
  .check svg {
    width: 16px;
    height: 16px;
  }
  .ep:hover .check:not(.on) {
    color: var(--text-faint);
  }
  .check:hover:not(.on) {
    border-color: var(--text-dim);
    color: var(--text-dim) !important;
  }
  .check.on {
    background: var(--good);
    border-color: var(--good);
    color: #04140c;
  }
  .extras-toggle {
    margin: 18px 48px 0;
    font-size: 13px;
  }
  .extras .ep {
    grid-template-columns: 52px 1fr;
  }
</style>

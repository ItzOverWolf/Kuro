<script lang="ts">
  import { onMount } from "svelte";
  import { api, type Media } from "./api";
  import { formatLabel } from "./util";

  let {
    heading,
    hint = "",
    initial = "",
    onPick,
    onClose,
  }: {
    heading: string;
    hint?: string;
    initial?: string;
    onPick: (m: Media) => void;
    onClose: () => void;
  } = $props();

  let query = $state("");
  let results = $state<Media[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let input: HTMLInputElement;
  let timer: number | undefined;
  let seq = 0;

  async function search(q: string) {
    const id = ++seq;
    if (!q.trim()) {
      results = [];
      return;
    }
    loading = true;
    error = null;
    try {
      const r = await api.search(q.trim());
      if (id === seq) results = r;
    } catch (e) {
      if (id === seq) error = String(e).includes("connect") ? "You're offline. Searching needs an internet connection." : String(e);
    } finally {
      if (id === seq) loading = false;
    }
  }

  function onInput() {
    clearTimeout(timer);
    timer = window.setTimeout(() => search(query), 350);
  }

  onMount(() => {
    query = initial;
    input.focus();
    input.select();
    if (initial) search(initial);
  });
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onClose()} />

<div class="backdrop" role="presentation" onclick={onClose}>
  <div class="modal" role="dialog" aria-label={heading} tabindex="-1" onclick={(e) => e.stopPropagation()} onkeydown={() => {}}>
    <div class="top">
      <div>
        <h2>{heading}</h2>
        {#if hint}<p class="muted">{hint}</p>{/if}
      </div>
      <button class="icon-btn" title="Close" onclick={onClose}>
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </div>
    <label class="field">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="11" cy="11" r="7" /><path d="m20 20-3.5-3.5" /></svg>
      <input bind:this={input} bind:value={query} oninput={onInput} placeholder="Search AniList…" />
      {#if loading}<span class="spinner"></span>{/if}
    </label>

    <div class="results">
      {#if error}
        <p class="muted pad">{error}</p>
      {:else if !results.length && !loading}
        <p class="faint pad">{query ? "No results." : "Type a title, in English or romaji."}</p>
      {/if}
      {#each results as m (m.id)}
        <button class="result" onclick={() => onPick(m)}>
          <div class="cover">{#if m.coverUrl}<img src={m.coverUrl} alt="" loading="lazy" />{/if}</div>
          <div class="info">
            <div class="t">{m.titleEnglish ?? m.title}</div>
            {#if m.titleRomaji && m.titleRomaji !== (m.titleEnglish ?? m.title)}<div class="r faint">{m.titleRomaji}</div>{/if}
            <div class="m muted">
              {[formatLabel(m.format), m.seasonYear, m.episodes ? `${m.episodes} ep` : null].filter(Boolean).join(" · ")}
            </div>
          </div>
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: grid;
    place-items: start center;
    padding-top: 9vh;
    background: rgba(0, 0, 0, 0.7);
    backdrop-filter: blur(6px);
    animation: fade 0.15s ease-out;
  }
  .modal {
    width: min(720px, 92vw);
    max-height: 78vh;
    display: flex;
    flex-direction: column;
    border-radius: 14px;
    background: var(--bg-raised);
    border: 1px solid var(--line);
    box-shadow: 0 30px 80px rgba(0, 0, 0, 0.8);
    overflow: hidden;
  }
  .top {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    padding: 20px 20px 0 24px;
  }
  h2 {
    font-size: 20px;
  }
  .top p {
    margin: 4px 0 0;
    font-size: 13px;
  }
  .field {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 16px 24px;
    height: 44px;
    padding: 0 14px;
    border-radius: var(--radius);
    background: var(--surface);
    border: 1px solid var(--line);
    color: var(--text-faint);
  }
  .field:focus-within {
    border-color: var(--accent);
  }
  .field svg {
    width: 18px;
    height: 18px;
  }
  .field input {
    flex: 1;
    border: 0;
    outline: 0;
    background: none;
    color: var(--text);
    font-size: 15px;
  }
  .results {
    overflow-y: auto;
    padding: 0 12px 16px;
  }
  .pad {
    padding: 8px 12px;
  }
  .result {
    display: flex;
    gap: 14px;
    width: 100%;
    padding: 10px 12px;
    border-radius: var(--radius);
    text-align: left;
  }
  .result:hover {
    background: var(--surface);
  }
  .cover {
    width: 54px;
    aspect-ratio: 2 / 3;
    flex: none;
    border-radius: 5px;
    overflow: hidden;
    background: var(--surface-2);
  }
  .cover img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .info {
    min-width: 0;
    padding-top: 2px;
  }
  .t {
    font-weight: 700;
  }
  .r {
    font-size: 13px;
  }
  .m {
    font-size: 13px;
    margin-top: 4px;
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>

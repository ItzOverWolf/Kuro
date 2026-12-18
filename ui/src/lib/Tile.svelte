<script lang="ts">
  import { img, type FranchiseView } from "./api";
  import { hue } from "./util";

  let { f, onclick }: { f: FranchiseView; onclick: () => void } = $props();

  const cover = $derived(img(f.coverPath, f.coverUrl));
  const progress = $derived(f.episodeCount ? f.watchedCount / f.episodeCount : 0);
  const sub = $derived(
    f.listOnly
      ? f.entries.length > 1
        ? `${f.entries.length} titles · not downloaded`
        : "Not downloaded"
      : f.watchedCount && f.watchedCount >= f.episodeCount
        ? "Completed"
        : f.watchedCount
          ? `${f.watchedCount} / ${f.episodeCount} watched`
          : `${f.episodeCount} ${f.episodeCount === 1 ? "file" : "episodes"}`
  );
  let failed = $state(false);
</script>

<button class="tile" class:dim={f.listOnly} style="--h: {hue(f.title)}" {onclick} title={f.title}>
  {#if cover && !failed}
    <img src={cover} alt="" loading="lazy" onerror={() => (failed = true)} />
  {:else}
    <div class="ph"><span>{f.title}</span></div>
  {/if}
  <div class="shade"></div>
  <div class="info">
    <div class="t">{f.title}</div>
    <div class="s">{sub}</div>
  </div>
  {#if f.listOnly}
    <span class="pill tag">My list</span>
  {/if}
  {#if progress > 0}
    <div class="bar edge"><i style="width: {progress * 100}%"></i></div>
  {/if}
</button>

<style>
  .tile {
    position: relative;
    display: block;
    width: 100%;
    aspect-ratio: 2 / 3;
    border-radius: 6px;
    overflow: hidden;
    background: var(--surface);
    box-shadow: 0 4px 18px rgba(0, 0, 0, 0.5);
    transition: transform 0.18s ease, box-shadow 0.18s ease;
    text-align: left;
  }
  .tile:hover,
  .tile:focus-visible {
    transform: translateY(-4px) scale(1.025);
    box-shadow:
      0 0 0 2px rgba(255, 255, 255, 0.85),
      0 18px 40px rgba(0, 0, 0, 0.8);
    z-index: 1;
  }
  .tile.dim img,
  .tile.dim .ph {
    filter: grayscale(0.85) brightness(0.55);
  }
  img {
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
    padding: 16px;
    background:
      radial-gradient(120% 80% at 20% 10%, hsl(var(--h) 55% 32%) 0%, transparent 60%),
      linear-gradient(160deg, hsl(var(--h) 35% 14%), #050506);
  }
  .ph span {
    font-family: var(--font-display);
    font-weight: 800;
    font-size: 21px;
    line-height: 1.12;
    color: rgba(255, 255, 255, 0.92);
    display: -webkit-box;
    -webkit-line-clamp: 5;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .shade {
    position: absolute;
    inset: 0;
    background: linear-gradient(to top, rgba(0, 0, 0, 0.92) 0%, rgba(0, 0, 0, 0.4) 30%, transparent 55%);
    opacity: 0;
    transition: opacity 0.18s;
  }
  .info {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    padding: 12px 12px 14px;
    opacity: 0;
    transform: translateY(6px);
    transition: opacity 0.18s, transform 0.18s;
  }
  .tile:hover .shade,
  .tile:hover .info,
  .tile:focus-visible .shade,
  .tile:focus-visible .info {
    opacity: 1;
    transform: none;
  }
  .t {
    font-weight: 700;
    line-height: 1.2;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .s {
    margin-top: 3px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .tag {
    position: absolute;
    top: 8px;
    left: 8px;
    background: rgba(0, 0, 0, 0.7);
    color: var(--text);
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
</style>

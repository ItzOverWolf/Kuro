<script lang="ts">
  import { api, type SettingsView } from "./api";

  let {
    settings = $bindable(),
    onChanged,
    onAddFolder,
    onRefetch,
  }: {
    settings: SettingsView;
    onChanged: () => void;
    onAddFolder: (kind: "library" | "show") => void;
    onRefetch: () => void;
  } = $props();

  async function save() {
    await api.saveSettings(settings);
    settings = await api.settings(); // refresh mpvFound etc.
    onChanged();
  }

  async function removeFolder(path: string) {
    settings.folders = settings.folders.filter((f) => f.path !== path);
    await save();
  }

  let malInput = $state(settings.malUsername ?? "");
  let malError = $state("");
  async function saveMal(e: SubmitEvent) {
    e.preventDefault();
    malError = "";
    try {
      malInput = (await api.setMalUser(malInput)) ?? "";
      settings = await api.settings();
    } catch (err) {
      malError = String(err);
    }
  }

  async function browseMpv() {
    const p = await api.pickMpv();
    if (p) {
      settings.mpvPath = p;
      await save();
    }
  }
</script>

<div class="page">
  <h1>Settings</h1>

  <section>
    <h2>Library folders</h2>
    <p class="muted">
      In a <b>library</b> folder every sub-folder is a show (like <code>D:\Movies\Anime</code>). A <b>show</b> folder is one show,
      with seasons, movies and OVAs in sub-folders.
    </p>
    <div class="list">
      {#each settings.folders as f (f.path)}
        <div class="row">
          <span class="pill">{f.kind}</span>
          <span class="path">{f.path}</span>
          <button class="btn ghost" onclick={() => api.reveal(f.path)}>Open</button>
          <button class="btn ghost" onclick={() => removeFolder(f.path)}>Remove</button>
        </div>
      {:else}
        <div class="row faint">No folders yet.</div>
      {/each}
    </div>
    <div class="buttons">
      <button class="btn" onclick={() => onAddFolder("library")}>Add library folder</button>
      <button class="btn ghost" onclick={() => onAddFolder("show")}>Add show folder</button>
    </div>
  </section>

  <section>
    <h2>Player</h2>
    <div class="list">
      <div class="row">
        <span class="label">mpv</span>
        {#if settings.mpvFound}
          <span class="path ok">{settings.mpvFound}</span>
        {:else}
          <span class="path warn">Not found. Install it with <code>winget install shinchiro.mpv</code>, or browse to mpv.exe.</span>
        {/if}
        <button class="btn ghost" onclick={browseMpv}>Browse…</button>
        {#if settings.mpvPath}
          <button class="btn ghost" onclick={() => { settings.mpvPath = null; save(); }}>Auto-detect</button>
        {/if}
      </div>
      <label class="row toggle">
        <span class="label">Play inside Kuro</span>
        <span class="grow muted">Video plays in this window. Off: mpv opens its own window.</span>
        <input type="checkbox" bind:checked={settings.embeddedPlayer} onchange={save} />
      </label>
      <label class="row toggle">
        <span class="label">Start fullscreen</span>
        <span class="grow muted">Open the player fullscreen when you press play.</span>
        <input type="checkbox" bind:checked={settings.fullscreen} onchange={save} />
      </label>
      <label class="row toggle">
        <span class="label">Prefer dub</span>
        <span class="grow muted">Default for shows you haven't picked Sub or Dub on yet.</span>
        <input type="checkbox" bind:checked={settings.preferDub} onchange={save} />
      </label>
    </div>
    <p class="faint small">
      In the player: <kbd>Ctrl</kbd>+<kbd>P</kbd> mini player (picture-in-picture) · <kbd>Ctrl</kbd>+<kbd>D</kbd> Sub/Dub ·
      <kbd>J</kbd> next subtitle · <kbd>#</kbd> next audio track · <kbd>[</kbd> <kbd>]</kbd> speed ·
      <kbd>Space</kbd> pause · <kbd>F</kbd> fullscreen
    </p>
  </section>

  <section>
    <h2>MyAnimeList</h2>
    <div class="list">
      <form class="row" onsubmit={saveMal}>
        <span class="label">Username</span>
        <input class="text grow" bind:value={malInput} placeholder="Your username, or the link to your list" spellcheck="false" />
        <button class="btn ghost" disabled={malInput.trim() === (settings.malUsername ?? "")}>Save</button>
      </form>
    </div>
    {#if malError}<p class="error small">{malError}</p>{/if}
    <p class="faint small">
      Your list shows in the MyAnimeList tab. It has to be public on MyAnimeList; Kuro keeps the last copy so it still shows offline.
    </p>
  </section>

  <section>
    <h2>Info &amp; artwork</h2>
    <div class="list">
      <label class="row toggle">
        <span class="label">Titles</span>
        <span class="grow muted">How AniList titles are shown.</span>
        <select bind:value={settings.titleLanguage} onchange={save}>
          <option value="english">English</option>
          <option value="romaji">Romaji</option>
        </select>
      </label>
      <div class="row">
        <span class="label">Re-match</span>
        <span class="grow muted">Look everything up again (your manual fixes are kept).</span>
        <button class="btn" onclick={onRefetch}>Re-match all</button>
      </div>
    </div>
    <p class="faint small">
      Covers, banners and descriptions come from AniList, episode titles from MyAnimeList (via Jikan). They are stored in
      <code>{settings.dataDir}</code> so Kuro works offline.
    </p>
  </section>
</div>

<style>
  .page {
    max-width: 860px;
    margin: 0 auto;
    padding: 36px 32px 80px;
  }
  h1 {
    font-size: 30px;
    margin-bottom: 28px;
  }
  section + section {
    margin-top: 38px;
  }
  h2 {
    font-size: 13px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--text-dim);
    margin-bottom: 10px;
  }
  p {
    margin: 0 0 14px;
    line-height: 1.6;
  }
  .small {
    font-size: 12.5px;
    margin-top: 12px;
  }
  code,
  kbd {
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--surface-2);
    color: var(--text);
    font-size: 12.5px;
    font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  }
  kbd {
    border: 1px solid var(--surface-3);
    border-bottom-width: 2px;
  }
  .list {
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--bg-raised);
    overflow: hidden;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    padding: 10px 16px;
  }
  .row + .row {
    border-top: 1px solid var(--line);
  }
  .toggle {
    cursor: pointer;
  }
  .label {
    width: 140px;
    flex: none;
    font-weight: 600;
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }
  .path.ok {
    color: var(--good);
  }
  .path.warn {
    color: var(--text-dim);
    white-space: normal;
  }
  .grow {
    flex: 1;
  }
  .buttons {
    display: flex;
    gap: 10px;
    margin-top: 14px;
  }
  input[type="checkbox"] {
    width: 18px;
    height: 18px;
    accent-color: var(--accent);
  }
  .text {
    min-width: 0;
    height: 34px;
    padding: 0 12px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
    outline: 0;
  }
  .text:focus {
    border-color: var(--surface-3);
  }
  .error {
    color: var(--bad, #ff6b6b);
  }
  select {
    height: 32px;
    padding: 0 10px;
    border-radius: var(--radius-sm);
    background: var(--surface);
    border: 1px solid var(--line);
  }
</style>

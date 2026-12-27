<script lang="ts">
  import InstanceIcon from "../components/InstanceIcon.svelte";
  import PlayButton from "../components/PlayButton.svelte";
  import ProgressBar from "../components/ProgressBar.svelte";
  import Icon from "../components/Icon.svelte";
  import BedrockCard from "../components/BedrockCard.svelte";
  import { app, go } from "../lib/store.svelte";
  import { duration, loaderName, relativeTime, speed } from "../lib/format";

  const played = $derived(app.recent.filter((i) => i.last_played).slice(0, 6));
  const hero = $derived(played[0] ?? app.recent[0]);
  const favorites = $derived(app.recent.filter((i) => i.favorite).slice(0, 8));
  const newest = $derived([...app.recent].sort((a, b) => b.created_at - a.created_at).slice(0, 4));
  const active = $derived(app.tasks.filter((t) => t.state === "running"));
</script>

<div class="page">
  {#if !hero}
    <section class="empty">
      <Icon name="cube" size={44} />
      <h1>Welcome</h1>
      <p class="muted">Create your first instance to download and play Minecraft.</p>
      <button class="primary" onclick={() => (app.newInstanceOpen = true)}><Icon name="plus" size={16} /> New instance</button>
    </section>
    <BedrockCard />
  {:else}
    <section class="hero" onclick={() => go({ name: "instance", id: hero.id })} role="presentation">
      <div class="glow"></div>
      <InstanceIcon id={hero.id} name={hero.name} icon={hero.icon} size={88} />
      <div class="hero-text">
        <div class="eyebrow">{hero.last_played ? "Continue playing" : "Ready to play"}</div>
        <h1>{hero.name}</h1>
        <div class="muted">
          {loaderName[hero.loader]} {hero.game_version} · Played {duration(hero.play_time_secs)} · {relativeTime(hero.last_played)}
        </div>
      </div>
      <PlayButton id={hero.id} name={hero.name} />
    </section>

    <BedrockCard />

    {#if active.length}
      <section>
        <div class="section-head"><h2>Downloads</h2><button class="link" onclick={() => go({ name: "downloads" })}>View all</button></div>
        <div class="card list">
          {#each active as t (t.id)}
            <div class="task">
              <div class="task-top"><span>{t.title}</span><span class="muted">{t.finished_files}/{t.total_files} · {speed(t.speed_bps)}</span></div>
              <ProgressBar value={t.total_files ? t.finished_files / t.total_files : 0} />
            </div>
          {/each}
        </div>
      </section>
    {/if}

    {#if played.length > 1}
      <section>
        <div class="section-head"><h2>Recently played</h2></div>
        <div class="strip">
          {#each played.slice(1) as i (i.id)}
            <button class="mini" onclick={() => go({ name: "instance", id: i.id })}>
              <InstanceIcon id={i.id} name={i.name} icon={i.icon} size={44} />
              <div class="mini-text"><b>{i.name}</b><span class="muted">{i.game_version} · {relativeTime(i.last_played)}</span></div>
              <PlayButton id={i.id} name={i.name} compact />
            </button>
          {/each}
        </div>
      </section>
    {/if}

    {#if favorites.length}
      <section>
        <div class="section-head"><h2>Favorites</h2></div>
        <div class="strip">
          {#each favorites as i (i.id)}
            <button class="mini" onclick={() => go({ name: "instance", id: i.id })}>
              <InstanceIcon id={i.id} name={i.name} icon={i.icon} size={44} />
              <div class="mini-text"><b>{i.name}</b><span class="muted">{loaderName[i.loader]} {i.game_version}</span></div>
              <PlayButton id={i.id} name={i.name} compact />
            </button>
          {/each}
        </div>
      </section>
    {/if}

    <section>
      <div class="section-head"><h2>Recently added</h2><button class="link" onclick={() => go({ name: "library" })}>Library</button></div>
      <div class="strip">
        {#each newest as i (i.id)}
          <button class="mini" onclick={() => go({ name: "instance", id: i.id })}>
            <InstanceIcon id={i.id} name={i.name} icon={i.icon} size={44} />
            <div class="mini-text"><b>{i.name}</b><span class="muted">{i.game_version} · added {relativeTime(i.created_at)}</span></div>
          </button>
        {/each}
        <button class="mini add" onclick={() => (app.newInstanceOpen = true)}><Icon name="plus" size={20} /> New instance</button>
      </div>
    </section>
  {/if}
</div>

<style>
  .hero {
    position: relative;
    overflow: hidden;
    display: flex;
    align-items: center;
    gap: 22px;
    padding: 28px;
    border-radius: 20px;
    background: linear-gradient(120deg, color-mix(in srgb, var(--accent) 16%, var(--surface-1)), var(--surface-1) 60%);
    border: 1px solid var(--border);
    cursor: pointer;
  }
  .glow {
    position: absolute;
    inset: -40% -10% auto auto;
    width: 420px;
    height: 420px;
    background: radial-gradient(circle, color-mix(in srgb, var(--accent) 18%, transparent), transparent 65%);
    pointer-events: none;
  }
  .hero-text {
    flex: 1;
    min-width: 0;
  }
  .eyebrow {
    color: var(--accent);
    font-size: 12px;
    font-weight: 650;
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }
  h1 {
    margin: 4px 0 6px;
    font-size: 28px;
    letter-spacing: -0.02em;
  }
  section {
    margin-bottom: 26px;
  }
  .section-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    margin-bottom: 10px;
  }
  h2 {
    font-size: 15px;
    margin: 0;
  }
  .strip {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 10px;
  }
  .mini {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border-radius: var(--radius);
    background: var(--surface-1);
    border: 1px solid var(--border);
    color: var(--text);
    text-align: left;
    transition: background 0.15s, transform 0.15s;
  }
  .mini:hover {
    background: var(--surface-2);
    transform: translateY(-1px);
  }
  .mini-text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .mini-text b {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .mini-text span {
    font-size: 12px;
  }
  .add {
    justify-content: center;
    color: var(--text-dim);
    border-style: dashed;
  }
  .task {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 14px;
  }
  .task-top {
    display: flex;
    justify-content: space-between;
    font-size: 13px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 100px 0;
    color: var(--text-dim);
  }
  .empty h1 {
    color: var(--text);
  }
</style>

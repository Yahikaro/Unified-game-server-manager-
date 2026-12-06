<script lang="ts">
  import type { GameEntry } from "../lib/types";
  import { t, tn } from "../lib/i18n.svelte";

  let { games, onopen }: { games: GameEntry[]; onopen: (gameId: string) => void } = $props();

  // Two-letter monogram shown until real artwork ships with an adapter.
  function monogram(title: string): string {
    const words = title.split(/\s+/).filter(Boolean);
    return (words.length > 1 ? words[0][0] + words[1][0] : title.slice(0, 2)).toUpperCase();
  }
</script>

<section class="screen">
  <header>
    <h1>{t("library.title")}</h1>
    <p class="sub">{t("library.subtitle")}</p>
  </header>

  {#if games.length === 0}
    <div class="empty">
      <div class="slots" aria-hidden="true">
        <span></span><span></span><span></span>
      </div>
      <h2>{t("library.empty_title")}</h2>
      <p>{t("library.empty_body")}</p>
    </div>
  {:else}
    <ul class="grid">
      {#each games as g (g.id)}
        <li class="tile" style:--game-accent={g.accent_hex}>
          <button class="open" onclick={() => onopen(g.id)}>
            <span class="art" aria-hidden="true">
              <span class="mono">{monogram(t(g.title_key))}</span>
            </span>
            <span class="head">
              <h2>{t(g.title_key)}</h2>
              <span class="count">{tn("library.servers_count", g.server_count)}</span>
            </span>
          </button>
          <div class="meta">
            {#if g.limitations.length}
              <ul class="limits">
                {#each g.limitations as l (l.key)}<li>{t(l.key)}</li>{/each}
              </ul>
            {/if}
            <details>
              <summary>{t("library.capabilities")}</summary>
              <ul class="caps">
                {#each g.capabilities as c (c)}<li>{t(`capability.${c}`)}</li>{/each}
              </ul>
            </details>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: 1280px;
  }

  header {
    margin-bottom: var(--s-8);
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .sub {
    color: var(--c-text-2);
    margin-top: var(--s-1);
  }

  .grid {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: var(--s-6);
  }

  .tile {
    border-radius: var(--r-tile);
    background: var(--c-surface);
    border: 1px solid var(--c-line);
    overflow: hidden;
    transition:
      border-color var(--t-med) var(--ease),
      transform var(--t-med) var(--ease);
  }

  .tile:hover {
    border-color: color-mix(in srgb, var(--game-accent) 55%, var(--c-line));
    transform: translateY(-2px);
  }

  /* The game's own color lights the cover from below, like a lit box on a shelf. */
  .open {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;
  }

  .head {
    display: grid;
    gap: var(--s-1);
    padding: var(--s-4) var(--s-4) 0;
  }

  .art {
    aspect-ratio: 4 / 3;
    display: grid;
    place-items: center;
    background:
      radial-gradient(120% 90% at 50% 110%, color-mix(in srgb, var(--game-accent) 70%, transparent), transparent 70%),
      linear-gradient(180deg, var(--c-surface-2), color-mix(in srgb, var(--game-accent) 18%, var(--c-surface-2)));
  }

  .mono {
    font-family: var(--f-display);
    font-weight: 700;
    font-size: 56px;
    color: color-mix(in srgb, var(--game-accent) 35%, white);
    opacity: 0.9;
  }

  .meta {
    padding: 0 var(--s-4) var(--s-4);
    display: grid;
    gap: var(--s-1);
  }

  .head h2 {
    font-family: var(--f-display);
    font-size: var(--fs-lg);
    font-weight: 500;
  }

  .count {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .limits {
    margin: var(--s-2) 0 0;
    padding: var(--s-2) var(--s-3);
    list-style: none;
    border-radius: var(--r-control);
    background: color-mix(in srgb, var(--c-transition) 10%, transparent);
    color: color-mix(in srgb, var(--c-transition) 80%, white);
    font-size: var(--fs-xs);
  }

  .limits li + li {
    margin-top: var(--s-2);
  }

  details {
    margin-top: var(--s-2);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  summary {
    cursor: pointer;
  }

  .caps {
    margin: var(--s-2) 0 0;
    padding-left: var(--s-4);
  }

  .empty {
    max-width: 520px;
    margin-top: var(--s-12);
  }

  .empty h2 {
    font-size: var(--fs-xl);
    margin-top: var(--s-6);
  }

  .empty p {
    color: var(--c-text-2);
    margin-top: var(--s-2);
  }

  .slots {
    display: flex;
    gap: var(--s-3);
  }

  .slots span {
    width: 88px;
    aspect-ratio: 4 / 3;
    border-radius: var(--r-panel);
    border: 1px dashed var(--c-line-strong);
  }
</style>

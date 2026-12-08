<script lang="ts">
  import { untrack } from "svelte";
  import Chip from "./Chip.svelte";
  import ModIcon from "./ModIcon.svelte";
  import Notice from "./Notice.svelte";
  import Panel from "./Panel.svelte";
  import SideBadge from "./SideBadge.svelte";
  import { modsApi } from "../../lib/api";
  import { i18n, t } from "../../lib/i18n.svelte";
  import { errorMessage, keyStr, type ReviewRequest } from "../../lib/mods";
  import type { ModSearchHit, ModServer } from "../../lib/types";

  let { server, refresh, onreview }: { server: ModServer; refresh: number; onreview: (r: ReviewRequest) => void } = $props();

  const PAGE = 20;
  let query = $state("");
  let searched = $state<string | null>(null);
  let hits = $state<ModSearchHit[]>([]);
  let total = $state(0);
  let busy = $state(false);
  let failure = $state<string | null>(null);

  const placeholder = $derived(t("mods.browse.placeholder"));
  const count = (n: number) => new Intl.NumberFormat(i18n.lang).format(n);

  async function run(offset = 0) {
    const q = query.trim();
    busy = true;
    failure = null;
    try {
      const page = await modsApi.search(server.id, { query: q, offset, limit: PAGE });
      hits = offset === 0 ? page.hits : [...hits, ...page.hits];
      total = page.total;
      searched = q;
    } catch (e) {
      failure = errorMessage(i18n.lang, e);
    } finally {
      busy = false;
    }
  }

  // After an install the "installed" marks change: search again.
  let seen: number | null = null;
  $effect(() => {
    const r = refresh;
    untrack(() => {
      if (seen !== null && r !== seen && searched !== null) run();
      seen = r;
    });
  });

  // A different server means different filters.
  let shownFor = "";
  $effect(() => {
    const id = server.id;
    untrack(() => {
      if (shownFor && id !== shownFor) {
        hits = [];
        total = 0;
        searched = null;
        failure = null;
      }
      shownFor = id;
    });
  });

  function install(h: ModSearchHit) {
    const id = server.id;
    const changes = [{ op: "install" as const, ref: h.ref }];
    onreview({
      title: t("mods.review.title_install", { name: h.title }),
      load: async () => ({ plan: await modsApi.plan(id, changes) }),
      apply: () => modsApi.apply(id, changes),
    });
  }
</script>

<div class="stack">
  <form
    class="bar"
    role="search"
    onsubmit={(e) => {
      e.preventDefault();
      run();
    }}
  >
    <label class="sr-only" for="mods-search">{t("mods.browse.label")}</label>
    <span class="field">
      <ModIcon name="search" />
      <input id="mods-search" type="search" bind:value={query} {placeholder} autocomplete="off" spellcheck="false" />
    </span>
    <button class="btn primary" type="submit" disabled={busy}>{busy ? t("mods.browse.searching") : t("mods.browse.search")}</button>
  </form>
  <p class="lede">{t("mods.browse.lede")}</p>

  {#if failure}
    <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
  {/if}

  {#if searched === null}
    {#if !failure}<p class="muted">{t("mods.browse.start")}</p>{/if}
  {:else if hits.length === 0}
    <p class="muted" role="status">{t("mods.browse.empty")}</p>
  {:else}
    <Panel title={t("mods.browse.results")} meta={t("mods.browse.shown", { shown: hits.length, total })}>
      <ul class="list">
        {#each hits as h (keyStr(h.ref))}
          <li class="hit">
            <div class="info">
              <div class="title">
                <span class="name">{h.title}</span>
                {#if h.author}<span class="by">{t("mods.browse.by", { author: h.author })}</span>{/if}
              </div>
              {#if h.description}<p class="desc">{h.description}</p>{/if}
              <div class="chips">
                <SideBadge side={h.side} />
                {#if h.downloads !== null}<span class="by">{t("mods.browse.downloads", { n: count(h.downloads) })}</span>{/if}
              </div>
              {#if h.side === "unknown"}<p class="hint">{t("mods.side_hint.unknown")}</p>{/if}
            </div>
            {#if h.installed}
              <Chip>{t("mods.browse.installed")}</Chip>
            {:else}
              <button class="btn sm" onclick={() => install(h)}><ModIcon name="download" />{t("mods.browse.install")}</button>
            {/if}
          </li>
        {/each}
      </ul>
      {#if hits.length < total}
        <div class="more">
          <button class="btn sm" disabled={busy} onclick={() => run(hits.length)}>{t("mods.browse.more")}</button>
        </div>
      {/if}
    </Panel>
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--s-4);
  }

  .bar {
    display: flex;
    gap: var(--s-3);
  }

  .field {
    flex: 1;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control-h);
    padding: 0 var(--s-3);
    border: 1px solid var(--c-line-strong, var(--c-line));
    border-radius: var(--r-control);
    background: var(--c-surface-2, transparent);
    color: var(--c-text-3);
  }

  .field:focus-within {
    border-color: var(--c-accent);
  }

  .field input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--c-text);
    font: inherit;
  }

  .lede,
  .muted,
  .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    margin: 0;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .list > li + li {
    border-top: 1px solid var(--c-line);
  }

  .hit {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: var(--s-4);
    align-items: center;
    padding: var(--s-3) var(--s-5);
  }

  .info {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  .title {
    display: flex;
    align-items: baseline;
    gap: var(--s-3);
    min-width: 0;
  }

  .name {
    font-weight: 600;
  }

  .by {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }

  .desc {
    margin: 0;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    align-items: center;
  }

  .btn.sm {
    height: 30px;
    padding: 0 var(--s-3);
  }

  .more {
    padding: var(--s-3) var(--s-5);
    border-top: 1px solid var(--c-line);
  }
</style>

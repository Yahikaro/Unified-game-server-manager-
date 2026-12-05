<script lang="ts">
  import GameGlyph, { hasGlyph } from "../components/GameGlyph.svelte";
  import { api, isCommandError } from "../lib/api";
  import { formatBytes } from "../lib/format";
  import { i18n, t, tn } from "../lib/i18n.svelte";
  import { countByFilter, filters, groupOf, monogram, tileTitle, visibleTiles, type Filter } from "../lib/library";
  import type { GameEntry, LibraryTile, LibraryUpdate, LibraryView } from "../lib/types";

  let {
    games,
    onopen,
    onupdate,
  }: { games: GameEntry[]; onopen: (gameId: string) => void; onupdate: (u: LibraryUpdate) => void } = $props();

  let view = $state<LibraryView | null>(null);
  let loadError = $state<string | null>(null);
  let filter = $state<Filter>("all");
  let query = $state("");
  let refreshing = $state(false);
  let busy = $state<Record<string, "install" | "remove">>({});
  let errors = $state<Record<string, string>>({});
  let confirmRemove = $state<string | null>(null);

  const tiles = $derived(view?.tiles ?? []);
  const counts = $derived(countByFilter(tiles));
  const shown = $derived(visibleTiles(tiles, filter, query, i18n.lang));
  const own = $derived(shown.filter((x) => groupOf(x.state) !== "soon"));
  const soon = $derived(shown.filter((x) => groupOf(x.state) === "soon"));
  const gameById = $derived(new Map(games.map((g) => [g.id, g])));

  function describe(e: unknown): string {
    return isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });
  }

  api
    .libraryCatalog()
    .then((v) => (view = v))
    .catch((e) => (loadError = describe(e)));

  async function refresh() {
    refreshing = true;
    try {
      view = await api.refreshCatalog();
    } catch (e) {
      loadError = describe(e);
    } finally {
      refreshing = false;
    }
  }

  async function run(id: string, kind: "install" | "remove") {
    busy[id] = kind;
    delete errors[id];
    try {
      const u = kind === "install" ? await api.installGamePackage(id) : await api.removeGamePackage(id);
      view = u.library;
      onupdate(u);
      confirmRemove = null;
    } catch (e) {
      errors[id] = describe(e);
    } finally {
      delete busy[id];
    }
  }

  function title(x: LibraryTile): string {
    const g = gameById.get(x.id);
    return g ? t(g.title_key) : tileTitle(x, i18n.lang);
  }

  function openable(x: LibraryTile): boolean {
    return (x.state === "ready" || x.state === "installed" || x.state === "update_available") && gameById.has(x.id);
  }

  function statusLine(): string {
    const s = view?.status;
    if (!s) return "";
    if (s.last_error) return t("library.catalog.failed", { reason: t(`errors.${s.last_error}`, { message: "" }) });
    if (!s.online_updates) return t("library.catalog.bundled_only");
    if (s.checked_at) {
      const when = new Date(s.checked_at).toLocaleString(i18n.lang, { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
      return t(s.source === "downloaded" ? "library.catalog.checked_downloaded" : "library.catalog.checked_bundled", { when });
    }
    return t("library.catalog.not_checked");
  }
</script>

<section class="screen">
  <header>
    <div class="titles">
      <h1>{t("library.title")}</h1>
      <p class="sub">{t("library.subtitle")}</p>
    </div>
    {#if view}
      <div class="catalog" class:warn={view.status.last_error}>
        <span>{statusLine()}</span>
        <button class="btn" onclick={refresh} disabled={refreshing || !view.status.online_updates} title={view.status.online_updates ? undefined : t("library.catalog.refresh_off")}>
          {refreshing ? t("library.catalog.refreshing") : t("library.catalog.refresh")}
        </button>
      </div>
    {/if}
  </header>

  {#if loadError}<p class="error" role="alert">{loadError}</p>{/if}

  {#if view}
    <div class="toolbar">
      <input class="search" type="search" placeholder={t("library.search")} aria-label={t("library.search")} bind:value={query} />
      <div class="seg" role="radiogroup" aria-label={t("library.filter.label")}>
        {#each filters as f (f)}
          <button role="radio" aria-checked={filter === f} class:on={filter === f} onclick={() => (filter = f)}>
            {t(`library.filter.${f}`)} <span class="n">{counts[f]}</span>
          </button>
        {/each}
      </div>
    </div>

    {#if shown.length === 0}
      <p class="nothing">{t("library.nothing_found")}</p>
    {/if}

    {#if own.length}
      <ul class="bays">
        {#each own as x (x.id)}
          {@const g = gameById.get(x.id)}
          {@const lit = openable(x)}
          <li class="bay" class:lit style:--game-accent={x.accent}>
            {#snippet cover()}
              <span class="art" aria-hidden="true">
                <span class="glyph">
                  {#if hasGlyph(x.glyph)}<GameGlyph name={x.glyph} size={76} stroke={1.3} />{:else}<span class="mono">{monogram(title(x))}</span>{/if}
                </span>
                <span class="led"></span>
              </span>
              <span class="head">
                <h2>{title(x)}</h2>
                <span class="meta">
                  {#if lit}
                    {tn("library.servers_count", g?.server_count ?? x.server_count)}
                  {:else if x.state === "available"}
                    {t("library.package_line", { version: x.available_version ?? "", size: formatBytes(x.download_size ?? 0, i18n.lang) })}
                  {/if}
                </span>
              </span>
            {/snippet}
            {#if lit}
              <button class="open" onclick={() => onopen(x.id)}>{@render cover()}</button>
            {:else}
              <div class="open static">{@render cover()}</div>
            {/if}

            <div class="foot">
              {#if x.state === "available" || x.state === "update_available"}
                <button class="btn primary" disabled={busy[x.id] !== undefined} onclick={() => run(x.id, "install")}>
                  {#if busy[x.id] === "install"}
                    {t("library.installing")}
                  {:else}
                    {x.state === "available" ? t("library.install") : t("library.update", { version: x.available_version ?? "" })}
                  {/if}
                </button>
                {#if x.state === "available"}<span class="from">{t("library.from_github")}</span>{/if}
              {/if}
              {#if errors[x.id]}<p class="error" role="alert">{errors[x.id]}</p>{/if}

              {#if g}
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
                  {#if x.installed_version}
                    <p class="pkg">{t("library.package_installed", { version: x.installed_version })}</p>
                    {#if confirmRemove === x.id}
                      <p class="confirm">{t("library.remove_confirm")}</p>
                      <span class="row">
                        <button class="btn danger" disabled={busy[x.id] !== undefined} onclick={() => run(x.id, "remove")}>{t("library.remove")}</button>
                        <button class="btn" onclick={() => (confirmRemove = null)}>{t("common.cancel")}</button>
                      </span>
                    {:else}
                      <button class="btn danger" onclick={() => (confirmRemove = x.id)}>{t("library.remove")}</button>
                    {/if}
                  {/if}
                </details>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {/if}

    {#if soon.length}
      <h2 class="rack-title">{t("library.soon_title")}</h2>
      <p class="rack-sub">{t("library.soon_body")}</p>
      <ul class="rack">
        {#each soon as x (x.id)}
          <li class="slot" style:--game-accent={x.accent}>
            <span class="slot-glyph" aria-hidden="true">
              {#if hasGlyph(x.glyph)}<GameGlyph name={x.glyph} size={22} />{:else}{monogram(title(x))}{/if}
            </span>
            <span class="slot-name">{title(x)}</span>
            <span class="slot-state">{t(`library.state.${x.state}`)}</span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: 1280px;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--s-4) var(--s-8);
    margin-bottom: var(--s-6);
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
    max-width: 60ch;
  }

  .catalog {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    max-width: 52ch;
  }

  .catalog.warn span {
    color: var(--c-transition);
  }

  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-3);
    align-items: center;
    margin-bottom: var(--s-6);
  }

  .search {
    height: var(--control-h);
    min-width: 240px;
    flex: 0 1 320px;
    padding: 0 var(--s-3);
    border-radius: var(--r-chip);
    border: 1px solid var(--c-line);
    background: var(--c-surface-2);
  }

  .seg {
    display: inline-flex;
    padding: 3px;
    gap: 2px;
    border-radius: var(--r-control);
    background: var(--c-surface);
    border: 1px solid var(--c-line);
  }

  .seg button {
    height: calc(var(--control-h) - 8px);
    padding: 0 var(--s-3);
    border: 0;
    border-radius: var(--r-chip);
    background: none;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .seg button.on {
    background: var(--c-surface-3);
    color: var(--c-text);
  }

  .seg .n {
    color: var(--c-text-3);
    margin-left: 2px;
  }

  .nothing {
    color: var(--c-text-2);
  }

  /* Bays: lit compartments of the server room. A game you can run glows in
     its own color; one you can install sits dark with its light on standby. */
  .bays {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(232px, 1fr));
    gap: var(--s-6);
  }

  .bay {
    display: flex;
    flex-direction: column;
    border-radius: var(--r-tile);
    background: var(--c-surface);
    border: 1px solid var(--c-line);
    overflow: hidden;
    transition:
      border-color var(--t-med) var(--ease),
      transform var(--t-med) var(--ease),
      box-shadow var(--t-med) var(--ease);
  }

  .bay.lit:hover {
    border-color: color-mix(in srgb, var(--game-accent) 55%, var(--c-line));
    transform: translateY(-2px);
    box-shadow: var(--e-tile-hover);
  }

  .open {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;
  }

  .open.static {
    cursor: default;
  }

  .art {
    position: relative;
    aspect-ratio: 16 / 10;
    display: grid;
    place-items: center;
    background: linear-gradient(180deg, var(--c-surface-2), color-mix(in srgb, var(--game-accent) 10%, var(--c-surface-2)));
    color: color-mix(in srgb, var(--game-accent) 45%, var(--c-text-3));
  }

  .lit .art {
    background:
      radial-gradient(120% 90% at 50% 115%, color-mix(in srgb, var(--game-accent) 70%, transparent), transparent 70%),
      linear-gradient(180deg, var(--c-surface-2), color-mix(in srgb, var(--game-accent) 20%, var(--c-surface-2)));
    color: color-mix(in srgb, var(--game-accent) 30%, white);
  }

  .glyph {
    display: grid;
    place-items: center;
    filter: drop-shadow(0 2px 14px rgba(0, 0, 0, 0.35));
  }

  .mono {
    font-family: var(--f-display);
    font-weight: 700;
    font-size: 52px;
  }

  /* The bay's light: off for installable games, the game's color when lit. */
  .led {
    position: absolute;
    top: var(--s-3);
    right: var(--s-3);
    width: 8px;
    height: 18px;
    border-radius: 3px;
    background: var(--c-surface-3);
    box-shadow: inset 0 0 0 1px var(--c-line-strong);
  }

  .lit .led {
    background: var(--game-accent);
    box-shadow: 0 0 10px color-mix(in srgb, var(--game-accent) 60%, transparent);
  }

  .head {
    display: grid;
    gap: var(--s-1);
    padding: var(--s-4) var(--s-4) 0;
  }

  .head h2 {
    font-family: var(--f-display);
    font-size: var(--fs-lg);
    font-weight: 500;
    line-height: 1.25;
  }

  .meta {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .foot {
    padding: var(--s-3) var(--s-4) var(--s-4);
    display: grid;
    gap: var(--s-2);
    align-content: start;
  }

  .foot > .btn {
    justify-self: start;
  }

  .from {
    color: var(--c-text-3);
    font-size: var(--fs-xs);
  }

  .error {
    color: var(--c-danger);
    font-size: var(--fs-sm);
  }

  .limits {
    margin: 0;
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

  .pkg,
  .confirm {
    margin: var(--s-3) 0 var(--s-2);
  }

  .row {
    display: flex;
    gap: var(--s-2);
  }

  /* "Soon": a rack of unlit slots, quieter than the bays above. */
  .rack-title {
    margin-top: var(--s-10);
    font-size: var(--fs-xl);
  }

  .rack-sub {
    color: var(--c-text-2);
    margin: var(--s-1) 0 var(--s-4);
    max-width: 64ch;
  }

  .rack {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    border: 1px solid var(--c-line);
    border-radius: var(--r-panel);
    background: var(--c-surface);
    overflow: hidden;
  }

  .slot {
    display: grid;
    grid-template-columns: 36px 1fr auto;
    align-items: center;
    gap: var(--s-3);
    min-height: 52px;
    padding: var(--s-2) var(--s-4) var(--s-2) var(--s-3);
    border-bottom: 1px solid var(--c-line);
    border-right: 1px solid var(--c-line);
    margin: 0 -1px -1px 0;
  }

  .slot-glyph {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-chip);
    background: color-mix(in srgb, var(--game-accent) 9%, var(--c-surface-2));
    color: color-mix(in srgb, var(--game-accent) 55%, var(--c-text-3));
    font-family: var(--f-display);
    font-size: 12px;
    font-weight: 700;
  }

  .slot-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .slot-state {
    color: var(--c-text-3);
    font-size: var(--fs-xs);
  }
</style>

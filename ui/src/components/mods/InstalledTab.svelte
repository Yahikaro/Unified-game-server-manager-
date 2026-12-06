<script lang="ts">
  import { untrack } from "svelte";
  import Toggle from "../Toggle.svelte";
  import Chip from "./Chip.svelte";
  import IssueList from "./IssueList.svelte";
  import ModIcon from "./ModIcon.svelte";
  import Notice from "./Notice.svelte";
  import Panel from "./Panel.svelte";
  import SideBadge from "./SideBadge.svelte";
  import { modsApi } from "../../lib/api";
  import { i18n, t, tn } from "../../lib/i18n.svelte";
  import { errorMessage, keyStr, parseWorkshopRef, sourceName, toKey, type ReviewRequest } from "../../lib/mods";
  import type { InstalledMod, InstalledMods, ModChange, ModServer, UpdateInfo } from "../../lib/types";

  let { server, refresh, onreview }: { server: ModServer; refresh: number; onreview: (r: ReviewRequest) => void } = $props();

  let data = $state<InstalledMods | null>(null);
  let failure = $state<string | null>(null);
  let updates = $state<UpdateInfo[] | null>(null);
  let checking = $state(false);

  // Reload when the server changes or after an applied change. Updates that
  // are already shown are re-checked so they stay accurate.
  let shown = "";
  $effect(() => {
    const id = server.id;
    void refresh;
    untrack(() => {
      if (id !== shown) {
        shown = id;
        data = null;
        updates = null;
      }
      failure = null;
      modsApi
        .installed(id)
        .then((d) => {
          if (id === server.id) data = d;
        })
        .catch((e) => (failure = errorMessage(i18n.lang, e)));
      if (updates !== null) checkUpdates();
    });
  });

  async function checkUpdates() {
    checking = true;
    try {
      updates = await modsApi.updates(server.id);
    } catch (e) {
      failure = errorMessage(i18n.lang, e);
    } finally {
      checking = false;
    }
  }

  const nameOf = (u: UpdateInfo) => data?.mods.find((m) => keyStr(m.ref) === keyStr(u.key))?.display_name ?? u.key.project;

  function review(title: string, changes: ModChange[]) {
    const id = server.id;
    onreview({ title, load: async () => ({ plan: await modsApi.plan(id, changes) }), apply: () => modsApi.apply(id, changes) });
  }

  const toggle = (m: InstalledMod, enabled: boolean) =>
    review(t(enabled ? "mods.review.title_enable" : "mods.review.title_disable", { name: m.display_name }), [
      { op: "set_enabled", key: toKey(m.ref), enabled },
    ]);
  const remove = (m: InstalledMod) => review(t("mods.review.title_remove", { name: m.display_name }), [{ op: "remove", key: toKey(m.ref) }]);
  const update = (u: UpdateInfo) =>
    review(t("mods.review.title_update", { name: nameOf(u) }), [{ op: "update", key: u.key, to: u.latest.ref.version }]);
  const updateAll = (list: UpdateInfo[]) =>
    review(
      t("mods.review.title_update_all"),
      list.map((u) => ({ op: "update" as const, key: u.key, to: u.latest.ref.version })),
    );

  // Adding by Workshop link or id (games whose adapter offers `steam-workshop`, e.g. Project Zomboid).
  const workshop = $derived(server.sources.includes("steam-workshop"));
  let wsInput = $state("");
  let wsInvalid = $state(false);
  function addWorkshop(e: SubmitEvent) {
    e.preventDefault();
    const item = parseWorkshopRef(wsInput);
    wsInvalid = item === null;
    if (item === null) return;
    review(t("mods.workshop.review_add", { item }), [
      { op: "install", ref: { source: "steam-workshop", project: item, version: null } },
    ]);
    wsInput = "";
  }

  const sides = ["server", "both", "client", "unknown"] as const;
</script>

{#if failure}
  <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
{/if}

{#if !data}
  <p class="loading" role="status">{t("mods.loading")}</p>
{:else}
  <div class="stack">
    {#if data.issues.length}
      <Panel title={t("mods.installed.issues_title")}>
        <div class="pad"><IssueList issues={data.issues} /></div>
      </Panel>
    {/if}

    {#if workshop}
      <Panel title={t("mods.workshop.add_title")}>
        <form class="pad add" onsubmit={addWorkshop}>
          <label for="ws-ref">{t("mods.workshop.add_label")}</label>
          <div class="row">
            <input
              id="ws-ref"
              class="input mono"
              type="text"
              inputmode="url"
              autocomplete="off"
              spellcheck="false"
              placeholder={t("mods.workshop.add_placeholder")}
              bind:value={wsInput}
              oninput={() => (wsInvalid = false)}
              aria-invalid={wsInvalid}
              aria-describedby="ws-hint"
            />
            <button class="btn sm primary" type="submit" disabled={!wsInput.trim()}><ModIcon name="download" />{t("mods.workshop.add_button")}</button>
          </div>
          <p id="ws-hint" class="hint" class:bad={wsInvalid} role={wsInvalid ? "alert" : undefined}>
            {wsInvalid ? t("mods.workshop.add_invalid") : t("mods.workshop.add_hint")}
          </p>
        </form>
      </Panel>
    {/if}

    {#if updates}
      <Panel title={t("mods.installed.updates_title")} meta={updates.length ? String(updates.length) : undefined}>
        {#snippet actions()}
          {#if updates && updates.length > 1}
            <button class="btn sm" onclick={() => updateAll(updates!)}><ModIcon name="download" />{t("mods.installed.update_all")}</button>
          {/if}
        {/snippet}
        {#if updates.length === 0}
          <p class="pad muted">{t("mods.installed.no_updates")}</p>
        {:else}
          <ul class="list">
            {#each updates as u (keyStr(u.key))}
              <li class="update">
                <span class="name">{nameOf(u)}</span>
                <span class="mono">{u.current ?? "?"} <span aria-hidden="true">→</span> {u.latest.version_label}</span>
                <button class="btn sm" onclick={() => update(u)}>{t("mods.installed.update")}</button>
              </li>
            {/each}
          </ul>
        {/if}
      </Panel>
    {/if}

    <Panel title={t("mods.installed.list_title")} meta={tn("mods.installed.count", data.mods.length)}>
      {#snippet actions()}
        <button class="btn sm" onclick={checkUpdates} disabled={checking}>
          <ModIcon name="refresh" />{checking ? t("mods.installed.checking") : t("mods.installed.check_updates")}
        </button>
      {/snippet}
      <details class="legend">
        <summary>{t("mods.side_legend")}</summary>
        <dl>
          {#each sides as s (s)}
            <div><dt><SideBadge side={s} /></dt><dd>{t(`mods.side_hint.${s}`)}</dd></div>
          {/each}
        </dl>
      </details>
      {#if data.mods.length === 0}
        <p class="pad muted">{t("mods.installed.empty")}</p>
      {:else}
        <ul class="list">
          {#each data.mods as m (keyStr(m.ref))}
            <li class="mod" class:off={!m.enabled}>
              <div class="info">
                <div class="title">
                  <span class="name">{m.display_name}</span>
                  <span class="mono ver">{m.version_label ?? t("mods.installed.no_version")}</span>
                </div>
                <div class="chips">
                  <SideBadge side={m.side} />
                  {#if m.side === "client" || m.side === "both" || m.client_delivery === "automatic"}
                    <Chip>{t(`mods.delivery.${m.client_delivery}`)}</Chip>
                  {/if}
                  <Chip title={t(`mods.origin.${m.origin}_hint`)}>
                    {t(`mods.origin.${m.origin}`)}
                  </Chip>
                  <span class="src">{sourceName(i18n.lang, m.ref.source)}</span>
                </div>
                {#if m.side === "unknown"}<p class="hint">{t("mods.side_hint.unknown")}</p>{/if}
              </div>
              <div class="switch" role="group" aria-label={m.display_name}>
                <Toggle checked={m.enabled} label={t("mods.installed.enabled")} onchange={(v) => toggle(m, v)} />
              </div>
              <button class="icon-btn" aria-label={t("mods.installed.remove_aria", { name: m.display_name })} title={t("mods.installed.remove_aria", { name: m.display_name })} onclick={() => remove(m)}>
                <ModIcon name="trash" size={18} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </Panel>
  </div>
{/if}

<style>
  .add {
    display: grid;
    gap: var(--s-2);
  }

  .add label {
    font-weight: 600;
  }

  .add .row {
    display: flex;
    gap: var(--s-3);
    align-items: center;
  }

  .add .input {
    flex: 1;
    min-width: 0;
  }

  .add .hint {
    margin: 0;
    color: var(--c-text-3);
  }

  .add .hint.bad {
    color: var(--c-fail);
  }

  .stack {
    display: grid;
    gap: var(--s-4);
  }

  .loading,
  .muted {
    color: var(--c-text-3);
  }

  .pad {
    padding: var(--s-4) var(--s-5);
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .list > li + li {
    border-top: 1px solid var(--c-line);
  }

  .update {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    gap: var(--s-4);
    align-items: center;
    padding: var(--s-2) var(--s-5);
  }

  .mod {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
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

  .off .name {
    color: var(--c-text-3);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }

  .ver {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    align-items: center;
  }

  .src {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }

  .hint {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }

  .switch :global(.row) {
    padding: 0;
    gap: var(--s-3);
  }

  .switch :global(label) {
    font-size: var(--fs-sm);
    font-weight: 400;
    color: var(--c-text-2);
  }

  .icon-btn {
    width: var(--control-h);
    height: var(--control-h);
    display: grid;
    place-items: center;
    border: 1px solid transparent;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--c-text-3);
    transition:
      background var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  .icon-btn:hover {
    background: var(--c-fail-wash);
    color: var(--c-danger);
  }

  .btn.sm {
    height: 30px;
    padding: 0 var(--s-3);
  }

  .legend {
    padding: var(--s-3) var(--s-5);
    border-bottom: 1px solid var(--c-line);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .legend summary {
    cursor: pointer;
    width: fit-content;
  }

  .legend dl {
    margin: var(--s-3) 0 var(--s-1);
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: var(--s-3);
  }

  .legend dl > div {
    display: grid;
    gap: 6px;
    align-content: start;
  }

  .legend dt,
  .legend dd {
    margin: 0;
  }
</style>

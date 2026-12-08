<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import CollectionsTab from "../components/mods/CollectionsTab.svelte";
  import HistoryTab from "../components/mods/HistoryTab.svelte";
  import InstalledTab from "../components/mods/InstalledTab.svelte";
  import LoadOrderTab from "../components/mods/LoadOrderTab.svelte";
  import SearchTab from "../components/mods/SearchTab.svelte";
  import Notice from "../components/mods/Notice.svelte";
  import ReviewDialog from "../components/mods/ReviewDialog.svelte";
  import { modsApi } from "../lib/api";
  import { i18n, t } from "../lib/i18n.svelte";
  import { errorMessage, gameName, sourceName, type ReviewRequest } from "../lib/mods";
  import type { ModServer } from "../lib/types";

  type Tab = "installed" | "browse" | "load_order" | "collections" | "history";

  const query = new URLSearchParams(location.search);
  let servers = $state<ModServer[] | null>(null);
  let failure = $state<string | null>(null);
  let serverId = $state<string>("");
  let tab = $state<Tab>((query.get("tab") as Tab) ?? "installed");
  let refresh = $state(0);
  let review = $state<ReviewRequest | null>(null);
  let status = $state<{ kind: "ok" | "error"; text: string } | null>(null);

  async function load() {
    failure = null;
    try {
      servers = await modsApi.servers();
      const wanted = query.get("server");
      serverId = servers.find((s) => s.id === wanted)?.id ?? servers.find((s) => s.mods_supported)?.id ?? servers[0]?.id ?? "";
    } catch (e) {
      failure = errorMessage(i18n.lang, e);
    }
  }
  load();

  const server = $derived(servers?.find((s) => s.id === serverId) ?? null);
  const tabs = $derived<Tab[]>([
    "installed",
    ...(server?.mods_supported && server.sources.includes("modrinth") ? (["browse"] as const) : []),
    ...(server?.load_order_supported ? (["load_order"] as const) : []),
    "collections",
    "history",
  ]);

  $effect(() => {
    if (server && !tabs.includes(tab)) tab = "installed";
  });

  function notify(kind: "ok" | "error", text: string) {
    status = { kind, text };
  }

  function closeReview(changed: boolean) {
    review = null;
    if (changed) refresh++;
  }

  function tabKey(e: KeyboardEvent) {
    const i = tabs.indexOf(tab);
    const next = { ArrowRight: i + 1, ArrowLeft: i - 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    tab = tabs[(next + tabs.length) % tabs.length];
    document.getElementById(`mods-tab-${tab}`)?.focus();
  }
</script>

<section class="screen">
  <header class="head">
    <div class="titles">
      <h1>{t("mods.title")}</h1>
      <p class="sub">{t("mods.subtitle")}</p>
    </div>
    {#if servers && servers.length > 0}
      <label class="picker">
        <span>{t("mods.server_label")}</span>
        <select bind:value={serverId} onchange={() => (status = null)}>
          {#each servers as s (s.id)}
            <option value={s.id}>{s.name} · {gameName(i18n.lang, s.game_id)}</option>
          {/each}
        </select>
      </label>
    {/if}
  </header>

  {#if failure}
    <Notice kind="fail" role="alert">
      <p>{failure}</p>
      <button class="btn" onclick={load}>{t("mods.retry")}</button>
    </Notice>
  {:else if !servers}
    <p class="muted" role="status">{t("mods.loading")}</p>
  {:else if servers.length === 0 || !server}
    <div class="empty">
      <span class="empty-icon"><Icon name="mods" size={28} /></span>
      <h2>{t("mods.empty_title")}</h2>
      <p>{t("mods.empty_body")}</p>
    </div>
  {:else}
    {#if server.mods_supported && server.sources.length}
      <p class="sources">{t("mods.sources", { list: server.sources.map((s) => sourceName(i18n.lang, s)).join(", ") })}</p>
    {/if}

    <div class="tabs" role="tablist" aria-label={t("mods.tabs.aria")}>
      {#each tabs as k (k)}
        <button
          id={`mods-tab-${k}`}
          role="tab"
          aria-selected={tab === k}
          aria-controls="mods-panel"
          tabindex={tab === k ? 0 : -1}
          onclick={() => {
            tab = k;
            status = null;
          }}
          onkeydown={tabKey}
        >
          {t(`mods.tabs.${k}`)}
        </button>
      {/each}
    </div>

    {#if status}
      <p class="status {status.kind}" role={status.kind === "error" ? "alert" : "status"}>
        <span class="selectable">{status.text}</span>
        <button class="dismiss" aria-label={t("common.close")} onclick={() => (status = null)}>×</button>
      </p>
    {/if}

    <div id="mods-panel" role="tabpanel" aria-labelledby={`mods-tab-${tab}`}>
      {#if tab === "collections"}
        <CollectionsTab {server} {refresh} onreview={(r) => (review = r)} {notify} />
      {:else if !server.mods_supported}
        <div class="unsupported">
          <span class="empty-icon"><Icon name="mods" size={28} /></span>
          <div>
            <h2>{t("mods.unsupported_title")}</h2>
            <p>{t("mods.unsupported_body")}</p>
          </div>
        </div>
      {:else if tab === "installed"}
        <InstalledTab {server} {refresh} onreview={(r) => (review = r)} />
      {:else if tab === "browse"}
        <SearchTab {server} {refresh} onreview={(r) => (review = r)} />
      {:else if tab === "load_order"}
        <LoadOrderTab {server} {refresh} onreview={(r) => (review = r)} />
      {:else}
        <HistoryTab {server} {refresh} onchanged={() => refresh++} {notify} />
      {/if}
    </div>
  {/if}
</section>

{#if review}
  {#key review}
    <ReviewDialog request={review} onclose={closeReview} />
  {/key}
{/if}

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: var(--content-max);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: var(--s-4);
    margin-bottom: var(--s-4);
  }

  .titles {
    flex: 1 1 360px;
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
    max-width: 70ch;
  }

  .picker {
    display: grid;
    gap: var(--s-1);
    font-size: var(--fs-sm);
    font-weight: 500;
    color: var(--c-text-2);
  }

  select {
    min-width: 280px;
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-control);
    border: 1px solid var(--c-line-strong);
    background: var(--c-surface-2);
    color: var(--c-text);
    font-size: var(--fs-md);
  }

  .sources {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    margin-bottom: var(--s-2);
  }

  .muted {
    color: var(--c-text-3);
  }

  .tabs {
    display: flex;
    gap: 2px;
    margin-bottom: var(--s-5);
    border-bottom: 1px solid var(--c-line);
    overflow-x: auto;
  }

  .tabs button {
    flex: none;
    height: 40px;
    padding: 0 var(--s-4);
    margin-bottom: -1px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--c-text-2);
    font-weight: 500;
    white-space: nowrap;
  }

  .tabs button:hover {
    color: var(--c-text);
  }

  .tabs button[aria-selected="true"] {
    color: var(--c-text);
    border-bottom-color: var(--c-accent);
  }

  .tabs button:focus-visible {
    outline-offset: -2px;
  }

  .status {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    margin-bottom: var(--s-4);
    padding: var(--s-2) var(--s-2) var(--s-2) var(--s-4);
    border-radius: var(--r-control);
    font-size: var(--fs-sm);
  }

  .status span {
    flex: 1;
    word-break: break-all;
  }

  .status.ok {
    background: var(--c-run-wash);
    color: var(--c-text);
  }

  .status.error {
    background: var(--c-fail-wash);
    color: var(--c-text);
  }

  .dismiss {
    width: 28px;
    height: 28px;
    border: 0;
    border-radius: var(--r-chip);
    background: transparent;
    color: var(--c-text-2);
    font-size: var(--fs-lg);
  }

  .dismiss:hover {
    background: var(--c-surface-3);
  }

  .empty {
    max-width: 520px;
    margin-top: var(--s-10);
    display: grid;
    gap: var(--s-2);
  }

  .empty h2,
  .unsupported h2 {
    font-size: var(--fs-xl);
  }

  .empty p,
  .unsupported p {
    color: var(--c-text-2);
    max-width: 60ch;
  }

  .unsupported {
    display: flex;
    gap: var(--s-5);
    max-width: 720px;
    padding: var(--s-6);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .unsupported h2 {
    margin-bottom: var(--s-2);
  }

  .empty-icon {
    color: var(--c-accent);
  }
</style>

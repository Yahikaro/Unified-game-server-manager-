<script lang="ts">
  import DeleteServerDialog from "../components/DeleteServerDialog.svelte";
  import StatusDot from "../components/StatusDot.svelte";
  import { api, isCommandError } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import { servers } from "../lib/servers.svelte";
  import type { GameEntry } from "../lib/types";

  let { game, onback, onopen, oncreate }: { game: GameEntry; onback: () => void; onopen: (id: string) => void; oncreate: () => void } =
    $props();

  const list = $derived(servers.list.filter((s) => s.game_id === game.id));
  let error = $state<string | null>(null);
  let deleting = $state<{ id: string; name: string } | null>(null);

  const describe = (e: unknown) =>
    isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });

  async function start(id: string) {
    error = null;
    try {
      await api.startServer(id);
    } catch (e) {
      error = describe(e);
    }
  }

  async function resume(id: string) {
    error = null;
    try {
      await api.resumeInstall(id);
      await servers.refresh();
    } catch (e) {
      error = describe(e);
    }
  }

  const canInstall = $derived(game.capabilities.includes("INSTALL"));
</script>

<section class="screen" style:--game-accent={game.accent_hex}>
  <button class="back" onclick={onback}>{t("common.back")}</button>
  <header>
    <h1>{t(game.title_key)}</h1>
    {#if canInstall}<button class="btn primary" onclick={oncreate}>{t("servers.create")}</button>{/if}
  </header>

  {#if error}<p class="notice fail" role="alert">{error}</p>{/if}

  {#if list.length === 0}
    <div class="empty">
      <h2>{t("servers.empty_title")}</h2>
      <p>{canInstall ? t("servers.empty_body") : t("servers.empty_no_install")}</p>
    </div>
  {:else}
    <ul class="list">
      {#each list as s (s.id)}
        <li>
          <button class="row" onclick={() => onopen(s.id)}>
            <span class="name">{s.name}</span>
            <span class="meta">
              {#if s.variant}{t(`games.${s.game_id}.variant.${s.variant}`)}{/if}
              {#if s.version}{s.version}{/if}
            </span>
            {#if s.installing}
              <span class="installing">{t("servers.installing")}</span>
            {:else if s.incomplete}
              <span class="problem">{t("servers.incomplete")}</span>
            {:else if s.problem}
              <span class="problem">{t("servers.problem")}</span>
            {:else}
              <StatusDot status={s.status} />
            {/if}
          </button>
          {#if s.incomplete && !s.installing}
            <button class="btn" onclick={() => resume(s.id)}>{t("server.resume")}</button>
            <button class="btn danger" onclick={() => (deleting = { id: s.id, name: s.name })}>{t("server.delete.button")}</button>
          {:else if !s.installing && !s.problem}
            {#if s.status === "stopped" || s.status === "crashed"}
              <button class="btn" onclick={() => start(s.id)}>{t("server.start")}</button>
            {:else if s.status === "running"}
              <button class="btn" onclick={() => api.stopServer(s.id)}>{t("server.stop")}</button>
            {/if}
            {#if s.status !== "running" && s.status !== "starting" && s.status !== "stopping"}
              <button class="btn danger" onclick={() => (deleting = { id: s.id, name: s.name })}>{t("server.delete.button")}</button>
            {/if}
          {:else if s.problem && !s.installing}
            <button class="btn danger" onclick={() => (deleting = { id: s.id, name: s.name })}>{t("server.delete.button")}</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if deleting}
  <DeleteServerDialog serverId={deleting.id} name={deleting.name} ondone={() => (deleting = null)} oncancel={() => (deleting = null)} />
{/if}

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: 960px;
  }

  .back {
    border: 0;
    background: none;
    color: var(--c-text-2);
    padding: 0;
    margin-bottom: var(--s-3);
    font-size: var(--fs-sm);
  }

  .back::before {
    content: "‹ ";
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: var(--s-6);
    padding-bottom: var(--s-4);
    border-bottom: 2px solid color-mix(in srgb, var(--game-accent) 60%, transparent);
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--c-line);
    border-radius: var(--r-panel);
    background: var(--c-surface);
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding-right: var(--s-4);
  }

  li + li {
    border-top: 1px solid var(--c-line);
  }

  .row {
    flex: 1;
    display: grid;
    grid-template-columns: 1fr auto 160px;
    align-items: center;
    gap: var(--s-4);
    padding: var(--s-4);
    border: 0;
    background: none;
    text-align: left;
  }

  .row:hover .name {
    color: var(--c-accent);
  }

  .name {
    font-weight: 600;
  }

  .meta {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    display: flex;
    gap: var(--s-2);
  }

  .installing {
    color: var(--c-transition);
    font-size: var(--fs-sm);
  }

  .problem {
    color: var(--c-danger);
    font-size: var(--fs-sm);
  }

  .empty {
    max-width: 520px;
  }

  .empty h2 {
    font-size: var(--fs-xl);
  }

  .empty p {
    color: var(--c-text-2);
    margin-top: var(--s-2);
  }
</style>

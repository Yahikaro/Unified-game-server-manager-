<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import { api, isCommandError } from "../lib/api";
  import { formatBytes } from "../lib/format";
  import { i18n, t } from "../lib/i18n.svelte";
  import type { LogFileInfo } from "../lib/types";

  let files = $state<LogFileInfo[]>([]);
  let message = $state<string | null>(null);
  let busy = $state(false);

  async function refresh() {
    files = await api.listLogFiles();
  }

  async function cleanup() {
    busy = true;
    try {
      const r = await api.cleanupLogs();
      message =
        r.removed_files === 0
          ? t("diagnostics.cleanup_nothing")
          : t("diagnostics.cleanup_done", { n: r.removed_files, size: formatBytes(r.freed_bytes, i18n.lang) });
      await refresh();
    } catch (e) {
      message = isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : String(e);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    refresh();
  });
</script>

<section class="screen">
  <h1>{t("diagnostics.title")}</h1>

  <div class="panel">
    <div class="head">
      <div>
        <h2>{t("diagnostics.logs_title")}</h2>
        <p class="hint">{t("diagnostics.logs_hint")}</p>
      </div>
      <div class="actions">
        <button class="btn" onclick={() => api.openFolder("logs")}><Icon name="folder" size={16} />{t("diagnostics.open_folder")}</button>
        <button class="btn" disabled={busy} onclick={cleanup}><Icon name="trash" size={16} />{t("diagnostics.cleanup")}</button>
      </div>
    </div>

    {#if message}<p class="message" role="status">{message}</p>{/if}

    {#if files.length === 0}
      <p class="hint">{t("diagnostics.no_logs")}</p>
    {:else}
      <table>
        <thead>
          <tr><th>{t("diagnostics.col_file")}</th><th></th><th class="num">{t("diagnostics.col_size")}</th></tr>
        </thead>
        <tbody>
          {#each files as f (f.name)}
            <tr>
              <td class="file selectable">{f.name}</td>
              <td>
                <span class="tag" class:active={f.active}>{f.active ? t("diagnostics.active") : t("diagnostics.previous")}</span>
              </td>
              <td class="num">{formatBytes(f.size, i18n.lang)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
  </div>

  <div class="panel muted">
    <h2>{t("diagnostics.checks_title")}</h2>
    <p class="hint">{t("diagnostics.checks_body")}</p>
  </div>
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    display: grid;
    gap: var(--s-6);
    max-width: 960px;
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
    margin-bottom: var(--s-2);
  }

  .panel {
    padding: var(--s-6);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .panel.muted {
    background: transparent;
  }

  .head {
    display: flex;
    justify-content: space-between;
    gap: var(--s-6);
    align-items: flex-start;
    margin-bottom: var(--s-4);
  }

  h2 {
    font-size: var(--fs-lg);
  }

  .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    max-width: 60ch;
  }

  .actions {
    display: flex;
    gap: var(--s-2);
    flex: none;
  }

  .message {
    margin-bottom: var(--s-3);
    color: var(--c-ok);
    font-size: var(--fs-sm);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-sm);
  }

  th {
    text-align: left;
    font-weight: 500;
    color: var(--c-text-3);
    padding: var(--s-2) 0;
    border-bottom: 1px solid var(--c-line);
  }

  td {
    padding: var(--s-2) 0;
    border-bottom: 1px solid color-mix(in srgb, var(--c-line) 50%, transparent);
  }

  .file {
    font-family: var(--f-mono);
  }

  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .tag {
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }

  .tag.active {
    color: var(--c-running);
  }
</style>

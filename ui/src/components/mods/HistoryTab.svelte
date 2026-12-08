<script lang="ts">
  import { untrack } from "svelte";
  import Chip from "./Chip.svelte";
  import Dialog from "./Dialog.svelte";
  import ModIcon from "./ModIcon.svelte";
  import Notice from "./Notice.svelte";
  import { modsApi } from "../../lib/api";
  import { i18n, t } from "../../lib/i18n.svelte";
  import { errorMessage, formatDateTime } from "../../lib/mods";
  import type { HistoryEntry, ModServer } from "../../lib/types";

  let {
    server,
    refresh,
    onchanged,
    notify,
  }: { server: ModServer; refresh: number; onchanged: () => void; notify: (kind: "ok" | "error", text: string) => void } = $props();

  let entries = $state<HistoryEntry[] | null>(null);
  let failure = $state<string | null>(null);
  let confirm = $state<{ backup: string } | null>(null);
  let busy = $state(false);

  $effect(() => {
    const id = server.id;
    void refresh;
    untrack(() => {
      entries = null;
      modsApi
        .history(id, 200)
        .then((h) => (entries = h))
        .catch((e) => (failure = errorMessage(i18n.lang, e)));
    });
  });

  interface Batch {
    id: string;
    at: string;
    outcome: HistoryEntry["outcome"];
    backup: string | null;
    error: string | null;
    entries: HistoryEntry[];
  }

  // Entries arrive newest first; one batch = one applied change set.
  const batches = $derived.by(() => {
    const out: Batch[] = [];
    for (const e of entries ?? []) {
      let b = out.find((x) => x.id === e.batch_id);
      if (!b) {
        b = { id: e.batch_id, at: e.at, outcome: e.outcome, backup: e.backup_path, error: e.error_code, entries: [] };
        out.push(b);
      }
      b.entries.push(e);
    }
    for (const b of out) b.entries.reverse();
    return out;
  });

  const outcomeKind = { applied: "ok", rolled_back: "warn", failed: "fail" } as const;

  function line(e: HistoryEntry): string {
    return t(`mods.history.action.${e.action}`, {
      name: e.display_name ?? e.project ?? "",
      from: e.from_version ?? "?",
      to: e.to_version ?? "",
    }).trim();
  }

  async function undo(backup: string) {
    busy = true;
    try {
      await modsApi.undo(server.id, backup);
      notify("ok", t("mods.history.undone"));
      confirm = null;
      onchanged();
    } catch (e) {
      confirm = null;
      notify("error", errorMessage(i18n.lang, e));
    } finally {
      busy = false;
    }
  }
</script>

<div class="stack">
  <p class="lede">{t("mods.history.lede")}</p>
  {#if failure}
    <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
  {/if}
  {#if !entries}
    <p class="muted" role="status">{t("mods.loading")}</p>
  {:else if batches.length === 0}
    <p class="muted">{t("mods.history.empty")}</p>
  {:else}
    <ol class="batches">
      {#each batches as b (b.id)}
        <li class="batch">
          <div class="when">
            <time class="mono" datetime={b.at}>{formatDateTime(i18n.lang, b.at)}</time>
            <Chip kind={outcomeKind[b.outcome]}>
              <ModIcon name={b.outcome === "applied" ? "check" : b.outcome === "rolled_back" ? "undo" : "fail"} size={14} />
              {t(`mods.history.outcome.${b.outcome}`)}
            </Chip>
          </div>
          <div class="what">
            <ul class="lines">
              {#each b.entries as e (e.id)}<li>{line(e)}</li>{/each}
            </ul>
            {#if b.error}<p class="reason">{t("mods.history.reason", { error: errorMessage(i18n.lang, b.error) })}</p>{/if}
            {#if b.backup}<p class="path selectable">{t("mods.history.backup", { path: b.backup })}</p>{/if}
          </div>
          <div class="act">
            {#if b.outcome === "applied" && b.backup}
              <button class="btn sm" onclick={() => (confirm = { backup: b.backup! })}><ModIcon name="undo" />{t("mods.history.undo")}</button>
            {/if}
          </div>
        </li>
      {/each}
    </ol>
  {/if}
</div>

{#if confirm}
  {@const backup = confirm.backup}
  <Dialog title={t("mods.history.undo_title")} role="alertdialog" {busy} onclose={() => (confirm = null)}>
    <p>{t("mods.history.undo_body")}</p>
    <p class="path selectable">{t("mods.history.backup", { path: backup })}</p>
    {#snippet actions()}
      <button class="btn" onclick={() => (confirm = null)} data-autofocus>{t("mods.review.cancel")}</button>
      <button class="btn primary" disabled={busy} onclick={() => undo(backup)}><ModIcon name="undo" />{t("mods.history.undo")}</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .stack {
    display: grid;
    gap: var(--s-4);
  }

  .lede {
    max-width: 70ch;
    color: var(--c-text-2);
  }

  .muted {
    color: var(--c-text-3);
  }

  .batches {
    list-style: none;
    margin: 0;
    padding: 0;
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .batch {
    display: grid;
    grid-template-columns: 190px minmax(0, 1fr) auto;
    gap: var(--s-4);
    align-items: start;
    padding: var(--s-4) var(--s-5);
  }

  .batch + .batch {
    border-top: 1px solid var(--c-line);
  }

  .when {
    display: grid;
    gap: var(--s-2);
    justify-items: start;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }

  .what {
    display: grid;
    gap: var(--s-1);
    min-width: 0;
  }

  .lines {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: 2px;
  }

  .reason {
    font-size: var(--fs-sm);
    color: var(--c-busy);
  }

  .path {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    word-break: break-all;
  }

  .btn.sm {
    height: 30px;
    padding: 0 var(--s-3);
  }
</style>

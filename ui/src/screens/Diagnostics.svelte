<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import ConfirmDialog from "../components/ConfirmDialog.svelte";
  import { api } from "../lib/api";
  import { formatBytes } from "../lib/format";
  import { i18n, t } from "../lib/i18n.svelte";
  import {
    absoluteTime,
    errorText,
    findingKeyBase,
    fixChanges,
    fixSummary,
    formatParams,
    relativeTime,
    sortFindings,
  } from "../lib/maintenance";
  import type { CheckStatus, DiagReport, Finding, FixRecord, LogFileInfo, ServerRef, Severity } from "../lib/types";

  // --- checks and fixes ------------------------------------------------------

  let servers = $state<ServerRef[]>([]);
  let scope = $state(""); // "" = the app itself, otherwise a server id
  let report = $state<DiagReport | null>(null);
  let fixes = $state<FixRecord[]>([]);
  let running = $state(false);
  let applying = $state(false);
  let undoing = $state<string | null>(null);
  let pending = $state<Finding | null>(null);
  let outcome = $state<{ kind: "ok" | "fail"; text: string; undo?: string } | null>(null);

  const serverId = $derived(scope === "" ? null : scope);
  const findings = $derived(report ? sortFindings(report.findings) : []);
  const counts = $derived({
    e: report?.checks.filter((c) => c.status === "error").length ?? 0,
    w: report?.checks.filter((c) => c.status === "warning").length ?? 0,
    o: report?.checks.filter((c) => c.status === "ok").length ?? 0,
  });

  api
    .maintenanceServers()
    .then((s) => (servers = s))
    .catch(() => (servers = []));

  $effect(() => {
    const id = serverId;
    report = null;
    outcome = null;
    api
      .listFixes(id)
      .then((r) => (fixes = r))
      .catch(() => (fixes = []));
  });

  async function runChecks() {
    running = true;
    try {
      report = await api.runDiagnostics(serverId);
    } catch (e) {
      outcome = { kind: "fail", text: errorText(e, i18n.lang) };
    } finally {
      running = false;
    }
  }

  async function reload() {
    const [r, f] = await Promise.all([api.runDiagnostics(serverId), api.listFixes(serverId)]);
    report = r;
    fixes = f;
  }

  async function applyFix() {
    if (!pending) return;
    applying = true;
    outcome = null;
    try {
      const r = await api.applyFix(serverId, pending.id);
      outcome = {
        kind: "ok",
        text: r.backup === "created" ? t("diag.fix.done_backup") : t("diag.fix.done"),
        undo: r.record.id,
      };
    } catch (e) {
      outcome = { kind: "fail", text: errorText(e, i18n.lang) };
    } finally {
      applying = false;
      pending = null;
      await reload().catch(() => {});
    }
  }

  async function undo(recordId: string) {
    undoing = recordId;
    try {
      await api.undoFix(serverId, recordId);
      outcome = { kind: "ok", text: t("diag.fix.undone") };
    } catch (e) {
      outcome = { kind: "fail", text: errorText(e, i18n.lang) };
    } finally {
      undoing = null;
      await reload().catch(() => {});
    }
  }

  function text(f: Finding, part: "title" | "explain" | "action"): string {
    return t(`${findingKeyBase(f.code)}.${part}`, formatParams(f, i18n.lang));
  }

  const sevIcon: Record<Severity, string> = { error: "fail", warning: "warn", info: "info" };
  const checkIcon: Record<CheckStatus, string> = { ok: "check", warning: "warn", error: "fail", skipped: "skip" };

  // --- logs (unchanged behaviour) -------------------------------------------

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
      message = errorText(e, i18n.lang);
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    refresh();
  });
</script>

<section class="screen">
  <header class="head">
    <div class="t">
      <h1>{t("diagnostics.title")}</h1>
      <p class="lede">{t("diag.lede")}</p>
    </div>
    <div class="field">
      <label for="dg-scope">{t("diag.scope")}</label>
      <select id="dg-scope" class="input" bind:value={scope}>
        <option value="">{t("diag.scope_app")}</option>
        {#each servers as s (s.id)}
          <option value={s.id}>{s.name}</option>
        {/each}
      </select>
    </div>
    <button class="btn primary" disabled={running} aria-busy={running} onclick={runChecks}>
      <Icon name="restart" size={16} />{running ? t("diag.running") : t("diag.run")}
    </button>
  </header>

  <div aria-live="polite">
    {#if outcome}
      <div class="notice {outcome.kind}" role={outcome.kind === "fail" ? "alert" : "status"}>
        <Icon name={outcome.kind === "ok" ? "check" : "fail"} size={18} />
        <span class="grow">{outcome.text}</span>
        {#if outcome.undo}
          {@const id = outcome.undo}
          <button class="btn sm" disabled={undoing === id} onclick={() => undo(id)}><Icon name="undo" size={16} />{t("common.undo")}</button>
        {/if}
      </div>
    {/if}
  </div>

  {#if !report}
    <div class="panel muted">
      <p class="hint">{t("diag.not_run")}</p>
    </div>
  {:else}
    <section class="panel" aria-labelledby="dg-found">
      <div class="panel-h">
        <h2 id="dg-found">{t("diag.problems")}</h2>
        <span class="meta">{t("diag.summary", counts)}</span>
        <span class="meta" title={absoluteTime(report.ran_at, i18n.lang)}>{t("diag.ran_at", { when: relativeTime(report.ran_at, i18n.lang) })}</span>
      </div>
      {#if findings.length === 0}
        <p class="all-good"><span class="ic ok"><Icon name="check" size={18} /></span>{t("diag.all_good")}</p>
      {:else}
        <ul class="list">
          {#each findings as f (f.id)}
            <li class="diag">
              <span class="ic {f.severity}" title={t(`diag.severity.${f.severity}`)}>
                <Icon name={sevIcon[f.severity]} size={18} />
                <span class="sr-only">{t(`diag.severity.${f.severity}`)}</span>
              </span>
              <div class="body">
                <h3>{text(f, "title")}</h3>
                <p>{text(f, "explain")}</p>
                <p class="action">{text(f, "action")}</p>
                <details>
                  <summary>{t("diag.details")}</summary>
                  <pre class="selectable">{[`${f.check} / ${f.code}`, ...Object.entries(f.params).map(([k, v]) => `${k}: ${v}`)].join("\n")}</pre>
                </details>
              </div>
              <div class="act">
                {#if f.fix}
                  <button class="btn sm {f.severity === 'error' ? 'primary' : ''}" onclick={() => (pending = f)}>{t("diag.fix.button")}</button>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <section class="panel" aria-labelledby="dg-checks">
      <div class="panel-h"><h2 id="dg-checks">{t("diag.checks")}</h2></div>
      <ul class="checks">
        {#each report.checks as c (c.id)}
          <li class="check">
            <span class="ic {c.status}"><Icon name={checkIcon[c.status]} size={16} /></span>
            <span class="name">{t(`diag.check.${c.id}`)}</span>
            <span class="state">{t(`diag.status.${c.status}`)}</span>
            {#if c.status === "skipped" && c.id === "ports"}<span class="meta why">{t("diag.skipped_hint.ports")}</span>{/if}
          </li>
        {/each}
      </ul>
    </section>
  {/if}

  <section class="panel" aria-labelledby="dg-history">
    <div class="panel-h"><h2 id="dg-history">{t("diag.history.title")}</h2></div>
    {#if fixes.length === 0}
      <p class="hint pad">{t("diag.history.empty")}</p>
    {:else}
      <ul class="list">
        {#each fixes as r (r.id)}
          {@const s = fixSummary(r.fix)}
          <li class="hist">
            <span class="selectable what">{t(s.key, s.params)}</span>
            <span class="meta" title={absoluteTime(r.applied_at, i18n.lang)}>{relativeTime(r.applied_at, i18n.lang)}</span>
            <button class="btn sm ghost" disabled={undoing === r.id} onclick={() => undo(r.id)}><Icon name="undo" size={16} />{t("common.undo")}</button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <div class="panel logs">
    <div class="logs-head">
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
</section>

{#if pending}
  {@const changes = pending.fix ? fixChanges(pending.fix) : []}
  <ConfirmDialog
    title={t("diag.fix.title", { title: text(pending, "title") })}
    confirmLabel={t("diag.fix.go")}
    busy={applying}
    onconfirm={applyFix}
    oncancel={() => (pending = null)}
  >
    <p>{t("diag.fix.what")}</p>
    <ul class="changes">
      {#each changes as c, i (i)}
        <li class="selectable">{t(c.key, c.params)}</li>
      {/each}
    </ul>
    <p class="note"><Icon name="shield" size={16} />{serverId ? t("diag.fix.backup_note") : t("diag.fix.undo_note")}</p>
  </ConfirmDialog>
{/if}

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    display: grid;
    gap: var(--s-4);
    max-width: 1040px;
  }

  .head {
    display: flex;
    align-items: flex-end;
    gap: var(--s-4);
    flex-wrap: wrap;
    margin-bottom: var(--s-2);
  }

  .head .t {
    flex: 1 1 360px;
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
  }

  .lede {
    margin-top: var(--s-2);
    color: var(--c-text-2);
    max-width: 62ch;
  }

  .field {
    display: grid;
    gap: 6px;
    min-width: 220px;
  }

  .field label {
    font-size: var(--fs-sm);
    font-weight: 500;
    color: var(--c-text-2);
  }

  .panel {
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .panel.muted {
    background: transparent;
    padding: var(--s-6);
  }

  .panel-h {
    display: flex;
    align-items: center;
    gap: var(--s-4);
    flex-wrap: wrap;
    padding: var(--s-4) var(--s-5);
    border-bottom: 1px solid var(--c-line);
  }

  .panel-h h2 {
    flex: 1 1 auto;
  }

  h2 {
    font-size: var(--fs-lg);
  }

  .meta {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
    max-width: 60ch;
  }

  .pad {
    padding: var(--s-4) var(--s-5);
  }

  .grow {
    flex: 1 1 auto;
    padding-top: 1px;
  }

  .notice {
    align-items: center;
  }

  .notice :global(svg) {
    flex: none;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .list > li + li {
    border-top: 1px solid var(--c-line);
  }

  .diag {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: var(--s-4);
    padding: var(--s-4) var(--s-5);
    align-items: start;
  }

  .ic {
    position: relative;
    width: 30px;
    height: 30px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: var(--r-control);
    background: var(--c-surface-2);
    color: var(--c-text-3);
  }

  .ic.ok {
    background: var(--c-run-wash);
    color: var(--c-run);
  }

  .ic.warning {
    background: var(--c-busy-wash);
    color: var(--c-busy);
  }

  .ic.error {
    background: var(--c-fail-wash);
    color: var(--c-fail);
  }

  .ic.info {
    background: var(--c-accent-wash);
    color: var(--c-accent);
  }

  h3 {
    font-size: var(--fs-md);
  }

  .body p {
    margin-top: var(--s-1);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    max-width: 75ch;
  }

  .body .action {
    color: var(--c-text);
  }

  details {
    margin-top: var(--s-2);
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }

  summary {
    cursor: pointer;
    width: fit-content;
  }

  pre {
    margin: var(--s-2) 0 0;
    padding: var(--s-3);
    border-radius: var(--r-chip);
    background: var(--c-bg);
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
    white-space: pre-wrap;
    word-break: break-all;
  }

  .all-good {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-4) var(--s-5);
  }

  .checks {
    list-style: none;
    margin: 0;
    padding: var(--s-3) var(--s-5) var(--s-4);
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--s-2) var(--s-6);
  }

  .check {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: var(--s-1) var(--s-3);
    padding: var(--s-1) 0;
  }

  .check .ic {
    width: 26px;
    height: 26px;
  }

  .check .state {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }

  .check .why {
    grid-column: 2 / -1;
  }

  .hist {
    display: flex;
    align-items: center;
    gap: var(--s-4);
    padding: var(--s-2) var(--s-3) var(--s-2) var(--s-5);
  }

  .hist .what {
    flex: 1 1 auto;
    font-size: var(--fs-sm);
    overflow-wrap: anywhere;
  }

  .changes {
    margin: 0;
    padding: var(--s-3) var(--s-4);
    list-style: none;
    display: grid;
    gap: var(--s-2);
    border-radius: var(--r-chip);
    background: var(--c-bg);
    color: var(--c-text);
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
    overflow-wrap: anywhere;
  }

  .note {
    display: flex;
    gap: var(--s-2);
    align-items: flex-start;
    font-size: var(--fs-sm);
  }

  .note :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--c-accent);
  }

  /* logs */
  .logs {
    padding: var(--s-6);
  }

  .logs-head {
    display: flex;
    justify-content: space-between;
    gap: var(--s-6);
    align-items: flex-start;
    margin-bottom: var(--s-4);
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

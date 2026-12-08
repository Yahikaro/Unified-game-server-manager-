<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import StatusDot from "../components/StatusDot.svelte";
  import ConfirmDialog from "../components/ConfirmDialog.svelte";
  import { api } from "../lib/api";
  import { formatBytes } from "../lib/format";
  import { i18n, t } from "../lib/i18n.svelte";
  import {
    absoluteTime,
    errorText,
    reasonText,
    relativeTime,
    restoreBlocked,
    SCHEDULE_OPTIONS,
    scheduleKey,
  } from "../lib/maintenance";
  import type { ServerRef, Slot, SlotInfo, TargetStatus } from "../lib/types";

  let servers = $state<ServerRef[] | null>(null);
  let { initialServerId = null }: { initialServerId?: string | null } = $props();
  let serverId = $state<string | null>(null);
  let targets = $state<TargetStatus[]>([]);
  let busy = $state<Record<string, boolean>>({});
  let note = $state<{ kind: "ok" | "fail"; text: string } | null>(null);
  let confirm = $state<{ target: TargetStatus; slot: SlotInfo } | null>(null);
  let now = $state(new Date());

  const server = $derived(servers?.find((s) => s.id === serverId) ?? null);
  const blocked = $derived(server ? restoreBlocked(server.status) : false);

  $effect(() => {
    const timer = setInterval(() => (now = new Date()), 30_000);
    return () => clearInterval(timer);
  });

  api
    .listServers()
    .then((list) => {
      servers = list;
      serverId = list.find((x) => x.id === initialServerId)?.id ?? list[0]?.id ?? null;
    })
    .catch((e) => (note = { kind: "fail", text: errorText(e, i18n.lang) }));

  async function refresh() {
    if (!serverId) return;
    const id = serverId;
    const list = await api.listBackups(id);
    if (id === serverId) targets = list;
  }

  $effect(() => {
    if (!serverId) return;
    targets = [];
    note = null;
    refresh().catch((e) => (note = { kind: "fail", text: errorText(e, i18n.lang) }));
  });

  /** Runs an action with a per-target busy flag and shows its outcome. */
  async function run(key: string, action: () => Promise<string | null>) {
    busy = { ...busy, [key]: true };
    note = null;
    try {
      const text = await action();
      if (text) note = { kind: "ok", text };
    } catch (e) {
      note = { kind: "fail", text: errorText(e, i18n.lang) };
    } finally {
      busy = { ...busy, [key]: false };
      await refresh().catch(() => {});
    }
  }

  function create(tgt: TargetStatus) {
    run(`${tgt.target.id}:create`, async () => {
      await api.createBackup(serverId!, tgt.target.id);
      return t("backups.done.created");
    });
  }

  function verify(tgt: TargetStatus, slot: Slot) {
    run(`${tgt.target.id}:verify:${slot}`, async () => {
      const r = await api.verifyBackup(serverId!, tgt.target.id, slot);
      if (!r.ok) throw { code: "backup_verify_failed", message: r.problems.join("; ") };
      return t("backups.done.verified", { n: r.checked_files.toLocaleString(i18n.lang) });
    });
  }

  function restore() {
    if (!confirm) return;
    const { target, slot } = confirm;
    run(`${target.target.id}:restore`, async () => {
      const r = await api.restoreBackup(serverId!, target.target.id, slot.slot);
      confirm = null;
      return t("backups.done.restored", { n: r.restored_files.toLocaleString(i18n.lang) });
    }).finally(() => (confirm = null));
  }

  function undoRestore(tgt: TargetStatus) {
    run(`${tgt.target.id}:undo`, async () => {
      await api.undoRestore(serverId!, tgt.target.id);
      return t("backups.done.undone");
    });
  }

  function keepRestore(tgt: TargetStatus) {
    run(`${tgt.target.id}:undo`, async () => {
      await api.finalizeRestore(serverId!, tgt.target.id);
      return t("backups.done.kept");
    });
  }

  function setSchedule(tgt: TargetStatus, value: string) {
    const minutes = value === "" ? null : Number(value);
    run(`${tgt.target.id}:schedule`, async () => {
      await api.setBackupSchedule(serverId!, tgt.target.id, minutes);
      return t("backups.done.schedule");
    });
  }

  function scheduleLabel(minutes: number | null): string {
    const key = scheduleKey(minutes);
    return key ? t(key) : t("backups.schedule.custom", { n: minutes ?? 0 });
  }

  function scheduleOptions(current: number | null): (number | null)[] {
    return SCHEDULE_OPTIONS.includes(current) ? SCHEDULE_OPTIONS : [...SCHEDULE_OPTIONS, current];
  }

  function when(iso: string): string {
    return relativeTime(iso, i18n.lang, now);
  }
</script>

<section class="screen">
  <header class="head">
    <div class="t">
      <h1>{t("backups.title")}</h1>
      <p class="lede">{t("backups.lede")}</p>
    </div>
    {#if servers && servers.length > 0}
      <div class="field">
        <label for="bk-server">{t("backups.server")}</label>
        <select id="bk-server" class="input" bind:value={serverId}>
          {#each servers as s (s.id)}
            <option value={s.id}>{s.name}</option>
          {/each}
        </select>
      </div>
    {/if}
  </header>

  {#if servers && servers.length === 0}
    <div class="empty">
      <span class="empty-icon"><Icon name="backups" size={28} /></span>
      <div>
        <h2>{t("backups.empty_title")}</h2>
        <p>{t("backups.empty_body")}</p>
      </div>
    </div>
  {:else if servers}
    <p class="notice info"><Icon name="info" size={18} /><span>{t("backups.rule")}</span></p>

    {#if server}
      <div class="server-line">
        <StatusDot status={server.status} />
        <span class="path selectable">{server.root}</span>
      </div>
    {/if}

    <div aria-live="polite">
      {#if note}
        <p class="notice {note.kind}" role={note.kind === "fail" ? "alert" : "status"}>
          <Icon name={note.kind === "ok" ? "check" : "fail"} size={18} /><span>{note.text}</span>
        </p>
      {/if}
    </div>

    {#if blocked && server}
      <p class="notice warn"><Icon name="warn" size={18} /><span>{t("backups.restore_blocked", { status: t(`status.${server.status}`).toLowerCase() })}</span></p>
    {/if}

    {#each targets as tgt (tgt.target.id)}
      {@const id = tgt.target.id}
      <section class="panel" aria-labelledby={`bk-${id}`}>
        <div class="panel-h">
          <div class="title">
            <h2 id={`bk-${id}`}>{t(tgt.target.title_key)}</h2>
            {#if tgt.target.before_changes}<p class="meta">{t("backups.auto_before")}</p>{/if}
          </div>
          <div class="schedule">
            <label class="meta" for={`bk-sched-${id}`}>{t("backups.schedule.label")}</label>
            <select
              id={`bk-sched-${id}`}
              class="input sm"
              value={tgt.interval_minutes === null ? "" : String(tgt.interval_minutes)}
              disabled={busy[`${id}:schedule`]}
              onchange={(e) => setSchedule(tgt, e.currentTarget.value)}
            >
              {#each scheduleOptions(tgt.interval_minutes) as m (m)}
                <option value={m === null ? "" : String(m)}>{scheduleLabel(m)}</option>
              {/each}
            </select>
          </div>
          <button class="btn sm ghost" onclick={() => api.openBackupFolder(serverId!, id).catch((e) => (note = { kind: "fail", text: errorText(e, i18n.lang) }))}>
            <Icon name="folder" size={16} />{t("backups.open_folder")}
          </button>
          <button class="btn sm" disabled={busy[`${id}:create`]} aria-busy={busy[`${id}:create`]} onclick={() => create(tgt)}>
            <Icon name="backups" size={16} />{busy[`${id}:create`] ? t("backups.creating") : t("backups.create")}
          </button>
        </div>

        <div class="panel-b">
          {#if tgt.restore_undo}
            <div class="notice warn undo">
              <Icon name="undo" size={18} />
              <span class="grow">
                {t("backups.undo_banner.text", {
                  slot: t(`backups.slot.${tgt.restore_undo.slot}`),
                  when: when(tgt.restore_undo.created_at),
                })}
              </span>
              <button class="btn sm" disabled={busy[`${id}:undo`]} onclick={() => undoRestore(tgt)}>
                <Icon name="undo" size={16} />{t("backups.undo_banner.undo")}
              </button>
              <button class="btn sm ghost" disabled={busy[`${id}:undo`]} onclick={() => keepRestore(tgt)}>{t("backups.undo_banner.keep")}</button>
            </div>
          {/if}

          <div class="slots">
            {#each ["primary", "intermediate"] as const as which (which)}
              {@const info = tgt[which]}
              {#if info}
                <article class="slot">
                  <p class="meta"><b>{t(`backups.slot.${which}`)}</b> · {t(`backups.slot.${which}_d`)}</p>
                  <p class="when" title={absoluteTime(info.created_at, i18n.lang)}>{when(info.created_at)}</p>
                  <p class="meta">{absoluteTime(info.created_at, i18n.lang)}</p>
                  <div class="chips">
                    <span class="chip">{reasonText(info.reason, i18n.lang)}</span>
                    <span class="chip">{t(`backups.strategy.${info.strategy}`)}</span>
                    {#if info.verified_at}
                      <span class="chip ok" title={absoluteTime(info.verified_at, i18n.lang)}>
                        <Icon name="check" size={14} />{t("backups.verified", { when: when(info.verified_at) })}
                      </span>
                    {/if}
                  </div>
                  <dl class="facts">
                    <dd>{t("backups.size", { size: formatBytes(info.archive_bytes, i18n.lang), n: info.file_count.toLocaleString(i18n.lang) })}</dd>
                    {#if info.game_version}<dd>{t("backups.game_version", { v: info.game_version })}</dd>{/if}
                    {#if !info.verified_at}<dd>{t("backups.not_verified")}</dd>{/if}
                  </dl>
                  {#if !info.consistent}
                    <p class="notice warn small"><Icon name="warn" size={16} /><span>{t("backups.inconsistent")}</span></p>
                  {/if}
                  <div class="acts">
                    <button
                      class="btn sm"
                      disabled={blocked || busy[`${id}:restore`]}
                      title={blocked && server ? t("backups.restore_blocked", { status: t(`status.${server.status}`).toLowerCase() }) : undefined}
                      onclick={() => (confirm = { target: tgt, slot: info })}
                    >
                      <Icon name="restart" size={16} />{t("backups.restore")}
                    </button>
                    <button class="btn sm ghost" disabled={busy[`${id}:verify:${which}`]} onclick={() => verify(tgt, which)}>
                      {busy[`${id}:verify:${which}`] ? t("backups.verifying") : t("backups.verify")}
                    </button>
                  </div>
                </article>
              {:else}
                <article class="slot empty-slot">
                  <p class="meta"><b>{t(`backups.slot.${which}`)}</b> · {t(`backups.slot.${which}_d`)}</p>
                  <p>{t("backups.slot.empty")}</p>
                </article>
              {/if}
            {/each}
          </div>

          {#if tgt.next_due}
            <p class="meta next" title={absoluteTime(tgt.next_due, i18n.lang)}>{t("backups.schedule.next", { when: when(tgt.next_due) })}</p>
          {/if}
        </div>
      </section>
    {/each}
  {/if}
</section>

{#if confirm}
  <ConfirmDialog
    title={t("backups.confirm.title", { target: t(confirm.target.target.title_key), when: when(confirm.slot.created_at) })}
    confirmLabel={busy[`${confirm.target.target.id}:restore`] ? t("backups.restoring") : t("backups.confirm.go")}
    busy={busy[`${confirm.target.target.id}:restore`]}
    onconfirm={restore}
    oncancel={() => (confirm = null)}
  >
    <p class="dlg-when">{absoluteTime(confirm.slot.created_at, i18n.lang)} · {t(`backups.slot.${confirm.slot.slot}`)}</p>
    <p>{t("backups.confirm.stopped")}</p>
    <p>{t("backups.confirm.aside")}</p>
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
    gap: var(--s-6);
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
    min-width: 240px;
  }

  .field label {
    font-size: var(--fs-sm);
    font-weight: 500;
    color: var(--c-text-2);
  }

  .input.sm {
    height: 30px;
  }

  .server-line {
    display: flex;
    align-items: center;
    gap: var(--s-4);
    flex-wrap: wrap;
  }

  .path {
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
    color: var(--c-text-3);
  }

  .panel {
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .panel-h {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    flex-wrap: wrap;
    padding: var(--s-4) var(--s-5);
    border-bottom: 1px solid var(--c-line);
  }

  .panel-h .title {
    flex: 1 1 220px;
  }

  h2 {
    font-size: var(--fs-xl);
  }

  .schedule {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }

  .panel-b {
    padding: var(--s-5);
    display: grid;
    gap: var(--s-4);
  }

  .meta {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .meta b {
    color: var(--c-text-2);
    font-weight: 600;
  }

  .slots {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: var(--s-3);
  }

  .slot {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-4);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line-strong);
    background: var(--c-surface-2);
  }

  .slot.empty-slot {
    border-style: dashed;
    background: none;
    color: var(--c-text-3);
  }

  .when {
    font-size: var(--fs-xl);
    font-weight: 600;
    line-height: var(--lh-tight);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-1);
  }

  .slot .chip:not(.ok) {
    background: var(--c-surface-3);
  }

  .facts {
    margin: 0;
    display: grid;
    gap: 2px;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .facts dd {
    margin: 0;
  }

  .notice.small {
    padding: var(--s-2) var(--s-3);
  }

  .notice > span {
    padding-top: 1px;
  }

  .notice :global(svg) {
    flex: none;
  }

  .undo {
    align-items: center;
    flex-wrap: wrap;
  }

  .grow {
    flex: 1 1 260px;
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    margin-top: auto;
    padding-top: var(--s-2);
  }

  .next {
    margin-top: calc(-1 * var(--s-1));
  }

  .empty {
    display: flex;
    gap: var(--s-6);
    max-width: 600px;
    padding: var(--s-6);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .empty-icon {
    color: var(--c-accent);
  }

  .empty p {
    margin-top: var(--s-2);
    color: var(--c-text-2);
  }

  .dlg-when {
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
    color: var(--c-text);
  }
</style>

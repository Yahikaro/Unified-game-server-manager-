<script lang="ts">
  import { untrack } from "svelte";
  import Chip from "./Chip.svelte";
  import Dialog from "./Dialog.svelte";
  import ModIcon from "./ModIcon.svelte";
  import Notice from "./Notice.svelte";
  import SideBadge from "./SideBadge.svelte";
  import { modsApi } from "../../lib/api";
  import { i18n, t, tn } from "../../lib/i18n.svelte";
  import { errorMessage, formatDate, gameName, keyStr, type ReviewRequest } from "../../lib/mods";
  import type { CollectionSummary, ModCollection, ModServer } from "../../lib/types";

  let {
    server,
    refresh,
    onreview,
    notify,
  }: {
    server: ModServer;
    refresh: number;
    onreview: (r: ReviewRequest) => void;
    notify: (kind: "ok" | "error", text: string) => void;
  } = $props();

  let list = $state<CollectionSummary[] | null>(null);
  let open = $state<Record<string, ModCollection>>({});
  let failure = $state<string | null>(null);
  let busy = $state(false);

  type Ask =
    | { kind: "create" | "clone" | "rename"; c?: CollectionSummary }
    | { kind: "delete"; c: CollectionSummary };
  let ask = $state<Ask | null>(null);
  let nameValue = $state("");

  function askName(a: Ask, name: string) {
    nameValue = name;
    ask = a;
  }

  async function load() {
    try {
      list = await modsApi.collections();
      failure = null;
    } catch (e) {
      failure = errorMessage(i18n.lang, e);
    }
  }

  $effect(() => {
    void refresh;
    untrack(load);
  });

  // Run an action, report its result, refresh the list.
  async function run<T>(fn: () => Promise<T>, ok: (r: T) => string | null) {
    busy = true;
    try {
      const r = await fn();
      const text = ok(r);
      if (text) notify("ok", text);
      ask = null;
      await load();
    } catch (e) {
      notify("error", errorMessage(i18n.lang, e));
    } finally {
      busy = false;
    }
  }

  async function toggleOpen(c: CollectionSummary) {
    if (open[c.id]) {
      const { [c.id]: _, ...rest } = open;
      open = rest;
      return;
    }
    try {
      open = { ...open, [c.id]: await modsApi.collection(c.id) };
    } catch (e) {
      notify("error", errorMessage(i18n.lang, e));
    }
  }

  function submitName() {
    if (!ask || ask.kind === "delete") return;
    const name = nameValue.trim();
    if (!name) return;
    const a = ask;
    if (a.kind === "create")
      run(() => modsApi.collectionFromServer(server.id, name), (c) => t("mods.collections.created", { name: c.name }));
    else if (a.kind === "clone")
      run(() => modsApi.collectionClone(a.c!.id, name), (c) => t("mods.collections.created", { name: c.name }));
    else
      run(
        () => modsApi.collectionRename(a.c!.id, name),
        () => {
          if (open[a.c!.id]) delete open[a.c!.id];
          return t("mods.collections.renamed");
        },
      );
  }

  function apply(c: CollectionSummary) {
    const sid = server.id;
    onreview({
      title: t("mods.collections.apply_title", { name: c.name, server: server.name }),
      load: async () => {
        const [p, installed] = await Promise.all([modsApi.collectionPlanApply(c.id, sid), modsApi.installed(sid)]);
        const names = Object.fromEntries(installed.mods.map((m) => [keyStr(m.ref), m.display_name]));
        return { plan: p.plan, target_issues: p.target_issues, kept_manual: p.kept_manual, names };
      },
      apply: () => modsApi.collectionApply(c.id, sid),
    });
  }

  function constraints(c: ModCollection): string {
    return [gameName(i18n.lang, c.game_id), c.constraints.game_version, c.constraints.loader].filter(Boolean).join(" · ");
  }

  const dialogTitle = { create: "mods.collections.new_title", clone: "mods.collections.clone_title", rename: "mods.collections.rename_title" } as const;
</script>

<div class="stack">
  <div class="bar">
    <p class="lede">{t("mods.collections.lede")}</p>
    <div class="row">
      <button
        class="btn primary"
        disabled={!server.mods_supported || busy}
        onclick={() => askName({ kind: "create" }, server.name)}
      >
        <ModIcon name="plus" />{t("mods.collections.create", { server: server.name })}
      </button>
      <button
        class="btn"
        disabled={busy}
        onclick={() => run(() => modsApi.collectionImport(), (c) => (c ? t("mods.collections.imported", { name: c.name }) : null))}
      >
        <ModIcon name="upload" />{t("mods.collections.import")}
      </button>
    </div>
  </div>

  {#if !server.mods_supported}
    <Notice><p>{t("mods.collections.unsupported_server")}</p></Notice>
  {/if}
  {#if failure}
    <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
  {/if}

  {#if !list}
    <p class="muted" role="status">{t("mods.loading")}</p>
  {:else if list.length === 0}
    <p class="muted">{t("mods.collections.empty")}</p>
  {:else}
    <ul class="grid">
      {#each list as c (c.id)}
        {@const detail = open[c.id]}
        {@const fits = c.game_id === server.game_id}
        <li class="card">
          <div class="head">
            <span class="icon"><ModIcon name="layers" size={20} /></span>
            <div class="titles">
              <h3>{c.name}{#if !fits}<Chip kind="warn">{t("mods.collections.other_game")}</Chip>{/if}</h3>
              <p class="meta">
                {gameName(i18n.lang, c.game_id)} · {tn("mods.collections.mods", c.mod_count)} ·
                {t("mods.collections.updated", { date: formatDate(i18n.lang, c.updated_at) })}
              </p>
            </div>
          </div>

          {#if detail}
            <div class="detail">
              <p class="meta">{t("mods.collections.constraints", { target: constraints(detail) })}</p>
              <ul class="mods">
                {#each detail.mods as m (m.source + m.project)}
                  <li>
                    <span class="mname">{m.display_name}</span>
                    <span class="mono">{m.version_label ?? ""}</span>
                    <SideBadge side={m.side} />
                    {#if !m.required}<Chip>{t("mods.collections.optional")}</Chip>{/if}
                  </li>
                {/each}
              </ul>
            </div>
          {/if}

          <div class="acts" role="group" aria-label={t("mods.collections.actions_aria", { name: c.name })}>
            <button class="btn sm primary" disabled={!server.mods_supported || busy} onclick={() => apply(c)}>
              {t("mods.collections.apply", { server: server.name })}
            </button>
            <button class="btn sm" aria-expanded={!!detail} onclick={() => toggleOpen(c)}>
              {detail ? t("mods.collections.hide") : t("mods.collections.show")}
            </button>
            <button class="btn sm" disabled={busy} onclick={() => askName({ kind: "clone", c }, t("mods.collections.clone_name", { name: c.name }))}>
              <ModIcon name="copy" />{t("mods.collections.clone")}
            </button>
            <button class="btn sm" disabled={busy} onclick={() => askName({ kind: "rename", c }, c.name)}>
              <ModIcon name="edit" />{t("mods.collections.rename")}
            </button>
            <button
              class="btn sm"
              disabled={busy}
              onclick={() => run(() => modsApi.collectionExport(c.id), (p) => (p ? t("mods.collections.exported", { path: p }) : null))}
            >
              <ModIcon name="download" />{t("mods.collections.export")}
            </button>
            <button class="btn sm danger" disabled={busy} onclick={() => (ask = { kind: "delete", c })}>
              <ModIcon name="trash" />{t("mods.collections.delete")}
            </button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</div>

{#if ask?.kind === "delete"}
  {@const c = ask.c}
  <Dialog title={t("mods.collections.delete_title", { name: c.name })} role="alertdialog" busy={busy} onclose={() => (ask = null)}>
    <p>{t("mods.collections.delete_body")}</p>
    {#snippet actions()}
      <button class="btn" onclick={() => (ask = null)} data-autofocus>{t("mods.review.cancel")}</button>
      <button class="btn danger-fill" disabled={busy} onclick={() => run(() => modsApi.collectionDelete(c.id), () => t("mods.collections.deleted"))}>
        {t("mods.collections.delete")}
      </button>
    {/snippet}
  </Dialog>
{:else if ask}
  {@const a = ask}
  <Dialog title={t(dialogTitle[a.kind])} busy={busy} onclose={() => (ask = null)}>
    <form
      id="collection-name"
      onsubmit={(e) => {
        e.preventDefault();
        submitName();
      }}
    >
      {#if a.kind === "create"}<p>{t("mods.collections.new_body", { server: server.name })}</p>{/if}
      <label class="field">
        <span>{t("mods.collections.name_label")}</span>
        <input class="input" bind:value={nameValue} maxlength="120" required data-autofocus />
      </label>
    </form>
    {#snippet actions()}
      <button class="btn" type="button" onclick={() => (ask = null)}>{t("mods.review.cancel")}</button>
      <button class="btn primary" type="submit" form="collection-name" disabled={busy || !nameValue.trim()}>{t("mods.collections.save")}</button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .stack {
    display: grid;
    gap: var(--s-4);
  }

  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-4);
  }

  .lede {
    flex: 1 1 360px;
    max-width: 70ch;
    color: var(--c-text-2);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }

  .muted {
    color: var(--c-text-3);
  }

  .grid {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: var(--s-4);
    align-items: start;
  }

  .card {
    display: grid;
    gap: var(--s-4);
    padding: var(--s-5);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .head {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
  }

  .icon {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-control);
    background: var(--c-accent-wash);
    color: var(--c-accent);
  }

  .titles {
    min-width: 0;
    display: grid;
    gap: 2px;
  }

  h3 {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--fs-lg);
    font-weight: 600;
  }

  .meta {
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }

  .detail {
    display: grid;
    gap: var(--s-2);
    padding-top: var(--s-3);
    border-top: 1px solid var(--c-line);
  }

  .mods {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
    font-size: var(--fs-sm);
  }

  .mods li {
    display: flex;
    gap: var(--s-2);
    align-items: center;
    flex-wrap: wrap;
  }

  .mname {
    font-weight: 500;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }

  .btn.sm {
    height: 30px;
    padding: 0 var(--s-3);
  }

  .btn.danger-fill {
    background: var(--c-danger);
    border-color: transparent;
    color: var(--c-ink-inverse);
  }

  .field {
    display: grid;
    gap: var(--s-1);
    margin-top: var(--s-3);
    color: var(--c-text);
    font-weight: 500;
  }

  .input {
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-control);
    border: 1px solid var(--c-line-strong);
    background: var(--c-bg);
    font-weight: 400;
    user-select: text;
  }

  .input:focus-visible {
    outline: 2px solid var(--c-accent);
    outline-offset: 0;
  }
</style>

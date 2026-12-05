<script lang="ts">
  import { tick, untrack } from "svelte";
  import Chip from "./Chip.svelte";
  import ModIcon from "./ModIcon.svelte";
  import Notice from "./Notice.svelte";
  import Panel from "./Panel.svelte";
  import { modsApi } from "../../lib/api";
  import { i18n, t } from "../../lib/i18n.svelte";
  import { errorMessage, keyStr, toKey, type ReviewRequest } from "../../lib/mods";
  import type { InstalledMod, ModServer } from "../../lib/types";

  let { server, refresh, onreview }: { server: ModServer; refresh: number; onreview: (r: ReviewRequest) => void } = $props();

  let saved = $state<InstalledMod[] | null>(null);
  let order = $state<InstalledMod[]>([]);
  let failure = $state<string | null>(null);
  let announce = $state("");
  let list: HTMLOListElement | undefined = $state();

  $effect(() => {
    const id = server.id;
    void refresh;
    untrack(() => {
      saved = null;
      modsApi
        .installed(id)
        .then((d) => {
          saved = d.mods;
          order = [...d.mods];
        })
        .catch((e) => (failure = errorMessage(i18n.lang, e)));
    });
  });

  const dirty = $derived(!!saved && saved.map((m) => keyStr(m.ref)).join() !== order.map((m) => keyStr(m.ref)).join());

  // Projects a mod must load after but currently doesn't.
  function lateDeps(m: InstalledMod, i: number): string[] {
    return m.load_after.filter((p) => order.findIndex((o) => o.ref.project === p) > i);
  }
  const nameOfProject = (p: string) => order.find((o) => o.ref.project === p)?.display_name ?? p;

  async function move(i: number, delta: number, refocus: "row" | "up" | "down") {
    const j = i + delta;
    if (j < 0 || j >= order.length) return;
    const next = [...order];
    [next[i], next[j]] = [next[j], next[i]];
    order = next;
    announce = t("mods.load_order.moved", { name: next[j].display_name, pos: j + 1, total: next.length });
    await tick();
    const row = list?.querySelectorAll<HTMLElement>(":scope > li")[j];
    const target = refocus === "row" ? row : row?.querySelector<HTMLButtonElement>(`button[data-dir="${refocus}"]:not(:disabled)`);
    (target ?? row)?.focus();
  }

  function onkeydown(e: KeyboardEvent, i: number) {
    if (!e.altKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
    e.preventDefault();
    move(i, e.key === "ArrowUp" ? -1 : 1, "row");
  }

  function save() {
    const id = server.id;
    const keys = order.map((m) => toKey(m.ref));
    onreview({
      title: t("mods.review.title_load_order"),
      load: async () => ({ plan: await modsApi.planLoadOrder(id, keys) }),
      apply: () => modsApi.setLoadOrder(id, keys),
    });
  }
</script>

{#if failure}
  <Notice kind="fail" role="alert"><p>{failure}</p></Notice>
{/if}

{#if !saved}
  <p class="muted" role="status">{t("mods.loading")}</p>
{:else}
  <Panel title={t("mods.tabs.load_order")}>
    {#snippet actions()}
      <button class="btn sm" onclick={() => (order = [...saved!])} disabled={!dirty}>{t("mods.load_order.reset")}</button>
      <button class="btn sm primary" onclick={save} disabled={!dirty}>{t("mods.load_order.save")}</button>
    {/snippet}
    <p class="hint">{t("mods.load_order.hint")}</p>
    {#if order.length === 0}
      <p class="pad muted">{t("mods.load_order.empty")}</p>
    {:else}
      <ol class="order" bind:this={list} aria-label={t("mods.tabs.load_order")}>
        {#each order as m, i (keyStr(m.ref))}
          {@const late = lateDeps(m, i)}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
          <li tabindex="0" class:off={!m.enabled} onkeydown={(e) => onkeydown(e, i)} aria-label={`${i + 1}. ${m.display_name}`}>
            <span class="pos" aria-hidden="true">{i + 1}</span>
            <div class="info">
              <span class="name">{m.display_name}</span>
              <div class="meta">
                {#if !m.enabled}<Chip>{t("mods.load_order.disabled")}</Chip>{/if}
                {#if m.load_after.length}
                  <span class:late={late.length > 0}>
                    {#if late.length}<ModIcon name="warn" size={14} />{/if}
                    {t("mods.load_order.after", { list: m.load_after.map(nameOfProject).join(", ") })}
                  </span>
                {/if}
              </div>
            </div>
            <div class="arrows">
              <button data-dir="up" class="arrow" disabled={i === 0} aria-label={t("mods.load_order.up", { name: m.display_name })} onclick={() => move(i, -1, "up")}>
                <ModIcon name="up" />
              </button>
              <button
                data-dir="down"
                class="arrow"
                disabled={i === order.length - 1}
                aria-label={t("mods.load_order.down", { name: m.display_name })}
                onclick={() => move(i, 1, "down")}
              >
                <ModIcon name="down" />
              </button>
            </div>
          </li>
        {/each}
      </ol>
    {/if}
    {#if dirty}<p class="unsaved">{t("mods.load_order.unsaved")}</p>{/if}
  </Panel>
  <p class="sr-only" aria-live="polite">{announce}</p>
{/if}

<style>
  .muted {
    color: var(--c-text-3);
  }

  .pad {
    padding: var(--s-4) var(--s-5);
  }

  .hint {
    padding: var(--s-3) var(--s-5);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
    border-bottom: 1px solid var(--c-line);
  }

  .order {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .order li {
    display: grid;
    grid-template-columns: 32px minmax(0, 1fr) auto;
    gap: var(--s-3);
    align-items: center;
    padding: var(--s-2) var(--s-5);
    border-top: 1px solid var(--c-line);
  }

  .order li:first-child {
    border-top: 0;
  }

  .order li:focus-visible {
    outline-offset: -2px;
    background: var(--c-surface-2);
  }

  .pos {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    text-align: right;
  }

  .info {
    display: grid;
    gap: 2px;
    min-width: 0;
  }

  .name {
    font-weight: 600;
  }

  .off .name {
    color: var(--c-text-3);
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    align-items: center;
    font-size: var(--fs-xs);
    color: var(--c-text-3);
  }

  .meta span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .late {
    color: var(--c-busy);
  }

  .arrows {
    display: flex;
    gap: 2px;
  }

  .arrow {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: var(--r-chip);
    background: transparent;
    color: var(--c-text-2);
  }

  .arrow:hover:not(:disabled) {
    background: var(--c-surface-3);
    color: var(--c-text);
  }

  .arrow:disabled {
    opacity: 0.3;
    cursor: default;
  }

  .unsaved {
    padding: var(--s-3) var(--s-5);
    border-top: 1px solid var(--c-line);
    font-size: var(--fs-sm);
    color: var(--c-busy);
  }

  .btn.sm {
    height: 30px;
    padding: 0 var(--s-3);
  }
</style>

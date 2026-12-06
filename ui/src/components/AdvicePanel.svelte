<script lang="ts">
  // Suggestions from the auto-configuration advisor. Applying one only changes
  // the form; the user still saves (or installs) explicitly.
  import { api } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import type { ConfigField, Recommendation } from "../lib/types";

  let {
    gameId,
    variant,
    fields,
    values = $bindable(),
  }: { gameId: string; variant: string | null; fields: ConfigField[]; values: Record<string, unknown> } = $props();

  let recs = $state<Recommendation[]>([]);
  let timer: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    const snapshot = $state.snapshot(values);
    clearTimeout(timer);
    timer = setTimeout(() => {
      api
        .configAdvice(gameId, variant, snapshot)
        .then((r) => (recs = r))
        .catch(() => (recs = []));
    }, 250);
    return () => clearTimeout(timer);
  });

  function show(r: Recommendation, v: unknown): string {
    const f = fields.find((x) => x.id === r.field);
    if (f?.kind.type === "integer" && f.kind.unit) return `${v} ${t(`units.${f.kind.unit.toLowerCase()}`)}`;
    return String(v);
  }

  function label(r: Recommendation): string {
    const f = fields.find((x) => x.id === r.field);
    return f ? t(f.label_key) : r.field;
  }
</script>

{#if recs.length}
  <section class="advice" aria-labelledby="advice-h">
    <h2 id="advice-h">{t("advisor.title")}</h2>
    <ul>
      {#each recs as r (r.field)}
        {@const change = JSON.stringify(r.current) !== JSON.stringify(r.suggested)}
        <li class:warning={!change}>
          <div class="what">
            <span class="field">{label(r)}</span>
            {#if change}
              <span class="diff"><s>{show(r, r.current)}</s> <b>{show(r, r.suggested)}</b></span>
            {/if}
          </div>
          <p class="why">{t(r.reason_key, r.args as Record<string, string | number>)}</p>
          {#if change}
            <button class="btn" onclick={() => (values[r.field] = r.suggested)}>{t("advisor.apply")}</button>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .advice {
    border-radius: var(--r-panel);
    border: 1px solid color-mix(in srgb, var(--c-accent) 35%, var(--c-line));
    background: var(--c-accent-wash);
    padding: var(--s-4);
  }

  h2 {
    font-size: var(--fs-md);
    font-weight: 600;
    margin-bottom: var(--s-2);
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: var(--s-3);
  }

  li {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: var(--s-1) var(--s-4);
    align-items: center;
  }

  li + li {
    padding-top: var(--s-3);
    border-top: 1px solid var(--c-line);
  }

  .what {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-3);
    align-items: baseline;
  }

  .field {
    font-weight: 500;
  }

  .diff {
    font-variant-numeric: tabular-nums;
  }

  s {
    color: var(--c-text-3);
  }

  b {
    color: var(--c-accent-strong);
    font-weight: 600;
  }

  .diff b::before {
    content: "→ ";
    color: var(--c-text-3);
    font-weight: 400;
  }

  .warning .field::before {
    content: "! ";
    color: var(--c-transition);
    font-weight: 700;
  }

  .why {
    grid-column: 1;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .btn {
    grid-column: 2;
    grid-row: 1 / span 2;
  }
</style>

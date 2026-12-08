<script module lang="ts">
  import type { ConfigField } from "../lib/types";
  import { t } from "../lib/i18n.svelte";

  /** Error text for a field value, or null when the value is valid. */
  export function fieldError(f: ConfigField, v: unknown): string | null {
    const k = f.kind;
    if (k.type === "integer" && (typeof v !== "number" || v < k.min || v > k.max)) return t("config.error.range", { min: k.min, max: k.max });
    if (k.type === "port" && (typeof v !== "number" || v < 1 || v > 65535)) return t("config.error.port");
    if (k.type === "text" && typeof v === "string" && [...v].length > k.max_len) return t("config.error.too_long", { n: k.max_len });
    return null;
  }
</script>

<script lang="ts">
  import { tOpt } from "../lib/i18n.svelte";
  import Toggle from "./Toggle.svelte";

  let {
    fields,
    values = $bindable(),
    level,
  }: { fields: ConfigField[]; values: Record<string, unknown>; level: "basic" | "advanced" } = $props();

  const shown = $derived(fields.filter((f) => f.level === level));

  function num(id: string, raw: string) {
    const n = Number(raw);
    values[id] = Number.isFinite(n) ? Math.round(n) : raw;
  }

  export function errorFor(f: ConfigField, v: unknown): string | null {
    return fieldError(f, v);
  }
</script>

<div class="form">
  {#each shown as f (f.id)}
    {#if f.kind.type === "bool"}
      <Toggle checked={Boolean(values[f.id])} label={t(f.label_key)} hint={tOpt(`${f.label_key}_hint`) ?? undefined} onchange={(v) => (values[f.id] = v)} />
    {:else}
      {@const err = errorFor(f, values[f.id])}
      <label class="field">
        <span class="label">{t(f.label_key)}</span>
        {#if f.kind.type === "choice"}
          <select value={values[f.id] as string} onchange={(e) => (values[f.id] = e.currentTarget.value)}>
            {#each f.kind.options as o (o)}<option value={o}>{t(`${f.label_key}_options.${o}`)}</option>{/each}
          </select>
        {:else if f.kind.type === "integer" || f.kind.type === "port"}
          <span class="with-unit">
            <input
              type="number"
              min={f.kind.type === "integer" ? f.kind.min : 1}
              max={f.kind.type === "integer" ? f.kind.max : 65535}
              value={values[f.id] as number}
              aria-invalid={err ? "true" : undefined}
              oninput={(e) => num(f.id, e.currentTarget.value)}
            />
            {#if f.kind.type === "integer" && f.kind.unit}<span class="unit">{t(`units.${f.kind.unit.toLowerCase()}`)}</span>{/if}
          </span>
        {:else if f.kind.type === "text"}
          <input
            type={f.kind.secret ? "password" : "text"}
            maxlength={f.kind.max_len}
            value={(values[f.id] as string) ?? ""}
            oninput={(e) => (values[f.id] = e.currentTarget.value)}
          />
        {/if}
        {#if err}<span class="err">{err}</span>{/if}
        {#if tOpt(`${f.label_key}_hint`)}<span class="hint">{tOpt(`${f.label_key}_hint`)}</span>{/if}
      </label>
    {/if}
  {/each}
</div>

<style>
  .form {
    display: grid;
    gap: var(--s-1);
  }

  .field {
    display: grid;
    grid-template-columns: minmax(180px, 1fr) minmax(180px, 280px);
    align-items: center;
    gap: var(--s-1) var(--s-4);
    padding: var(--s-2) 0;
  }

  .label {
    font-weight: 500;
  }

  input,
  select {
    width: 100%;
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-chip);
    border: 1px solid var(--c-line-strong);
    background: var(--c-bg);
  }

  input[aria-invalid="true"] {
    border-color: var(--c-danger);
  }

  .with-unit {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }

  .unit {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .hint {
    grid-column: 1 / -1;
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .err {
    grid-column: 2;
    color: var(--c-danger);
    font-size: var(--fs-sm);
  }
</style>

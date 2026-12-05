<script lang="ts">
  import type { Snippet } from "svelte";

  export type ChipKind = "server" | "client" | "both" | "unknown" | "warn" | "fail" | "ok" | "info" | "neutral";
  let { kind = "neutral", title, children }: { kind?: ChipKind; title?: string; children: Snippet } = $props();
</script>

<span class="chip {kind}" {title}>{@render children()}</span>

<style>
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 var(--s-2);
    border-radius: var(--r-chip);
    font-size: var(--fs-xs);
    font-weight: var(--fw-medium);
    line-height: 1;
    white-space: nowrap;
    background: var(--c-surface-2);
    color: var(--c-text-2);
  }

  /* Mod sides: blue server, gold client, lilac both (design README, badges). */
  .server {
    background: var(--c-accent-wash);
    color: var(--c-accent-strong);
  }

  .client {
    background: color-mix(in srgb, var(--g-valheim) 14%, transparent);
    color: color-mix(in srgb, var(--g-valheim) 80%, var(--c-text));
  }

  .both {
    --lilac: color-mix(in srgb, var(--c-accent) 55%, var(--g-zomboid));
    background: color-mix(in srgb, var(--lilac) 18%, transparent);
    color: color-mix(in srgb, var(--lilac) 60%, var(--c-text));
  }

  .unknown {
    background: transparent;
    border: 1px dashed var(--c-line-strong);
    color: var(--c-text-2);
  }

  .warn {
    background: var(--c-busy-wash);
    color: var(--c-busy);
  }

  .fail {
    background: var(--c-fail-wash);
    color: var(--c-fail);
  }

  .ok {
    background: var(--c-run-wash);
    color: var(--c-run);
  }

  .info {
    background: var(--c-accent-wash);
    color: var(--c-text-2);
  }
</style>

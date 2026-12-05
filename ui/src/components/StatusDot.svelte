<script lang="ts">
  import type { ServerStatus } from "../lib/types";
  import { t } from "../lib/i18n.svelte";
  let { status, withLabel = true }: { status: ServerStatus; withLabel?: boolean } = $props();
</script>

<span class="status {status}">
  <span class="dot" aria-hidden="true"></span>
  {#if withLabel}{t(`status.${status}`)}{:else}<span class="sr-only">{t(`status.${status}`)}</span>{/if}
</span>

<style>
  .status {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--c-stopped);
  }

  .running .dot {
    background: var(--c-running);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--c-running) 22%, transparent);
  }

  .starting .dot,
  .stopping .dot {
    background: var(--c-transition);
    animation: pulse 1.2s var(--ease) infinite;
  }

  .crashed .dot {
    background: var(--c-crashed);
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }

  :global(.reduce-motion) .dot {
    animation: none;
  }
</style>

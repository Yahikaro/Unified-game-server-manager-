<script lang="ts">
  import type { Snippet } from "svelte";
  import ModIcon from "./ModIcon.svelte";

  type Kind = "info" | "ok" | "warn" | "fail";
  const icons: Record<Kind, string> = { info: "info", ok: "check", warn: "warn", fail: "fail" };

  let {
    kind = "info",
    icon,
    role,
    children,
  }: { kind?: Kind; icon?: string; role?: "status" | "alert"; children: Snippet } = $props();
</script>

<div class="notice {kind}" {role}>
  <ModIcon name={icon ?? icons[kind]} size={18} />
  <div class="content">{@render children()}</div>
</div>

<style>
  .notice {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-control);
    background: var(--c-surface-2);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .notice > :global(svg) {
    flex: none;
    margin-top: 1px;
    color: var(--c-accent);
  }

  .content {
    display: grid;
    gap: var(--s-1);
    min-width: 0;
  }

  .ok {
    background: var(--c-run-wash);
    color: var(--c-text);
  }

  .ok > :global(svg) {
    color: var(--c-ok);
  }

  .warn {
    background: var(--c-busy-wash);
    color: var(--c-text);
  }

  .warn > :global(svg) {
    color: var(--c-busy);
  }

  .fail {
    background: var(--c-fail-wash);
    color: var(--c-text);
  }

  .fail > :global(svg) {
    color: var(--c-fail);
  }
</style>

<script lang="ts">
  // Modal confirmation. Focus moves into the dialog (to the confirm button),
  // Tab stays inside, Esc or a click on the scrim cancels, and focus returns to
  // the element that opened it.
  import type { Snippet } from "svelte";
  import { t } from "../lib/i18n.svelte";

  let {
    title,
    confirmLabel,
    cancelLabel,
    busy = false,
    tone = "primary",
    onconfirm,
    oncancel,
    children,
  }: {
    title: string;
    confirmLabel: string;
    cancelLabel?: string;
    busy?: boolean;
    tone?: "primary" | "danger";
    onconfirm: () => void;
    oncancel: () => void;
    children?: Snippet;
  } = $props();

  const id = `dlg-${Math.random().toString(36).slice(2, 9)}`;
  let box: HTMLDivElement;
  let confirmBtn: HTMLButtonElement;

  $effect(() => {
    const opener = document.activeElement as HTMLElement | null;
    confirmBtn?.focus();
    return () => {
      if (opener && document.contains(opener)) opener.focus();
    };
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (!busy) oncancel();
      return;
    }
    if (e.key !== "Tab") return;
    const items = [...box.querySelectorAll<HTMLElement>("button:not(:disabled), [href], input, select, [tabindex]:not([tabindex='-1'])")];
    if (items.length === 0) return;
    const first = items[0];
    const last = items[items.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
<div class="scrim" onclick={(e) => e.target === e.currentTarget && !busy && oncancel()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby={`${id}-h`} tabindex="-1" bind:this={box} {onkeydown}>
    <h2 id={`${id}-h`}>{title}</h2>
    {#if children}<div class="body">{@render children()}</div>{/if}
    <div class="acts">
      <button class="btn ghost" disabled={busy} onclick={oncancel}>{cancelLabel ?? t("common.cancel")}</button>
      <button class="btn {tone === 'danger' ? 'danger-fill' : 'primary'}" disabled={busy} bind:this={confirmBtn} onclick={onconfirm}>
        {confirmLabel}
      </button>
    </div>
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    padding: var(--s-4);
    background: var(--c-scrim);
    animation: fade var(--t-base) var(--ease-out);
  }

  .dialog {
    width: min(540px, 100%);
    max-height: 90vh;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding: var(--s-6);
    border-radius: var(--r-tile);
    border: 1px solid var(--c-line-strong);
    background: var(--c-glass);
    backdrop-filter: blur(var(--blur-glass));
    box-shadow: var(--e-float);
    animation: rise var(--t-base) var(--ease-out);
  }

  :global(.no-transparency) .dialog {
    background: var(--c-surface);
    backdrop-filter: none;
  }

  .dialog:focus {
    outline: none;
  }

  h2 {
    font-size: var(--fs-xl);
    line-height: var(--lh-tight);
  }

  .body {
    display: grid;
    gap: var(--s-3);
    color: var(--c-text-2);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--s-2);
    margin-top: var(--s-2);
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.985);
    }
  }
</style>

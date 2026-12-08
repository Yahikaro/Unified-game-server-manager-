<script lang="ts">
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";

  // Modal dialog: focus moves inside, Tab stays inside, Escape closes,
  // and focus returns to whatever opened it.
  let {
    title,
    onclose,
    busy = false,
    wide = false,
    role = "dialog",
    children,
    actions,
  }: {
    title: string;
    onclose: () => void;
    busy?: boolean;
    wide?: boolean;
    role?: "dialog" | "alertdialog";
    children: Snippet;
    actions?: Snippet;
  } = $props();

  const id = `dlg-${Math.random().toString(36).slice(2, 9)}`;
  let box: HTMLDivElement;

  const focusables = () =>
    Array.from(
      box.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), select, textarea, [href], [tabindex]:not([tabindex="-1"])'),
    );

  onMount(() => {
    const opener = document.activeElement as HTMLElement | null;
    const first = box.querySelector<HTMLElement>("[data-autofocus]") ?? focusables()[0] ?? box;
    first.focus();
    return () => opener?.focus?.();
  });

  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && !busy) {
      e.stopPropagation();
      onclose();
    } else if (e.key === "Tab") {
      const f = focusables();
      if (!f.length) return;
      const [a, z] = [f[0], f[f.length - 1]];
      if (e.shiftKey && document.activeElement === a) {
        z.focus();
        e.preventDefault();
      } else if (!e.shiftKey && document.activeElement === z) {
        a.focus();
        e.preventDefault();
      }
    }
  }
</script>

<div class="scrim">
  <div bind:this={box} class="dialog" class:wide {role} aria-modal="true" aria-labelledby={id} tabindex="-1" {onkeydown}>
    <h2 {id}>{title}</h2>
    <div class="body">{@render children()}</div>
    {#if actions}<div class="acts">{@render actions()}</div>{/if}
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
    animation: fade var(--t-med) var(--ease);
  }

  .dialog {
    width: min(520px, 100%);
    max-height: 88vh;
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    padding: var(--s-6);
    border-radius: var(--r-tile);
    border: 1px solid var(--c-line-strong);
    background: var(--c-glass);
    backdrop-filter: blur(var(--blur-glass));
    box-shadow: var(--e-float);
    animation: rise var(--t-med) var(--ease);
  }

  .dialog.wide {
    width: min(760px, 100%);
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
    line-height: 1.3;
  }

  .body {
    overflow: auto;
    display: grid;
    gap: var(--s-4);
    color: var(--c-text-2);
    min-height: 0;
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--s-2);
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

<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, meta, actions, children }: { title?: string; meta?: string; actions?: Snippet; children: Snippet } = $props();
</script>

<section class="panel">
  {#if title || actions}
    <header>
      {#if title}<h2>{title}{#if meta}<span class="meta">{meta}</span>{/if}</h2>{/if}
      {#if actions}<div class="actions">{@render actions()}</div>{/if}
    </header>
  {/if}
  {@render children()}
</section>

<style>
  .panel {
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
    overflow: hidden;
  }

  header {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--s-3);
    padding: var(--s-3) var(--s-5);
    min-height: 56px;
    border-bottom: 1px solid var(--c-line);
  }

  h2 {
    flex: 1 1 auto;
    font-size: var(--fs-lg);
    font-weight: 600;
    display: flex;
    align-items: baseline;
    gap: var(--s-2);
  }

  .meta {
    font-size: var(--fs-sm);
    font-weight: 400;
    color: var(--c-text-3);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }
</style>

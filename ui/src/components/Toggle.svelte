<script lang="ts">
  let {
    checked,
    label,
    hint,
    onchange,
  }: { checked: boolean; label: string; hint?: string; onchange: (v: boolean) => void } = $props();
  const id = `tg-${Math.random().toString(36).slice(2, 9)}`;
</script>

<div class="row">
  <div class="text">
    <label for={id} id={`${id}-label`}>{label}</label>
    {#if hint}<p class="hint">{hint}</p>{/if}
  </div>
  <button
    {id}
    role="switch"
    aria-labelledby={`${id}-label`}
    aria-checked={checked}
    class="switch"
    class:on={checked}
    onclick={() => onchange(!checked)}
  >
    <span class="knob"></span>
  </button>
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-6);
    padding: var(--s-3) 0;
  }

  label {
    font-weight: 500;
  }

  .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .switch {
    flex: none;
    width: 40px;
    height: 22px;
    padding: 2px;
    border-radius: 11px;
    border: 1px solid var(--c-line-strong);
    background: var(--c-surface-3);
    transition: background var(--t-fast) var(--ease);
  }

  .switch.on {
    background: var(--c-accent);
    border-color: transparent;
  }

  .knob {
    display: block;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--c-text);
    transition: transform var(--t-med) var(--ease);
  }

  .switch.on .knob {
    transform: translateX(18px);
    background: var(--c-accent-ink);
  }
</style>

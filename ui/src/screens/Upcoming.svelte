<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import { t } from "../lib/i18n.svelte";
  let { section }: { section: "mods" | "monitoring" | "backups" } = $props();
</script>

<section class="screen">
  <h1>{t(`nav.${section}`)}</h1>
  <div class="card">
    <span class="icon"><Icon name={section} size={28} /></span>
    <div>
      <p class="note">{t("upcoming.phase_note")}</p>
      <h2>{t(`upcoming.${section}.title`)}</h2>
      <p class="body">{t(`upcoming.${section}.body`)}</p>
    </div>
  </div>
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
    margin-bottom: var(--s-8);
  }

  .card {
    display: flex;
    gap: var(--s-6);
    max-width: 600px;
    padding: var(--s-6);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .icon {
    color: var(--c-accent);
  }

  .note {
    color: var(--c-transition);
    font-size: var(--fs-sm);
  }

  h2 {
    font-size: var(--fs-xl);
    margin: var(--s-1) 0 var(--s-2);
  }

  .body {
    color: var(--c-text-2);
  }
</style>

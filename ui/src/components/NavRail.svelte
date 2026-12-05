<script lang="ts">
  import Icon from "./Icon.svelte";
  import { t } from "../lib/i18n.svelte";

  export type Section = "library" | "mods" | "monitoring" | "diagnostics" | "backups" | "settings";

  let { active, onselect, version, dev }: { active: Section; onselect: (s: Section) => void; version: string; dev: boolean } =
    $props();

  const main: Section[] = ["library", "mods", "monitoring", "diagnostics", "backups"];
</script>

<nav class="rail" aria-label={t("nav.aria")}>
  <div class="brand">
    <svg class="mark" width="28" height="28" viewBox="0 0 28 28" aria-hidden="true">
      <rect x="3" y="5" width="22" height="7" rx="2" />
      <rect x="3" y="16" width="22" height="7" rx="2" />
      <circle class="led" cx="7.5" cy="8.5" r="1.6" />
      <circle class="led" cx="7.5" cy="19.5" r="1.6" />
    </svg>
    <span class="wordmark">{t("app.name")}</span>
  </div>

  <ul>
    {#each main as s (s)}
      <li>
        <button class:active={active === s} aria-current={active === s ? "page" : undefined} onclick={() => onselect(s)}>
          <Icon name={s} />
          <span>{t(`nav.${s}`)}</span>
        </button>
      </li>
    {/each}
  </ul>

  <div class="bottom">
    <button class:active={active === "settings"} aria-current={active === "settings" ? "page" : undefined} onclick={() => onselect("settings")}>
      <Icon name="settings" />
      <span>{t("nav.settings")}</span>
    </button>
    <p class="version">
      {t("settings.about.version", { v: version })}
      {#if dev}<span class="dev">{t("common.dev_build")}</span>{/if}
    </p>
  </div>
</nav>

<style>
  .rail {
    width: var(--rail-w);
    flex: none;
    display: flex;
    flex-direction: column;
    padding: var(--s-4) var(--s-3);
    background: var(--c-surface);
    border-right: 1px solid var(--c-line);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3) var(--s-6);
  }

  .mark rect {
    fill: none;
    stroke: var(--c-text-2);
    stroke-width: 1.75;
  }

  .mark .led {
    fill: var(--c-running);
  }

  .wordmark {
    font-family: var(--f-display);
    font-weight: 700;
    font-size: var(--fs-lg);
    letter-spacing: 0.04em;
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 2px;
  }

  button {
    position: relative;
    width: 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 40px;
    padding: 0 var(--s-3);
    border: 0;
    border-radius: var(--r-control);
    background: transparent;
    color: var(--c-text-2);
    font-size: var(--fs-md);
    font-weight: 500;
    text-align: left;
    transition:
      background var(--t-fast) var(--ease),
      color var(--t-fast) var(--ease);
  }

  button:hover {
    background: var(--c-surface-2);
    color: var(--c-text);
  }

  button.active {
    background: var(--c-surface-3);
    color: var(--c-text);
  }

  button.active::before {
    content: "";
    position: absolute;
    left: -12px;
    top: 10px;
    bottom: 10px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--c-accent);
  }

  .bottom {
    margin-top: auto;
    display: grid;
    gap: var(--s-3);
  }

  .version {
    padding: 0 var(--s-3);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    display: grid;
  }

  .dev {
    color: var(--c-transition);
  }
</style>

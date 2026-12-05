<script lang="ts">
  import NavRail, { type Section } from "./components/NavRail.svelte";
  import Library from "./screens/Library.svelte";
  import Upcoming from "./screens/Upcoming.svelte";
  import Diagnostics from "./screens/Diagnostics.svelte";
  import Backups from "./screens/Backups.svelte";
  import SettingsScreen from "./screens/Settings.svelte";
  import Mods from "./screens/Mods.svelte";
  import { api, isDevBackend } from "./lib/api";
  import { i18n, t } from "./lib/i18n.svelte";
  import type { Bootstrap, SettingsSaved } from "./lib/types";

  let boot = $state<Bootstrap | null>(null);
  let failure = $state<string | null>(null);
  let section = $state<Section>("library");

  api
    .bootstrap()
    .then((b) => {
      boot = b;
      const s = new URLSearchParams(location.search).get("section");
      if (s) section = s as Section;
    })
    .catch((e) => (failure = JSON.stringify(e)));

  $effect(() => {
    if (!boot) return;
    i18n.lang = boot.settings.language;
    const root = document.documentElement.classList;
    root.toggle("reduce-motion", boot.settings.appearance.reduce_motion);
    root.toggle("no-transparency", !boot.settings.appearance.transparency);
  });

  function onsaved(r: SettingsSaved) {
    if (boot) boot = { ...boot, settings: r.settings, paths: r.paths };
  }
</script>

{#if failure}
  <p class="fatal selectable">{failure}</p>
{:else if boot}
  <div class="shell">
    <NavRail active={section} onselect={(s) => (section = s)} version={boot.version} dev={isDevBackend} />
    <main>
      {#if boot.settings_recovered}
        <p class="banner" role="alert">{t("settings.recovered")}</p>
      {/if}
      {#if section === "library"}
        <Library games={boot.games} />
      {:else if section === "backups"}
        <Backups />
      {:else if section === "mods"}
        <Mods />
      {:else if section === "diagnostics"}
        <Diagnostics />
      {:else if section === "settings"}
        <SettingsScreen settings={boot.settings} paths={boot.paths} version={boot.version} {onsaved} />
      {:else}
        <Upcoming section={section as "mods" | "monitoring"} />
      {/if}
    </main>
  </div>
{/if}

<style>
  .shell {
    display: flex;
    height: 100%;
  }

  main {
    flex: 1;
    overflow: auto;
    /* A faint lamp in the corner gives depth without blur or animation cost. */
    background: radial-gradient(900px 500px at 100% -10%, color-mix(in srgb, var(--c-accent) 7%, transparent), transparent 70%);
  }

  :global(.no-transparency) main {
    background: none;
  }

  .banner {
    margin: var(--s-4) var(--s-12) 0;
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-control);
    background: color-mix(in srgb, var(--c-transition) 14%, transparent);
    color: color-mix(in srgb, var(--c-transition) 80%, white);
  }

  .fatal {
    padding: var(--s-8);
    color: var(--c-danger);
    font-family: var(--f-mono);
  }
</style>

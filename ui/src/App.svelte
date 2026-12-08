<script lang="ts">
  import NavRail, { type Section } from "./components/NavRail.svelte";
  import Library from "./screens/Library.svelte";
  import Upcoming from "./screens/Upcoming.svelte";
  import Diagnostics from "./screens/Diagnostics.svelte";
  import Backups from "./screens/Backups.svelte";
  import Monitoring from "./screens/Monitoring.svelte";
  import SettingsScreen from "./screens/Settings.svelte";
  import Mods from "./screens/Mods.svelte";
  import GameServers from "./screens/GameServers.svelte";
  import Wizard from "./screens/Wizard.svelte";
  import Server from "./screens/Server.svelte";
  import { servers } from "./lib/servers.svelte";
  import { api, isDevBackend } from "./lib/api";
  import { addGameStrings, i18n, t } from "./lib/i18n.svelte";
  import type { Bootstrap, LibraryUpdate, SettingsSaved } from "./lib/types";

  let boot = $state<Bootstrap | null>(null);
  let failure = $state<string | null>(null);
  let section = $state<Section>("library");
  // Drill-down inside the library: game -> its servers -> wizard or server.
  type View = { kind: "game"; game: string } | { kind: "wizard"; game: string } | { kind: "server"; id: string; game: string };
  let view = $state<View | null>(null);
  let lastServerId = $state<string | null>(null);
  $effect(() => {
    if (view?.kind === "server") lastServerId = view.id;
  });
  const viewGame = $derived(view ? boot?.games.find((g) => g.id === view!.game) : undefined);

  api
    .bootstrap()
    .then((b) => {
      addGameStrings(b.game_strings ?? {});
      boot = b;
      const s = new URLSearchParams(location.search).get("section");
      if (s) section = s as Section;
      const open = new URLSearchParams(location.search).get("open");
      if (open) {
        const [kind, game, id] = open.split(":");
        view = kind === "server" ? { kind, game, id } : ({ kind, game } as View);
      }
      servers.start().catch((e) => console.error(e));
    })
    .catch((e) => (failure = JSON.stringify(e)));

  $effect(() => {
    if (!boot) return;
    i18n.lang = boot.settings.language;
    const root = document.documentElement.classList;
    root.toggle("reduce-motion", boot.settings.appearance.reduce_motion);
    root.toggle("no-transparency", !boot.settings.appearance.transparency);
  });

  // A game package was installed or removed: new games for the wizard and their text.
  function onlibrary(u: LibraryUpdate) {
    addGameStrings(u.game_strings);
    if (boot) boot = { ...boot, games: u.games, game_strings: u.game_strings };
  }

  function onsaved(r: SettingsSaved) {
    if (boot) boot = { ...boot, settings: r.settings, paths: r.paths };
  }
</script>

{#if failure}
  <p class="fatal selectable">{failure}</p>
{:else if boot}
  <div class="shell">
    <NavRail
      active={section}
      onselect={(s) => {
        section = s;
        view = null;
      }}
      version={boot.version}
      dev={isDevBackend}
    />
    <main>
      {#if boot.settings_recovered}
        <p class="banner" role="alert">{t("settings.recovered")}</p>
      {/if}
      {#if section === "monitoring"}
        <Monitoring />
      {:else if section === "backups"}
        <Backups initialServerId={lastServerId} />
      {:else if section === "mods"}
        <Mods />
      {:else if section === "library" && view?.kind === "game" && viewGame}
        {@const g = viewGame}
        <GameServers
          game={g}
          onback={() => (view = null)}
          oncreate={() => (view = { kind: "wizard", game: g.id })}
          onopen={(id) => (view = { kind: "server", id, game: g.id })}
        />
      {:else if section === "library" && view?.kind === "wizard" && viewGame}
        {@const g = viewGame}
        <Wizard game={g} oncancel={() => (view = { kind: "game", game: g.id })} ondone={(id) => (view = { kind: "server", id, game: g.id })} />
      {:else if section === "library" && view?.kind === "server"}
        {@const v = view}
        <Server
          serverId={v.id}
          game={viewGame}
          confirmDestructive={boot.settings.behavior.confirm_destructive}
          onback={() => (view = { kind: "game", game: v.game })}
        />
      {:else if section === "library"}
        <Library games={boot.games.map((g) => ({ ...g, server_count: servers.list.filter((s) => s.game_id === g.id).length }))} onopen={(id) => (view = { kind: "game", game: id })} onupdate={onlibrary} />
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

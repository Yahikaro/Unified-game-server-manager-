<script lang="ts">
  import Toggle from "../components/Toggle.svelte";
  import Icon from "../components/Icon.svelte";
  import { api, isCommandError, isDevBackend } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import type { AppPaths, FolderKind, Settings, SettingsSaved } from "../lib/types";

  let {
    settings,
    paths,
    version,
    onsaved,
  }: { settings: Settings; paths: AppPaths; version: string; onsaved: (r: SettingsSaved) => void } = $props();

  let status = $state<{ kind: "ok" | "error" | "info"; text: string } | null>(null);

  async function save(next: Settings) {
    try {
      const r = await api.updateSettings(next);
      onsaved(r);
      status = r.restart_required
        ? { kind: "info", text: t("settings.restart_required") }
        : { kind: "ok", text: t("settings.saved") };
    } catch (e) {
      status = {
        kind: "error",
        text: isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) }),
      };
    }
  }

  // Update one nested field and save immediately.
  function set<S extends keyof Settings, K extends keyof Settings[S]>(section: S, key: K, value: Settings[S][K]) {
    const next = structuredClone($state.snapshot(settings)) as Settings;
    (next[section] as Settings[S])[key] = value;
    save(next);
  }

  const dirs: { key: keyof Settings["storage"]; folder: FolderKind | null; pathKey: keyof AppPaths }[] = [
    { key: "servers_dir", folder: "servers", pathKey: "servers_dir" },
    { key: "backups_dir", folder: "backups", pathKey: "backups_dir" },
    { key: "logs_dir", folder: "logs", pathKey: "logs_dir" },
    { key: "temp_dir", folder: null, pathKey: "temp_dir" },
  ];

  async function choose(key: keyof Settings["storage"]) {
    const dir = await api.pickFolder();
    if (dir) set("storage", key, dir);
  }
</script>

<section class="screen">
  <header>
    <h1>{t("settings.title")}</h1>
    {#if status}
      <p class="status {status.kind}" role="status">{status.text}</p>
    {/if}
  </header>

  <div class="group">
    <h2>{t("settings.section.language")}</h2>
    <div class="segmented" role="radiogroup" aria-label={t("settings.language.label")}>
      {#each ["ru", "en"] as const as lang (lang)}
        <button role="radio" aria-checked={settings.language === lang} class:on={settings.language === lang} onclick={() => save({ ...settings, language: lang })}>
          {t(`settings.language.${lang}`)}
        </button>
      {/each}
    </div>
  </div>

  <div class="group">
    <h2>{t("settings.section.appearance")}</h2>
    <Toggle
      checked={settings.appearance.reduce_motion}
      label={t("settings.appearance.reduce_motion")}
      hint={t("settings.appearance.reduce_motion_hint")}
      onchange={(v) => set("appearance", "reduce_motion", v)}
    />
    <Toggle
      checked={settings.appearance.transparency}
      label={t("settings.appearance.transparency")}
      hint={t("settings.appearance.transparency_hint")}
      onchange={(v) => set("appearance", "transparency", v)}
    />
  </div>

  <div class="group">
    <h2>{t("settings.section.behavior")}</h2>
    <Toggle
      checked={settings.behavior.start_with_windows}
      label={t("settings.behavior.start_with_windows")}
      onchange={(v) => set("behavior", "start_with_windows", v)}
    />
    <Toggle
      checked={settings.behavior.start_minimized}
      label={t("settings.behavior.start_minimized")}
      onchange={(v) => set("behavior", "start_minimized", v)}
    />
    <Toggle
      checked={settings.behavior.close_to_tray}
      label={t("settings.behavior.close_to_tray")}
      hint={t("settings.behavior.close_to_tray_hint")}
      onchange={(v) => set("behavior", "close_to_tray", v)}
    />
  </div>

  <div class="group">
    <h2>{t("settings.section.storage")}</h2>
    {#each dirs as d (d.key)}
      <div class="dir">
        <div class="dir-text">
          <span class="label">{t(`settings.storage.${d.key}`)}</span>
          <span class="path selectable">{paths[d.pathKey]}</span>
        </div>
        <div class="dir-actions">
          {#if d.folder}
            <button class="btn" onclick={() => api.openFolder(d.folder!)}><Icon name="folder" size={16} />{t("settings.storage.open")}</button>
          {/if}
          <button class="btn" disabled={isDevBackend} onclick={() => choose(d.key)}>{t("settings.storage.choose")}</button>
          {#if settings.storage[d.key]}
            <button class="btn" onclick={() => set("storage", d.key, null)}>{t("settings.storage.reset")}</button>
          {/if}
        </div>
      </div>
    {/each}
  </div>

  <div class="group">
    <h2>{t("settings.section.maintenance")}</h2>
    <div class="field">
      <span class="label">{t("settings.maintenance.log_retention")}</span>
      <div class="segmented" role="radiogroup" aria-label={t("settings.maintenance.log_retention")}>
        {#each [1, 2] as n (n)}
          <button
            role="radio"
            aria-checked={settings.maintenance.log_retention_per_topic === n}
            class:on={settings.maintenance.log_retention_per_topic === n}
            onclick={() => set("maintenance", "log_retention_per_topic", n)}
          >
            {t(`settings.maintenance.log_retention_${n}`)}
          </button>
        {/each}
      </div>
    </div>
    <label class="field">
      <span class="label">{t("settings.maintenance.log_max_size")}</span>
      <input
        type="number"
        min="1"
        max="500"
        value={settings.maintenance.log_max_size_mb}
        onchange={(e) => {
          const v = Math.round(Number(e.currentTarget.value));
          if (v >= 1 && v <= 500) set("maintenance", "log_max_size_mb", v);
        }}
      />
    </label>
  </div>

  <div class="group">
    <h2>{t("settings.section.about")}</h2>
    <p>{t("app.full_name")} · {t("settings.about.version", { v: version })}</p>
    <div class="dir">
      <div class="dir-text">
        <span class="label">{t("settings.about.config_dir")}</span>
        <span class="path selectable">{paths.config_dir}</span>
      </div>
      <div class="dir-actions">
        <button class="btn" onclick={() => api.openFolder("config")}><Icon name="folder" size={16} />{t("settings.storage.open")}</button>
      </div>
    </div>
    <div>
      <button class="btn danger" onclick={() => api.quit()}><Icon name="power" size={16} />{t("settings.about.quit")}</button>
    </div>
  </div>
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: 880px;
    display: grid;
    gap: var(--s-6);
  }

  header {
    display: flex;
    align-items: baseline;
    gap: var(--s-4);
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
  }

  .status {
    font-size: var(--fs-sm);
  }

  .status.ok {
    color: var(--c-ok);
  }

  .status.error {
    color: var(--c-danger);
  }

  .status.info {
    color: var(--c-transition);
  }

  .group {
    display: grid;
    gap: var(--s-2);
    padding: var(--s-6);
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  h2 {
    font-size: var(--fs-sm);
    font-weight: 600;
    color: var(--c-text-2);
    margin-bottom: var(--s-1);
  }

  .segmented {
    display: inline-flex;
    width: fit-content;
    padding: 3px;
    gap: 3px;
    border-radius: var(--r-control);
    background: var(--c-bg);
    border: 1px solid var(--c-line);
  }

  .segmented button {
    height: 30px;
    padding: 0 var(--s-4);
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    font-weight: 500;
  }

  .segmented button.on {
    background: var(--c-surface-3);
    color: var(--c-text);
  }

  .dir,
  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-4);
    padding: var(--s-2) 0;
  }

  .dir-text {
    display: grid;
    min-width: 0;
  }

  .label {
    font-weight: 500;
  }

  .path {
    font-family: var(--f-mono);
    font-size: var(--fs-xs);
    color: var(--c-text-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dir-actions {
    display: flex;
    gap: var(--s-2);
    flex: none;
  }

  input[type="number"] {
    width: 96px;
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-control);
    border: 1px solid var(--c-line-strong);
    background: var(--c-bg);
  }
</style>

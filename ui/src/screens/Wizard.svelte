<script lang="ts">
  import AdvicePanel from "../components/AdvicePanel.svelte";
  import ConfigForm, { fieldError } from "../components/ConfigForm.svelte";
  import { api, isCommandError } from "../lib/api";
  import { formatBytes } from "../lib/format";
  import { i18n, t } from "../lib/i18n.svelte";
  import { servers } from "../lib/servers.svelte";
  import type { GameEntry, InstallPreview, VersionsView } from "../lib/types";

  let { game, oncancel, ondone }: { game: GameEntry; oncancel: () => void; ondone: (id: string) => void } = $props();

  const steps = ["name", "version", "settings", "check", "install"] as const;
  type Step = (typeof steps)[number];
  let step = $state<Step>("name");

  let name = $state("");
  let variant = $state<string | null>(null);
  let version = $state<string | null>(null);
  let showUnstable = $state(false);
  let catalog = $state<VersionsView | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let preview = $state<InstallPreview | null>(null);
  let values = $state<Record<string, unknown>>({});
  let accepted = $state<string[]>([]);
  let serverId = $state<string | null>(null);

  const versions = $derived((catalog?.versions ?? []).filter((v) => showUnstable || v.stable));
  const install = $derived(serverId ? servers.install[serverId] : undefined);
  // Success only once the backend reports `install-event.finished.ok`, never from the server merely appearing in the list.
  const installDone = $derived(install?.ok === true);
  const notEnoughSpace = $derived(
    preview?.free_disk_bytes != null && preview.disk_bytes != null && preview.free_disk_bytes < preview.disk_bytes,
  );

  function describe(e: unknown): string {
    return isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });
  }

  async function loadVersions() {
    loading = true;
    error = null;
    try {
      catalog = await api.gameVersions(game.id, variant);
      if (variant === null && catalog.variants.length) variant = catalog.variants[0].id;
      version = versions[0]?.id ?? null;
    } catch (e) {
      error = describe(e);
    } finally {
      loading = false;
    }
  }

  function request() {
    return { game_id: game.id, name: name.trim(), version, variant, config: $state.snapshot(values), accepted_agreements: [...accepted], root: null };
  }

  async function toSettings() {
    loading = true;
    error = null;
    try {
      preview = await api.installPreview(request());
      values = Object.fromEntries(preview.fields.map((f) => [f.id, values[f.id] ?? f.default]));
      step = "settings";
    } catch (e) {
      error = describe(e);
    } finally {
      loading = false;
    }
  }

  async function startInstall() {
    loading = true;
    error = null;
    try {
      serverId = await api.createServer(request());
      await servers.refresh();
      step = "install";
    } catch (e) {
      error = describe(e);
    } finally {
      loading = false;
    }
  }

  function toggleAgreement(key: string, on: boolean) {
    accepted = on ? [...accepted, key] : accepted.filter((k) => k !== key);
  }

  const canNext = $derived(
    step === "name"
      ? name.trim().length > 0 && name.trim().length <= 64
      : step === "version"
        ? version !== null
        : step === "check"
          ? (preview?.agreements ?? []).every((a) => accepted.includes(a.label_key)) && !notEnoughSpace
          : step === "settings"
            ? (preview?.fields ?? []).every((f) => fieldError(f, values[f.id]) === null)
            : true,
  );

  async function next() {
    if (step === "name") {
      step = "version";
      if (!catalog) await loadVersions();
    } else if (step === "version") await toSettings();
    else if (step === "settings") step = "check";
    else if (step === "check") await startInstall();
  }

  function back() {
    const i = steps.indexOf(step);
    if (i > 0 && step !== "install") step = steps[i - 1];
  }
</script>

<section class="wizard" style:--game-accent={game.accent_hex}>
  <ol class="steps" aria-label={t("wizard.steps")}>
    {#each steps as s, i (s)}
      <li class:current={s === step} class:done={steps.indexOf(step) > i}>
        <span class="n">{i + 1}</span>{t(`wizard.step.${s}`)}
      </li>
    {/each}
  </ol>

  <div class="body">
    <h1>{t("wizard.title", { game: t(game.title_key) })}</h1>

    {#if step === "name"}
      <label class="field">
        <span class="label">{t("wizard.name")}</span>
        <!-- svelte-ignore a11y_autofocus -->
        <input autofocus maxlength="64" bind:value={name} placeholder={t("wizard.name_example")} onkeydown={(e) => e.key === "Enter" && canNext && next()} />
        <span class="help">{t("wizard.name_help")}</span>
      </label>
    {:else if step === "version"}
      {#if catalog && catalog.variants.length}
        <div class="variants" role="radiogroup" aria-label={t("wizard.variant")}>
          {#each catalog.variants as v (v.id)}
            <button
              role="radio"
              aria-checked={variant === v.id}
              class="variant"
              class:on={variant === v.id}
              onclick={() => {
                variant = v.id;
                loadVersions();
              }}
            >
              <span class="v-title">{t(v.label_key)}</span>
              <span class="v-hint">{t(v.hint_key)}</span>
            </button>
          {/each}
        </div>
      {/if}
      <label class="field">
        <span class="label">{t("wizard.version")}</span>
        <select disabled={loading} value={version} onchange={(e) => (version = e.currentTarget.value)}>
          {#each versions as v (v.id)}<option value={v.id}>{v.id}{v.stable ? "" : ` (${t("wizard.unstable")})`}</option>{/each}
        </select>
      </label>
      <label class="check">
        <input type="checkbox" bind:checked={showUnstable} />
        {t("wizard.show_unstable")}
      </label>
    {:else if step === "settings" && preview}
      <p class="lead">{t("wizard.settings_lead")}</p>
      <AdvicePanel gameId={game.id} {variant} fields={preview.fields} bind:values />
      <ConfigForm fields={preview.fields} bind:values level="basic" />
    {:else if step === "check" && preview}
      <dl class="facts">
        <dt>{t("wizard.folder")}</dt>
        <dd class="mono selectable">{preview.root}</dd>
        {#if preview.download_bytes}
          <dt>{t("wizard.download")}</dt>
          <dd>{formatBytes(preview.download_bytes, i18n.lang)}</dd>
        {/if}
        {#if preview.free_disk_bytes != null}
          <dt>{t("wizard.free_space")}</dt>
          <dd class:bad={notEnoughSpace}>{formatBytes(preview.free_disk_bytes, i18n.lang)}</dd>
        {/if}
      </dl>
      {#if notEnoughSpace}<p class="notice fail">{t("wizard.not_enough_space", { need: formatBytes(preview.disk_bytes ?? 0, i18n.lang) })}</p>{/if}
      {#each preview.agreements as a (a.label_key)}
        <label class="check agreement">
          <input type="checkbox" checked={accepted.includes(a.label_key)} onchange={(e) => toggleAgreement(a.label_key, e.currentTarget.checked)} />
          <span>{t(a.label_key)} <a href={a.url} target="_blank" rel="noreferrer">{a.url}</a></span>
        </label>
      {/each}
    {:else if step === "install"}
      {#if install?.error}
        <p class="notice fail">{t(`errors.${install.error.code}`, { message: install.error.message ?? "" })}</p>
        <p class="help selectable">{install.error.message}</p>
      {:else if installDone}
        <p class="notice ok">{t("wizard.installed")}</p>
      {:else}
        <div class="progress">
          <p>
            {install?.progress ? t(install.progress.label_key) : t("wizard.preparing")}
            {#if install?.progress?.detail}<span class="detail">{install.progress.detail}</span>{/if}
          </p>
          <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={Math.round(((install?.progress?.fraction ?? 0) * 100))}>
            <span style:width={`${(((install?.progress?.step ?? 1) - 1 + (install?.progress?.fraction ?? 0)) / (install?.progress?.steps ?? 1)) * 100}%`}></span>
          </div>
          {#if install?.progress}<p class="help">{t("wizard.step_of", { n: install.progress.step, total: install.progress.steps })}</p>{/if}
        </div>
      {/if}
    {/if}

    {#if error}<p class="notice fail" role="alert">{error}</p>{/if}

    <div class="actions">
      {#if step === "install"}
        {#if installDone && serverId}
          <button class="btn primary" onclick={() => ondone(serverId!)}>{t("wizard.open_server")}</button>
        {:else if install?.error}
          <button class="btn" onclick={oncancel}>{t("common.close")}</button>
        {:else if serverId}
          <button class="btn" onclick={() => api.cancelInstall(serverId!)}>{t("wizard.cancel_install")}</button>
        {/if}
      {:else}
        <button class="btn" onclick={oncancel}>{t("common.cancel")}</button>
        <span class="spacer"></span>
        {#if step !== "name"}<button class="btn" onclick={back}>{t("common.back")}</button>{/if}
        <button class="btn primary" disabled={!canNext || loading} onclick={next}>
          {step === "check" ? t("wizard.install") : t("common.next")}
        </button>
      {/if}
    </div>
  </div>
</section>

<style>
  .wizard {
    display: grid;
    grid-template-columns: 220px 1fr;
    min-height: 100%;
  }

  .steps {
    list-style: none;
    margin: 0;
    padding: var(--s-8) var(--s-4);
    border-right: 1px solid var(--c-line);
    display: grid;
    align-content: start;
    gap: var(--s-1);
  }

  .steps li {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-control);
    color: var(--c-text-3);
  }

  .steps li.current {
    color: var(--c-text);
    background: var(--c-surface-2);
  }

  .steps li.done {
    color: var(--c-text-2);
  }

  .n {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    border: 1px solid currentColor;
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
  }

  .current .n {
    background: var(--game-accent);
    border-color: transparent;
    color: var(--c-ink-inverse);
  }

  .body {
    padding: var(--s-8) var(--s-12);
    max-width: 760px;
    display: grid;
    gap: var(--s-4);
    align-content: start;
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
    margin-bottom: var(--s-2);
  }

  .field {
    display: grid;
    gap: var(--s-2);
  }

  .label {
    font-weight: 500;
  }

  .help,
  .lead {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .lead {
    color: var(--c-text-2);
    font-size: var(--fs-md);
  }

  input:not([type="checkbox"]),
  select {
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-chip);
    border: 1px solid var(--c-line-strong);
    background: var(--c-bg);
    max-width: 420px;
  }

  .variants {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(180px, 1fr));
    gap: var(--s-3);
  }

  .variant {
    display: grid;
    gap: var(--s-1);
    padding: var(--s-4);
    text-align: left;
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  .variant.on {
    border-color: var(--game-accent);
    background: color-mix(in srgb, var(--game-accent) 10%, var(--c-surface));
  }

  .v-title {
    font-weight: 600;
  }

  .v-hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .check {
    display: flex;
    gap: var(--s-2);
    align-items: flex-start;
    color: var(--c-text-2);
  }

  .agreement {
    padding: var(--s-4);
    border-radius: var(--r-panel);
    background: var(--c-surface);
    border: 1px solid var(--c-line);
    color: var(--c-text);
  }

  .agreement a {
    color: var(--c-accent);
  }

  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: var(--s-2) var(--s-6);
    margin: 0;
  }

  dt {
    color: var(--c-text-3);
  }

  dd {
    margin: 0;
  }

  .mono {
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
  }

  .bad {
    color: var(--c-danger);
  }

  .notice {
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-control);
  }

  .notice.fail {
    background: var(--c-fail-wash);
    color: var(--c-fail);
  }

  .notice.ok {
    background: var(--c-run-wash);
    color: var(--c-run);
  }

  .progress {
    display: grid;
    gap: var(--s-2);
  }

  .detail {
    color: var(--c-text-3);
    margin-left: var(--s-2);
    font-family: var(--f-mono);
    font-size: var(--fs-sm);
  }

  .bar {
    height: 8px;
    border-radius: 4px;
    background: var(--c-surface-3);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--game-accent);
    transition: width var(--t-base) var(--ease);
  }

  .actions {
    display: flex;
    gap: var(--s-2);
    margin-top: var(--s-4);
  }

  .spacer {
    flex: 1;
  }
</style>

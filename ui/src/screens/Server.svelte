<script lang="ts">
  import AdvicePanel from "../components/AdvicePanel.svelte";
  import ConfigForm from "../components/ConfigForm.svelte";
  import DeleteServerDialog from "../components/DeleteServerDialog.svelte";
  import StatusDot from "../components/StatusDot.svelte";
  import { api, isCommandError } from "../lib/api";
  import { t } from "../lib/i18n.svelte";
  import { servers } from "../lib/servers.svelte";
  import type { ConfigField, ConfigView, GameEntry, SuggestedCommand } from "../lib/types";

  let {
    serverId,
    game,
    confirmDestructive,
    onback,
  }: { serverId: string; game: GameEntry | undefined; confirmDestructive: boolean; onback: () => void } = $props();

  const server = $derived(servers.byId(serverId));
  const status = $derived(server?.status ?? "stopped");
  const lines = $derived(servers.console[serverId] ?? []);
  const stopTimedOut = $derived(servers.stopTimeout[serverId] ?? false);
  const canConsole = $derived(game?.capabilities.includes("CONSOLE_INPUT") ?? false);

  let tab = $state<"console" | "settings">("console");
  let error = $state<string | null>(null);
  let busy = $state(false);
  let confirmKill = $state(false);
  let restartPending = $state(false);
  let deleting = $state(false);

  function describe(e: unknown): string {
    return isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });
  }

  async function act(f: () => Promise<void>) {
    busy = true;
    error = null;
    try {
      await f();
    } catch (e) {
      error = describe(e);
      restartPending = false;
    } finally {
      busy = false;
    }
  }

  const resume = () => act(async () => { await api.resumeInstall(serverId); await servers.refresh(); });
  const start = () => act(() => api.startServer(serverId));
  const stop = () => act(() => api.stopServer(serverId));
  function restart() {
    restartPending = true;
    stop();
  }
  function kill() {
    if (confirmDestructive && !confirmKill) {
      confirmKill = true;
      return;
    }
    confirmKill = false;
    restartPending = false;
    act(() => api.killServer(serverId));
  }

  // Restart = graceful stop, then start once the host reports the process gone.
  $effect(() => {
    if (restartPending && (status === "stopped" || status === "crashed")) {
      restartPending = false;
      start();
    }
  });

  // ---- console -----------------------------------------------------------

  let commands = $state<SuggestedCommand[]>([]);
  let input = $state("");
  let history: string[] = [];
  let historyAt = -1;
  let pane = $state<HTMLElement | null>(null);
  let pinned = $state(true);

  $effect(() => {
    const id = serverId;
    api.consoleCommands(id).then((c) => (commands = c)).catch(() => (commands = []));
    if (!servers.console[id]?.length) {
      api
        .consoleBacklog(id, 500)
        .then((b) => {
          if (!servers.console[id]?.length) servers.console[id] = b.map((line) => ({ stream: "stdout", line }));
        })
        .catch(() => {});
    }
  });

  // Follow new output unless the user scrolled up to read something.
  $effect(() => {
    void lines.length;
    if (pane && pinned) queueMicrotask(() => pane && (pane.scrollTop = pane.scrollHeight));
  });

  function onscroll() {
    if (pane) pinned = pane.scrollHeight - pane.scrollTop - pane.clientHeight < 24;
  }

  function tone(l: { stream: string; line: string }): string {
    if (l.stream === "stderr" || /\b(ERROR|SEVERE|FATAL)\b/.test(l.line)) return "err";
    if (/\bWARN(ING)?\b/.test(l.line)) return "warn";
    return "";
  }

  async function send(cmd = input) {
    const line = cmd.trim();
    if (!line) return;
    await act(() => api.sendConsole(serverId, line));
    if (!error) {
      history = [line, ...history.filter((h) => h !== line)].slice(0, 50);
      historyAt = -1;
      if (cmd === input) input = "";
    }
  }

  function onkey(e: KeyboardEvent) {
    if (e.key === "Enter") send();
    else if (e.key === "ArrowUp" && history.length) {
      historyAt = Math.min(historyAt + 1, history.length - 1);
      input = history[historyAt];
      e.preventDefault();
    } else if (e.key === "ArrowDown" && historyAt >= 0) {
      historyAt -= 1;
      input = historyAt >= 0 ? history[historyAt] : "";
      e.preventDefault();
    }
  }

  // ---- settings ----------------------------------------------------------

  let config = $state<ConfigView | null>(null);
  let values = $state<Record<string, unknown>>({});
  let level = $state<"basic" | "advanced">("basic");
  let form = $state<ReturnType<typeof ConfigForm> | null>(null);
  let saved = $state(false);
  let configError = $state<string | null>(null);

  async function loadConfig() {
    configError = null;
    try {
      config = await api.serverConfig(serverId);
      values = { ...config.values };
    } catch (e) {
      configError = describe(e);
    }
  }

  $effect(() => {
    if (tab === "settings" && !config) loadConfig();
  });

  const changed = $derived(
    config ? config.fields.filter((f) => JSON.stringify(values[f.id]) !== JSON.stringify(config!.values[f.id])) : [],
  );
  const invalid = $derived(form && config ? config.fields.some((f: ConfigField) => form!.errorFor(f, values[f.id]) !== null) : false);
  const hasAdvanced = $derived(config?.fields.some((f) => f.level === "advanced") ?? false);
  let needsRestart = $state(false);

  async function save() {
    const restartFields = changed.filter((f) => f.needs_restart);
    await act(() => api.saveServerConfig(serverId, Object.fromEntries(changed.map((f) => [f.id, $state.snapshot(values[f.id])]))));
    if (!error && config) {
      needsRestart = status !== "stopped" && status !== "crashed" && restartFields.length > 0;
      config = { ...config, values: { ...$state.snapshot(values) } };
      saved = true;
      setTimeout(() => (saved = false), 2500);
    }
  }
</script>

{#if server}
  <section class="screen" style:--game-accent={game?.accent_hex ?? "var(--c-accent)"}>
    <button class="back" onclick={onback}>{game ? t(game.title_key) : t("common.back")}</button>

    <header>
      <div class="title">
        <h1>{server.name}</h1>
        <p class="meta">
          {#if server.variant}<span>{t(`games.${server.game_id}.variant.${server.variant}`)}</span>{/if}
          {#if server.version}<span>{server.version}</span>{/if}
          {#if server.pid}<span class="pid">{t("server.pid", { pid: server.pid })}</span>{/if}
        </p>
      </div>
      <div class="state">
        <StatusDot {status} />
      </div>
      <div class="actions">
        {#if server.incomplete && !server.installing}
          <button class="btn primary" disabled={busy} onclick={resume}>{t("server.resume")}</button>
          <button class="btn danger" disabled={busy} onclick={() => (deleting = true)}>{t("server.delete.button")}</button>
        {:else if status === "stopped" || status === "crashed"}
          <button class="btn primary" disabled={busy || server.installing || server.problem !== null} onclick={start}>{t("server.start")}</button>
          <button class="btn danger" disabled={busy || server.installing} onclick={() => (deleting = true)}>{t("server.delete.button")}</button>
          {#if deleting}
    <DeleteServerDialog serverId={serverId} name={server.name} ondone={onback} oncancel={() => (deleting = false)} />
  {/if}
{:else}
          <button class="btn" disabled={busy || status !== "running"} onclick={restart}>{t("server.restart")}</button>
          <button class="btn" disabled={busy || status === "stopping"} onclick={stop}>{t("server.stop")}</button>
          <button class="btn danger" disabled={busy} onclick={kill}>{t("server.kill")}</button>
        {/if}
      </div>
    </header>

    {#if confirmKill}
      <div class="notice warn" role="alertdialog" aria-labelledby="kill-q">
        <p id="kill-q">{t("server.kill_confirm")}</p>
        <button class="btn danger" onclick={kill}>{t("server.kill")}</button>
        <button class="btn" onclick={() => (confirmKill = false)}>{t("common.cancel")}</button>
      </div>
    {:else if stopTimedOut && status === "stopping"}
      <div class="notice warn" role="alert">
        <p>{t("server.stop_timeout")}</p>
        <button class="btn" onclick={() => (servers.stopTimeout[serverId] = false)}>{t("server.keep_waiting")}</button>
        <button class="btn danger" onclick={kill}>{t("server.kill")}</button>
      </div>
    {/if}
    {#if status === "crashed"}<p class="notice fail">{t("server.crashed")}</p>{/if}
    {#if server.incomplete && !server.installing}<p class="notice warn">{t("server.incomplete_note")}</p>{/if}
    {#if server.problem}<p class="notice fail selectable">{t("servers.problem")}: {server.problem}</p>{/if}
    {#if needsRestart}<p class="notice warn">{t("server.restart_to_apply")}</p>{/if}
    {#if error}<p class="notice fail" role="alert">{error}</p>{/if}

    <div class="tabs" role="tablist">
      <button role="tab" aria-selected={tab === "console"} class:on={tab === "console"} onclick={() => (tab = "console")}>{t("server.tab.console")}</button>
      <button role="tab" aria-selected={tab === "settings"} class:on={tab === "settings"} onclick={() => (tab = "settings")}>{t("server.tab.settings")}</button>
    </div>

    {#if tab === "console"}
      <div class="console">
        <div class="pane selectable" bind:this={pane} {onscroll} role="log" aria-live="off">
          {#if lines.length === 0}
            <p class="quiet">{status === "stopped" ? t("server.console_empty_stopped") : t("server.console_empty")}</p>
          {/if}
          {#each lines as l, i (i)}<div class="line {tone(l)}">{l.line}</div>{/each}
        </div>
        {#if !pinned}
          <button class="jump" onclick={() => ((pinned = true), pane && (pane.scrollTop = pane.scrollHeight))}>{t("server.console_follow")}</button>
        {/if}
        {#if canConsole}
          <div class="console-input">
            {#if commands.length}
              <div class="chips">
                {#each commands as c (c.command)}
                  <button class="chip" disabled={status !== "running"} title={c.command} onclick={() => send(c.command)}>{t(c.label_key)}</button>
                {/each}
              </div>
            {/if}
            <div class="prompt">
              <span class="caret" aria-hidden="true">&gt;</span>
              <input
                bind:value={input}
                onkeydown={onkey}
                disabled={status !== "running" && status !== "starting"}
                placeholder={status === "running" || status === "starting" ? t("server.console_placeholder") : t("server.console_offline")}
                aria-label={t("server.console_placeholder")}
                spellcheck="false"
                autocomplete="off"
              />
              <button class="btn" disabled={!input.trim() || (status !== "running" && status !== "starting")} onclick={() => send()}>{t("server.send")}</button>
            </div>
          </div>
        {:else}
          <p class="input readonly">{t("server.console_readonly")}</p>
        {/if}
      </div>
    {:else}
      <div class="settings">
        {#if configError}
          <p class="notice fail">{configError}</p>
        {:else if config}
          {#if hasAdvanced}
            <div class="level" role="radiogroup" aria-label={t("server.settings_level")}>
              <button role="radio" aria-checked={level === "basic"} class:on={level === "basic"} onclick={() => (level = "basic")}>{t("server.settings_basic")}</button>
              <button role="radio" aria-checked={level === "advanced"} class:on={level === "advanced"} onclick={() => (level = "advanced")}>{t("server.settings_advanced")}</button>
            </div>
          {/if}
          {#if server}<AdvicePanel gameId={server.game_id} variant={server.variant} fields={config.fields} bind:values />{/if}
          <ConfigForm bind:this={form} fields={config.fields} bind:values {level} />
          <div class="save">
            <button class="btn primary" disabled={busy || changed.length === 0 || invalid} onclick={save}>{t("server.save")}</button>
            {#if changed.length}
              <button class="btn" onclick={() => (values = { ...config!.values })}>{t("server.discard")}</button>
              <span class="hint">{t("server.unsaved", { n: changed.length })}</span>
            {:else if saved}
              <span class="hint ok">{t("server.saved")}</span>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </section>
  {#if deleting}
    <DeleteServerDialog serverId={serverId} name={server.name} ondone={onback} oncancel={() => (deleting = false)} />
  {/if}
{:else}
  <section class="screen">
    <button class="back" onclick={onback}>{t("common.back")}</button>
    <p class="notice fail">{t("errors.unknown_server", { message: serverId })}</p>
  </section>
{/if}

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    max-width: 1100px;
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
    height: 100%;
    box-sizing: border-box;
  }

  .back {
    align-self: flex-start;
    border: 0;
    background: none;
    color: var(--c-text-2);
    padding: 0;
    font-size: var(--fs-sm);
  }

  .back::before {
    content: "‹ ";
  }

  header {
    display: grid;
    grid-template-columns: 1fr auto auto;
    align-items: center;
    gap: var(--s-6);
    padding-bottom: var(--s-4);
    border-bottom: 2px solid color-mix(in srgb, var(--game-accent) 60%, transparent);
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
    overflow-wrap: anywhere;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
    margin-top: var(--s-2);
  }

  .meta span {
    padding: 2px var(--s-2);
    border-radius: var(--r-chip);
    background: var(--c-surface-2);
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .meta .pid {
    background: none;
    color: var(--c-text-3);
    font-variant-numeric: tabular-nums;
  }

  .actions {
    display: flex;
    gap: var(--s-2);
  }

  .notice {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-control);
  }

  .notice p {
    flex: 1;
  }

  .notice.warn {
    background: color-mix(in srgb, var(--c-transition) 12%, transparent);
    color: color-mix(in srgb, var(--c-transition) 80%, white);
  }

  .notice.fail {
    background: color-mix(in srgb, var(--c-danger) 12%, transparent);
    color: color-mix(in srgb, var(--c-danger) 80%, white);
  }

  .tabs,
  .level {
    display: flex;
    gap: var(--s-1);
  }

  .tabs button,
  .level button {
    border: 0;
    background: none;
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-control);
    color: var(--c-text-2);
  }

  .tabs button.on,
  .level button.on {
    background: var(--c-surface-2);
    color: var(--c-text);
  }

  .tabs button.on {
    box-shadow: inset 0 -2px 0 var(--game-accent);
  }

  /* The console is the one dark well on the screen: the server's own voice. */
  .console {
    flex: 1;
    min-height: 320px;
    display: flex;
    flex-direction: column;
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-bg);
    overflow: hidden;
    position: relative;
  }

  .pane {
    flex: 1;
    overflow: auto;
    padding: var(--s-3) var(--s-4);
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
    line-height: 1.55;
    contain: strict;
  }

  .line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    color: var(--c-text-2);
  }

  .line.warn {
    color: var(--c-transition);
  }

  .line.err {
    color: var(--c-danger);
  }

  .quiet {
    color: var(--c-text-3);
    font-family: var(--f-ui);
  }

  .jump {
    position: absolute;
    right: var(--s-4);
    bottom: 96px;
    border: 1px solid var(--c-line-strong);
    background: var(--c-surface-2);
    border-radius: var(--r-control);
    padding: var(--s-1) var(--s-3);
    font-size: var(--fs-sm);
  }

  .console-input {
    border-top: 1px solid var(--c-line);
    background: var(--c-surface);
    padding: var(--s-3) var(--s-4);
    display: grid;
    gap: var(--s-2);
  }

  .readonly {
    margin: 0;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }

  .chip {
    border: 1px solid var(--c-line-strong);
    background: none;
    border-radius: var(--r-chip);
    padding: 2px var(--s-2);
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .chip:hover:not(:disabled) {
    border-color: var(--game-accent);
    color: var(--c-text);
  }

  .chip:disabled {
    opacity: 0.5;
  }

  .prompt {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }

  .caret {
    font-family: var(--f-mono);
    color: var(--game-accent);
  }

  .prompt input {
    flex: 1;
    height: var(--control-h);
    padding: 0 var(--s-3);
    border-radius: var(--r-chip);
    border: 1px solid var(--c-line-strong);
    background: var(--c-bg);
    font-family: var(--f-mono);
    font-size: var(--fs-mono);
  }

  .settings {
    display: grid;
    gap: var(--s-4);
    max-width: 640px;
    align-content: start;
  }

  .save {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding-top: var(--s-4);
    border-top: 1px solid var(--c-line);
  }

  .hint {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .hint.ok {
    color: var(--c-ok);
  }

  @media (max-width: 760px) {
    .screen {
      padding: var(--s-6);
    }

    header {
      grid-template-columns: 1fr;
      gap: var(--s-3);
    }
  }
</style>

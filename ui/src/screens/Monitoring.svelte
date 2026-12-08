<script lang="ts" module>
  type Range = "15m" | "1h" | "24h";
  const RANGES: Record<Range, number> = { "15m": 15 * 60_000, "1h": 3_600_000, "24h": 24 * 3_600_000 };
  const INTERVAL_MS = 2000;
  /** Upper bound on points per chart: live samples are averaged into buckets of range / this. */
  const MAX_POINTS = 450;

  type Key = "cpuSys" | "cpuSrv" | "memSys" | "memSrv" | "diskSys" | "diskSrv" | "netSys" | "temp";
  const KEYS: Key[] = ["cpuSys", "cpuSrv", "memSys", "memSrv", "diskSys", "diskSrv", "netSys", "temp"];

  /** History series (ugsm-monitor-proto `series::*`) summed into each chart key. */
  const HISTORY: Record<Key, string[]> = {
    cpuSys: ["system.cpu"],
    cpuSrv: ["servers.cpu"],
    memSys: ["system.mem"],
    memSrv: ["servers.mem"],
    diskSys: ["system.disk_read", "system.disk_write"],
    diskSrv: ["servers.disk_read", "servers.disk_write"],
    netSys: ["system.net_rx", "system.net_tx"],
    temp: ["system.temp_cpu"],
  };

  interface Buffer {
    times: number[];
    values: Record<Key, (number | null)[]>;
    /** Samples averaged into the last point, 0 if it came from history. */
    lastCount: number;
    histStep: number;
  }

  function emptyBuffer(): Buffer {
    return { times: [], values: Object.fromEntries(KEYS.map((k) => [k, []])) as unknown as Buffer["values"], lastCount: 0, histStep: 0 };
  }

  function sum(...xs: (number | null | undefined)[]): number | null {
    let any = false;
    let s = 0;
    for (const x of xs)
      if (x !== null && x !== undefined) {
        any = true;
        s += x;
      }
    return any ? s : null;
  }
</script>

<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";
  import LineChart, { type ChartSeries } from "../components/LineChart.svelte";
  import { api, isCommandError, listenMonitor, type Unlisten } from "../lib/api";
  import { formatBytes, formatCelsius, formatMemoryPair, formatPercent, formatRate } from "../lib/format";
  import { i18n, t } from "../lib/i18n.svelte";
  import type { MonitorInstallProgress, MonitorStatus, ProcessMetrics, Snapshot, MonitorUpdateInfo } from "../lib/types";

  const SYS = "var(--c-ink-2)";
  const SRV = "var(--c-accent)";
  const TEMP = "var(--c-busy)";

  let status = $state<MonitorStatus | null>(null);
  let error = $state<string | null>(null);

  // Install / update
  let release = $state<MonitorUpdateInfo["latest"]>(null);
  let checking = $state(false);
  let installing = $state(false);
  let progress = $state<MonitorInstallProgress | null>(null);
  let updateInfo = $state<MonitorUpdateInfo | null>(null);

  // Live view
  let live = $state<"off" | "connecting" | "on" | "disconnected">("off");
  let disconnectReason = $state("");
  let range = $state<Range>("15m");
  let snap = $state.raw<Snapshot | null>(null);
  let buf = $state.raw<Buffer>(emptyBuffer());
  let histToken = 0;
  let queued: Snapshot[] | null = null;

  // Removal
  let confirmRemove = $state(false);
  let removeHistory = $state(false);

  let unlisteners: Unlisten[] = [];
  let destroyed = false;

  const phase = $derived(
    status === null ? "loading" : !status.installed ? "absent" : status.incompatible ? "incompatible" : "installed",
  );
  const caps = $derived(new Set(status?.capabilities ?? []));
  const lang = $derived(i18n.lang);

  function showError(e: unknown) {
    error = isCommandError(e) ? t(`errors.${e.code}`, { message: e.message }) : t("errors.generic", { message: String(e) });
  }

  onMount(() => {
    init();
    const onVisibility = () => {
      if (phase !== "installed") return;
      if (document.hidden) stopLive();
      else if (live === "off") startLive();
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      destroyed = true;
      document.removeEventListener("visibilitychange", onVisibility);
      stopLive();
      for (const u of unlisteners) u();
      unlisteners = [];
    };
  });

  async function init() {
    try {
      status = await api.monitorStatus();
      if (phase === "installed" && !document.hidden) await startLive();
    } catch (e) {
      showError(e);
    }
  }

  async function ensureListeners() {
    if (unlisteners.length) return;
    const subs = await Promise.all([
      listenMonitor("monitor://metrics", onMetrics),
      listenMonitor("monitor://disconnected", (p) => {
        live = "disconnected";
        disconnectReason = p.reason;
      }),
    ]);
    if (destroyed) subs.forEach((u) => u());
    else unlisteners = subs;
  }

  async function startLive() {
    error = null;
    live = "connecting";
    try {
      await ensureListeners();
      const st = await api.monitorStartLive(INTERVAL_MS);
      if (destroyed) {
        api.monitorStopLive().catch(() => {});
        return;
      }
      status = st;
      live = "on";
      loadHistory();
    } catch (e) {
      live = "off";
      if (isCommandError(e) && e.code === "monitor_incompatible" && status) status = { ...status, incompatible: true };
      showError(e);
    }
  }

  function stopLive() {
    if (live === "on" || live === "connecting") api.monitorStopLive().catch(() => {});
    live = "off";
  }

  // ---------- data ----------

  function bucketMs() {
    return Math.max(INTERVAL_MS, RANGES[range] / MAX_POINTS);
  }

  async function loadHistory() {
    const token = ++histToken;
    const span = RANGES[range];
    if (!caps.has("history")) {
      buf = emptyBuffer();
      return;
    }
    queued = [];
    const to = Date.now();
    try {
      const names = [...new Set(KEYS.flatMap((k) => HISTORY[k]))];
      const r = await api.monitorHistory({ series: names, from_ms: to - span, to_ms: to, step_ms: Math.round(span / 300) });
      if (token !== histToken) return;
      const byName = new Map(r.series.map((s) => [s.name, s.values]));
      const n = Math.max(0, ...r.series.map((s) => s.values.length));
      const next = emptyBuffer();
      next.histStep = r.step_ms;
      for (let i = 0; i < n; i++) {
        next.times.push(r.start_ms + i * r.step_ms);
        for (const k of KEYS) next.values[k].push(sum(...HISTORY[k].map((name) => byName.get(name)?.[i])));
      }
      const pending = queued ?? [];
      queued = null;
      buf = next;
      for (const s of pending) if (s.ts_ms > (next.times.at(-1) ?? 0)) append(s);
      if (pending.length) buf = { ...buf };
    } catch (e) {
      if (token !== histToken) return;
      queued = null;
      showError(e);
    }
  }

  function valuesOf(s: Snapshot): Record<Key, number | null> {
    const sys = s.system;
    const cpuTemp = sys.temperatures.find((x) => x.kind === "cpu");
    return {
      cpuSys: sys.cpu_percent,
      cpuSrv: s.groups.servers.cpu_percent,
      memSys: sys.mem_used_bytes,
      memSrv: s.groups.servers.mem_bytes,
      diskSys: sum(sys.disk_read_bps, sys.disk_write_bps),
      diskSrv: s.groups.servers.disk_read_bps + s.groups.servers.disk_write_bps,
      netSys: sum(sys.net_rx_bps, sys.net_tx_bps),
      temp: cpuTemp?.celsius ?? null,
    };
  }

  /** Mutates `buf` in place; the caller publishes a new reference once. */
  function append(s: Snapshot) {
    const vals = valuesOf(s);
    const last = buf.times.length - 1;
    if (buf.lastCount > 0 && last >= 0 && s.ts_ms - buf.times[last] < bucketMs()) {
      const c = buf.lastCount;
      for (const k of KEYS) {
        const old = buf.values[k][last];
        const v = vals[k];
        buf.values[k][last] = v === null ? old : old === null ? v : (old * c + v) / (c + 1);
      }
      buf.lastCount = c + 1;
    } else {
      buf.times.push(s.ts_ms);
      for (const k of KEYS) buf.values[k].push(vals[k]);
      buf.lastCount = 1;
    }
    const cut = s.ts_ms - RANGES[range];
    let drop = 0;
    while (drop < buf.times.length && buf.times[drop] < cut) drop++;
    if (drop > 0) {
      buf.times.splice(0, drop);
      for (const k of KEYS) buf.values[k].splice(0, drop);
    }
  }

  function onMetrics(s: Snapshot) {
    if (live === "disconnected") live = "on";
    snap = s;
    if (queued) queued.push(s);
    else {
      append(s);
      buf = { ...buf };
    }
  }

  function setRange(r: Range) {
    if (r === range) return;
    range = r;
    buf = emptyBuffer();
    loadHistory();
  }

  // ---------- install / update / remove ----------

  async function checkUpdate(): Promise<MonitorUpdateInfo | null> {
    checking = true;
    error = null;
    try {
      const info = await api.monitorCheckUpdate();
      release = info.latest;
      updateInfo = info;
      if (!info.latest) error = t("errors.monitor_no_release");
      return info;
    } catch (e) {
      showError(e);
      return null;
    } finally {
      checking = false;
    }
  }

  async function install(checkFirst: boolean) {
    if (installing) return;
    if (checkFirst) {
      const info = await checkUpdate();
      if (!info?.latest) return;
    }
    error = null;
    installing = true;
    const wasLive = live !== "off";
    stopLive();
    let unlisten: Unlisten | null = null;
    try {
      unlisten = await listenMonitor("monitor://install-progress", (p) => (progress = p));
      status = await api.monitorInstall();
      updateInfo = null;
      progress = null;
      if (phase === "installed" && !destroyed) {
        buf = emptyBuffer();
        await startLive();
      }
    } catch (e) {
      showError(e);
      if (wasLive && phase === "installed") startLive();
    } finally {
      unlisten?.();
      installing = false;
      progress = null;
    }
  }

  async function setBackground(v: boolean) {
    try {
      const cfg = await api.monitorConfigure({ background_history: v });
      if (status) status = { ...status, config: cfg };
    } catch (e) {
      showError(e);
    }
  }

  async function uninstall() {
    error = null;
    stopLive();
    try {
      status = await api.monitorUninstall(removeHistory);
      confirmRemove = false;
      removeHistory = false;
      snap = null;
      buf = emptyBuffer();
      updateInfo = null;
    } catch (e) {
      showError(e);
      if (phase === "installed") startLive();
    }
  }

  // ---------- view helpers ----------

  const STAGE_WEIGHT = { verify: 0.9, extract: 0.95, handshake: 0.98 } as const;
  const percentDone = $derived.by(() => {
    if (!progress) return 0;
    if (progress.stage !== "download") return Math.round(STAGE_WEIGHT[progress.stage] * 100);
    if (!progress.total_bytes) return null;
    return Math.round((progress.done_bytes / progress.total_bytes) * 85);
  });
  const stageText = $derived.by(() => {
    if (!progress) return t("monitoring.installing");
    if (progress.stage === "download") {
      return progress.total_bytes
        ? t("monitoring.stage.download_of", { done: formatBytes(progress.done_bytes, lang), total: formatBytes(progress.total_bytes, lang) })
        : `${t("monitoring.stage.download")} · ${formatBytes(progress.done_bytes, lang)}`;
    }
    return t(`monitoring.stage.${progress.stage}`);
  });

  const pct = (v: number) => formatPercent(v, lang);
  const rate = (v: number) => formatRate(v, lang);
  const deg = (v: number) => formatCelsius(v, lang);
  const gb = (v: number) => formatBytes(v, lang);

  const to = $derived(snap?.ts_ms ?? buf.times.at(-1) ?? Date.now());
  const from = $derived(to - RANGES[range]);
  const gapMs = $derived(2.5 * Math.max(buf.histStep, bucketMs(), INTERVAL_MS));
  const rangeLabel = $derived(t(`monitoring.range_${range}`));

  const chart = $derived.by(() => {
    const v = buf.values;
    const sysL = t("monitoring.series_sys");
    const srvL = t("monitoring.series_srv");
    const pair = (a: Key, b: Key): ChartSeries[] => [
      { label: sysL, color: SYS, values: v[a] },
      { label: srvL, color: SRV, values: v[b] },
    ];
    return {
      cpu: pair("cpuSys", "cpuSrv"),
      mem: pair("memSys", "memSrv"),
      disk: pair("diskSys", "diskSrv"),
      net: [{ label: sysL, color: SYS, values: v.netSys }],
      temp: [{ label: t("monitoring.temp"), color: TEMP, values: v.temp }],
    };
  });

  const sys = $derived(snap?.system ?? null);
  const cpuTemp = $derived(sys?.temperatures.find((x) => x.kind === "cpu") ?? null);
  const otherSensors = $derived(sys?.temperatures.filter((x) => x.kind !== "cpu") ?? []);
  const hasDisk = $derived(caps.has("disk_io") && (sys === null || sys.disk_read_bps !== null));
  const hasNet = $derived(caps.has("network") && (sys === null || sys.net_rx_bps !== null));
  const hasTemp = $derived(caps.has("temperature") && (sys === null ? buf.values.temp.some((x) => x !== null) : cpuTemp !== null));
  const mem = $derived(sys ? formatMemoryPair(sys.mem_used_bytes, sys.mem_total_bytes, lang) : null);

  const procs = $derived.by(() => {
    const ps = snap?.processes ?? [];
    const byLabel = (a: ProcessMetrics, b: ProcessMetrics) => a.label.localeCompare(b.label, lang);
    return [...ps.filter((p) => p.kind === "server").sort(byLabel), ...ps.filter((p) => p.kind === "client").sort(byLabel)];
  });
  const hasServers = $derived(procs.some((p) => p.kind === "server"));
  const procNet = $derived(caps.has("process_network"));
  const memShare = (bytes: number) => (sys && sys.mem_total_bytes > 0 ? (bytes / sys.mem_total_bytes) * 100 : 0);
</script>

{#snippet progressBlock()}
  <div class="install-progress">
    <div
      class="progress"
      class:indeterminate={percentDone === null}
      role="progressbar"
      aria-label={t("monitoring.installing")}
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={percentDone ?? undefined}
      aria-valuetext={stageText}
    >
      <div style:width={`${percentDone ?? 30}%`}></div>
    </div>
    <span class="meta" aria-live="polite">{stageText}</span>
  </div>
{/snippet}

{#snippet bar(v: number)}
  <span class="bar" aria-hidden="true"><span style:width={`${Math.max(0, Math.min(100, v))}%`}></span></span>
{/snippet}

<section class="screen">
  <header class="page-head">
    <div class="t">
      <h1>{t("monitoring.title")}</h1>
      <p class="lede">{t("monitoring.lede")}</p>
    </div>
    {#if phase === "installed"}
      <div class="seg" role="group" aria-label={t("monitoring.range")}>
        {#each Object.keys(RANGES) as Range[] as r (r)}
          <button aria-pressed={range === r} onclick={() => setRange(r)}>{t(`monitoring.range_${r}`)}</button>
        {/each}
      </div>
    {/if}
  </header>

  {#if error}
    <p class="notice fail" role="alert"><Icon name="warn" size={18} /><span>{error}</span></p>
  {/if}

  {#if phase === "absent"}
    <div class="panel empty">
      <span class="empty-icon"><Icon name="monitoring" size={32} /></span>
      <h2>{t("monitoring.off_title")}</h2>
      <p>{t("monitoring.off_text")}</p>
      {#if release}
        <p class="meta">{t("monitoring.release_meta", { v: release.version, size: gb(release.size_bytes) })}</p>
      {/if}
      {#if installing && progress}
        {@render progressBlock()}
      {:else if checking}
        <p class="meta" role="status">{t("monitoring.checking")}</p>
      {:else}
        <button class="btn primary" disabled={installing} onclick={() => install(true)}>
          <Icon name="download" size={16} />{error ? t("monitoring.retry_install") : t("monitoring.check_install")}
        </button>
      {/if}
    </div>
  {:else if phase === "incompatible"}
    <div class="notice warn banner">
      <Icon name="warn" size={20} />
      <div class="banner-body">
        <h2>{t("monitoring.outdated_title")}</h2>
        <p>{t("monitoring.outdated_text", { v: status?.installed?.version ?? "" })}</p>
        {#if installing && progress}{@render progressBlock()}{/if}
      </div>
      {#if !installing}
        <button class="btn primary" onclick={() => install(true)}><Icon name="download" size={16} />{t("monitoring.update")}</button>
      {/if}
    </div>
  {:else if phase === "installed"}
    {#if live === "disconnected"}
      <div class="notice warn banner" role="alert">
        <Icon name="unplug" size={20} />
        <div class="banner-body">
          <h2>{t("monitoring.disconnected_title")}</h2>
          <p>{t("monitoring.disconnected_text", { reason: disconnectReason })}</p>
        </div>
        <button class="btn" onclick={startLive}><Icon name="refresh" size={16} />{t("monitoring.reconnect")}</button>
      </div>
    {:else if live === "connecting" && !snap}
      <p class="meta" role="status">{t("monitoring.connecting")}</p>
    {/if}

    <ul class="series-key" aria-label={t("monitoring.series_legend")}>
      <li><i style:background={SYS}></i>{t("monitoring.series_sys")}</li>
      <li><i style:background={SRV}></i>{t("monitoring.series_srv")}</li>
    </ul>

    <div class="mon-grid">
      <section class="panel card">
        <div class="card-h">
          <h2>{t("monitoring.cpu")}</h2>
          {#if snap}
            <span class="v">{pct(snap.system.cpu_percent)}</span>
            <span class="sub"><i style:background={SRV}></i>{t("monitoring.srv_value", { v: pct(snap.groups.servers.cpu_percent) })}</span>
          {/if}
        </div>
        <LineChart times={buf.times} series={chart.cpu} {from} {to} max={100} {gapMs} format={pct} title={t("monitoring.cpu")} {rangeLabel} />
      </section>

      <section class="panel card">
        <div class="card-h">
          <h2>{t("monitoring.ram")}</h2>
          {#if snap && mem}
            <span class="v">{t("monitoring.mem_of", mem)}</span>
            <span class="sub"><i style:background={SRV}></i>{t("monitoring.srv_value", { v: gb(snap.groups.servers.mem_bytes) })}</span>
          {/if}
        </div>
        <LineChart times={buf.times} series={chart.mem} {from} {to} max={sys?.mem_total_bytes} {gapMs} format={gb} title={t("monitoring.ram")} {rangeLabel} />
      </section>

      <section class="panel card">
        <div class="card-h">
          <h2>{t("monitoring.disk")}</h2>
          {#if hasDisk && sys}
            <span class="v">{rate((sys.disk_read_bps ?? 0) + (sys.disk_write_bps ?? 0))}</span>
            <span class="sub">{t("monitoring.disk_detail", { r: rate(sys.disk_read_bps ?? 0), w: rate(sys.disk_write_bps ?? 0) })}</span>
          {/if}
        </div>
        {#if hasDisk}
          <LineChart times={buf.times} series={chart.disk} {from} {to} {gapMs} format={rate} title={t("monitoring.disk")} {rangeLabel} />
        {:else}
          <p class="na"><Icon name="info" size={18} />{t("monitoring.no_disk")}</p>
        {/if}
      </section>

      <section class="panel card">
        <div class="card-h">
          <h2>{t("monitoring.net")}</h2>
          {#if hasNet && sys}
            <span class="v">{rate((sys.net_rx_bps ?? 0) + (sys.net_tx_bps ?? 0))}</span>
            <span class="sub">{t("monitoring.net_detail", { rx: rate(sys.net_rx_bps ?? 0), tx: rate(sys.net_tx_bps ?? 0) })}</span>
          {/if}
        </div>
        {#if hasNet}
          <LineChart times={buf.times} series={chart.net} {from} {to} {gapMs} format={rate} title={t("monitoring.net")} {rangeLabel} />
        {:else}
          <p class="na"><Icon name="info" size={18} />{t("monitoring.no_net")}</p>
        {/if}
      </section>

      <section class="panel card">
        <div class="card-h">
          <h2>{t("monitoring.temp")}</h2>
          {#if hasTemp && cpuTemp}
            <span class="v">{deg(cpuTemp.celsius)}</span>
          {/if}
        </div>
        {#if hasTemp}
          <LineChart times={buf.times} series={chart.temp} {from} {to} {gapMs} format={deg} title={t("monitoring.temp")} {rangeLabel} />
        {:else}
          <div class="na">
            <Icon name="info" size={18} />
            <div>
              <p>{t("monitoring.no_temp")}</p>
              {#if otherSensors.length}
                <p class="sensors">
                  {t("monitoring.other_sensors", { list: otherSensors.map((s) => `${s.label} ${deg(s.celsius)}`).join(", ") })}
                </p>
              {/if}
            </div>
          </div>
        {/if}
      </section>
    </div>

    <section class="panel procs">
      <div class="panel-h"><h2>{t("monitoring.by_proc")}</h2></div>
      <table>
        <thead>
          <tr>
            <th scope="col">{t("monitoring.col_proc")}</th>
            <th scope="col" class="num">{t("monitoring.col_cpu")}</th>
            <th scope="col" class="num">{t("monitoring.col_ram")}</th>
            <th scope="col" class="num">{t("monitoring.col_disk")}</th>
            <th scope="col" class="num">{t("monitoring.col_net")}</th>
          </tr>
        </thead>
        <tbody>
          {#each procs as p (p.pid)}
            <tr class:dead={!p.alive}>
              <th scope="row">
                <span class="pname selectable">{p.label}</span>
                <span class="tag" class:server={p.kind === "server"}>{t(`monitoring.kind.${p.kind}`)}</span>
                {#if !p.alive}<span class="tag">{t("monitoring.exited")}</span>{/if}
              </th>
              <td class="num">{pct(p.cpu_percent)}{@render bar(p.cpu_percent)}</td>
              <td class="num">{gb(p.mem_bytes)}{@render bar(memShare(p.mem_bytes))}</td>
              <td class="num">{rate(p.disk_read_bps + p.disk_write_bps)}</td>
              <td class="num">
                {#if procNet && p.net_rx_bps !== null}
                  {rate(p.net_rx_bps + (p.net_tx_bps ?? 0))}
                {:else}
                  <span class="dash" title={t("monitoring.net_na_short")}>—<span class="sr-only">{t("monitoring.net_na_short")}</span></span>
                {/if}
              </td>
            </tr>
          {/each}
          {#if snap}
            <tr class="other">
              <th scope="row"><span class="pname">{t("monitoring.other")}</span></th>
              <td class="num">{pct(snap.groups.other.cpu_percent)}{@render bar(snap.groups.other.cpu_percent)}</td>
              <td class="num">{gb(snap.groups.other.mem_bytes)}{@render bar(memShare(snap.groups.other.mem_bytes))}</td>
              <td class="num">{rate(snap.groups.other.disk_read_bps + snap.groups.other.disk_write_bps)}</td>
              <td class="num"><span class="dash" title={t("monitoring.net_na_short")}>—</span></td>
            </tr>
          {/if}
        </tbody>
      </table>
      {#if !hasServers || !procNet}
        <div class="procs-foot">
          {#if !hasServers}<p>{t("monitoring.no_servers")}</p>{/if}
          {#if !procNet}<p>{t("monitoring.net_na")}</p>{/if}
        </div>
      {/if}
    </section>
  {/if}

  {#if phase === "installed" || phase === "incompatible"}
    <footer class="panel foot">
      <div class="foot-row">
        <div class="foot-meta">
          {#if phase === "installed"}<p>{t("monitoring.sample_note")}</p>{/if}
          <p class="meta">
            {status?.protocol
              ? t("monitoring.module_protocol", { v: status?.installed?.version ?? "", p: status.protocol })
              : t("monitoring.module_version", { v: status?.installed?.version ?? "" })}
          </p>
        </div>
        {#if phase === "installed"}
          <div class="foot-actions">
            {#if installing && progress}
              {@render progressBlock()}
            {:else if updateInfo?.update_available && updateInfo.latest}
              <button class="btn primary" onclick={() => install(false)}>
                <Icon name="download" size={16} />{t("monitoring.update_to", { v: updateInfo.latest.version })}
              </button>
            {:else if updateInfo?.latest}
              <span class="ok" role="status"><Icon name="check" size={16} />{t("monitoring.up_to_date")}</span>
            {:else}
              <button class="btn" disabled={checking} onclick={checkUpdate}>
                <Icon name="refresh" size={16} />{checking ? t("monitoring.checking_updates") : t("monitoring.check_updates")}
              </button>
            {/if}
          </div>
        {/if}
      </div>

      {#if phase === "installed" && status?.config}
        <div class="foot-toggle">
          <Toggle
            checked={status.config.background_history ?? false}
            label={t("monitoring.bg_history")}
            hint={t("monitoring.bg_history_hint")}
            onchange={setBackground}
          />
        </div>
      {/if}

      <div class="remove">
        {#if confirmRemove}
          <div class="confirm" role="group" aria-labelledby="mon-remove-title">
            <h3 id="mon-remove-title">{t("monitoring.remove_title")}</h3>
            <p>{t("monitoring.remove_text")}</p>
            <label class="check">
              <input type="checkbox" bind:checked={removeHistory} />
              <span>{t("monitoring.remove_history")}</span>
            </label>
            <div class="confirm-actions">
              <button class="btn danger-fill" onclick={uninstall}><Icon name="trash" size={16} />{t("monitoring.remove_confirm")}</button>
              <button class="btn" onclick={() => ((confirmRemove = false), (removeHistory = false))}>{t("common.cancel")}</button>
            </div>
          </div>
        {:else}
          <button class="btn danger" disabled={installing} onclick={() => (confirmRemove = true)}>
            <Icon name="trash" size={16} />{t("monitoring.remove")}
          </button>
        {/if}
      </div>
    </footer>
  {/if}
</section>

<style>
  .screen {
    padding: var(--s-8) var(--s-12);
    display: grid;
    gap: var(--s-4);
    max-width: var(--content-max);
  }

  .page-head {
    display: flex;
    align-items: flex-end;
    gap: var(--s-4);
    flex-wrap: wrap;
    margin-bottom: var(--s-2);
  }

  .page-head .t {
    flex: 1 1 320px;
  }

  h1 {
    font-family: var(--f-display);
    font-size: var(--fs-2xl);
    font-weight: 700;
  }

  h2 {
    font-size: var(--fs-lg);
  }

  .lede {
    color: var(--c-text-2);
    margin-top: var(--s-2);
    max-width: 70ch;
  }

  .meta {
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  .panel {
    border-radius: var(--r-panel);
    border: 1px solid var(--c-line);
    background: var(--c-surface);
  }

  /* Segmented range control */
  .seg {
    display: inline-flex;
    padding: 3px;
    gap: 2px;
    border-radius: var(--r-control);
    background: var(--c-surface-2);
    border: 1px solid var(--c-line);
  }

  .seg button {
    height: 28px;
    padding: 0 var(--s-3);
    border: 0;
    border-radius: 6px;
    background: none;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
    font-weight: 500;
    white-space: nowrap;
  }

  .seg button:hover {
    color: var(--c-text);
  }

  .seg button[aria-pressed="true"] {
    background: var(--c-surface-3);
    color: var(--c-text);
    box-shadow: 0 1px 0 rgba(255, 255, 255, 0.05) inset;
  }

  /* Notices */
  .notice {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
    padding: var(--s-3) var(--s-4);
    border-radius: var(--r-control);
    font-size: var(--fs-sm);
  }

  .notice :global(svg) {
    flex: none;
    margin-top: 1px;
  }

  .notice.fail {
    background: var(--c-fail-wash);
    color: #ffb3a9;
  }

  .notice.warn {
    background: var(--c-busy-wash);
    color: #f3cf8e;
  }

  .banner {
    padding: var(--s-4) var(--s-5);
    align-items: center;
    flex-wrap: wrap;
  }

  .banner-body {
    flex: 1 1 360px;
    display: grid;
    gap: var(--s-1);
  }

  .banner h2 {
    color: var(--c-text);
  }

  .banner p {
    color: color-mix(in srgb, #f3cf8e 80%, var(--c-text));
  }

  /* Empty state */
  .empty {
    display: grid;
    justify-items: center;
    gap: var(--s-3);
    text-align: center;
    padding: var(--s-10) var(--s-6);
    color: var(--c-text-2);
  }

  .empty-icon {
    display: grid;
    place-items: center;
    width: 64px;
    height: 64px;
    border-radius: var(--r-tile);
    background: var(--c-accent-wash);
    color: var(--c-accent);
    margin-bottom: var(--s-2);
  }

  .empty h2 {
    color: var(--c-text);
    font-size: var(--fs-xl);
  }

  .empty p {
    max-width: 56ch;
  }

  .empty .btn {
    margin-top: var(--s-2);
  }

  .install-progress {
    display: grid;
    gap: var(--s-2);
    width: min(360px, 100%);
    margin-top: var(--s-2);
  }

  .foot-actions .install-progress {
    margin-top: 0;
    width: 280px;
  }

  .progress {
    height: 6px;
    border-radius: 3px;
    background: var(--c-surface-3);
    overflow: hidden;
  }

  .progress > div {
    height: 100%;
    background: var(--c-accent);
    transition: width var(--t-slow) var(--ease);
  }

  .progress.indeterminate > div {
    opacity: 0.6;
  }

  /* Legend */
  .series-key {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-4);
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-sm);
    color: var(--c-text-2);
  }

  .series-key i,
  .sub i {
    display: inline-block;
    width: 14px;
    height: 3px;
    border-radius: 2px;
    vertical-align: 3px;
    margin-right: 6px;
  }

  /* Cards */
  .mon-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--s-4);
  }

  @media (max-width: 900px) {
    .mon-grid {
      grid-template-columns: 1fr;
    }
  }

  .card {
    padding: var(--s-4) var(--s-5) var(--s-5);
    display: grid;
    gap: var(--s-5);
    grid-template-rows: auto 1fr;
    align-content: start;
  }

  .card-h {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: var(--s-3);
    row-gap: 0;
    min-height: 50px;
  }

  .card-h h2 {
    flex: 1 1 auto;
    font-size: var(--fs-md);
    font-weight: 600;
    color: var(--c-text-2);
  }

  .card-h .v {
    font-size: 20px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .card-h .sub {
    flex-basis: 100%;
    text-align: right;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
    font-variant-numeric: tabular-nums;
  }

  .na {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
    min-height: 140px;
    padding: var(--s-4);
    border-radius: var(--r-control);
    border: 1px dashed var(--c-line-strong);
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .na :global(svg) {
    flex: none;
    color: var(--c-text-3);
    margin-top: 1px;
  }

  .na .sensors {
    margin-top: var(--s-2);
    color: var(--c-text-3);
  }

  /* Process table */
  .panel-h {
    padding: var(--s-4) var(--s-5);
    border-bottom: 1px solid var(--c-line);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-sm);
    font-variant-numeric: tabular-nums;
  }

  thead th {
    font-weight: 500;
    color: var(--c-text-3);
    text-align: left;
    padding: var(--s-3) var(--s-5) var(--s-2);
  }

  tbody th,
  tbody td {
    padding: var(--s-3) var(--s-5);
    border-top: 1px solid var(--c-line);
    vertical-align: middle;
  }

  tbody th {
    text-align: left;
    font-weight: 500;
    width: 34%;
  }

  .num {
    text-align: right;
    white-space: nowrap;
  }

  thead th.num {
    text-align: right;
  }

  td.num {
    width: 16.5%;
  }

  .pname {
    margin-right: var(--s-2);
  }

  .tag {
    display: inline-block;
    padding: 1px var(--s-2);
    border-radius: var(--r-chip);
    background: var(--c-surface-2);
    color: var(--c-text-2);
    font-size: var(--fs-xs);
    font-weight: 500;
    white-space: nowrap;
  }

  .tag.server {
    background: var(--c-accent-wash);
    color: var(--c-accent-strong);
  }

  tr.dead {
    color: var(--c-text-3);
  }

  tr.other th {
    color: var(--c-text-2);
    font-weight: 400;
  }

  .bar {
    display: block;
    height: 6px;
    margin-top: 6px;
    border-radius: 3px;
    background: var(--c-surface-3);
    overflow: hidden;
  }

  .bar > span {
    display: block;
    height: 100%;
    background: var(--c-accent);
  }

  tr.other .bar > span {
    background: var(--c-ink-2);
  }

  .dash {
    color: var(--c-text-3);
    cursor: help;
  }

  .procs-foot {
    display: grid;
    gap: var(--s-1);
    padding: var(--s-3) var(--s-5) var(--s-4);
    border-top: 1px solid var(--c-line);
    color: var(--c-text-3);
    font-size: var(--fs-sm);
  }

  /* Footer */
  .foot {
    padding: var(--s-4) var(--s-5);
    display: grid;
    gap: var(--s-3);
  }

  .foot-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-4);
  }

  .foot-meta {
    display: grid;
    gap: 2px;
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .foot-actions {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }

  .ok {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--c-ok);
    font-size: var(--fs-sm);
  }

  .foot-toggle {
    border-top: 1px solid var(--c-line);
  }

  .remove {
    border-top: 1px solid var(--c-line);
    padding-top: var(--s-3);
  }

  .confirm {
    display: grid;
    gap: var(--s-2);
    padding: var(--s-4);
    border-radius: var(--r-control);
    border: 1px solid color-mix(in srgb, var(--c-danger) 45%, transparent);
    background: var(--c-fail-wash);
    max-width: 640px;
  }

  .confirm h3 {
    font-size: var(--fs-md);
  }

  .confirm p {
    color: var(--c-text-2);
    font-size: var(--fs-sm);
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--fs-sm);
    width: fit-content;
    min-height: var(--hit-min);
  }

  .check input {
    width: 16px;
    height: 16px;
    accent-color: var(--c-danger);
    margin: 0;
  }

  .confirm-actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-2);
  }

  .btn.danger-fill {
    background: var(--c-danger);
    border-color: transparent;
    color: var(--c-ink-inverse);
  }

  .btn.danger-fill:hover {
    background: color-mix(in srgb, var(--c-danger) 88%, white);
  }
</style>

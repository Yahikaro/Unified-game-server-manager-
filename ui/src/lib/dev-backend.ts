// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.

import type {
  Bootstrap,
  Capability,
  ConfigField,
  HistoryQuery,
  HistoryResult,
  HostEvent,
  MonitorInstallProgress,
  ModuleConfig,
  MonitorStatus,
  ProcessMetrics,
  ServerStatus,
  ServerView,
  Settings,
  Snapshot,
  UpdateInfo,
} from "./types";

let settings: Settings = {
  schema_version: 1,
  language: "ru",
  appearance: { theme: "dark", reduce_motion: false, transparency: true },
  behavior: {
    start_with_windows: false,
    start_minimized: false,
    close_to_tray: true,
    notifications: true,
    on_exit_with_running_servers: "ask",
    confirm_destructive: true,
  },
  storage: { servers_dir: null, backups_dir: null, logs_dir: null, temp_dir: null },
  maintenance: { log_retention_per_topic: 2, log_max_size_mb: 10, check_updates: "notify", cache_max_gb: 5 },
};

const paths = {
  config_dir: "C:\\Users\\you\\AppData\\Roaming\\UGSM",
  runtimes_dir: "C:\\Users\\you\\AppData\\Local\\UGSM\\runtimes",
  modules_dir: "C:\\Users\\you\\AppData\\Local\\UGSM\\modules",
  logs_dir: "C:\\Users\\you\\AppData\\Local\\UGSM\\logs",
  temp_dir: "C:\\Users\\you\\AppData\\Local\\UGSM\\cache",
  servers_dir: "C:\\Users\\you\\Documents\\UGSM Servers",
  backups_dir: "C:\\Users\\you\\Documents\\UGSM Backups",
};

const params = new URLSearchParams(typeof location !== "undefined" ? location.search : "");

export async function devBackend(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  switch (cmd) {
    case "get_bootstrap": {
      const lang = params.get("lang");
      if (lang === "en" || lang === "ru") settings.language = lang;
      const b: Bootstrap = {
        version: "0.1.0-dev",
        settings,
        paths,
        settings_recovered: false,
        games: params.has("empty")
          ? []
          : [
              {
                id: "minecraft-java",
                title_key: "games.minecraft-java.title",
                artwork: "minecraft-java",
                accent_hex: "#6cbf5a",
                limitations: [],
                capabilities: ["LIFECYCLE", "INSTALL", "CONFIG", "CONSOLE_INPUT", "LOG_PARSING", "SAFE_SAVE", "VERSIONS"],
                server_count: servers.filter((s) => s.game_id === "minecraft-java").length,
              },
              {
                id: "test-game",
                title_key: "games.test-game.title",
                artwork: "test-game",
                accent_hex: "#6c8cff",
                limitations: [{ key: "games.test-game.limitations.fake" }],
                capabilities: ["LIFECYCLE", "CONFIG", "CONSOLE_INPUT", "LOG_PARSING", "SAFE_SAVE"],
                server_count: 0,
              },
            ],
      };
      return b;
    }
    case "update_settings":
      settings = args!.settings as Settings;
      return { settings, paths, restart_required: false };
    case "list_log_files":
      return [
        { name: "app.1.log", topic: "app", size: 18_230, active: false },
        { name: "app.log", topic: "app", size: 4_096, active: true },
        { name: "lifecycle.log", topic: "lifecycle", size: 912, active: true },
      ];
    case "cleanup_logs":
      return { removed_files: 1, skipped_files: 0, freed_bytes: 18_230 };
    case "open_folder":
    case "quit_app":
    case "cancel_install":
      return undefined;
    case "list_servers":
      return servers.map((s) => ({ ...s }));
    case "game_versions": {
      const variant = (args?.variant as string | null) ?? "vanilla";
      return {
        variants: ["vanilla", "paper", "fabric"].map((id) => ({
          id,
          label_key: `games.minecraft-java.variant.${id}`,
          hint_key: `games.minecraft-java.variant.${id}_hint`,
        })),
        versions: (variant === "paper" ? ["1.21.10", "1.21.8", "1.21.4"] : ["1.21.11", "25w45a", "1.21.10", "1.21.4"]).map((id) => ({
          id,
          stable: !id.includes("w"),
        })),
      };
    }
    case "install_preview":
      return {
        root: "C:\\Users\\you\\Documents\\UGSM Servers\\" + ((args!.request as { name: string }).name || "server"),
        steps: 3,
        download_bytes: 57_000_000,
        disk_bytes: 1_073_741_824,
        agreements: [{ label_key: "games.minecraft-java.eula", url: "https://aka.ms/MinecraftEULA" }],
        free_disk_bytes: 182_000_000_000,
        fields: mcFields,
      };
    case "create_server": {
      const req = args!.request as { name: string; game_id: string; version: string; variant: string };
      const id = `dev${Date.now()}`;
      servers.push({ id, game_id: req.game_id, name: req.name, root: "C:\\srv\\" + req.name, version: req.version, variant: req.variant, status: "stopped", pid: null, installing: true, problem: null });
      simulateInstall(id);
      return id;
    }
    case "start_server":
      simulateRun(args!.serverId as string);
      return undefined;
    case "stop_server":
      simulateStop(args!.serverId as string);
      return undefined;
    case "kill_server":
      setStatus(args!.serverId as string, "stopped");
      return undefined;
    case "send_console":
      emitServer(args!.serverId as string, { ev: "output", stream: "stdout", line: `[12:00:00] [Server thread/INFO]: > ${args!.line}` });
      return undefined;
    case "console_backlog":
      return servers.find((x) => x.id === args!.serverId)?.status === "running"
        ? [
            "[11:58:40] [Server thread/INFO]: Starting minecraft server version 1.21.10",
            "[11:58:44] [Server thread/INFO]: Done (3.912s)! For help, type \"help\"",
            "[11:59:02] [Server thread/INFO]: Steve joined the game",
            "[11:59:30] [Server thread/WARN]: Can't keep up! Is the server overloaded? Running 2041ms or 40 ticks behind",
            "[12:00:00] [Server thread/INFO]: Alex joined the game",
          ]
        : [];
    case "config_advice": {
      // Pretend this is a 16 GB, 4-core machine; mirrors the Rust rules loosely.
      const v = args!.values as Record<string, number>;
      const players = v.max_players ?? 20;
      const need = Math.ceil((Math.max(4096, 1024 + 150 * players) + (args!.variant === "fabric" ? 1024 : 0)) / 512) * 512;
      const target = Math.min(need, 12288);
      const mem = v.memory_mb ?? 2048;
      if (mem > 12288) return [{ field: "memory_mb", current: mem, suggested: 12288, reason_key: "advisor.memory_too_much", args: { total: 16384, reserve: 2048 } }];
      if (mem + 512 <= target)
        return [{ field: "memory_mb", current: mem, suggested: target, reason_key: "advisor.memory_too_little", args: { players, total: 16384 } }];
      return [];
    }
    case "console_commands":
      return [
        { command: "list", label_key: "console.minecraft.list" },
        { command: "save-all", label_key: "console.minecraft.save_all" },
        { command: "whitelist list", label_key: "console.minecraft.whitelist" },
      ];
    case "server_config":
      return { fields: mcFields, values: { ...mcValues } };
    case "save_server_config":
      Object.assign(mcValues, args!.values as object);
      return undefined;
    case "monitor_status":
      return monStatus();
    case "monitor_check_update":
      return monCheckUpdate();
    case "monitor_install":
      return monInstall();
    case "monitor_uninstall":
      stopLive();
      mon.installed = null;
      mon.incompatible = false;
      return monStatus();
    case "monitor_start_live":
      return startLive(args!.intervalMs as number);
    case "monitor_stop_live":
      stopLive();
      return null;
    case "monitor_history":
      return history(args!.query as HistoryQuery);
    case "monitor_configure":
      mon.config = { ...mon.config, ...(args!.config as ModuleConfig) };
      return mon.config;
    default:
      throw { code: "unknown_command", message: cmd };
  }
}

// ---- simulated servers -------------------------------------------------

const servers: ServerView[] = params.has("servers")
  ? [
      { id: "dev1", game_id: "minecraft-java", name: "Survival with friends", root: "C:\\srv\\a", version: "1.21.10", variant: "paper", status: "running", pid: 4242, installing: false, problem: null },
      { id: "dev2", game_id: "minecraft-java", name: "Creative test", root: "C:\\srv\\b", version: "1.21.4", variant: "fabric", status: "stopped", pid: null, installing: false, problem: null },
    ]
  : [];

const mcFields: ConfigField[] = [
  { id: "memory_mb", label_key: "config.memory_mb", kind: { type: "integer", min: 512, max: 65536, unit: "MB" }, level: "basic", default: 2048, needs_restart: true },
  { id: "motd", label_key: "config.minecraft.motd", kind: { type: "text", max_len: 59, secret: false }, level: "basic", default: "A Minecraft Server", needs_restart: true },
  { id: "max_players", label_key: "config.minecraft.max_players", kind: { type: "integer", min: 1, max: 1000, unit: null }, level: "basic", default: 20, needs_restart: true },
  { id: "port", label_key: "config.minecraft.port", kind: { type: "port" }, level: "basic", default: 25565, needs_restart: true },
  { id: "difficulty", label_key: "config.minecraft.difficulty", kind: { type: "choice", options: ["peaceful", "easy", "normal", "hard"] }, level: "basic", default: "easy", needs_restart: true },
  { id: "pvp", label_key: "config.minecraft.pvp", kind: { type: "bool" }, level: "basic", default: true, needs_restart: true },
  { id: "online_mode", label_key: "config.minecraft.online_mode", kind: { type: "bool" }, level: "basic", default: true, needs_restart: true },
  { id: "rcon_password", label_key: "config.minecraft.rcon_password", kind: { type: "text", max_len: 64, secret: true }, level: "advanced", default: "", needs_restart: true },
];
const mcValues: Record<string, unknown> = Object.fromEntries(mcFields.map((f) => [f.id, f.default]));

type Handler = (p: unknown) => void;
const handlers = new Map<string, Set<Handler>>();

export function devListen(event: string, h: Handler): () => void {
  if (!handlers.has(event)) handlers.set(event, new Set());
  handlers.get(event)!.add(h);
  return () => handlers.get(event)!.delete(h);
}

function emit(event: string, payload: unknown) {
  handlers.get(event)?.forEach((h) => h(payload));
}

function emitServer(server_id: string, event: HostEvent) {
  emit("server-event", { server_id, event });
}

function setStatus(id: string, status: ServerStatus) {
  const s = servers.find((x) => x.id === id);
  if (s) s.status = status;
  emitServer(id, { ev: "status", status });
}

function simulateInstall(id: string) {
  const steps = ["install.step.java", "install.step.download", "install.step.write"];
  let i = 0;
  const tick = () => {
    if (i < steps.length) {
      emit("install-event", { server_id: id, progress: { step: i + 1, steps: steps.length, label_key: steps[i], detail: "", fraction: 0.6 }, finished: null });
      i++;
      setTimeout(tick, 600);
    } else {
      const s = servers.find((x) => x.id === id);
      if (s) s.installing = false;
      emit("install-event", { server_id: id, progress: null, finished: { ok: true, code: null, message: null } });
    }
  };
  setTimeout(tick, 300);
}

function simulateRun(id: string) {
  setStatus(id, "starting");
  const lines = [
    "[12:00:01] [ServerMain/INFO]: Environment: Environment[sessionHost=https://sessionserver.mojang.com]",
    "[12:00:02] [Server thread/INFO]: Starting minecraft server version 1.21.10",
    "[12:00:02] [Server thread/INFO]: Preparing level \"world\"",
    "[12:00:05] [Server thread/INFO]: Done (3.912s)! For help, type \"help\"",
  ];
  lines.forEach((line, n) => setTimeout(() => emitServer(id, { ev: "output", stream: "stdout", line }), 200 * (n + 1)));
  setTimeout(() => setStatus(id, "running"), 1000);
}

function simulateStop(id: string) {
  setStatus(id, "stopping");
  setTimeout(() => {
    emitServer(id, { ev: "output", stream: "stdout", line: "[12:10:00] [Server thread/INFO]: Saving worlds" });
    setStatus(id, "stopped");
    emitServer(id, { ev: "exited", code: 0, expected: true });
  }, 800);
}

// ---------- Monitoring add-on simulation (dev only) ----------
// URL params: mon=none|installed|incompatible|norelease, temp=1 (expose a CPU
// sensor), noservers=1, drop=<sec> (simulate the module going away).

// Same event bus as the server simulation above.
export const devEvents = { on: devListen, emit };

const monMode = params.get("mon") ?? "installed";
const DEV_MODULE = "0.1.0";
const GIB = 1024 ** 3;

const mon: { installed: MonitorStatus["installed"]; incompatible: boolean; running: boolean; config: ModuleConfig } = {
  installed:
    monMode === "installed" || monMode === "incompatible"
      ? { version: monMode === "incompatible" ? "0.0.9" : DEV_MODULE, path: `${paths.modules_dir}\\monitor\\${DEV_MODULE}\\ugsm-monitor.exe` }
      : null,
  incompatible: monMode === "incompatible",
  running: false,
  config: { background_history: false, history_max_mb: 64 },
};

function capabilities(): Capability[] {
  const c: Capability[] = ["system", "process", "history", "disk_io", "network", "game_clients"];
  if (params.get("temp") === "1") c.push("temperature");
  return c;
}

function monStatus(): MonitorStatus {
  const live = mon.running && !!mon.installed && !mon.incompatible;
  return {
    installed: mon.installed,
    running: live,
    protocol: live ? "1.0" : null,
    capabilities: live ? capabilities() : [],
    incompatible: mon.incompatible,
    config: live ? mon.config : null,
  };
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function monCheckUpdate(): Promise<UpdateInfo> {
  await sleep(600);
  if (monMode === "norelease") throw { code: "monitor_no_release", message: "no monitor-v* release" };
  const latest = { version: DEV_MODULE, size_bytes: 2_516_582, published_at: "2026-12-01T10:00:00Z", release_url: "https://example.invalid/dev" };
  return { latest, update_available: !mon.installed || mon.incompatible };
}

async function monInstall(): Promise<MonitorStatus> {
  if (monMode === "norelease") throw { code: "monitor_no_release", message: "no monitor-v* release" };
  if (mon.running) throw { code: "monitor_busy", message: "live view is running" };
  const total = 2_516_582;
  const emit = (p: MonitorInstallProgress) => devEvents.emit("monitor://install-progress", p);
  for (let done = 0; done < total; done += 96_000) {
    emit({ stage: "download", done_bytes: done, total_bytes: total });
    await sleep(120);
  }
  emit({ stage: "download", done_bytes: total, total_bytes: total });
  for (const stage of ["verify", "extract", "handshake"] as const) {
    emit({ stage, done_bytes: total, total_bytes: total });
    await sleep(500);
  }
  mon.installed = { version: DEV_MODULE, path: `${paths.modules_dir}\\monitor\\${DEV_MODULE}\\ugsm-monitor.exe` };
  mon.incompatible = false;
  return monStatus();
}

// Smooth, deterministic load curves so history and live samples agree.
function wave(t: number, base: number, amp: number, seed: number): number {
  const s = t / 1000;
  return base + amp * (0.6 * Math.sin(s / 97 + seed) + 0.3 * Math.sin(s / 13 + seed * 2) + 0.1 * Math.sin(s / 3.1 + seed * 3));
}

function sample(t: number) {
  const srvCpu = Math.max(1, wave(t, 14, 7, 4));
  const sysCpu = Math.min(98, srvCpu + Math.max(4, wave(t, 22, 12, 1)));
  const srvMem = 9.1 * GIB + wave(t, 0, 0.4 * GIB, 5);
  const sysMem = srvMem + 9.1 * GIB + wave(t, 0, 0.6 * GIB, 2);
  const diskR = Math.max(0, wave(t, 1.2e6, 1.1e6, 3));
  const diskW = Math.max(0, wave(t, 5e6, 5e6, 6));
  const rx = Math.max(0, wave(t, 1.5e6, 0.9e6, 7));
  const tx = Math.max(0, wave(t, 0.4e6, 0.3e6, 8));
  const temp = wave(t, 58, 8, 9);
  return { srvCpu, sysCpu, srvMem, sysMem, diskR, diskW, rx, tx, temp };
}

function seriesValue(name: string, t: number): number | null {
  // The module was not running for a while in the last day: leave a gap.
  if ((Date.now() - t) / 3_600_000 > 5 && (Date.now() - t) / 3_600_000 < 7) return null;
  const v = sample(t);
  const map: Record<string, number> = {
    "system.cpu": v.sysCpu,
    "servers.cpu": v.srvCpu,
    "system.mem": v.sysMem,
    "servers.mem": v.srvMem,
    "system.disk_read": v.diskR,
    "system.disk_write": v.diskW,
    "servers.disk_read": v.diskR * 0.2,
    "servers.disk_write": v.diskW * 0.4,
    "system.net_rx": v.rx,
    "system.net_tx": v.tx,
  };
  if (name === "system.temp_cpu") return params.get("temp") === "1" ? v.temp : null;
  if (name.startsWith("servers.") && params.get("noservers") === "1") return 0;
  return map[name] ?? null;
}

async function history(q: HistoryQuery): Promise<HistoryResult> {
  await sleep(150);
  const age = Date.now() - q.from_ms;
  const resolution = age <= 3_600_000 ? 1_000 : age <= 6 * 3_600_000 ? 10_000 : 60_000;
  const step = Math.max(resolution, q.step_ms ?? resolution);
  const start = Math.floor(q.from_ms / step) * step;
  const n = Math.max(0, Math.ceil((q.to_ms - start) / step));
  return {
    start_ms: start,
    step_ms: step,
    series: q.series.map((name) => ({ name, values: Array.from({ length: n }, (_, i) => seriesValue(name, start + i * step + step / 2)) })),
  };
}

let liveTimer: ReturnType<typeof setInterval> | null = null;
let dropTimer: ReturnType<typeof setTimeout> | null = null;

function snapshot(t: number): Snapshot {
  const v = sample(t);
  const servers: ProcessMetrics[] =
    params.get("noservers") === "1"
      ? []
      : [
          proc(4312, "server", "Survival with friends", "minecraft-java", v.srvCpu * 0.4, v.srvMem * 0.45, v.diskR * 0.1, v.diskW * 0.3),
          proc(5120, "server", "Kentucky", "project-zomboid", v.srvCpu * 0.6, v.srvMem * 0.55, v.diskR * 0.1, v.diskW * 0.1),
        ];
  const clients = [proc(9120, "client", "Minecraft (javaw.exe)", "minecraft-java", 11 + v.temp / 20, 3.1 * GIB, 4096, 0)];
  const sum = (ps: ProcessMetrics[]) => ({
    cpu_percent: ps.reduce((a, p) => a + p.cpu_percent, 0),
    mem_bytes: ps.reduce((a, p) => a + p.mem_bytes, 0),
    disk_read_bps: ps.reduce((a, p) => a + p.disk_read_bps, 0),
    disk_write_bps: ps.reduce((a, p) => a + p.disk_write_bps, 0),
  });
  const s = sum(servers);
  const c = sum(clients);
  const sysCpu = Math.min(100, Math.max(v.sysCpu, s.cpu_percent + c.cpu_percent + 3));
  const sysMem = Math.max(v.sysMem, s.mem_bytes + c.mem_bytes + 4 * GIB);
  const caps = capabilities();
  return {
    ts_ms: t,
    system: {
      cpu_percent: sysCpu,
      cpu_logical_cores: 16,
      mem_used_bytes: Math.round(sysMem),
      mem_total_bytes: 32 * GIB,
      disk_read_bps: Math.round(v.diskR),
      disk_write_bps: Math.round(v.diskW),
      net_rx_bps: Math.round(v.rx),
      net_tx_bps: Math.round(v.tx),
      temperatures: caps.includes("temperature")
        ? [
            { label: "CPU Package", kind: "cpu", celsius: v.temp },
            { label: "GPU 0", kind: "gpu", celsius: v.temp + 3 },
          ]
        : [],
    },
    processes: [...servers, ...clients],
    groups: {
      servers: s,
      clients: c,
      other: {
        cpu_percent: Math.max(0, sysCpu - s.cpu_percent - c.cpu_percent),
        mem_bytes: Math.max(0, Math.round(sysMem - s.mem_bytes - c.mem_bytes)),
        disk_read_bps: Math.max(0, Math.round(v.diskR - s.disk_read_bps - c.disk_read_bps)),
        disk_write_bps: Math.max(0, Math.round(v.diskW - s.disk_write_bps - c.disk_write_bps)),
      },
    },
  };
}

function proc(pid: number, kind: ProcessMetrics["kind"], label: string, game: string, cpu: number, mem: number, r: number, w: number): ProcessMetrics {
  return {
    pid,
    kind,
    label,
    game,
    server_id: kind === "server" ? `srv-${pid}` : undefined,
    alive: true,
    cpu_percent: cpu,
    mem_bytes: Math.round(mem),
    disk_read_bps: Math.round(r),
    disk_write_bps: Math.round(w),
    net_rx_bps: null,
    net_tx_bps: null,
  };
}

async function startLive(intervalMs: number): Promise<MonitorStatus> {
  if (!mon.installed) throw { code: "monitor_not_installed", message: "" };
  if (mon.incompatible) throw { code: "monitor_incompatible", message: "module speaks protocol 0.9" };
  await sleep(250);
  stopLive();
  mon.running = true;
  const tick = () => devEvents.emit("monitor://metrics", snapshot(Date.now()));
  tick();
  liveTimer = setInterval(tick, Math.max(1000, intervalMs));
  const drop = Number(params.get("drop"));
  if (drop > 0) {
    dropTimer = setTimeout(() => {
      stopLive();
      devEvents.emit("monitor://disconnected", { reason: "pipe closed (dev simulation)" });
    }, drop * 1000);
  }
  return monStatus();
}

function stopLive() {
  if (liveTimer) clearInterval(liveTimer);
  if (dropTimer) clearTimeout(dropTimer);
  liveTimer = dropTimer = null;
  mon.running = false;
}

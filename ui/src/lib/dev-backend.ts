// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.
//
// URL switches: `?empty` (no games, no servers), `?lang=en`,
// `?fail=<error code>` (create/verify/restore/apply fail with that code).

import type {
  AppliedFix,
  BackupTargetSpec,
  Bootstrap,
  CheckResult,
  CheckStatus,
  ConfigField,
  DiagReport,
  Finding,
  FixRecord,
  HostEvent,
  RestoreUndoInfo,
  ServerRef,
  ServerStatus,
  ServerView,
  Settings,
  Slot,
  SlotInfo,
  TargetStatus,
} from "./types";
import { devMods } from "./dev-mods";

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
    case "open_backup_folder":
      return undefined;
    default:
      if (cmd in maintenance) return maintenance[cmd](args ?? {});
      if (cmd.startsWith("mods_") || cmd.startsWith("collection")) return devMods(cmd, args ?? {}, params.has("empty"));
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

// ---------------------------------------------------------------------------
// Backups and diagnostics
// ---------------------------------------------------------------------------

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const fail = params.get("fail");
const err = (code: string, message = code) => ({ code, message });
const iso = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 60_000).toISOString();

const maintServers: ServerRef[] = params.has("empty")
  ? []
  : [
      {
        id: "srv-1",
        name: "Creative Island",
        game_id: "test-game",
        status: "stopped",
        root: "C:\\Users\\you\\Documents\\UGSM Servers\\creative-island",
      },
      {
        id: "srv-2",
        name: "Survival 2026",
        game_id: "test-game",
        status: "running",
        root: "C:\\Users\\you\\Documents\\UGSM Servers\\survival-2026",
      },
    ];

const targets: BackupTargetSpec[] = [
  {
    id: "world",
    title_key: "backups.target.world",
    include: ["world", "server.properties"],
    exclude: [],
    default_interval_minutes: 60,
    before_changes: false,
  },
  {
    id: "server",
    title_key: "backups.target.server",
    include: ["."],
    exclude: ["logs"],
    default_interval_minutes: null,
    before_changes: true,
  },
];

interface Store {
  primary: SlotInfo | null;
  intermediate: SlotInfo | null;
  interval: number | null;
  undo: RestoreUndoInfo | null;
}

function slot(s: Slot, minutesAgo: number, extra: Partial<SlotInfo> = {}): SlotInfo {
  return {
    slot: s,
    archive_bytes: 148_000_000,
    created_at: iso(minutesAgo),
    verified_at: iso(minutesAgo - 1),
    strategy: "offline",
    consistent: true,
    reason: { kind: "scheduled" },
    game_version: "1.4.2",
    file_count: 1_284,
    total_bytes: 412_000_000,
    ...extra,
  };
}

const stores = new Map<string, Store>([
  [
    "srv-1/world",
    {
      primary: slot("primary", 42),
      intermediate: slot("intermediate", 102, { archive_bytes: 146_200_000, verified_at: null }),
      interval: 60,
      undo: null,
    },
  ],
  [
    "srv-1/server",
    {
      primary: slot("primary", 60 * 26, {
        reason: { kind: "before_change", change: "mods" },
        archive_bytes: 1_610_000_000,
        total_bytes: 2_900_000_000,
        file_count: 9_412,
      }),
      intermediate: null,
      interval: null,
      undo: null,
    },
  ],
  [
    "srv-2/world",
    {
      primary: slot("primary", 18, {
        strategy: "stable_snapshot",
        consistent: false,
        game_version: "1.5.0",
        archive_bytes: 231_000_000,
      }),
      intermediate: slot("intermediate", 78, {
        strategy: "save_freeze",
        game_version: "1.5.0",
        reason: { kind: "manual" },
        archive_bytes: 229_400_000,
      }),
      interval: 60,
      undo: null,
    },
  ],
  ["srv-2/server", { primary: null, intermediate: null, interval: null, undo: null }],
]);

function server(id: unknown): ServerRef {
  const s = maintServers.find((x) => x.id === id);
  if (!s) throw err("server_not_found", String(id));
  return s;
}

function store(a: Record<string, unknown>): Store {
  server(a.serverId);
  const st = stores.get(`${a.serverId}/${a.targetId}`);
  if (!st) throw err("server_not_found", `${a.serverId}/${a.targetId}`);
  return st;
}

function nextDue(st: Store): string | null {
  if (st.interval === null) return null;
  if (!st.primary) return new Date().toISOString();
  return new Date(new Date(st.primary.created_at).getTime() + st.interval * 60_000).toISOString();
}

// --- diagnostics -----------------------------------------------------------

const appFindings: Finding[] = [
  {
    id: "disk_low:backups",
    check: "disk_space",
    code: "disk_low",
    severity: "warning",
    params: { path: "C:\\Users\\you\\Documents\\UGSM Backups", free_bytes: "734003200" },
    fix: null,
  },
];

function serverFindings(s: ServerRef): Finding[] {
  if (s.id === "srv-1") {
    return [
      {
        id: "readonly_files",
        check: "permissions",
        code: "readonly_files",
        severity: "warning",
        params: { count: "2", example: "server.properties" },
        fix: {
          kind: "clear_read_only",
          paths: [`${s.root}\\server.properties`, `${s.root}\\world\\level.dat`],
        },
      },
      {
        id: "port_busy:27000/tcp",
        check: "ports",
        code: "port_busy",
        severity: "error",
        params: { port: "27000", proto: "tcp", purpose: "diag.port_purpose.game" },
        fix: { kind: "edit_key_value", file: `${s.root}\\server.properties`, key: "port", from: "27000", to: "27001" },
      },
      {
        id: "java_mismatch",
        check: "java",
        code: "java_mismatch",
        severity: "error",
        params: { found: "8, 11", need: "17–21" },
        fix: null,
      },
      {
        id: "world_dir_missing",
        check: "files",
        code: "required_missing",
        severity: "error",
        params: { path: "world", kind: "directory" },
        fix: { kind: "create_directory", path: `${s.root}\\world` },
      },
      {
        id: "adapter:test_eula",
        check: "adapter",
        code: "test_eula_not_accepted",
        severity: "info",
        params: { file: "eula.txt" },
        fix: null,
      },
    ];
  }
  return [];
}

const fixedFindings = new Map<string, { scope: string; finding: Finding }>();
const fixHistory = new Map<string, FixRecord[]>();
const removed = new Set<string>();
let fixCounter = 0;

function scopeOf(serverId: unknown): string {
  return serverId == null ? "app" : String(serverId);
}

function buildReport(serverId: string | null): DiagReport {
  const s = serverId === null ? null : server(serverId);
  const scope = scopeOf(serverId);
  const all = [...appFindings, ...(s ? serverFindings(s) : [])].filter((f) => !removed.has(`${scope}:${f.id}`));
  const ids = s ? ["app_dirs", "disk_space", "ram", "instance", "files", "permissions", "ports", "java", "adapter"] : ["app_dirs", "disk_space"];
  const checks: CheckResult[] = ids.map((id) => {
    if (id === "ports" && s && s.status !== "stopped") return { id, status: "skipped" };
    const sev = all.filter((f) => f.check === id).map((f) => f.severity);
    const status: CheckStatus = sev.includes("error") ? "error" : sev.includes("warning") ? "warning" : "ok";
    return { id, status };
  });
  return { ran_at: new Date().toISOString(), server_id: serverId, checks, findings: all };
}

const maintenance: Record<string, (a: Record<string, unknown>) => unknown> = {
  maintenance_servers: () => maintServers.map((s) => ({ ...s })),

  list_backups: async (a) => {
    server(a.serverId);
    await sleep(120);
    return targets.map((target): TargetStatus => {
      const st = store({ serverId: a.serverId, targetId: target.id });
      return {
        target,
        primary: st.primary,
        intermediate: st.intermediate,
        interval_minutes: st.interval,
        next_due: nextDue(st),
        restore_undo: st.undo,
      };
    });
  },

  create_backup: async (a) => {
    const st = store(a);
    const s = server(a.serverId);
    await sleep(1200);
    if (fail) throw err(fail);
    const base = st.primary ?? slot("primary", 0);
    const created = slot("primary", 0, {
      archive_bytes: base.archive_bytes + 1_300_000,
      total_bytes: base.total_bytes + 3_000_000,
      file_count: base.file_count + 3,
      game_version: base.game_version,
      strategy: s.status === "running" ? "save_freeze" : "offline",
      reason: { kind: "manual" },
      verified_at: new Date().toISOString(),
    });
    st.intermediate = st.primary ? { ...st.primary, slot: "intermediate" } : null;
    st.primary = created;
    return created;
  },

  verify_backup: async (a) => {
    const st = store(a);
    const sl = st[a.slot as Slot];
    if (!sl) throw err("backup_slot_empty");
    await sleep(700);
    if (fail) throw err(fail);
    sl.verified_at = new Date().toISOString();
    return { ok: true, checked_files: sl.file_count, problems: [] };
  },

  restore_backup: async (a) => {
    const st = store(a);
    if (server(a.serverId).status !== "stopped") throw err("restore_server_running");
    const sl = st[a.slot as Slot];
    if (!sl) throw err("backup_slot_empty");
    await sleep(1000);
    if (fail) throw err(fail);
    st.undo = { created_at: new Date().toISOString(), slot: a.slot as Slot };
    return { restored_files: sl.file_count, undo_available: true };
  },

  undo_restore: async (a) => {
    const st = store(a);
    if (!st.undo) throw err("restore_no_undo");
    await sleep(500);
    st.undo = null;
  },

  finalize_restore: (a) => {
    store(a).undo = null;
  },

  set_backup_schedule: (a) => {
    store(a).interval = (a.intervalMinutes as number | null) ?? null;
  },

  run_diagnostics: async (a) => {
    await sleep(700);
    return buildReport((a.serverId as string | null) ?? null);
  },

  apply_fix: async (a) => {
    const serverId = (a.serverId as string | null) ?? null;
    const scope = scopeOf(serverId);
    const f = buildReport(serverId).findings.find((x) => x.id === a.findingId);
    if (!f || !f.fix) throw err("fix_not_found", String(a.findingId));
    await sleep(600);
    if (fail) throw err(fail);
    const record: FixRecord = {
      id: `20261205T${String(++fixCounter).padStart(6, "0")}`,
      fix: f.fix,
      applied_at: new Date().toISOString(),
      journal_dir: `C:\\Users\\you\\AppData\\Roaming\\UGSM\\fixes\\${fixCounter}`,
    };
    removed.add(`${scope}:${f.id}`);
    fixedFindings.set(record.id, { scope, finding: f });
    fixHistory.set(scope, [record, ...(fixHistory.get(scope) ?? [])]);
    const result: AppliedFix = { record, backup: serverId ? "created" : "not_needed" };
    return result;
  },

  undo_fix: async (a) => {
    const scope = scopeOf(a.serverId);
    const list = fixHistory.get(scope) ?? [];
    const rec = list.find((r) => r.id === a.recordId);
    if (!rec) throw err("fix_undo_missing");
    await sleep(400);
    const f = fixedFindings.get(rec.id);
    if (f) removed.delete(`${f.scope}:${f.finding.id}`);
    fixHistory.set(
      scope,
      list.filter((r) => r.id !== rec.id),
    );
  },

  list_fixes: (a) => [...(fixHistory.get(scopeOf(a.serverId)) ?? [])],
};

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
  DiagReport,
  Finding,
  FixRecord,
  RestoreUndoInfo,
  ServerRef,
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
    case "open_backup_folder":
      return undefined;
    default:
      if (cmd in maintenance) return maintenance[cmd](args ?? {});
      if (cmd.startsWith("mods_") || cmd.startsWith("collection")) return devMods(cmd, args ?? {}, params.has("empty"));
      throw { code: "unknown_command", message: cmd };
  }
}

// ---------------------------------------------------------------------------
// Backups and diagnostics
// ---------------------------------------------------------------------------

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const fail = params.get("fail");
const err = (code: string, message = code) => ({ code, message });
const iso = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 60_000).toISOString();

const servers: ServerRef[] = params.has("empty")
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
  const s = servers.find((x) => x.id === id);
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
  list_servers: () => servers.map((s) => ({ ...s })),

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

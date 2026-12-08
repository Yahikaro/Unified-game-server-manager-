// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.
//
// URL switches: `?empty` (no games, no servers), `?lang=en`,
// `?fail=<error code>` (create/verify/restore/apply fail with that code).

import type {
  AppliedFix,
  BackupTargetSpec,
  Bootstrap,
  Capability,
  CheckResult,
  CheckStatus,
  ConfigField,
  DiagReport,
  Finding,
  FixRecord,
  GameEntry,
  HistoryQuery,
  HistoryResult,
  HostEvent,
  LibraryTile,
  LibraryUpdate,
  LibraryView,
  ModuleConfig,
  MonitorInstallProgress,
  MonitorStatus,
  MonitorUpdateInfo,
  ProcessMetrics,
  RestoreUndoInfo,
  ServerRef,
  ServerStatus,
  ServerView,
  Settings,
  Slot,
  SlotInfo,
  Snapshot,
  TargetStatus,
} from "./types";
import { devMods } from "./dev-mods";
import catalogJson from "../../../catalog/catalog.json";
import terrariaPackage from "../../../catalog/packages/terraria/1.0.0.json";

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
        game_strings: packageStrings(),
        games: params.has("empty")
          ? []
          : [
              ...packageGames(),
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
                id: "valheim",
                title_key: "games.valheim.title",
                artwork: "valheim",
                accent_hex: "#c88a3c",
                limitations: ["no_console", "ctrl_c", "live_backup"].map((k) => ({ key: `games.valheim.limitations.${k}` })),
                capabilities: ["LIFECYCLE", "INSTALL", "CONFIG", "LOG_PARSING", "VERSIONS"],
                server_count: servers.filter((s) => s.game_id === "valheim").length,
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
      return [...servers, ...maintServers].map((s) => ({ ...s }));
    case "library_catalog":
      return libraryView();
    case "refresh_catalog":
      await sleep(600);
      return libraryView();
    case "install_game_package": {
      await sleep(1200);
      const id = args!.gameId as string;
      if (id !== "terraria") throw { code: "catalog.not_installable", message: id };
      installedPackages.add(id);
      return libraryUpdate();
    }
    case "remove_game_package":
      installedPackages.delete(args!.gameId as string);
      return libraryUpdate();
    case "game_versions": {
      if (args?.gameId === "valheim")
        return {
          variants: ["vanilla", "bepinex"].map((id) => ({ id, label_key: `games.valheim.variant.${id}`, hint_key: `games.valheim.variant.${id}_hint` })),
          versions: [{ id: "latest", stable: true }],
        };
      if (args?.gameId === "terraria") return { variants: [], versions: [{ id: terrariaPackage.game_version, stable: true }] };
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
      if ((args!.request as { game_id: string }).game_id === "valheim")
        return {
          root: "C:\\Users\\you\\Documents\\UGSM Servers\\" + ((args!.request as { name: string }).name || "server"),
          steps: (args!.request as { variant: string | null }).variant === "bepinex" ? 2 : 1,
          download_bytes: 1_154_000_000,
          disk_bytes: 2_147_483_648,
          agreements: [],
          free_disk_bytes: 182_000_000_000,
          fields: vhFields,
        };
      if ((args!.request as { game_id: string }).game_id === "terraria")
        return {
          root: "C:\\Users\\you\\Documents\\UGSM Servers\\" + ((args!.request as { name: string }).name || "server"),
          steps: 3,
          download_bytes: 57_392_309,
          disk_bytes: 314_572_800,
          agreements: [],
          free_disk_bytes: 182_000_000_000,
          fields: terrariaPackage.config.fields.map((f) => ({
            id: f.id,
            label_key: `games.terraria.fields.${f.id}`,
            kind: f.kind,
            level: f.level,
            location: { kind: "file", path: f.file, format: "cfg", key: f.key },
            default: f.default,
            needs_restart: true,
          })) as ConfigField[],
        };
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
      if (gameOf(args!.serverId as string) === "valheim")
        return [
          "12/05/2026 11:58:40: Starting to load scene:start",
          "12/05/2026 11:58:52: Load world: Midgard (Midgard)",
          "12/05/2026 11:58:55: Game server connected",
          "12/05/2026 11:59:30: Got connection SteamID 76561198000000001",
          "12/05/2026 11:59:41: Got character ZDOID from Ragnar : 3366219571:1",
          "12/05/2026 12:00:00: World save (5/5) done. Total time [2,760ms]",
        ];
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
      if (args!.gameId === "valheim") return []; // the Valheim adapter has no advisor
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
      if (gameOf(args!.serverId as string) === "valheim") return { fields: vhFields, values: { ...vhValues } };
      return { fields: mcFields, values: { ...mcValues } };
    case "save_server_config": {
      if (gameOf(args!.serverId as string) === "valheim") {
        // Mirrors the Rust rule so the error path can be reviewed.
        const v = { ...vhValues, ...(args!.values as Record<string, unknown>) };
        const pw = String(v.password ?? "");
        if (pw && [...pw].length < 5) throw { code: "valheim.password_too_short", message: "" };
        if (pw && pw.includes(String(v.server_name))) throw { code: "valheim.password_contains_name", message: "" };
        if (!pw && v.public) throw { code: "valheim.password_required_public", message: "" };
        Object.assign(vhValues, args!.values as object);
        return undefined;
      }
      Object.assign(mcValues, args!.values as object);
      return undefined;
    }
    case "open_backup_folder":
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
      if (cmd in maintenance) return maintenance[cmd](args ?? {});
      if (cmd.startsWith("mods_") || cmd.startsWith("collection")) return devMods(cmd, args ?? {}, params.has("empty"));
      throw { code: "unknown_command", message: cmd };
  }
}

// ---- simulated catalog -------------------------------------------------
// `?catalog=offline` shows a failed check, `?catalog=fresh` a downloaded catalog,
// `?installed` starts with the Terraria package installed.

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const builtinIds = ["minecraft-java", "test-game"];
const installedPackages = new Set<string>(params.has("installed") ? ["terraria"] : []);

type CatalogGameJson = (typeof catalogJson.games)[number] & { support: { kind: string; version?: string; size?: number } };

function packageGames(): GameEntry[] {
  return [...installedPackages].map((id) => ({
    id,
    title_key: `games.${id}.title`,
    artwork: id,
    accent_hex: terrariaPackage.accent,
    limitations: terrariaPackage.limitations.map((l) => ({ key: `games.${id}.limitations.${l}` })),
    capabilities: ["LIFECYCLE", "INSTALL", "CONFIG", "CONSOLE_INPUT", "VERSIONS"],
    server_count: servers.filter((s) => s.game_id === id).length,
  }));
}

function packageStrings(): Record<string, Record<string, string>> {
  const out: Record<string, Record<string, string>> = {};
  if (!installedPackages.has("terraria")) return out;
  for (const [lang, dict] of Object.entries(terrariaPackage.strings)) {
    out[lang] = Object.fromEntries(Object.entries(dict).map(([k, v]) => [`games.terraria.${k}`, v]));
  }
  return out;
}

function libraryView(): LibraryView {
  const mode = params.get("catalog");
  const tiles: LibraryTile[] = (catalogJson.games as CatalogGameJson[]).map((g) => {
    const pkg = g.support.kind === "package" ? g.support : null;
    const state = builtinIds.includes(g.id)
      ? "ready"
      : installedPackages.has(g.id)
        ? "installed"
        : pkg
          ? "available"
          : "planned";
    return {
      id: g.id,
      title: g.title,
      accent: g.accent,
      glyph: g.glyph,
      tags: g.tags,
      state,
      installed_version: installedPackages.has(g.id) ? (pkg?.version ?? null) : null,
      available_version: pkg?.version ?? null,
      download_size: pkg?.size ?? null,
      server_count: servers.filter((s) => s.game_id === g.id).length,
    };
  });
  return {
    tiles,
    status: {
      source: mode === "fresh" ? "downloaded" : "bundled",
      sequence: catalogJson.sequence,
      checked_at: mode === "fresh" ? new Date().toISOString() : null,
      last_error: mode === "offline" ? "catalog.network" : null,
      online_updates: mode === "fresh" || mode === "offline",
    },
  };
}

function libraryUpdate(): LibraryUpdate {
  const boot = { games: [...packageGames()] };
  return { library: libraryView(), games: [...boot.games, ...devBuiltinGames()], game_strings: packageStrings() };
}

function devBuiltinGames(): GameEntry[] {
  return [
    {
      id: "minecraft-java",
      title_key: "games.minecraft-java.title",
      artwork: "minecraft-java",
      accent_hex: "#6cbf5a",
      limitations: [],
      capabilities: ["LIFECYCLE", "INSTALL", "CONFIG", "CONSOLE_INPUT", "LOG_PARSING", "SAFE_SAVE", "VERSIONS"],
      server_count: servers.filter((s) => s.game_id === "minecraft-java").length,
    },
  ];
}

// ---- simulated servers -------------------------------------------------

const servers: ServerView[] = params.has("servers")
  ? [
      { id: "dev1", game_id: "minecraft-java", name: "Survival with friends", root: "C:\\srv\\a", version: "1.21.10", variant: "paper", status: "running", pid: 4242, installing: false, problem: null },
      { id: "dev3", game_id: "valheim", name: "Vikings", root: "C:\\srv\\v", version: "latest", variant: "bepinex", status: "running", pid: 5150, installing: false, problem: null },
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
function gameOf(id: string): string | undefined {
  return servers.find((s) => s.id === id)?.game_id;
}

const keep = (o: string[]) => ["keep", ...o];
const vhField = (id: string, kind: ConfigField["kind"], level: "basic" | "advanced", def: unknown): ConfigField => ({
  id,
  label_key: `config.valheim.${id}`,
  kind,
  level,
  default: def,
  needs_restart: true,
});
// Same fields as the Rust adapter (crates/core/src/adapters/valheim/mod.rs, fields_for).
const vhFields: ConfigField[] = [
  vhField("server_name", { type: "text", max_len: 64, secret: false }, "basic", "Vikings"),
  vhField("world", { type: "text", max_len: 20, secret: false }, "basic", "Dedicated"),
  vhField("password", { type: "text", max_len: 64, secret: true }, "basic", ""),
  vhField("port", { type: "port" }, "basic", 2456),
  vhField("public", { type: "bool" }, "basic", false),
  vhField("crossplay", { type: "bool" }, "basic", false),
  vhField("preset", { type: "choice", options: keep(["normal", "casual", "easy", "hard", "hardcore", "immersive", "hammer"]) }, "basic", "keep"),
  vhField("modifier_combat", { type: "choice", options: keep(["veryeasy", "easy", "hard", "veryhard"]) }, "advanced", "keep"),
  vhField("modifier_deathpenalty", { type: "choice", options: keep(["casual", "veryeasy", "easy", "hard", "hardcore"]) }, "advanced", "keep"),
  vhField("modifier_resources", { type: "choice", options: keep(["muchless", "less", "more", "muchmore", "most"]) }, "advanced", "keep"),
  vhField("modifier_raids", { type: "choice", options: keep(["none", "muchless", "less", "more", "muchmore"]) }, "advanced", "keep"),
  vhField("modifier_portals", { type: "choice", options: keep(["casual", "hard", "veryhard"]) }, "advanced", "keep"),
  ...["nobuildcost", "playerevents", "passivemobs", "nomap"].map((k) => vhField(`key_${k}`, { type: "bool" }, "advanced", false)),
  vhField("save_interval_min", { type: "integer", min: 1, max: 240, unit: "min" }, "advanced", 30),
  vhField("backups", { type: "integer", min: 0, max: 50, unit: null }, "advanced", 4),
  vhField("backup_short_min", { type: "integer", min: 1, max: 10080, unit: "min" }, "advanced", 120),
  vhField("backup_long_min", { type: "integer", min: 1, max: 43200, unit: "min" }, "advanced", 720),
  vhField("instance_id", { type: "text", max_len: 32, secret: false }, "advanced", ""),
];
const vhValues: Record<string, unknown> = { ...Object.fromEntries(vhFields.map((f) => [f.id, f.default])), world: "Midgard", password: "hunter22" };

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

const fail = params.get("fail");
const err = (code: string, message = code) => ({ code, message });
const iso = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 60_000).toISOString();

const maintServers: ServerView[] = params.has("empty")
  ? []
  : [
      {
        id: "srv-1",
        name: "Creative Island",
        game_id: "test-game",
        status: "stopped",
        root: "C:\\Users\\you\\Documents\\UGSM Servers\\creative-island",
        version: null,
        variant: null,
        pid: null,
        installing: false,
        problem: null,
      },
      {
        id: "srv-2",
        name: "Survival 2026",
        game_id: "test-game",
        status: "running",
        version: null,
        variant: null,
        pid: 4242,
        installing: false,
        problem: null,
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
    "dev2/world",
    {
      primary: slot("primary", 42),
      intermediate: slot("intermediate", 102, { archive_bytes: 146_200_000, verified_at: null }),
      interval: 60,
      undo: null,
    },
  ],
  [
    "dev2/server",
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
    "dev1/world",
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
  ["dev1/server", { primary: null, intermediate: null, interval: null, undo: null }],
]);

function server(id: unknown): ServerView {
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

function serverFindings(s: ServerView): Finding[] {
  if (s.id === "dev2") {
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

// ---------- Monitoring add-on simulation (dev only) ----------
// URL params: mon=none|installed|incompatible|norelease, temp=1 (expose a CPU
// sensor), noservers=1, drop=<sec> (simulate the module going away).

export const devEvents = {
  on(event: string, h: Handler): () => void {
    if (!handlers.has(event)) handlers.set(event, new Set());
    handlers.get(event)!.add(h);
    return () => handlers.get(event)?.delete(h);
  },
  emit(event: string, payload: unknown) {
    for (const h of handlers.get(event) ?? []) h(payload);
  },
};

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

async function monCheckUpdate(): Promise<MonitorUpdateInfo> {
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

// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.

import type { Bootstrap, ConfigField, HostEvent, ServerStatus, ServerView, Settings } from "./types";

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
      return servers.map((s) => ({ ...s }));
    case "game_versions": {
      if (args?.gameId === "valheim")
        return {
          variants: ["vanilla", "bepinex"].map((id) => ({ id, label_key: `games.valheim.variant.${id}`, hint_key: `games.valheim.variant.${id}_hint` })),
          versions: [{ id: "latest", stable: true }],
        };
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
    default:
      throw { code: "unknown_command", message: cmd };
  }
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

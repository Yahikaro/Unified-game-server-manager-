// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.

import type { Bootstrap, ConfigField, GameEntry, HostEvent, LibraryTile, LibraryUpdate, LibraryView, ServerStatus, ServerView, Settings } from "./types";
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
    default:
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

// In-memory stand-in for the Rust backend, used only outside Tauri during
// development. It mirrors command shapes, not behavior.

import type { Bootstrap, Settings } from "./types";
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
      return undefined;
    default:
      if (cmd.startsWith("mods_") || cmd.startsWith("collection")) return devMods(cmd, args ?? {}, params.has("empty"));
      throw { code: "unknown_command", message: cmd };
  }
}

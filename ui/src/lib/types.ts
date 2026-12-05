// Mirrors of the Rust types sent over IPC (crates/core, src-tauri/src/commands.rs).

export type Language = "ru" | "en";
export type ServerStatus = "stopped" | "starting" | "running" | "stopping" | "crashed";

export interface Settings {
  schema_version: number;
  language: Language;
  appearance: { theme: "dark" | "light" | "system"; reduce_motion: boolean; transparency: boolean };
  behavior: {
    start_with_windows: boolean;
    start_minimized: boolean;
    close_to_tray: boolean;
    notifications: boolean;
    on_exit_with_running_servers: "ask" | "stop" | "keep";
    confirm_destructive: boolean;
  };
  storage: { servers_dir: string | null; backups_dir: string | null; logs_dir: string | null; temp_dir: string | null };
  maintenance: { log_retention_per_topic: number; log_max_size_mb: number; check_updates: "off" | "notify"; cache_max_gb: number };
  [unknown: string]: unknown;
}

export interface AppPaths {
  config_dir: string;
  runtimes_dir: string;
  modules_dir: string;
  logs_dir: string;
  temp_dir: string;
  servers_dir: string;
  backups_dir: string;
}

export interface GameEntry {
  id: string;
  title_key: string;
  artwork: string;
  accent_hex: string;
  limitations: { key: string }[];
  capabilities: string[];
  server_count: number;
}

export interface Bootstrap {
  version: string;
  settings: Settings;
  paths: AppPaths;
  settings_recovered: boolean;
  games: GameEntry[];
}

export interface SettingsSaved {
  settings: Settings;
  paths: AppPaths;
  restart_required: boolean;
}

export interface LogFileInfo {
  name: string;
  topic: string;
  size: number;
  active: boolean;
}

export interface CleanupReport {
  removed_files: number;
  skipped_files: number;
  freed_bytes: number;
}

export interface CommandError {
  code: string;
  message: string;
}

export type FolderKind = "logs" | "servers" | "backups" | "config";

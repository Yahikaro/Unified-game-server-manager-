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

export interface ServerView {
  id: string;
  game_id: string;
  name: string;
  root: string;
  version: string | null;
  variant: string | null;
  status: ServerStatus;
  pid: number | null;
  installing: boolean;
  problem: string | null;
}

export interface Variant {
  id: string;
  label_key: string;
  hint_key: string;
}

export interface GameVersion {
  id: string;
  stable: boolean;
}

export interface VersionsView {
  variants: Variant[];
  versions: GameVersion[];
}

export type FieldKind =
  | { type: "bool" }
  | { type: "integer"; min: number; max: number; unit: string | null }
  | { type: "text"; max_len: number; secret: boolean }
  | { type: "choice"; options: string[] }
  | { type: "port" }
  | { type: "path"; directory: boolean };

export interface ConfigField {
  id: string;
  label_key: string;
  kind: FieldKind;
  level: "basic" | "advanced";
  default: unknown;
  needs_restart: boolean;
}

export interface ConfigView {
  fields: ConfigField[];
  values: Record<string, unknown>;
}

export interface CreateRequest {
  game_id: string;
  name: string;
  version: string | null;
  variant: string | null;
  config: Record<string, unknown>;
  accepted_agreements: string[];
  root: string | null;
}

export interface InstallPreview {
  root: string;
  steps: number;
  download_bytes: number | null;
  disk_bytes: number | null;
  agreements: { label_key: string; url: string }[];
  free_disk_bytes: number | null;
  fields: ConfigField[];
}

export interface InstallProgress {
  step: number;
  steps: number;
  label_key: string;
  detail: string;
  fraction: number | null;
}

export interface InstallEvent {
  server_id: string;
  progress: InstallProgress | null;
  finished: { ok: boolean; code: string | null; message: string | null } | null;
}

export type HostEvent =
  | { ev: "hello"; protocol: number; server_id: string; pid: number; status: ServerStatus }
  | { ev: "output"; stream: "stdout" | "stderr"; line: string }
  | { ev: "status"; status: ServerStatus }
  | { ev: "stop_timeout"; waited_secs: number }
  | { ev: "exited"; code: number | null; expected: boolean }
  | { ev: "error"; code: string; message: string };

export interface ServerEvent {
  server_id: string;
  event: HostEvent;
}

export interface SuggestedCommand {
  command: string;
  label_key: string;
}

export interface Recommendation {
  field: string;
  current: unknown;
  suggested: unknown;
  reason_key: string;
  args: Record<string, unknown>;
}

// ---------- Monitoring add-on (crates/monitor-proto types + src-tauri monitor commands) ----------

export type Capability =
  | "system"
  | "process"
  | "history"
  | "temperature"
  | "disk_io"
  | "network"
  | "game_clients"
  | "process_network";

export type SensorKind = "cpu" | "gpu" | "other";
export type ProcessKind = "server" | "client";

export interface Temperature {
  label: string;
  kind: SensorKind;
  celsius: number;
}

export interface SystemMetrics {
  cpu_percent: number;
  cpu_logical_cores: number;
  mem_used_bytes: number;
  mem_total_bytes: number;
  disk_read_bps: number | null;
  disk_write_bps: number | null;
  net_rx_bps: number | null;
  net_tx_bps: number | null;
  temperatures: Temperature[];
}

export interface ProcessMetrics {
  pid: number;
  kind: ProcessKind;
  label: string;
  server_id?: string;
  game?: string;
  alive: boolean;
  cpu_percent: number;
  mem_bytes: number;
  disk_read_bps: number;
  disk_write_bps: number;
  net_rx_bps: number | null;
  net_tx_bps: number | null;
}

export interface GroupTotals {
  cpu_percent: number;
  mem_bytes: number;
  disk_read_bps: number;
  disk_write_bps: number;
}

export interface Groups {
  servers: GroupTotals;
  clients: GroupTotals;
  other: GroupTotals;
}

export interface Snapshot {
  ts_ms: number;
  system: SystemMetrics;
  processes: ProcessMetrics[];
  groups: Groups;
}

export interface HistoryQuery {
  series: string[];
  from_ms: number;
  to_ms: number;
  step_ms?: number;
}

export interface HistorySeries {
  name: string;
  values: (number | null)[];
}

export interface HistoryResult {
  start_ms: number;
  step_ms: number;
  series: HistorySeries[];
}

export interface ModuleConfig {
  background_history?: boolean;
  history_max_mb?: number;
}

export interface MonitorStatus {
  installed: { version: string; path: string } | null;
  running: boolean;
  protocol: string | null;
  capabilities: Capability[];
  incompatible: boolean;
  config: ModuleConfig | null;
}

export interface UpdateInfo {
  latest: { version: string; size_bytes: number; published_at: string; release_url: string } | null;
  update_available: boolean;
}

export type InstallStage = "download" | "verify" | "extract" | "handshake";

export interface MonitorInstallProgress {
  stage: InstallStage;
  done_bytes: number;
  total_bytes: number | null;
}

export interface MonitorDisconnected {
  reason: string;
}

/** Events emitted by the backend, by name. */
export interface MonitorEvents {
  "monitor://install-progress": MonitorInstallProgress;
  "monitor://metrics": Snapshot;
  "monitor://disconnected": MonitorDisconnected;
}

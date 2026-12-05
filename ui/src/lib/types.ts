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

// ---- Mods (crates/core/src/mods/model.rs, src-tauri mods commands) ----

export type Side = "server" | "client" | "both" | "unknown";
export type ClientDelivery = "automatic" | "manual" | "not_needed" | "unknown";
export type Origin = "ugsm" | "found_on_disk";
export type DependencyKind = "required" | "optional" | "incompatible" | "embedded";
export type WarningLevel = "info" | "warning" | "error";
export type Stability = "release" | "beta" | "alpha";

export interface ModKey {
  source: string;
  project: string;
}

export interface ModRef extends ModKey {
  version: string | null;
}

export interface Dependency {
  target: ModRef;
  kind: DependencyKind;
}

export interface InstalledFile {
  path: string;
  sha256: string;
  size: number;
}

export interface InstalledMod {
  ref: ModRef;
  display_name: string;
  version_label: string | null;
  files: InstalledFile[];
  side: Side;
  client_delivery: ClientDelivery;
  enabled: boolean;
  deps: Dependency[];
  origin: Origin;
  load_after: string[];
  load_before: string[];
}

export interface RemoteFile {
  url: string;
  file_name: string;
  sha256: string | null;
  sha512: string | null;
  sha1: string | null;
  size: number | null;
  dest_dir: string;
}

export interface ModVersion {
  ref: ModRef;
  version_label: string;
  published_at: string | null;
  game_versions: string[];
  loaders: string[];
  deps: Dependency[];
  files: RemoteFile[];
  stability: Stability;
}

export type ModChange =
  | { op: "install"; ref: ModRef }
  | { op: "update"; key: ModKey; to: string | null }
  | { op: "remove"; key: ModKey }
  | { op: "set_enabled"; key: ModKey; enabled: boolean };

export type FileOp =
  | { op: "put"; from: string; to: string; sha256: string }
  | { op: "remove"; path: string }
  | { op: "rename"; from: string; to: string }
  | { op: "write_text"; path: string; contents: string };

export interface ModIssue {
  level: WarningLevel;
  code: string;
  params: Record<string, string>;
}

export interface ApplyPlan {
  ops: FileOp[];
  result: InstalledMod[];
  issues: ModIssue[];
}

export type ApplyOutcome =
  | { status: "applied"; backup_dir: string; ops_applied: number }
  | { status: "rolled_back"; backup_dir: string; error_code: string }
  | { status: "rollback_failed"; backup_dir: string; error_code: string };

export interface ModServer {
  id: string;
  name: string;
  game_id: string;
  mods_supported: boolean;
  load_order_supported: boolean;
  sources: string[];
}

export interface InstalledMods {
  mods: InstalledMod[];
  issues: ModIssue[];
}

export interface UpdateInfo {
  key: ModKey;
  current: string | null;
  latest: ModVersion;
}

export type HistoryAction = "install" | "update" | "remove" | "enable" | "disable" | "load_order" | "apply_collection";
export type HistoryOutcome = "applied" | "rolled_back" | "failed";

export interface HistoryEntry {
  id: number;
  server_id: string;
  batch_id: string;
  at: string;
  action: HistoryAction;
  source: string | null;
  project: string | null;
  display_name: string | null;
  from_version: string | null;
  to_version: string | null;
  outcome: HistoryOutcome;
  backup_path: string | null;
  error_code: string | null;
}

export interface CollectionSummary {
  id: string;
  name: string;
  game_id: string;
  mod_count: number;
  updated_at: string;
}

export interface CollectionMod {
  source: string;
  project: string;
  version: string | null;
  version_label: string | null;
  display_name: string;
  file_sha256: string | null;
  side: Side;
  enabled: boolean;
  required: boolean;
}

export interface ModCollection {
  format: string;
  format_version: number;
  id: string;
  name: string;
  game_id: string;
  constraints: { game_version: string | null; loader: string | null };
  mods: CollectionMod[];
  load_order: ModKey[] | null;
  created_at: string;
  updated_at: string;
  notes: string | null;
}

export interface ModSearch {
  query: string;
  offset: number;
  limit: number;
}

export interface ModSearchHit {
  ref: ModRef;
  title: string;
  description: string;
  author: string | null;
  downloads: number | null;
  icon_url: string | null;
  side: Side;
  installed: boolean;
}

export interface ModSearchPage {
  hits: ModSearchHit[];
  total: number;
  offset: number;
}

export interface CollectionApplyPlan {
  plan: ApplyPlan;
  target_issues: ModIssue[];
  kept_manual: ModKey[];
}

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

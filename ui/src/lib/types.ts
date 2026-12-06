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

// ---------------------------------------------------------------------------
// Servers (minimal reference used by backups and diagnostics)
// ---------------------------------------------------------------------------

/** The part of `ServerView` that backups and diagnostics need. */
export type ServerRef = Pick<ServerView, "id" | "name" | "game_id" | "status" | "root">;

// ---------------------------------------------------------------------------
// Backups (crates/core/src/backup)
// ---------------------------------------------------------------------------

export type Slot = "primary" | "intermediate";
export type Strategy = "offline" | "save_freeze" | "stable_snapshot";
export type Reason = { kind: "manual" } | { kind: "scheduled" } | { kind: "before_change"; change: string };

export interface BackupTargetSpec {
  id: string;
  title_key: string;
  include: string[];
  exclude: string[];
  default_interval_minutes: number | null;
  before_changes: boolean;
}

export interface SlotInfo {
  slot: Slot;
  archive_bytes: number;
  created_at: string;
  verified_at: string | null;
  strategy: Strategy;
  consistent: boolean;
  reason: Reason;
  game_version: string | null;
  file_count: number;
  total_bytes: number;
}

export interface RestoreUndoInfo {
  created_at: string;
  slot: Slot;
}

export interface TargetStatus {
  target: BackupTargetSpec;
  primary: SlotInfo | null;
  intermediate: SlotInfo | null;
  interval_minutes: number | null;
  next_due: string | null;
  restore_undo: RestoreUndoInfo | null;
}

export interface VerifyReport {
  ok: boolean;
  checked_files: number;
  problems: string[];
}

export interface RestoreReport {
  restored_files: number;
  undo_available: boolean;
}

// ---------------------------------------------------------------------------
// Diagnostics (crates/core/src/diagnostics)
// ---------------------------------------------------------------------------

export type Severity = "info" | "warning" | "error";
export type CheckStatus = "ok" | "warning" | "error" | "skipped";

export interface CheckResult {
  id: string;
  status: CheckStatus;
}

export type Fix =
  | { kind: "create_directory"; path: string }
  | { kind: "clear_read_only"; paths: string[] }
  | { kind: "edit_key_value"; file: string; key: string; from: string; to: string };

export interface Finding {
  id: string;
  check: string;
  code: string;
  severity: Severity;
  params: Record<string, string>;
  fix: Fix | null;
}

export interface DiagReport {
  ran_at: string;
  server_id: string | null;
  checks: CheckResult[];
  findings: Finding[];
}

export interface FixRecord {
  id: string;
  fix: Fix;
  applied_at: string;
  journal_dir: string;
}

export interface AppliedFix {
  record: FixRecord;
  backup: "created" | "already_current" | "not_needed";
}

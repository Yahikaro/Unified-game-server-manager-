// Typed wrappers around Tauri commands. When the UI runs in a plain browser
// (`pnpm dev` without Tauri, or screenshots) a dev-only in-memory backend is
// used instead, so screens can be built and reviewed in the cloud.

import type {
  AppliedFix,
  Bootstrap,
  CleanupReport,
  CommandError,
  ConfigView,
  CreateRequest,
  DiagReport,
  FixRecord,
  FolderKind,
  InstallPreview,
  LogFileInfo,
  Recommendation,
  RestoreReport,
  ServerView,
  Settings,
  SettingsSaved,
  Slot,
  SlotInfo,
  SuggestedCommand,
  TargetStatus,
  VerifyReport,
  VersionsView,
} from "./types";

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (inTauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<T>(cmd, args);
  }
  const { devBackend } = await import("./dev-backend");
  return devBackend(cmd, args) as Promise<T>;
}

export const api = {
  bootstrap: () => call<Bootstrap>("get_bootstrap"),
  updateSettings: (settings: Settings) => call<SettingsSaved>("update_settings", { settings }),
  listLogFiles: () => call<LogFileInfo[]>("list_log_files"),
  cleanupLogs: () => call<CleanupReport>("cleanup_logs"),
  openFolder: (kind: FolderKind) => call<void>("open_folder", { kind }),
  quit: () => call<void>("quit_app"),
  listServers: () => call<ServerView[]>("list_servers"),
  gameVersions: (gameId: string, variant: string | null) => call<VersionsView>("game_versions", { gameId, variant }),
  installPreview: (request: CreateRequest) => call<InstallPreview>("install_preview", { request }),
  createServer: (request: CreateRequest) => call<string>("create_server", { request }),
  cancelInstall: (serverId: string) => call<void>("cancel_install", { serverId }),
  startServer: (serverId: string) => call<void>("start_server", { serverId }),
  stopServer: (serverId: string) => call<void>("stop_server", { serverId }),
  killServer: (serverId: string) => call<void>("kill_server", { serverId }),
  sendConsole: (serverId: string, line: string) => call<void>("send_console", { serverId, line }),
  consoleBacklog: (serverId: string, lines: number) => call<string[]>("console_backlog", { serverId, lines }),
  consoleCommands: (serverId: string) => call<SuggestedCommand[]>("console_commands", { serverId }),
  configAdvice: (gameId: string, variant: string | null, values: Record<string, unknown>) =>
    call<Recommendation[]>("config_advice", { gameId, variant, values }),
  serverConfig: (serverId: string) => call<ConfigView>("server_config", { serverId }),
  saveServerConfig: (serverId: string, values: Record<string, unknown>) => call<void>("save_server_config", { serverId, values }),

  listBackups: (serverId: string) => call<TargetStatus[]>("list_backups", { serverId }),
  createBackup: (serverId: string, targetId: string) => call<SlotInfo>("create_backup", { serverId, targetId }),
  verifyBackup: (serverId: string, targetId: string, slot: Slot) =>
    call<VerifyReport>("verify_backup", { serverId, targetId, slot }),
  restoreBackup: (serverId: string, targetId: string, slot: Slot) =>
    call<RestoreReport>("restore_backup", { serverId, targetId, slot }),
  undoRestore: (serverId: string, targetId: string) => call<void>("undo_restore", { serverId, targetId }),
  finalizeRestore: (serverId: string, targetId: string) => call<void>("finalize_restore", { serverId, targetId }),
  setBackupSchedule: (serverId: string, targetId: string, intervalMinutes: number | null) =>
    call<void>("set_backup_schedule", { serverId, targetId, intervalMinutes }),
  openBackupFolder: (serverId: string, targetId: string) => call<void>("open_backup_folder", { serverId, targetId }),

  runDiagnostics: (serverId: string | null) => call<DiagReport>("run_diagnostics", { serverId }),
  applyFix: (serverId: string | null, findingId: string) => call<AppliedFix>("apply_fix", { serverId, findingId }),
  undoFix: (serverId: string | null, recordId: string) => call<void>("undo_fix", { serverId, recordId }),
  listFixes: (serverId: string | null) => call<FixRecord[]>("list_fixes", { serverId }),
  pickFolder: async (): Promise<string | null> => {
    if (!inTauri) return null;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ directory: true, multiple: false });
    return typeof r === "string" ? r : null;
  },
};

export function isCommandError(e: unknown): e is CommandError {
  return typeof e === "object" && e !== null && "code" in e && "message" in e;
}

export const isDevBackend = !inTauri;

/** Subscribe to a backend event. Outside Tauri the dev backend emits them. */
export async function listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  if (inTauri) {
    const { listen } = await import("@tauri-apps/api/event");
    return listen<T>(event, (e) => handler(e.payload));
  }
  const { devListen } = await import("./dev-backend");
  return devListen(event, handler as (p: unknown) => void);
}

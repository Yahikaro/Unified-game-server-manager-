// Typed wrappers around Tauri commands. When the UI runs in a plain browser
// (`pnpm dev` without Tauri, or screenshots) a dev-only in-memory backend is
// used instead, so screens can be built and reviewed in the cloud.

import type {
  AppliedFix,
  ApplyOutcome,
  ApplyPlan,
  Bootstrap,
  CleanupReport,
  CollectionApplyPlan,
  CollectionSummary,
  CommandError,
  ConfigView,
  CreateRequest,
  DiagReport,
  FixRecord,
  FolderKind,
  HistoryEntry,
  HistoryQuery,
  HistoryResult,
  InstallPreview,
  InstalledMods,
  LibraryUpdate,
  LibraryView,
  LogFileInfo,
  ModChange,
  ModCollection,
  ModKey,
  ModSearch,
  ModSearchPage,
  ModServer,
  ModuleConfig,
  MonitorEvents,
  MonitorStatus,
  Recommendation,
  RestoreReport,
  ServerRef,
  ServerView,
  Settings,
  SettingsSaved,
  Slot,
  SlotInfo,
  SuggestedCommand,
  TargetStatus,
  MonitorUpdateInfo,
  UpdateInfo,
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
  resumeInstall: (serverId: string) => call<void>("resume_install", { serverId }),
  deleteServer: (serverId: string, deleteFiles: boolean) => call<void>("delete_server", { serverId, deleteFiles }),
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
  libraryCatalog: () => call<LibraryView>("library_catalog"),
  refreshCatalog: () => call<LibraryView>("refresh_catalog"),
  installGamePackage: (gameId: string) => call<LibraryUpdate>("install_game_package", { gameId }),
  removeGamePackage: (gameId: string) => call<LibraryUpdate>("remove_game_package", { gameId }),
  pickFolder: async (): Promise<string | null> => {
    if (!inTauri) return null;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ directory: true, multiple: false });
    return typeof r === "string" ? r : null;
  },

  // Monitoring add-on. Nothing here starts the module except monitorStartLive.
  monitorStatus: () => call<MonitorStatus>("monitor_status"),
  monitorCheckUpdate: () => call<MonitorUpdateInfo>("monitor_check_update"),
  monitorInstall: () => call<MonitorStatus>("monitor_install"),
  monitorUninstall: (removeHistory: boolean) => call<MonitorStatus>("monitor_uninstall", { removeHistory }),
  monitorStartLive: (intervalMs: number) => call<MonitorStatus>("monitor_start_live", { intervalMs }),
  monitorStopLive: () => call<null>("monitor_stop_live"),
  monitorHistory: (query: HistoryQuery) => call<HistoryResult>("monitor_history", { query }),
  monitorConfigure: (config: ModuleConfig) => call<ModuleConfig>("monitor_configure", { config }),
};

// Server mods and collections (docs/architecture/09-modding.md).
export const modsApi = {
  servers: () => call<ModServer[]>("mods_servers"),
  installed: (serverId: string) => call<InstalledMods>("mods_installed", { serverId }),
  search: (serverId: string, query: ModSearch) => call<ModSearchPage>("mods_search", { serverId, query }),
  plan: (serverId: string, changes: ModChange[]) => call<ApplyPlan>("mods_plan", { serverId, changes }),
  apply: (serverId: string, changes: ModChange[]) => call<ApplyOutcome>("mods_apply", { serverId, changes }),
  updates: (serverId: string) => call<UpdateInfo[]>("mods_updates", { serverId }),
  planLoadOrder: (serverId: string, order: ModKey[]) => call<ApplyPlan>("mods_plan_load_order", { serverId, order }),
  setLoadOrder: (serverId: string, order: ModKey[]) => call<ApplyOutcome>("mods_set_load_order", { serverId, order }),
  history: (serverId: string, limit: number) => call<HistoryEntry[]>("mods_history", { serverId, limit }),
  undo: (serverId: string, backupDir: string) => call<void>("mods_undo", { serverId, backupDir }),

  collections: () => call<CollectionSummary[]>("collections_list"),
  collection: (id: string) => call<ModCollection>("collection_get", { id }),
  collectionFromServer: (serverId: string, name: string) => call<ModCollection>("collection_from_server", { serverId, name }),
  collectionClone: (id: string, name: string) => call<ModCollection>("collection_clone", { id, name }),
  collectionRename: (id: string, name: string) => call<ModCollection>("collection_rename", { id, name }),
  collectionDelete: (id: string) => call<void>("collection_delete", { id }),
  /** Path written, or null when the user cancelled the save dialog. */
  collectionExport: (id: string) => call<string | null>("collection_export", { id }),
  /** Null when the user cancelled the open dialog. */
  collectionImport: () => call<ModCollection | null>("collection_import"),
  collectionPlanApply: (id: string, serverId: string) => call<CollectionApplyPlan>("collection_plan_apply", { id, serverId }),
  collectionApply: (id: string, serverId: string) => call<ApplyOutcome>("collection_apply", { id, serverId }),
};
export type Unlisten = () => void;

/** Subscribes to a backend event; resolves to a function that unsubscribes. */
export async function listenMonitor<E extends keyof MonitorEvents>(event: E, handler: (payload: MonitorEvents[E]) => void): Promise<Unlisten> {
  if (inTauri) {
    const ev = await import("@tauri-apps/api/event");
    return ev.listen<MonitorEvents[E]>(event, (e) => handler(e.payload));
  }
  const { devEvents } = await import("./dev-backend");
  return devEvents.on(event, handler as (p: unknown) => void);
}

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

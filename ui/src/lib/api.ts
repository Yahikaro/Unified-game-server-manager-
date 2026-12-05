// Typed wrappers around Tauri commands. When the UI runs in a plain browser
// (`pnpm dev` without Tauri, or screenshots) a dev-only in-memory backend is
// used instead, so screens can be built and reviewed in the cloud.

import type {
  Bootstrap,
  CleanupReport,
  CommandError,
  ConfigView,
  CreateRequest,
  FolderKind,
  InstallPreview,
  LibraryUpdate,
  LibraryView,
  LogFileInfo,
  Recommendation,
  ServerView,
  Settings,
  SettingsSaved,
  SuggestedCommand,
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

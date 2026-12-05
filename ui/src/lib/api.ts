// Typed wrappers around Tauri commands. When the UI runs in a plain browser
// (`pnpm dev` without Tauri, or screenshots) a dev-only in-memory backend is
// used instead, so screens can be built and reviewed in the cloud.

import type {
  Bootstrap,
  CleanupReport,
  CommandError,
  FolderKind,
  HistoryQuery,
  HistoryResult,
  LogFileInfo,
  ModuleConfig,
  MonitorEvents,
  MonitorStatus,
  Settings,
  SettingsSaved,
  UpdateInfo,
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
  pickFolder: async (): Promise<string | null> => {
    if (!inTauri) return null;
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ directory: true, multiple: false });
    return typeof r === "string" ? r : null;
  },

  // Monitoring add-on. Nothing here starts the module except monitorStartLive.
  monitorStatus: () => call<MonitorStatus>("monitor_status"),
  monitorCheckUpdate: () => call<UpdateInfo>("monitor_check_update"),
  monitorInstall: () => call<MonitorStatus>("monitor_install"),
  monitorUninstall: (removeHistory: boolean) => call<MonitorStatus>("monitor_uninstall", { removeHistory }),
  monitorStartLive: (intervalMs: number) => call<MonitorStatus>("monitor_start_live", { intervalMs }),
  monitorStopLive: () => call<null>("monitor_stop_live"),
  monitorHistory: (query: HistoryQuery) => call<HistoryResult>("monitor_history", { query }),
  monitorConfigure: (config: ModuleConfig) => call<ModuleConfig>("monitor_configure", { config }),
};

export type Unlisten = () => void;

/** Subscribes to a backend event; resolves to a function that unsubscribes. */
export async function listen<E extends keyof MonitorEvents>(event: E, handler: (payload: MonitorEvents[E]) => void): Promise<Unlisten> {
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

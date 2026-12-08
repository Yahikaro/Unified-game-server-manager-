// Live state of servers, fed by backend events. Screens read from here
// instead of polling.

import { api, listen } from "./api";
import type { InstallEvent, InstallProgress, ServerEvent, ServerView } from "./types";

const MAX_CONSOLE = 2000;

class ServersStore {
  list = $state<ServerView[]>([]);
  console = $state<Record<string, { stream: string; line: string }[]>>({});
  install = $state<Record<string, { progress: InstallProgress | null; error: { code: string | null; message: string | null } | null; ok: boolean }>>({});
  stopTimeout = $state<Record<string, boolean>>({});
  private started = false;

  async refresh() {
    this.list = await api.listServers();
  }

  byId(id: string) {
    return this.list.find((s) => s.id === id);
  }

  async start() {
    if (this.started) return;
    this.started = true;
    await listen<ServerEvent>("server-event", (p) => this.onServer(p));
    await listen<InstallEvent>("install-event", (p) => this.onInstall(p));
    await this.refresh();
  }

  private onServer({ server_id, event }: ServerEvent) {
    const s = this.byId(server_id);
    switch (event.ev) {
      case "hello":
        if (s) {
          s.pid = event.pid;
          s.status = event.status;
        }
        break;
      case "status":
        if (s) s.status = event.status;
        if (event.status !== "stopping") this.stopTimeout[server_id] = false;
        break;
      case "output": {
        const buf = (this.console[server_id] ??= []);
        buf.push({ stream: event.stream, line: event.line });
        if (buf.length > MAX_CONSOLE) buf.splice(0, buf.length - MAX_CONSOLE);
        break;
      }
      case "stop_timeout":
        this.stopTimeout[server_id] = true;
        break;
      case "exited":
        if (s) s.pid = null;
        break;
    }
  }

  private onInstall(e: InstallEvent) {
    const entry = (this.install[e.server_id] ??= { progress: null, error: null, ok: false });
    if (e.progress) entry.progress = e.progress;
    if (e.finished) {
      entry.ok = e.finished.ok;
      entry.error = e.finished.ok ? null : { code: e.finished.code, message: e.finished.message };
      this.refresh();
    }
  }
}

export const servers = new ServersStore();

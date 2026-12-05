import { describe, expect, it } from "vitest";
import {
  errorText,
  findingKeyBase,
  fixChanges,
  formatParams,
  reasonText,
  relativeTime,
  restoreBlocked,
  scheduleKey,
  SCHEDULE_OPTIONS,
  sortFindings,
} from "./maintenance";
import { dictionaries, lookup, translate } from "./i18n.svelte";
import type { Finding } from "./types";

const f = (id: string, check: string, severity: Finding["severity"], code = "x"): Finding => ({
  id,
  check,
  code,
  severity,
  params: {},
  fix: null,
});

describe("relativeTime", () => {
  const now = new Date("2026-12-05T12:00:00Z");
  it("formats past and future in both languages", () => {
    expect(relativeTime("2026-12-05T11:55:00Z", "en", now)).toBe("5 minutes ago");
    expect(relativeTime("2026-12-05T10:00:00Z", "ru", now)).toBe("2 часа назад");
    expect(relativeTime("2026-12-05T13:00:00Z", "en", now)).toBe("in 1 hour");
    expect(relativeTime("2026-12-04T12:00:00Z", "en", now)).toBe("yesterday");
  });
  it("treats the last few seconds as now", () => {
    expect(relativeTime("2026-12-05T11:59:50Z", "en", now)).toBe("now");
    expect(relativeTime("2026-12-05T11:59:50Z", "ru", now)).toBe("сейчас");
  });
});

describe("sortFindings", () => {
  it("puts errors first, then warnings, then info; keeps check order within a severity", () => {
    const sorted = sortFindings([
      f("a", "adapter", "info"),
      f("b", "disk_space", "warning"),
      f("c", "java", "error"),
      f("d", "ports", "error"),
      f("e", "app_dirs", "warning"),
    ]);
    expect(sorted.map((x) => x.id)).toEqual(["d", "c", "e", "b", "a"]);
  });
  it("does not mutate the input", () => {
    const input = [f("a", "java", "info"), f("b", "java", "error")];
    sortFindings(input);
    expect(input[0].id).toBe("a");
  });
});

describe("formatParams", () => {
  it("formats *_bytes as sizes", () => {
    const p = formatParams({ code: "disk_low", params: { path: "C:\\x", free_bytes: "734003200" } }, "en");
    expect(p).toEqual({ path: "C:\\x", free_bytes: "700 MB" });
  });
  it("translates purpose (full key or short value) and dir", () => {
    expect(formatParams({ code: "port_busy", params: { purpose: "diag.port_purpose.game" } }, "ru").purpose).toBe("игровой");
    expect(formatParams({ code: "port_busy", params: { purpose: "rcon" } }, "en").purpose).toBe("RCON");
    expect(formatParams({ code: "dir_not_writable", params: { dir: "backups" } }, "en").dir).toBe("backups");
  });
  it("adds the code for unknown adapter findings", () => {
    expect(findingKeyBase("my_adapter_thing")).toBe("diag.unknown");
    expect(findingKeyBase("port_busy")).toBe("diag.port_busy");
    const p = formatParams({ code: "my_adapter_thing", params: {} }, "en");
    expect(translate("en", "diag.unknown.title", p)).toContain("my_adapter_thing");
  });
  it("fills every placeholder of every known finding text", () => {
    const sample: Record<string, Record<string, string>> = {
      dir_not_writable: { dir: "servers", path: "p" },
      disk_low: { path: "p", free_bytes: "1" },
      disk_critical: { path: "p", free_bytes: "1" },
      ram_below_min: { total_mb: "1", need_mb: "2" },
      ram_below_recommended: { total_mb: "1", need_mb: "2" },
      instance_unreadable: { path: "p" },
      server_root_missing: { path: "p" },
      required_missing: { path: "p", kind: "directory" },
      readonly_files: { count: "2", example: "e" },
      protected_location: { path: "p" },
      port_busy: { port: "1", proto: "tcp", purpose: "game" },
      port_conflict_server: { port: "1", proto: "udp", other: "o" },
      java_missing: { need: "17+" },
      java_mismatch: { found: "8", need: "17+" },
    };
    for (const [code, params] of Object.entries(sample)) {
      for (const lang of ["ru", "en"] as const) {
        const p = formatParams({ code, params }, lang);
        for (const part of ["title", "explain", "action"]) {
          const s = translate(lang, `diag.${code}.${part}`, p);
          expect(s, `${lang}:${code}.${part}`).not.toMatch(/\{\w+\}/);
          expect(s).not.toBe(`diag.${code}.${part}`);
        }
      }
    }
  });
});

describe("fixChanges", () => {
  it("lists one line per changed thing", () => {
    expect(fixChanges({ kind: "clear_read_only", paths: ["a", "b"] })).toHaveLength(2);
    const [line] = fixChanges({ kind: "edit_key_value", file: "server.properties", key: "port", from: "27000", to: "27001" });
    expect(translate("en", line.key, line.params)).toBe("In server.properties, change port from 27000 to 27001");
  });
});

describe("backups helpers", () => {
  it("blocks restore only while the server is busy", () => {
    expect(restoreBlocked("running")).toBe(true);
    expect(restoreBlocked("starting")).toBe(true);
    expect(restoreBlocked("stopping")).toBe(true);
    expect(restoreBlocked("stopped")).toBe(false);
    expect(restoreBlocked("crashed")).toBe(false);
  });
  it("describes reasons, translating known changes", () => {
    expect(reasonText({ kind: "manual" }, "en")).toBe("Manual");
    expect(reasonText({ kind: "before_change", change: "mods" }, "ru")).toBe("Перед изменением: моды");
    expect(reasonText({ kind: "before_change", change: "loader_swap" }, "en")).toBe("Before change: loader_swap");
  });
  it("has a label for every schedule option", () => {
    for (const m of SCHEDULE_OPTIONS) {
      const k = scheduleKey(m);
      expect(k).not.toBeNull();
      expect(typeof lookup(dictionaries.ru, k!)).toBe("string");
    }
    expect(scheduleKey(45)).toBeNull();
  });
});

describe("errorText", () => {
  it("uses errors.<code> when known and falls back to generic", () => {
    expect(errorText({ code: "restore_server_running", message: "x" }, "en")).toBe("Stop the server first.");
    expect(errorText({ code: "weird", message: "boom" }, "en")).toBe("Something went wrong: boom");
    expect(errorText("plain", "en")).toBe("Something went wrong: plain");
  });
  it("has text for every error code in the contract", () => {
    const codes = [
      "backup_no_space",
      "backup_verify_failed",
      "backup_slot_empty",
      "backup_source_missing",
      "backup_save_timeout",
      "backup_in_progress",
      "restore_server_running",
      "restore_failed_rolled_back",
      "restore_no_undo",
      "fix_not_found",
      "fix_failed_rolled_back",
      "fix_stale",
      "fix_undo_missing",
      "server_not_found",
    ];
    for (const c of codes) expect(typeof lookup(dictionaries.ru, `errors.${c}`), c).toBe("string");
  });
});

// Pure helpers shared by the Backups and Diagnostics screens. No Svelte state
// here, so everything is unit-testable (maintenance.test.ts).

import { formatBytes } from "./format";
import { dictionaries, lookup, translate } from "./i18n.svelte";
import type { Finding, Fix, Language, Reason, ServerStatus, Severity } from "./types";

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ["year", 365 * 24 * 3600],
  ["month", 30 * 24 * 3600],
  ["week", 7 * 24 * 3600],
  ["day", 24 * 3600],
  ["hour", 3600],
  ["minute", 60],
  ["second", 1],
];

/** "5 minutes ago" / "in 2 hours", localized by Intl. */
export function relativeTime(iso: string, lang: Language, now: Date = new Date()): string {
  const diff = (new Date(iso).getTime() - now.getTime()) / 1000;
  const abs = Math.abs(diff);
  const rtf = new Intl.RelativeTimeFormat(lang, { numeric: "auto" });
  if (abs < 45) return rtf.format(0, "second");
  for (const [unit, secs] of UNITS) {
    if (abs >= secs) return rtf.format(Math.round(diff / secs), unit);
  }
  return rtf.format(0, "second");
}

/** Full local date and time, e.g. "Dec 5, 2026, 2:03 PM". */
export function absoluteTime(iso: string, lang: Language): string {
  return new Intl.DateTimeFormat(lang, { dateStyle: "medium", timeStyle: "short" }).format(new Date(iso));
}

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

/** Schedule choices in minutes; `null` = off. */
export const SCHEDULE_OPTIONS: (number | null)[] = [null, 30, 60, 180, 360, 720, 1440];

/** Statuses during which files are in use and restore is refused. */
export function restoreBlocked(status: ServerStatus): boolean {
  return status === "starting" || status === "running" || status === "stopping";
}

/** Why a backup was made, as display text. Unknown change kinds show as-is. */
export function reasonText(reason: Reason, lang: Language): string {
  if (reason.kind === "before_change") {
    const key = `backups.change.${reason.change}`;
    const change = typeof lookup(dictionaries.en, key) === "string" ? translate(lang, key) : reason.change;
    return translate(lang, "backups.reason.before_change", { change });
  }
  return translate(lang, `backups.reason.${reason.kind}`);
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

const SEVERITY_RANK: Record<Severity, number> = { error: 0, warning: 1, info: 2 };
export const CHECK_ORDER = ["app_dirs", "disk_space", "ram", "instance", "files", "permissions", "ports", "java", "adapter"];

/** Worst first; ties keep the check order, then the finding id. */
export function sortFindings(findings: Finding[]): Finding[] {
  const order = (c: string) => {
    const i = CHECK_ORDER.indexOf(c);
    return i === -1 ? CHECK_ORDER.length : i;
  };
  return [...findings].sort(
    (a, b) =>
      SEVERITY_RANK[a.severity] - SEVERITY_RANK[b.severity] || order(a.check) - order(b.check) || a.id.localeCompare(b.id),
  );
}

/** Whether the locale has text for this finding code; adapters may send codes we do not know. */
export function knownFinding(code: string): boolean {
  return typeof lookup(dictionaries.en, `diag.${code}.title`) === "string";
}

/** Locale key prefix for a finding: `diag.<code>` or the generic fallback. */
export function findingKeyBase(code: string): string {
  return knownFinding(code) ? `diag.${code}` : "diag.unknown";
}

/**
 * Turns raw finding params into display strings: `*_bytes` as sizes, `purpose`
 * and `dir` translated. Unknown codes also get `code` so the fallback text can
 * name it.
 */
export function formatParams(finding: Pick<Finding, "code" | "params">, lang: Language): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(finding.params)) {
    if (k.endsWith("_bytes") && /^\d+$/.test(v)) out[k] = formatBytes(Number(v), lang);
    else if (k === "purpose") out[k] = translate(lang, v.startsWith("diag.") ? v : `diag.port_purpose.${v}`);
    else if (k === "dir") out[k] = translate(lang, `diag.dir.${v}`);
    else if (k === "kind") out[k] = translate(lang, `diag.kind.${v}`);
    else out[k] = v;
  }
  if (!knownFinding(finding.code)) out.code = finding.code;
  return out;
}

/** Lines for the fix confirmation: what exactly will change on disk. */
export function fixChanges(fix: Fix): { key: string; params: Record<string, string> }[] {
  switch (fix.kind) {
    case "create_directory":
      return [{ key: "diag.fix.create_directory", params: { path: fix.path } }];
    case "clear_read_only":
      return fix.paths.map((path) => ({ key: "diag.fix.clear_read_only", params: { path } }));
    case "edit_key_value":
      return [{ key: "diag.fix.edit_key_value", params: { file: fix.file, key: fix.key, from: fix.from, to: fix.to } }];
  }
}

/** Short one-line summary of an applied fix, for the history list. */
export function fixSummary(fix: Fix): { key: string; params: Record<string, string> } {
  switch (fix.kind) {
    case "create_directory":
      return { key: "diag.fix.summary.create_directory", params: { path: fix.path } };
    case "clear_read_only":
      return { key: "diag.fix.summary.clear_read_only", params: { n: String(fix.paths.length) } };
    case "edit_key_value":
      return { key: "diag.fix.summary.edit_key_value", params: { key: fix.key, from: fix.from, to: fix.to } };
  }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/** Localized error text: `errors.<code>` when known, otherwise the generic one. */
export function errorText(e: unknown, lang: Language): string {
  if (typeof e === "object" && e !== null && "code" in e) {
    const { code, message } = e as { code: string; message?: string };
    if (typeof lookup(dictionaries.en, `errors.${code}`) === "string")
      return translate(lang, `errors.${code}`, { message: message ?? "" });
    return translate(lang, "errors.generic", { message: message ?? code });
  }
  return translate(lang, "errors.generic", { message: String(e) });
}

/** Locale key for a schedule option. */
export function scheduleKey(minutes: number | null): string | null {
  const map: Record<string, string> = { null: "off", 30: "m30", 60: "h1", 180: "h3", 360: "h6", 720: "h12", 1440: "h24" };
  const k = map[String(minutes)];
  return k ? `backups.schedule.${k}` : null;
}

// Helpers shared by the Mods screen: keys, issue and error texts, formatting.

import { dictionaries, lookup, translate } from "./i18n.svelte";
import type { CommandError, Language, ModIssue, ModKey, WarningLevel } from "./types";

export const ISSUE_CODES = [
  "client_only_on_server",
  "players_must_install",
  "side_unknown",
  "duplicate",
  "missing_dependency",
  "dependency_disabled",
  "incompatible",
  "optional_missing",
  "dependency_version_mismatch",
  "load_order_cycle",
  "load_order_violation",
  "collection_wrong_game",
  "collection_game_version_differs",
  "collection_loader_differs",
  "file_modified",
] as const;

/** Issue codes the Project Zomboid adapter adds (`mods.issue.pz.*`). */
export const PZ_ISSUE_CODES = [
  "invalid_workshop_id",
  "item_not_downloaded",
  "mod_not_found",
  "item_not_listed",
  "item_unused",
  "ambiguous_mod_id",
  "needs_newer_game",
  "map_not_listed",
  "vanilla_map_not_last",
  "unknown_map",
  "broken_mod_info",
  "dependency_enabled",
  "ini_before_first_start",
  "downloads_on_start",
  "workshop_download_failed",
  "mod_not_in_item",
  "choose_mods",
  "updates_on_restart",
  "local_files_kept",
] as const;

/**
 * Workshop item id from a link (`...filedetails/?id=123`) or a bare number, like the
 * adapter's `parse_workshop_ref`. `null` when it is neither.
 */
export function parseWorkshopRef(input: string): string | null {
  const s = input.trim();
  if (/^\d{1,20}$/.test(s)) return s;
  const m = /[?&]id=(\d{1,20})/.exec(s);
  return m ? m[1] : null;
}

export const MOD_ERROR_CODES = [
  "mods_unsafe_path",
  "mods_hash_mismatch",
  "mods_source_missing",
  "mods_backup_failed",
  "mods_apply_failed",
  "mods_rollback_failed",
  "mods_undo_refused",
  "mods_plan_blocked",
  "collection_too_new",
  "collection_invalid",
  "collection_duplicate",
  "collection_bad_load_order",
  "unsupported",
  "mods_nothing_to_do",
  "mods_backup_gone",
  "mods_not_installed",
  "mods_already_installed",
  "mods_server_not_found",
  "collection_not_found",
  "mods_server_running",
] as const;

export const keyStr = (k: ModKey) => `${k.source}:${k.project}`;
export const sameKey = (a: ModKey, b: ModKey) => a.source === b.source && a.project === b.project;
export const toKey = (k: ModKey): ModKey => ({ source: k.source, project: k.project });

const has = (lang: Language, key: string) => typeof lookup(dictionaries[lang], key) === "string";

/** Text of a plan issue. Unknown codes still show something readable. */
export function issueMessage(lang: Language, issue: ModIssue): string {
  const key = `mods.issue.${issue.code}`;
  if (!has(lang, key) && !has("en", key)) return translate(lang, "mods.issue.unknown", { code: issue.code });
  return translate(lang, key, issue.params);
}

/** Text for an error code from a command or an apply outcome. */
export function errorMessage(lang: Language, e: unknown): string {
  if (typeof e === "string") e = { code: e, message: e };
  if (typeof e === "object" && e !== null && "code" in e) {
    const ce = e as CommandError;
    const key = `errors.${ce.code}`;
    if (has(lang, key)) return translate(lang, key, { message: ce.message ?? ce.code });
    return translate(lang, "errors.generic", { message: ce.message ?? ce.code });
  }
  return translate(lang, "errors.generic", { message: String(e) });
}

const RANK: Record<WarningLevel, number> = { error: 0, warning: 1, info: 2 };
export const sortIssues = (issues: ModIssue[]) => [...issues].sort((a, b) => RANK[a.level] - RANK[b.level]);
export const isBlocked = (issues: ModIssue[]) => issues.some((i) => i.level === "error");

/** Localized name of a mod source, or its raw id. */
export function sourceName(lang: Language, id: string): string {
  const key = `mods.source.${id}`;
  return has(lang, key) ? translate(lang, key) : id;
}

/** Localized game title, falling back to the raw id. */
export function gameName(lang: Language, id: string): string {
  for (const key of [`games.${id}.title`, `mods.game.${id}`]) if (has(lang, key)) return translate(lang, key);
  return id;
}

export function formatDateTime(lang: Language, iso: string): string {
  return new Intl.DateTimeFormat(lang, { dateStyle: "medium", timeStyle: "short" }).format(new Date(iso));
}

export function formatDate(lang: Language, iso: string): string {
  return new Intl.DateTimeFormat(lang, { dateStyle: "medium" }).format(new Date(iso));
}

import type { ApplyOutcome, ApplyPlan } from "./types";

/** What the review step needs: how to build the plan and how to apply it. */
export interface ReviewData {
  plan: ApplyPlan;
  target_issues?: ModIssue[];
  kept_manual?: ModKey[];
  /** Display names by `keyStr`, for keys the plan mentions. */
  names?: Record<string, string>;
}

export interface ReviewRequest {
  title: string;
  load: () => Promise<ReviewData>;
  apply: () => Promise<ApplyOutcome>;
}

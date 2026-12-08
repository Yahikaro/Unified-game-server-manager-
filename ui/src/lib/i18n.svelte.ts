// Localization. All UI text comes from locales/*.json; components never
// contain user-facing literals. Language switches live, without reload.

import ru from "../locales/ru.json";
import en from "../locales/en.json";
import type { Language } from "./types";

type Dict = { [k: string]: string | Dict };
export const dictionaries: Record<Language, Dict> = { ru, en };

let current = $state<Language>("ru");
// Bumped when game packages add their text, so visible strings re-render.
let revision = $state(0);

export const i18n = {
  get lang() {
    return current;
  },
  set lang(l: Language) {
    current = l;
    if (typeof document !== "undefined") document.documentElement.lang = l;
  },
};

export function lookup(dict: Dict, key: string): string | Dict | undefined {
  let node: string | Dict | undefined = dict;
  for (const part of key.split(".")) {
    if (typeof node !== "object" || node === null) return undefined;
    node = node[part];
  }
  return node;
}

function interpolate(s: string, params?: Record<string, string | number>): string {
  if (!params) return s;
  return s.replace(/\{(\w+)\}/g, (m, name) => (name in params ? String(params[name]) : m));
}

export function translate(lang: Language, key: string, params?: Record<string, string | number>): string {
  const v = lookup(dictionaries[lang], key) ?? lookup(dictionaries.en, key);
  return typeof v === "string" ? interpolate(v, params) : key;
}

/** Plural category name used in locale files: zero | one | few | many. */
export function pluralCategory(lang: Language, n: number): "zero" | "one" | "few" | "many" {
  if (n === 0) return "zero";
  const c = new Intl.PluralRules(lang).select(n);
  if (c === "one") return "one";
  if (c === "few") return "few";
  return "many";
}

/**
 * Merge flat keys (`games.terraria.fields.port`) from a game package into a
 * dictionary. Keys that would overwrite a built-in string, or turn a string
 * into a group, are ignored: package text can only add, never replace
 * built-in text. Keys added earlier by a package (in `owned`) may be updated.
 */
export function mergeStrings(dict: Dict, flat: Record<string, string>, owned: Set<string> = new Set()): void {
  for (const [key, value] of Object.entries(flat)) {
    if (!key.startsWith("games.") || typeof value !== "string") continue;
    const parts = key.split(".");
    let node: Dict = dict;
    let ok = true;
    for (const part of parts.slice(0, -1)) {
      const next = node[part];
      if (next === undefined) node[part] = {};
      else if (typeof next === "string") {
        ok = false;
        break;
      }
      node = node[part] as Dict;
    }
    const leaf = parts[parts.length - 1];
    if (ok && (node[leaf] === undefined || (owned.has(key) && typeof node[leaf] === "string"))) {
      node[leaf] = value;
      owned.add(key);
    }
  }
}

/** Add UI text of installed game packages (lang → flat keys). */
const packageKeys: Record<Language, Set<string>> = { ru: new Set(), en: new Set() };

export function addGameStrings(strings: Record<string, Record<string, string>>): void {
  for (const lang of ["ru", "en"] as const) {
    if (strings[lang]) mergeStrings(dictionaries[lang], strings[lang], packageKeys[lang]);
  }
  revision++;
}

export function t(key: string, params?: Record<string, string | number>): string {
  void revision;
  return translate(current, key, params);
}

/** Optional text: the translation, or null when the key does not exist. */
export function tOpt(key: string): string | null {
  void revision;
  const v = lookup(dictionaries[current], key) ?? lookup(dictionaries.en, key);
  return typeof v === "string" ? v : null;
}

export function tn(key: string, n: number): string {
  return translate(current, `${key}.${pluralCategory(current, n)}`, { n });
}

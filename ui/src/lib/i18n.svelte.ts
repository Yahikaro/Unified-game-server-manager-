// Localization. All UI text comes from locales/*.json; components never
// contain user-facing literals. Language switches live, without reload.

import ru from "../locales/ru.json";
import en from "../locales/en.json";
import type { Language } from "./types";

type Dict = { [k: string]: string | Dict };
export const dictionaries: Record<Language, Dict> = { ru, en };

let current = $state<Language>("ru");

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

export function t(key: string, params?: Record<string, string | number>): string {
  return translate(current, key, params);
}

/** Optional text: the translation, or null when the key does not exist. */
export function tOpt(key: string): string | null {
  const v = lookup(dictionaries[current], key) ?? lookup(dictionaries.en, key);
  return typeof v === "string" ? v : null;
}

export function tn(key: string, n: number): string {
  return translate(current, `${key}.${pluralCategory(current, n)}`, { n });
}

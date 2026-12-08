import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { dictionaries, lookup, pluralCategory, translate } from "./i18n.svelte";

type Dict = { [k: string]: string | Dict };

function keys(d: Dict, prefix = ""): string[] {
  return Object.entries(d).flatMap(([k, v]) => (typeof v === "string" ? [prefix + k] : keys(v, `${prefix}${k}.`)));
}

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) return sourceFiles(p);
    return /\.(svelte|ts)$/.test(name) && !name.endsWith(".test.ts") ? [p] : [];
  });
}

function rustFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) return name === "target" || name === "node_modules" || name === "tests" ? [] : rustFiles(p);
    return name.endsWith(".rs") && name !== "tests.rs" ? [p] : [];
  });
}

const srcDir = join(import.meta.dirname, "..");

describe("locales", () => {
  it("ru and en have exactly the same keys", () => {
    expect(keys(dictionaries.ru).sort()).toEqual(keys(dictionaries.en).sort());
  });

  it("no empty strings", () => {
    for (const lang of ["ru", "en"] as const) {
      for (const k of keys(dictionaries[lang])) expect(translate(lang, k).trim(), `${lang}:${k}`).not.toBe("");
    }
  });

  it("every literal key used in components exists", () => {
    const used = new Set<string>();
    for (const f of sourceFiles(srcDir)) {
      const text = readFileSync(f, "utf8");
      for (const m of text.matchAll(/\bt\(\s*"([a-z0-9_.\-]+)"/gi)) used.add(m[1]);
      for (const m of text.matchAll(/\btn\(\s*"([a-z0-9_.\-]+)"/gi)) used.add(`${m[1]}.zero`);
    }
    expect(used.size).toBeGreaterThan(10);
    for (const k of used) expect(typeof lookup(dictionaries.ru, k), k).toBe("string");
  });

  it("every literal i18n key in Rust adapters exists", () => {
    const crates = join(import.meta.dirname, "..", "..", "..", "crates");
    const used = new Set<string>();
    for (const f of rustFiles(crates)) {
      const text = readFileSync(f, "utf8");
      for (const m of text.matchAll(/"((?:games|backup|backups|diag|config|errors)\.[a-z0-9_\-]+(?:\.[a-z0-9_\-]+)+)"/g)) used.add(m[1]);
    }
    expect(used.size).toBeGreaterThan(10);
    for (const k of used) expect(typeof lookup(dictionaries.ru, k), k).toBe("string");
  });

  it("Project Zomboid texts exist in both languages", () => {
    for (const lang of ["ru", "en"] as const) {
      const d = dictionaries[lang];
      for (const k of ["title", "config.public_name", "config.memory_mb", "console.save", "limitations.no_save_freeze"]) {
        expect(typeof lookup(d, `games.project-zomboid.${k}`), `${lang}:${k}`).toBe("string");
      }
    }
  });

  it("components contain no Cyrillic literals (all text lives in locales)", () => {
    for (const f of sourceFiles(srcDir)) {
      if (f.includes("locales")) continue;
      const text = readFileSync(f, "utf8").replace(/\/\/.*$/gm, "").replace(/<!--[\s\S]*?-->/g, "");
      expect(/[а-яё]/i.test(text), f).toBe(false);
    }
  });
});

describe("plurals", () => {
  it("russian categories", () => {
    expect(pluralCategory("ru", 0)).toBe("zero");
    expect(pluralCategory("ru", 1)).toBe("one");
    expect(pluralCategory("ru", 3)).toBe("few");
    expect(pluralCategory("ru", 5)).toBe("many");
    expect(pluralCategory("ru", 21)).toBe("one");
    expect(pluralCategory("ru", 11)).toBe("many");
  });

  it("interpolates", () => {
    expect(translate("ru", "library.servers_count.few", { n: 3 })).toBe("3 сервера");
    expect(translate("en", "settings.about.version", { v: "1.0" })).toBe("Version 1.0");
  });
});

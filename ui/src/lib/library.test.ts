import { describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { countByFilter, groupOf, matches, monogram, sortTiles, visibleTiles } from "./library";
import { mergeStrings } from "./i18n.svelte";
import type { LibraryTile, TileState } from "./types";

const root = join(import.meta.dirname, "../../..");
const catalog = JSON.parse(readFileSync(join(root, "catalog/catalog.json"), "utf8")) as { games: { id: string; glyph: string }[] };
const glyphSource = readFileSync(join(import.meta.dirname, "../components/GameGlyph.svelte"), "utf8");

function tile(id: string, state: TileState, extra: Partial<LibraryTile> = {}): LibraryTile {
  return {
    id,
    title: { en: id, ru: null },
    accent: "#808080",
    glyph: "cube",
    tags: [],
    state,
    installed_version: null,
    available_version: null,
    download_size: null,
    server_count: 0,
    ...extra,
  };
}

describe("game glyphs", () => {
  it("every glyph named in the catalog is drawn", () => {
    for (const g of catalog.games) expect(glyphSource, `${g.id}: ${g.glyph}`).toMatch(new RegExp(`\\n\\s+${g.glyph}:`));
  });
});

describe("library tiles", () => {
  it("groups states honestly", () => {
    expect(groupOf("ready")).toBe("ready");
    expect(groupOf("update_available")).toBe("ready");
    expect(groupOf("available")).toBe("available");
    for (const s of ["planned", "unsupported_platform", "needs_app_update"] as const) expect(groupOf(s)).toBe("soon");
  });

  it("puts playable games first, busiest first, then installable, then the rest A-Z", () => {
    const sorted = sortTiles(
      [tile("zeta", "planned"), tile("alpha", "planned"), tile("terraria", "available"), tile("mc", "ready", { server_count: 1 }), tile("vh", "ready", { server_count: 3 })],
      "en",
    );
    expect(sorted.map((t) => t.id)).toEqual(["vh", "mc", "terraria", "alpha", "zeta"]);
  });

  it("searches titles in both languages, ids and tags, ignoring case and punctuation", () => {
    const t = tile("7-days-to-die", "planned", { title: { en: "7 Days to Die", ru: "7 дней до смерти" }, tags: ["survival"] });
    expect(matches(t, "days DIE")).toBe(true);
    expect(matches(t, "смерти")).toBe(true);
    expect(matches(t, "survival")).toBe(true);
    expect(matches(t, "minecraft")).toBe(false);
    expect(matches(tile("dont-starve-together", "planned", { title: { en: "Don't Starve Together" } }), "dont starve")).toBe(true);
  });

  it("filters and counts", () => {
    const all = [tile("a", "ready"), tile("b", "available"), tile("c", "planned"), tile("d", "planned")];
    expect(countByFilter(all)).toEqual({ all: 4, ready: 1, available: 1, soon: 2 });
    expect(visibleTiles(all, "soon", "", "ru").map((t) => t.id)).toEqual(["c", "d"]);
  });

  it("makes monograms", () => {
    expect(monogram("Minecraft: Java Edition")).toBe("MJ");
    expect(monogram("Rust")).toBe("RU");
  });
});

describe("package strings", () => {
  it("add game text but never replace built-in text", () => {
    const dict = { games: { "minecraft-java": { title: "Minecraft" } }, library: { title: "Servers" } };
    const owned = new Set<string>();
    mergeStrings(
      dict,
      {
        "games.terraria.title": "Terraria",
        "games.terraria.fields.port": "Port",
        "games.minecraft-java.title": "Hijacked",
        "library.title": "Hijacked",
        "games.minecraft-java.title.x": "Bad",
      },
      owned,
    );
    expect(dict.games["minecraft-java"].title).toBe("Minecraft");
    expect(dict.library.title).toBe("Servers");
    expect((dict.games as Record<string, unknown>).terraria).toEqual({ title: "Terraria", fields: { port: "Port" } });
    // A package update may change its own text.
    mergeStrings(dict, { "games.terraria.title": "Terraria 2" }, owned);
    expect((dict.games as Record<string, Record<string, unknown>>).terraria.title).toBe("Terraria 2");
  });
});

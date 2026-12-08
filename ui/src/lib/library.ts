// Pure helpers for the library screen: grouping, filtering, titles.

import type { Language, LibraryTile, TileState } from "./types";

export type Filter = "all" | "ready" | "available" | "soon";

export const filters: Filter[] = ["all", "ready", "available", "soon"];

/** Which filter group a tile belongs to. */
export function groupOf(state: TileState): Exclude<Filter, "all"> {
  switch (state) {
    case "ready":
    case "installed":
    case "update_available":
      return "ready";
    case "available":
      return "available";
    default:
      return "soon";
  }
}

const groupOrder: Record<Exclude<Filter, "all">, number> = { ready: 0, available: 1, soon: 2 };

export function tileTitle(tile: Pick<LibraryTile, "title">, lang: Language): string {
  return (lang === "ru" ? tile.title.ru : null) || tile.title.en;
}

/** Ready games first (busiest first), then installable, then the rest; A–Z inside. */
export function sortTiles(tiles: LibraryTile[], lang: Language): LibraryTile[] {
  return [...tiles].sort((a, b) => {
    const g = groupOrder[groupOf(a.state)] - groupOrder[groupOf(b.state)];
    if (g !== 0) return g;
    if (b.server_count !== a.server_count) return b.server_count - a.server_count;
    return tileTitle(a, lang).localeCompare(tileTitle(b, lang), lang);
  });
}

/** Case- and accent-insensitive search over title (both languages), id and tags. */
export function matches(tile: LibraryTile, query: string): boolean {
  const norm = (s: string) =>
    s
      .toLocaleLowerCase()
      .normalize("NFD")
      .replace(/\p{M}/gu, "")
      .replace(/[^\p{L}\p{N}]+/gu, " ")
      .trim();
  const q = norm(query);
  if (!q) return true;
  const hay = norm([tile.title.en, tile.title.ru ?? "", tile.id.replace(/-/g, " "), ...tile.tags].join(" "));
  return q.split(" ").every((w) => hay.includes(w));
}

export function visibleTiles(tiles: LibraryTile[], filter: Filter, query: string, lang: Language): LibraryTile[] {
  return sortTiles(
    tiles.filter((t) => (filter === "all" || groupOf(t.state) === filter) && matches(t, query)),
    lang,
  );
}

export function countByFilter(tiles: LibraryTile[]): Record<Filter, number> {
  const c: Record<Filter, number> = { all: tiles.length, ready: 0, available: 0, soon: 0 };
  for (const t of tiles) c[groupOf(t.state)]++;
  return c;
}

/** Two letters for a tile without a glyph. */
export function monogram(title: string): string {
  const words = title.split(/[\s:]+/).filter((w) => /\p{L}|\p{N}/u.test(w));
  return (words.length > 1 ? words[0][0] + words[1][0] : title.replace(/\s/g, "").slice(0, 2)).toUpperCase();
}

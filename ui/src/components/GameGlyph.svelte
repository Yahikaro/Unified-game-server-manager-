<script lang="ts" module>
  // UGSM's own pictograms for game tiles, in the same 24px stroke style as
  // Icon.svelte. They hint at a genre or theme and are deliberately NOT the
  // games' logos or art (those are trademarks we have no licence for).
  // Names are referenced by catalog/catalog.json (`glyph`).
  const paths: Record<string, string> = {
    cube: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9",
    axe: "M4 20l11-11M12.5 6.5c1.8-2.2 4.6-3 7-2.5.5 2.4-.3 5.2-2.5 7z",
    skull:
      "M12 3a7 7 0 0 0-7 7c0 2.6 1.3 4.2 3 5.2V19h8v-3.8c1.7-1 3-2.6 3-5.2a7 7 0 0 0-7-7zM8.25 11a1.25 1.25 0 1 0 2.5 0 1.25 1.25 0 1 0-2.5 0M13.25 11a1.25 1.25 0 1 0 2.5 0 1.25 1.25 0 1 0-2.5 0M10.5 19v-2M13.5 19v-2",
    tree: "M12 3l5 6h-3l4 5h-3l3 4H6l3-4H6l4-5H7zM12 18v3",
    paw: "M12 13c-2.5 0-4.5 2.2-4.5 4.2 0 1.6 1.4 2.3 2.8 1.9 1.1-.3 2.3-.3 3.4 0 1.4.4 2.8-.3 2.8-1.9 0-2-2-4.2-4.5-4.2zM4.5 10.5a1.5 1.8 0 1 0 3 0 1.5 1.8 0 1 0-3 0M8.5 6.5a1.5 1.8 0 1 0 3 0 1.5 1.8 0 1 0-3 0M12.5 6.5a1.5 1.8 0 1 0 3 0 1.5 1.8 0 1 0-3 0M16.5 10.5a1.5 1.8 0 1 0 3 0 1.5 1.8 0 1 0-3 0",
    gear: "M12 6a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM12 9.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM12 2.5V6M12 18v3.5M2.5 12H6M18 12h3.5M5.3 5.3l2.4 2.4M16.3 16.3l2.4 2.4M5.3 18.7l2.4-2.4M16.3 7.7l2.4-2.4",
    ghost: "M6 20V10a6 6 0 0 1 12 0v10l-2-1.5-2 1.5-2-1.5-2 1.5-2-1.5zM10 10h.01M14 10h.01",
    crosshair: "M12 5a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM12 2.5v5M12 16.5v5M2.5 12h5M16.5 12h5M12 12h.01",
    flame:
      "M12 21c-3.5 0-6-2.4-6-5.6 0-3.4 2.6-5.3 3.6-8.4 2.3 1.3 3.4 3.3 3.4 5 1-.7 1.6-1.8 1.7-3 1.9 1.6 3.3 4 3.3 6.4 0 3.2-2.5 5.6-6 5.6z",
    pickaxe: "M4 10c3.5-4.5 12.5-4.5 16 0M12 6.6V21",
    mask: "M4 6c3 1.2 13 1.2 16 0v5c0 5-4 9-8 9s-8-4-8-9zM7.5 11.5c1-.8 2.5-.8 3.5 0M13 11.5c1-.8 2.5-.8 3.5 0M10 16c1.2.8 2.8.8 4 0",
    sword: "M19 3.5l-9.5 9.5M19 3.5h1.5V5M7 11l6 6M8.5 15.5L4.5 19.5",
    rocket:
      "M12 2.5c3.2 2.6 4.6 6.3 4 11L14 16h-4l-2-2.5c-.6-4.7.8-8.4 4-11zM12 8.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3zM8 13.5l-2.5 2.5v3l3-1.5M16 13.5l2.5 2.5v3l-3-1.5M12 16v4",
    planet:
      "M12 6a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM5.2 14.4C2.9 16.1 2.3 17.6 3.4 18.3c1.7 1.1 7.1-.9 11.9-4.6 4.8-3.7 6.9-7.5 5.2-8.5-.9-.5-2.5 0-4.4 1.2",
    anchor:
      "M12 3a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM12 7v14M8.5 10h7M5 13.5c0 4 3.5 7.5 7 7.5s7-3.5 7-7.5M3.5 15L5 13.5 6.5 15M17.5 15l1.5-1.5 1.5 1.5",
    wheel: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 10a2 2 0 1 0 0 4 2 2 0 0 0 0-4zM3.3 10.5l6.7 1.2M20.7 10.5l-6.7 1.2M12 14v6.8",
    truck: "M3 6.5h11v9.5H3zM14 9.5h4l3 3.5v3h-7M5 18a1.75 1.75 0 1 0 3.5 0 1.75 1.75 0 1 0-3.5 0M15.5 18a1.75 1.75 0 1 0 3.5 0 1.75 1.75 0 1 0-3.5 0",
    flask: "M8.5 3h7M10 3v6L4.6 18.4A1.7 1.7 0 0 0 6.1 21h11.8a1.7 1.7 0 0 0 1.5-2.6L14 9V3M7 15.5h10",
    shield: "M12 3l7 3v5c0 4.5-3 8.2-7 10-4-1.8-7-5.5-7-10V6zM12 7.5v9M8.5 11.5h7",
    leaf: "M5 19c0-8 5-14 15-15-1 10-7 15-15 15zM5 19l8.5-8.5",
  };
  export const glyphNames = Object.keys(paths);
  export function hasGlyph(name: string): boolean {
    return name in paths;
  }
</script>

<script lang="ts">
  let { name, size = 24, stroke = 1.6 }: { name: string; size?: number; stroke?: number } = $props();
</script>

{#if name in paths}
  <svg
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width={stroke}
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"><path d={paths[name]} /></svg>
{/if}

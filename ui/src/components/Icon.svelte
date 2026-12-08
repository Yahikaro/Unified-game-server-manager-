<script lang="ts" module>
  // One consistent 24px stroke icon set (1.75 stroke, round joins).
  const paths: Record<string, string> = {
    library:
      "M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v3A1.5 1.5 0 0 1 18.5 10h-13A1.5 1.5 0 0 1 4 8.5zM4 15.5A1.5 1.5 0 0 1 5.5 14h13a1.5 1.5 0 0 1 1.5 1.5v3a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5zM7.5 7h.01M7.5 17h.01M11 7h5M11 17h5",
    mods: "M10 4h4v2.5a1.5 1.5 0 1 0 3 0V4h3v6h-2.5a1.5 1.5 0 1 0 0 3H20v7h-6v-2.5a1.5 1.5 0 1 0-3 0V20H4v-7h2.5a1.5 1.5 0 1 0 0-3H4V4h6",
    monitoring: "M3 12h4l2.5-6 5 12 2.5-6h4",
    diagnostics: "M9 4v5a3 3 0 0 0 6 0V4M12 12v3a4 4 0 0 0 8 0v-1M20 12a1.5 1.5 0 1 0 0-.01M7 4h4M13 4h4",
    backups: "M4 12a8 8 0 1 0 2.4-5.7M4 4v4h4M12 8v4l3 2",
    settings:
      "M5 7h8M17 7h2M5 17h2M11 17h8M15 5v4M9 15v4M5 12h3M12 12h7M10 10v4",
    folder: "M4 7.5A1.5 1.5 0 0 1 5.5 6H10l2 2h6.5A1.5 1.5 0 0 1 20 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 17.5z",
    trash: "M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12",
    power: "M12 4v8M7.5 7.5a6 6 0 1 0 9 0",
    info: "M12 11v5M12 8h.01M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z",
    check: "M5 12.5l4.5 4.5L19 7.5",
    warn: "M12 9v4M12 16.5h.01M10.3 4.6 3.2 17a2 2 0 0 0 1.7 3h14.2a2 2 0 0 0 1.7-3L13.7 4.6a2 2 0 0 0-3.4 0z",
    fail: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM9 9l6 6M15 9l-6 6",
    skip: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM8 12h8",
    restart: "M20 12a8 8 0 1 1-2.4-5.7M20 4v4h-4",
    undo: "M9 14 4 9l5-5M4 9h10.5a5.5 5.5 0 0 1 0 11H11",
    shield: "M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z",
    plus: "M12 5v14M5 12h14",
    download: "M12 4v11M7.5 10.5 12 15l4.5-4.5M5 19h14",
    refresh: "M19 12a7 7 0 1 1-2.05-4.95M19 4v4h-4",
    unplug: "M8 4v4M16 4v4M6 8h12v3a6 6 0 0 1-12 0zM12 17v3M4 4l16 16",
  };
  export type IconName = keyof typeof paths;
</script>

<script lang="ts">
  let { name, size = 20 }: { name: string; size?: number } = $props();
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.75"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={paths[name]} /></svg>

<script lang="ts" module>
  export interface ChartSeries {
    label: string;
    /** CSS colour, e.g. "var(--c-accent)". */
    color: string;
    /** Aligned with `times`; null leaves a gap. */
    values: (number | null)[];
  }

  /** Rounds an auto-scale maximum up to 1, 2 or 5 × 10^n so gridlines land on readable values. */
  export function niceMax(v: number): number {
    if (!(v > 0)) return 1;
    const p = 10 ** Math.floor(Math.log10(v));
    for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= v) return m * p;
    return 10 * p;
  }
</script>

<script lang="ts">
  import { t } from "../lib/i18n.svelte";

  let {
    times,
    series,
    from,
    to,
    title,
    rangeLabel,
    format,
    min = 0,
    max,
    gapMs,
  }: {
    times: number[];
    series: ChartSeries[];
    from: number;
    to: number;
    title: string;
    rangeLabel: string;
    format: (v: number) => string;
    min?: number;
    /** Fixed top of the scale (e.g. 100 for %); auto when omitted. */
    max?: number;
    /** Consecutive points further apart than this are not joined. */
    gapMs: number;
  } = $props();

  // One pass over the data per update: scale, paths and the text summary.
  const model = $derived.by(() => {
    let peak = 0;
    let points = 0;
    for (const s of series)
      for (const v of s.values)
        if (v !== null) {
          points++;
          if (v > peak) peak = v;
        }
    const top = max ?? niceMax(peak * 1.1);
    const span = top - min || 1;
    const dx = to - from || 1;
    const x = (ts: number) => (((ts - from) / dx) * 100).toFixed(2);
    const y = (v: number) => (100 - ((Math.min(Math.max(v, min), top) - min) / span) * 100).toFixed(2);

    const lines = series.map((s) => {
      let line = "";
      let area = "";
      let runStart = -1;
      let prevT = -Infinity;
      let lastX = "";
      const close = () => {
        if (runStart >= 0) area += `L${lastX} 100L${x(times[runStart])} 100Z`;
        runStart = -1;
      };
      for (let i = 0; i < times.length; i++) {
        const v = s.values[i];
        if (v === null || v === undefined || times[i] < from) {
          close();
          continue;
        }
        const px = x(times[i]);
        const seg = `${px} ${y(v)}`;
        if (runStart < 0 || times[i] - prevT > gapMs) {
          close();
          runStart = i;
          line += `M${seg}`;
          area += `M${px} 100L${seg}`;
        } else {
          line += `L${seg}`;
          area += `L${seg}`;
        }
        prevT = times[i];
        lastX = px;
      }
      close();
      return { color: s.color, line, area };
    });

    const summary =
      points === 0
        ? t("monitoring.chart_empty", { title })
        : t("monitoring.chart_summary", {
            title,
            range: rangeLabel,
            series: series
              .map((s) => {
                const vals = s.values.filter((v): v is number => v !== null);
                if (vals.length === 0) return null;
                return t("monitoring.chart_series", { label: s.label, now: format(vals[vals.length - 1]), max: format(Math.max(...vals)) });
              })
              .filter(Boolean)
              .join("; "),
          });

    return { lines, top, points, summary };
  });
</script>

<div class="chart">
  <svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label={model.summary}>
    {#each [0, 25, 50, 75] as gy (gy)}
      <line x1="0" x2="100" y1={gy} y2={gy} class="grid" vector-effect="non-scaling-stroke" />
    {/each}
    <line x1="0" x2="100" y1="100" y2="100" class="base" vector-effect="non-scaling-stroke" />
    {#each model.lines as l, i (i)}
      <path d={l.area} style:fill={l.color} class="area" />
      <path d={l.line} style:stroke={l.color} class="line" vector-effect="non-scaling-stroke" />
    {/each}
  </svg>
  <span class="scale" aria-hidden="true">{format(model.top)}</span>
  {#if model.points < 2}
    <span class="waiting">{t("monitoring.waiting")}</span>
  {/if}
</div>

<style>
  .chart {
    position: relative;
    height: 140px;
  }

  svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  .grid {
    stroke: var(--c-line);
    stroke-width: 1;
  }

  .base {
    stroke: var(--c-line-strong);
    stroke-width: 1;
  }

  .area {
    opacity: 0.08;
    stroke: none;
  }

  .line {
    fill: none;
    stroke-width: 2;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  .scale {
    position: absolute;
    top: 0;
    left: 0;
    padding-right: var(--s-2);
    font-size: var(--fs-xs);
    line-height: 1;
    color: var(--c-text-3);
    background: var(--c-surface);
    font-variant-numeric: tabular-nums;
    transform: translateY(-50%);
  }

  .waiting {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    font-size: var(--fs-sm);
    color: var(--c-text-3);
  }
</style>

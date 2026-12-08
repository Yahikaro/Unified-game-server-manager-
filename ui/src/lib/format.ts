import { translate } from "./i18n.svelte";

const UNIT_KEYS = ["b", "kb", "mb", "gb"] as const;

export function formatBytes(bytes: number, lang: "ru" | "en"): string {
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < UNIT_KEYS.length - 1) {
    v /= 1024;
    i++;
  }
  const n = new Intl.NumberFormat(lang, { maximumFractionDigits: i === 0 ? 0 : 1 }).format(v);
  return `${n} ${translate(lang, `units.bytes.${UNIT_KEYS[i]}`)}`;
}

/** Bytes per second, e.g. "1.7 MB/s". */
export function formatRate(bps: number, lang: "ru" | "en"): string {
  return `${formatBytes(bps, lang)}${translate(lang, "units.per_second")}`;
}

/** Percent of 0..=100 with locale spacing; one decimal below 10. */
export function formatPercent(v: number, lang: "ru" | "en"): string {
  const clamped = Math.max(0, Math.min(100, v));
  return new Intl.NumberFormat(lang, { style: "percent", maximumFractionDigits: clamped < 10 ? 1 : 0 }).format(clamped / 100);
}

export function formatCelsius(v: number, lang: "ru" | "en"): string {
  return new Intl.NumberFormat(lang, { style: "unit", unit: "celsius", maximumFractionDigits: 0 }).format(v);
}

/** Used and total memory in the unit of the total: { used: "18.2", total: "32 GB" }. */
export function formatMemoryPair(used: number, total: number, lang: "ru" | "en"): { used: string; total: string } {
  let i = 0;
  let div = 1;
  while (total / div >= 1024 && i < UNIT_KEYS.length - 1) {
    div *= 1024;
    i++;
  }
  const nf = (v: number) => new Intl.NumberFormat(lang, { maximumFractionDigits: i === 0 ? 0 : 1 }).format(v);
  return { used: nf(used / div), total: `${nf(total / div)} ${translate(lang, `units.bytes.${UNIT_KEYS[i]}`)}` };
}

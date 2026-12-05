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

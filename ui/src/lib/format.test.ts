import { expect, it } from "vitest";
import { formatBytes, formatCelsius, formatMemoryPair, formatPercent, formatRate } from "./format";

const nbsp = (s: string) => s.replace(/[  ]/g, " ");

it("formats bytes per language", () => {
  expect(formatBytes(512, "en")).toBe("512 B");
  expect(formatBytes(18230, "en")).toBe("17.8 KB");
  expect(formatBytes(18230, "ru")).toBe("17,8 КБ");
});

it("formats rates", () => {
  expect(formatRate(1782579, "en")).toBe("1.7 MB/s");
  expect(formatRate(1782579, "ru")).toBe("1,7 МБ/с");
  expect(formatRate(0, "en")).toBe("0 B/s");
});

it("formats percent with locale spacing and clamps", () => {
  expect(nbsp(formatPercent(38.4, "ru"))).toBe("38 %");
  expect(formatPercent(38.4, "en")).toBe("38%");
  expect(formatPercent(4.25, "en")).toBe("4.3%");
  expect(formatPercent(140, "en")).toBe("100%");
  expect(formatPercent(-3, "en")).toBe("0%");
});

it("formats celsius", () => {
  expect(nbsp(formatCelsius(61.2, "ru"))).toBe("61 °C");
  expect(formatCelsius(61.2, "en")).toBe("61°C");
});

it("formats memory in the unit of the total", () => {
  const gib = 1024 ** 3;
  expect(formatMemoryPair(18.2 * gib, 32 * gib, "ru")).toEqual({ used: "18,2", total: "32 ГБ" });
  expect(formatMemoryPair(512 * 1024 ** 2, 32 * gib, "en")).toEqual({ used: "0.5", total: "32 GB" });
});

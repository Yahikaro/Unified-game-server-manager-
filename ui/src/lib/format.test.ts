import { expect, it } from "vitest";
import { formatBytes } from "./format";

it("formats bytes per language", () => {
  expect(formatBytes(512, "en")).toBe("512 B");
  expect(formatBytes(18230, "en")).toBe("17.8 KB");
  expect(formatBytes(18230, "ru")).toBe("17,8 КБ");
});

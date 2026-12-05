// Build ugsm-host and place it where Tauri's `externalBin` expects it:
// src-tauri/binaries/ugsm-host-<target-triple>[.exe]
// Usage: node scripts/prepare-host.mjs [--release]
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const release = process.argv.includes("--release");
const triple = execFileSync("rustc", ["-vV"], { encoding: "utf8" }).match(/^host: (\S+)$/m)[1];
const ext = process.platform === "win32" ? ".exe" : "";

execFileSync("cargo", ["build", "-p", "ugsm-host", "--bin", "ugsm-host", ...(release ? ["--release"] : [])], {
  cwd: root,
  stdio: "inherit",
});
const built = join(root, "target", release ? "release" : "debug", `ugsm-host${ext}`);
const dest = join(root, "src-tauri", "binaries", `ugsm-host-${triple}${ext}`);
mkdirSync(dirname(dest), { recursive: true });
copyFileSync(built, dest);
console.log(`ugsm-host -> ${dest}`);

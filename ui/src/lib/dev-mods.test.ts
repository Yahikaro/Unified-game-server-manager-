import { describe, expect, it } from "vitest";
import { devMods } from "./dev-mods";
import type { ApplyOutcome, ApplyPlan, HistoryEntry, InstalledMods, ModSearchPage } from "./types";

// The dev backend backs screenshots and manual review; keep its flows honest.
describe("dev mods backend", () => {
  const mc = "mc-friends";
  const fabric = { source: "modrinth", project: "P7dR8mSH" };
  const lithium = { source: "modrinth", project: "gvQqBUqZ" };

  it("searches only what the server can use and marks installed mods", async () => {
    const page = (await devMods("mods_search", { serverId: mc, query: { query: "", offset: 0, limit: 20 } }, false)) as ModSearchPage;
    expect(page.hits.length).toBeGreaterThan(0);
    expect(page.hits.every((h) => h.ref.source === "modrinth" && h.side !== "client")).toBe(true);
    expect(page.hits.find((h) => h.ref.project === "fQEb0iXm")?.installed).toBe(false);
    expect(page.hits.find((h) => h.ref.project === "gvQqBUqZ")?.installed).toBe(true);
    await expect(devMods("mods_search", { serverId: "pz-knox", query: { query: "", offset: 0, limit: 20 } }, false)).rejects.toMatchObject({
      code: "unsupported",
    });
  });

  it("blocks a plan that breaks a dependency", async () => {
    const plan = (await devMods("mods_plan", { serverId: mc, changes: [{ op: "remove", key: fabric }] }, false)) as ApplyPlan;
    expect(plan.issues.some((i) => i.code === "missing_dependency" && i.level === "error")).toBe(true);
    await expect(devMods("mods_apply", { serverId: mc, changes: [{ op: "remove", key: fabric }] }, false)).rejects.toMatchObject({
      code: "mods_plan_blocked",
    });
  });

  it("applies an update, records history, and undoes it", async () => {
    const changes = [{ op: "update", key: lithium, to: null }];
    const out = (await devMods("mods_apply", { serverId: mc, changes }, false)) as ApplyOutcome;
    expect(out.status).toBe("applied");
    const label = async () =>
      ((await devMods("mods_installed", { serverId: mc }, false)) as InstalledMods).mods.find((m) => m.ref.project === lithium.project)!
        .version_label;
    expect(await label()).toBe("0.14.4");
    const hist = (await devMods("mods_history", { serverId: mc, limit: 1 }, false)) as HistoryEntry[];
    expect(hist[0]).toMatchObject({ action: "update", from_version: "0.14.3", to_version: "0.14.4", backup_path: out.backup_dir });
    await devMods("mods_undo", { serverId: mc, backupDir: out.backup_dir }, false);
    expect(await label()).toBe("0.14.3");
  }, 10_000);

  it("servers without mod support are refused", async () => {
    await expect(devMods("mods_installed", { serverId: "test-1" }, false)).rejects.toMatchObject({ code: "unsupported" });
  });
});

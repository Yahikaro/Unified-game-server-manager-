// In-memory stand-in for the mods/collections commands, used only outside
// Tauri (see dev-backend.ts). Applying changes mutates this state and writes
// history, so the Mods screen can be reviewed end to end in a browser.

import type {
  ApplyOutcome,
  ApplyPlan,
  CollectionApplyPlan,
  CollectionSummary,
  Dependency,
  FileOp,
  HistoryAction,
  HistoryEntry,
  InstalledMod,
  ModChange,
  ModCollection,
  ModIssue,
  ModKey,
  ModServer,
  Side,
  ClientDelivery,
  UpdateInfo,
} from "./types";

const BACKUPS = "C:\\Users\\you\\Documents\\UGSM Backups";
const DOCS = "C:\\Users\\you\\Documents";

interface CatalogEntry {
  source: string;
  project: string;
  name: string;
  slug: string;
  latest: string;
  side: Side;
  delivery: ClientDelivery;
  deps: Dependency[];
  load_after?: string[];
  pzId?: string;
}

interface DevServer {
  info: ModServer;
  game_version: string | null;
  loader: string | null;
  mods: InstalledMod[];
}

// ---- helpers ----

function hex(seed: string, len = 64): string {
  let h = 2166136261;
  let out = "";
  while (out.length < len) {
    for (let i = 0; i < seed.length; i++) h = Math.imul(h ^ seed.charCodeAt(i), 16777619);
    seed += "#";
    out += (h >>> 0).toString(16).padStart(8, "0");
  }
  return out.slice(0, len);
}

const keyOf = (m: { ref: ModKey } | ModKey): string => {
  const k = "ref" in m ? m.ref : m;
  return `${k.source}:${k.project}`;
};
const clone = <T>(v: T): T => structuredClone(v);
const req = (source: string, project: string): Dependency => ({ target: { source, project, version: null }, kind: "required" });

function err(code: string, message = code): never {
  throw { code, message };
}

function delay<T>(v: T, ms = 120): Promise<T> {
  return new Promise((r) => setTimeout(() => r(v), ms));
}

// ---- catalog: what "the source" knows about projects ----

const catalog: CatalogEntry[] = [
  { source: "modrinth", project: "P7dR8mSH", name: "Fabric API", slug: "fabric-api", latest: "0.119.2+1.21.4", side: "both", delivery: "manual", deps: [] },
  { source: "modrinth", project: "gvQqBUqZ", name: "Lithium", slug: "lithium-fabric", latest: "0.14.4", side: "server", delivery: "not_needed", deps: [] },
  { source: "modrinth", project: "uXXizFIs", name: "FerriteCore", slug: "ferritecore", latest: "7.1.1", side: "server", delivery: "not_needed", deps: [] },
  { source: "modrinth", project: "9eGKb6K1", name: "Simple Voice Chat", slug: "voicechat-fabric", latest: "2.5.28", side: "both", delivery: "manual", deps: [req("modrinth", "P7dR8mSH")] },
  { source: "modrinth", project: "AANobbMI", name: "Sodium", slug: "sodium-fabric", latest: "0.6.9", side: "client", delivery: "manual", deps: [] },
  { source: "modrinth", project: "fALzjamp", name: "Chunky", slug: "Chunky-Fabric", latest: "1.4.29", side: "server", delivery: "not_needed", deps: [] },
  { source: "modrinth", project: "l6YH9Als", name: "spark", slug: "spark-fabric", latest: "1.10.124", side: "server", delivery: "not_needed", deps: [req("modrinth", "P7dR8mSH")] },
  { source: "modrinth", project: "fQEb0iXm", name: "Krypton", slug: "krypton", latest: "0.2.8", side: "server", delivery: "not_needed", deps: [] },
  { source: "modrinth", project: "LNytGWDc", name: "Create", slug: "create", latest: "0.5.1-j", side: "both", delivery: "manual", deps: [] },
  // Project Zomboid: keys are `<workshop item>/<Mod ID>` like the real adapter.
  { source: "steam-workshop", project: "2169435993/modoptions", name: "Mod Options", slug: "", latest: "1.6", side: "both", delivery: "automatic", deps: [], pzId: "modoptions" },
  { source: "steam-workshop", project: "2297098490/GunFighter_Mod", name: "Arsenal(26) GunFighter", slug: "", latest: "2.1", side: "both", delivery: "automatic", deps: [], pzId: "GunFighter_Mod" },
  {
    source: "steam-workshop",
    project: "2200148440/Brita",
    name: "Brita's Weapon Pack",
    slug: "",
    latest: "3.0",
    side: "both",
    delivery: "automatic",
    deps: [req("steam-workshop", "2297098490/GunFighter_Mod")],
    load_after: ["2297098490/GunFighter_Mod"],
    pzId: "Brita",
  },
  { source: "steam-workshop", project: "2875848298/CommonSense", name: "Common Sense", slug: "", latest: "1.2", side: "both", delivery: "automatic", deps: [], pzId: "CommonSense" },
  { source: "steam-workshop", project: "2313387159/BetterSorting", name: "Better Sorting", slug: "", latest: "1.0", side: "both", delivery: "automatic", deps: [], pzId: "BetterSorting" },
  { source: "steam-workshop", project: "3619862853/ZombieBuddy", name: "ZombieBuddy (Java mod loader)", slug: "", latest: "0.9", side: "both", delivery: "manual", deps: [], pzId: "ZombieBuddy" },
];

const findCat = (k: ModKey) => catalog.find((c) => c.source === k.source && c.project === k.project);
const nameOf = (k: ModKey, mods: InstalledMod[] = []) =>
  mods.find((m) => keyOf(m) === keyOf(k))?.display_name ?? findCat(k)?.name ?? k.project;

function fileFor(c: CatalogEntry, label: string): string {
  return `mods/${c.slug}-${label}.jar`;
}

// Source version id -> human label, filled as versions are "seen".
const versionLabels = new Map<string, string>();

function fromCatalog(c: CatalogEntry, label = c.latest, enabled = true): InstalledMod {
  versionLabels.set(hex(c.project + label, 8), label);
  const path = fileFor(c, label) + (enabled || c.source !== "modrinth" ? "" : ".disabled");
  // Workshop mods: UGSM writes only the server ini, the server downloads the files itself.
  const files = c.source === "steam-workshop" ? [] : [{ path, sha256: hex(path), size: 40_000 + (parseInt(hex(path, 4), 16) % 900_000) }];
  return {
    ref: { source: c.source, project: c.project, version: hex(c.project + label, 8) },
    display_name: c.name,
    version_label: label,
    files,
    side: c.side,
    client_delivery: c.delivery,
    enabled,
    deps: clone(c.deps),
    origin: "ugsm",
    load_after: c.load_after ?? [],
    load_before: [],
  };
}

function cat(project: string): CatalogEntry {
  return catalog.find((c) => c.project === project)!;
}

// ---- servers ----

function initServers(): DevServer[] {
  const tweaks: InstalledMod = {
    ref: { source: "local", project: "custom-tweaks-1.2.jar", version: null },
    display_name: "custom-tweaks",
    version_label: null,
    files: [{ path: "mods/custom-tweaks-1.2.jar", sha256: hex("tweaks"), size: 18_432 }],
    side: "unknown",
    client_delivery: "unknown",
    enabled: true,
    deps: [],
    origin: "found_on_disk",
    load_after: [],
    load_before: [],
  };
  const sorting = { ...fromCatalog(cat("2313387159/BetterSorting")), origin: "found_on_disk" as const };
  return [
    {
      info: {
        id: "mc-friends",
        name: "Friends SMP",
        game_id: "minecraft-java",
        mods_supported: true,
        load_order_supported: false,
        sources: ["modrinth", "local"],
      },
      game_version: "1.21.4",
      loader: "fabric",
      mods: [
        fromCatalog(cat("P7dR8mSH")),
        fromCatalog(cat("gvQqBUqZ"), "0.14.3"),
        fromCatalog(cat("uXXizFIs")),
        fromCatalog(cat("9eGKb6K1"), "2.5.27"),
        fromCatalog(cat("AANobbMI")),
        fromCatalog(cat("fALzjamp"), "1.4.27"),
        fromCatalog(cat("l6YH9Als"), "1.10.124", false),
        tweaks,
      ],
    },
    {
      info: {
        id: "pz-knox",
        name: "Knox County",
        game_id: "project-zomboid",
        mods_supported: true,
        load_order_supported: true,
        sources: ["steam-workshop", "local"],
      },
      game_version: "42.22.2",
      loader: null,
      mods: [
        fromCatalog(cat("3619862853/ZombieBuddy")),
        fromCatalog(cat("2169435993/modoptions")),
        fromCatalog(cat("2297098490/GunFighter_Mod"), "2.0"),
        fromCatalog(cat("2200148440/Brita")),
        fromCatalog(cat("2875848298/CommonSense")),
        sorting,
      ],
    },
    {
      info: {
        id: "test-1",
        name: "Test server",
        game_id: "test-game",
        mods_supported: false,
        load_order_supported: false,
        sources: [],
      },
      game_version: null,
      loader: null,
      mods: [],
    },
  ];
}

const servers = initServers();

function server(id: unknown): DevServer {
  const s = servers.find((x) => x.info.id === id);
  if (!s) err("unknown_server", String(id));
  if (!s.info.mods_supported) err("unsupported", s.info.name);
  return s;
}

// ---- analysis: issues of a resulting mod set ----

function analyze(s: DevServer, mods: InstalledMod[]): ModIssue[] {
  const issues: ModIssue[] = [];
  const byKey = new Map(mods.map((m) => [keyOf(m), m]));
  const mustInstall: string[] = [];
  for (const m of mods) {
    if (m.side === "unknown") issues.push({ level: "info", code: "side_unknown", params: { mod: m.display_name } });
    if (!m.enabled) continue;
    if (m.side === "client") issues.push({ level: "warning", code: "client_only_on_server", params: { mod: m.display_name } });
    if (m.side === "both" && m.client_delivery === "manual") mustInstall.push(m.display_name);
    for (const d of m.deps) {
      const dep = byKey.get(keyOf(d.target));
      const depName = nameOf(d.target, mods);
      if (d.kind === "required" && !dep)
        issues.push({ level: "error", code: "missing_dependency", params: { mod: m.display_name, dependency: depName } });
      else if (d.kind === "required" && dep && !dep.enabled)
        issues.push({ level: "error", code: "dependency_disabled", params: { mod: m.display_name, dependency: depName } });
      else if (d.kind === "optional" && !dep)
        issues.push({ level: "info", code: "optional_missing", params: { mod: m.display_name, dependency: depName } });
      else if (d.kind === "incompatible" && dep?.enabled)
        issues.push({ level: "error", code: "incompatible", params: { mod: m.display_name, other: depName } });
    }
  }
  if (mustInstall.length) issues.push({ level: "info", code: "players_must_install", params: { mods: mustInstall.join(", ") } });
  if (s.info.load_order_supported) {
    const order = mods.filter((m) => m.enabled).map((m) => m.ref.project);
    mods.forEach((m) => {
      if (!m.enabled) return;
      for (const after of m.load_after) {
        const a = order.indexOf(after);
        if (a > order.indexOf(m.ref.project))
          issues.push({
            level: "warning",
            code: "load_order_violation",
            params: { mod: m.display_name, after: nameOf({ source: m.ref.source, project: after }, mods) },
          });
      }
    });
  }
  return issues;
}

// ---- planning ----

const iniPath = "data/Server/ugsm.ini";

function pzIni(mods: InstalledMod[]): string {
  const on = mods.filter((m) => m.enabled);
  const items = [...new Set(mods.map((m) => m.ref.project.split("/")[0]))];
  return [
    `Mods=${on.map((m) => findCat(m.ref)?.pzId ?? m.ref.project.split("/")[1]).join(";")}`,
    `WorkshopItems=${items.join(";")}`,
  ].join("\r\n");
}

function plan(s: DevServer, changes: ModChange[]): ApplyPlan {
  const result = clone(s.mods);
  const ops: FileOp[] = [];
  const pz = s.info.game_id === "project-zomboid";
  const idx = (k: ModKey) => result.findIndex((m) => keyOf(m) === keyOf(k));

  const extra: ModIssue[] = [];
  const queue = [...changes];
  for (let q = 0; q < queue.length; q++) {
    const ch = queue[q];
    if (ch.op === "install") {
      // A bare Workshop item id, like the real adapter accepts.
      const byItem = pz && !ch.ref.project.includes("/") ? catalog.find((c) => c.project.startsWith(`${ch.ref.project}/`)) : undefined;
      if (pz && !ch.ref.project.includes("/") && !byItem) {
        extra.push({
          level: "error",
          code: "pz.workshop_download_failed",
          params: { item: ch.ref.project, error: "ERROR! Download item " + ch.ref.project + " failed (Failure)." },
        });
        continue;
      }
      const c = byItem ?? findCat(ch.ref) ?? err("mods_source_missing", ch.ref.project);
      if (pz) extra.push({ level: "info", code: "pz.downloads_on_start", params: {} });
      const i = idx({ source: c.source, project: c.project });
      if (i >= 0) {
        queue.push({ op: "update", key: { source: c.source, project: c.project }, to: ch.ref.version });
        continue;
      }
      const m = fromCatalog(c, (ch.ref.version && versionLabels.get(ch.ref.version)) || c.latest);
      result.push(m);
      if (!pz) ops.push({ op: "put", from: `cache/modrinth/${m.files[0].sha256.slice(0, 2)}/${m.files[0].path.slice(5)}`, to: m.files[0].path, sha256: m.files[0].sha256 });
    } else if (ch.op === "update") {
      if (pz) {
        extra.push({ level: "info", code: "pz.updates_on_restart", params: { mod: nameOf(ch.key, result) } });
        continue;
      }
      const i = idx(ch.key);
      const c = findCat(ch.key);
      if (i < 0 || !c) continue;
      const old = result[i];
      const next = { ...fromCatalog(c, (ch.to && versionLabels.get(ch.to)) ?? ch.to ?? c.latest, old.enabled), origin: old.origin };
      if (!pz) {
        ops.push({ op: "put", from: `cache/modrinth/${next.files[0].sha256.slice(0, 2)}/${next.files[0].path.slice(5)}`, to: next.files[0].path, sha256: next.files[0].sha256 });
        for (const f of old.files) ops.push({ op: "remove", path: f.path });
      }
      result[i] = next;
    } else if (ch.op === "remove") {
      const i = idx(ch.key);
      if (i < 0) continue;
      for (const f of result[i].files) ops.push({ op: "remove", path: f.path });
      result.splice(i, 1);
    } else if (ch.op === "set_enabled") {
      const i = idx(ch.key);
      if (i < 0 || result[i].enabled === ch.enabled) continue;
      const m = result[i];
      if (!pz) {
        m.files = m.files.map((f) => {
          const to = ch.enabled ? f.path.replace(/\.disabled$/, "") : `${f.path}.disabled`;
          ops.push({ op: "rename", from: f.path, to });
          return { ...f, path: to };
        });
      }
      m.enabled = ch.enabled;
    }
  }
  if (pz && pzIni(result) !== pzIni(s.mods)) ops.push({ op: "write_text", path: iniPath, contents: pzIni(result) });
  return { ops, result, issues: [...extra, ...analyze(s, result)] };
}

function reorder(mods: InstalledMod[], order: ModKey[]): InstalledMod[] {
  const keys = order.map(keyOf);
  const listed = keys.map((k) => mods.find((m) => keyOf(m) === k)).filter((m): m is InstalledMod => !!m);
  return [...listed, ...mods.filter((m) => !keys.includes(keyOf(m)))];
}

function planLoadOrder(s: DevServer, order: ModKey[]): ApplyPlan {
  if (!s.info.load_order_supported) err("unsupported");
  const result = reorder(clone(s.mods), order);
  return { ops: [{ op: "write_text", path: iniPath, contents: pzIni(result) }], result, issues: analyze(s, result) };
}

// ---- history and apply ----

const history: HistoryEntry[] = [];
const snapshots = new Map<string, InstalledMod[]>();
let historyId = 1;
let batchSeq = 1;

function stamp(at: Date): string {
  return at.toISOString().replace(/[-:]/g, "").slice(0, 15);
}

function backupDir(s: DevServer, at: Date): string {
  return `${BACKUPS}\\${s.info.name}\\mods-${stamp(at)}-${batchSeq}`;
}

type Row = { action: HistoryAction; key?: ModKey; name?: string | null; from?: string | null; to?: string | null };

function record(s: DevServer, rows: Row[], outcome: HistoryEntry["outcome"], backup: string | null, error: string | null, at: Date) {
  const batch = `b${batchSeq++}`;
  for (const r of rows) {
    history.push({
      id: historyId++,
      server_id: s.info.id,
      batch_id: batch,
      at: at.toISOString(),
      action: r.action,
      source: r.key?.source ?? null,
      project: r.key?.project ?? null,
      display_name: r.name ?? (r.key ? nameOf(r.key, s.mods) : null),
      from_version: r.from ?? null,
      to_version: r.to ?? null,
      outcome,
      backup_path: backup,
      error_code: error,
    });
  }
}

/** History rows describing the difference between two mod sets. */
function diffRows(before: InstalledMod[], after: InstalledMod[], orderChanged: boolean): Row[] {
  const rows: Row[] = [];
  const b = new Map(before.map((m) => [keyOf(m), m]));
  const a = new Map(after.map((m) => [keyOf(m), m]));
  for (const m of after) {
    const old = b.get(keyOf(m));
    if (!old) rows.push({ action: "install", key: m.ref, name: m.display_name, to: m.version_label });
    else if (old.version_label !== m.version_label)
      rows.push({ action: "update", key: m.ref, name: m.display_name, from: old.version_label, to: m.version_label });
    else if (old.enabled !== m.enabled) rows.push({ action: m.enabled ? "enable" : "disable", key: m.ref, name: m.display_name });
  }
  for (const m of before) if (!a.has(keyOf(m))) rows.push({ action: "remove", key: m.ref, name: m.display_name, from: m.version_label });
  if (orderChanged) rows.push({ action: "load_order" });
  return rows;
}

const sameOrder = (x: InstalledMod[], y: InstalledMod[]) => {
  const ky = y.map(keyOf);
  const kx = x.map(keyOf).filter((k) => ky.includes(k));
  return kx.join() === ky.filter((k) => kx.includes(k)).join();
};

function commit(s: DevServer, p: ApplyPlan, lead: Row[] = [], failOn?: string): ApplyOutcome {
  if (p.issues.some((i) => i.level === "error")) err("mods_plan_blocked", "plan has errors");
  const at = new Date();
  const dir = backupDir(s, at);
  const rows = [...lead, ...diffRows(s.mods, p.result, !sameOrder(s.mods, p.result))];
  // A fake failure so the rollback path can be reviewed: Chunky's new build "fails" its hash check.
  if (failOn && rows.some((r) => r.key?.project === failOn && r.action === "update")) {
    record(s, rows, "rolled_back", dir, "mods_hash_mismatch", at);
    return { status: "rolled_back", backup_dir: dir, error_code: "mods_hash_mismatch" };
  }
  snapshots.set(dir, clone(s.mods));
  s.mods = clone(p.result);
  record(s, rows, "applied", dir, null, at);
  return { status: "applied", backup_dir: dir, ops_applied: p.ops.length };
}

function undo(s: DevServer, dir: string) {
  const snap = snapshots.get(dir);
  const entries = history.filter((h) => h.server_id === s.info.id && h.backup_path === dir && h.outcome === "applied");
  if (!snap || !entries.length) err("mods_undo_refused", dir);
  let next = clone(s.mods);
  const touched = new Set(entries.filter((e) => e.project).map((e) => `${e.source}:${e.project}`));
  for (const k of touched) {
    const was = snap.find((m) => keyOf(m) === k);
    const i = next.findIndex((m) => keyOf(m) === k);
    if (was && i >= 0) next[i] = clone(was);
    else if (was) next.splice(Math.min(snap.indexOf(was), next.length), 0, clone(was));
    else if (i >= 0) next.splice(i, 1);
  }
  if (entries.some((e) => e.action === "load_order" || e.action === "apply_collection")) next = reorder(next, snap.map((m) => m.ref));
  const at = new Date();
  const back = backupDir(s, at);
  const rows = diffRows(s.mods, next, !sameOrder(s.mods, next));
  snapshots.set(back, clone(s.mods));
  s.mods = next;
  record(s, rows.length ? rows : [{ action: "load_order" }], "applied", back, null, at);
}

function seedHistory() {
  const [mc, pz] = servers;
  const hours = (h: number) => new Date(Date.now() - h * 3_600_000);
  // Two days ago: the first set of mods went in. The snapshot is the empty server.
  const first = hours(50);
  const firstDir = backupDir(mc, first);
  snapshots.set(firstDir, []);
  record(
    mc,
    mc.mods.filter((m) => m.origin === "ugsm" && m.ref.project !== "l6YH9Als").map((m) => ({ action: "install" as const, key: m.ref, name: m.display_name, to: m.version_label })),
    "applied",
    firstDir,
    null,
    first,
  );
  const sparkAt = hours(26);
  const sparkDir = backupDir(mc, sparkAt);
  snapshots.set(sparkDir, mc.mods.map((m) => (m.ref.project === "l6YH9Als" ? { ...clone(m), enabled: true } : clone(m))));
  record(mc, [{ action: "disable", key: cat("l6YH9Als"), name: "spark" }], "applied", sparkDir, null, sparkAt);
  const failAt = hours(3);
  record(mc, [{ action: "update", key: cat("fALzjamp"), name: "Chunky", from: "1.4.27", to: "1.4.29" }], "rolled_back", backupDir(mc, failAt), "mods_hash_mismatch", failAt);

  const pzAt = hours(30);
  const pzDir = backupDir(pz, pzAt);
  snapshots.set(pzDir, pz.mods.filter((m) => m.origin === "found_on_disk"));
  record(
    pz,
    [
      { action: "apply_collection", name: "Knox base" },
      ...pz.mods.filter((m) => m.origin === "ugsm").map((m) => ({ action: "install" as const, key: m.ref, name: m.display_name, to: m.version_label })),
    ],
    "applied",
    pzDir,
    null,
    pzAt,
  );
}
seedHistory();

// ---- collections ----

let collections: ModCollection[] = [];
let collectionSeq = 1;
let imports = 0;

function newCollection(name: string, game_id: string, game_version: string | null, loader: string | null, mods: InstalledMod[], lo: boolean, at = new Date()): ModCollection {
  return {
    format: "ugsm-mod-collection",
    format_version: 1,
    id: `col-${collectionSeq++}`,
    name,
    game_id,
    constraints: { game_version, loader },
    mods: mods
      .filter((m) => m.ref.source !== "local")
      .map((m) => ({
        source: m.ref.source,
        project: m.ref.project,
        version: m.ref.version,
        version_label: m.version_label,
        display_name: m.display_name,
        file_sha256: m.files[0]?.sha256 ?? null,
        side: m.side,
        enabled: m.enabled,
        required: true,
      })),
    load_order: lo ? mods.filter((m) => m.ref.source !== "local").map((m) => ({ source: m.ref.source, project: m.ref.project })) : null,
    created_at: at.toISOString(),
    updated_at: at.toISOString(),
    notes: null,
  };
}

function seedCollections() {
  const days = (d: number) => new Date(Date.now() - d * 86_400_000);
  collections = [
    newCollection("Performance basics", "minecraft-java", "1.21.4", "fabric", [fromCatalog(cat("P7dR8mSH")), fromCatalog(cat("gvQqBUqZ")), fromCatalog(cat("uXXizFIs")), fromCatalog(cat("fQEb0iXm"))], false, days(6)),
    newCollection(
      "Knox base",
      "project-zomboid",
      "42.22.2",
      null,
      ["2169435993/modoptions", "2297098490/GunFighter_Mod", "2200148440/Brita", "2875848298/CommonSense"].map((p) => fromCatalog(cat(p))),
      true,
      days(12),
    ),
    newCollection("Create 1.20.1 (old)", "minecraft-java", "1.20.1", "forge", [fromCatalog(cat("LNytGWDc"), "0.5.1-f")], false, days(140)),
  ];
}
seedCollections();

function collection(id: unknown): ModCollection {
  return collections.find((c) => c.id === id) ?? err("unknown_collection", String(id));
}

function summary(c: ModCollection): CollectionSummary {
  return { id: c.id, name: c.name, game_id: c.game_id, mod_count: c.mods.length, updated_at: c.updated_at };
}

function planCollection(c: ModCollection, s: DevServer): CollectionApplyPlan {
  const target_issues: ModIssue[] = [];
  if (c.game_id !== s.info.game_id) {
    target_issues.push({ level: "error", code: "collection_wrong_game", params: { collection: c.name, server: s.info.name } });
    return { plan: { ops: [], result: clone(s.mods), issues: [] }, target_issues, kept_manual: [] };
  }
  if (c.constraints.game_version && s.game_version && c.constraints.game_version !== s.game_version)
    target_issues.push({ level: "warning", code: "collection_game_version_differs", params: { expected: c.constraints.game_version, actual: s.game_version } });
  if (c.constraints.loader && s.loader && c.constraints.loader !== s.loader)
    target_issues.push({ level: "warning", code: "collection_loader_differs", params: { expected: c.constraints.loader, actual: s.loader } });

  const changes: ModChange[] = [];
  const wanted = new Set(c.mods.map((m) => keyOf(m)));
  for (const cm of c.mods) {
    const key = { source: cm.source, project: cm.project };
    const cur = s.mods.find((m) => keyOf(m) === keyOf(key));
    if (!cur) changes.push({ op: "install", ref: { ...key, version: cm.version } });
    else if (cur.version_label !== cm.version_label) changes.push({ op: "update", key, to: cm.version });
    if (cur && cur.enabled !== cm.enabled) changes.push({ op: "set_enabled", key, enabled: cm.enabled });
  }
  const kept_manual: ModKey[] = [];
  for (const m of s.mods) {
    if (wanted.has(keyOf(m))) continue;
    if (m.origin === "found_on_disk") kept_manual.push({ source: m.ref.source, project: m.ref.project });
    else changes.push({ op: "remove", key: m.ref });
  }
  const p = plan(s, changes);
  if (c.load_order && s.info.load_order_supported) {
    p.result = reorder(p.result, c.load_order);
    p.issues = analyze(s, p.result);
  }
  return { plan: p, target_issues, kept_manual };
}

// ---- command dispatch ----

export async function devMods(cmd: string, a: Record<string, unknown>, empty: boolean): Promise<unknown> {
  switch (cmd) {
    case "mods_servers":
      return delay(empty ? [] : servers.map((s) => clone(s.info)));
    case "mods_installed": {
      const s = server(a.serverId);
      return delay({ mods: clone(s.mods), issues: analyze(s, s.mods) });
    }
    case "mods_search": {
      const s = server(a.serverId);
      if (!s.info.sources.includes("modrinth")) err("unsupported");
      if (s.loader === null) err("mods_no_loader", "vanilla");
      const q = String((a.query as { query?: string })?.query ?? "").trim().toLowerCase();
      const hits = catalog
        .filter((c) => s.info.sources.includes(c.source) && c.side !== "client")
        .filter((c) => !q || c.name.toLowerCase().includes(q) || c.slug.toLowerCase().includes(q))
        .map((c) => ({
          ref: { source: c.source, project: c.project, version: null },
          title: c.name,
          description: "",
          author: null,
          downloads: null,
          icon_url: null,
          side: c.side,
          installed: s.mods.some((m) => keyOf(m) === `${c.source}:${c.project}`),
        }));
      return delay({ hits, total: hits.length, offset: 0 }, 300);
    }
    case "mods_plan":
      return delay(plan(server(a.serverId), a.changes as ModChange[]));
    case "mods_apply": {
      const s = server(a.serverId);
      return delay(commit(s, plan(s, a.changes as ModChange[]), [], "fALzjamp"), 600);
    }
    case "mods_updates": {
      const s = server(a.serverId);
      const ups: UpdateInfo[] = [];
      for (const m of s.mods) {
        const c = findCat(m.ref);
        if (!c || m.origin !== "ugsm" || c.latest === m.version_label) continue;
        const v = fromCatalog(c);
        ups.push({
          key: { source: m.ref.source, project: m.ref.project },
          current: m.version_label,
          latest: {
            ref: v.ref,
            version_label: c.latest,
            published_at: new Date(Date.now() - 4 * 86_400_000).toISOString(),
            game_versions: s.game_version ? [s.game_version] : [],
            loaders: s.loader ? [s.loader] : [],
            deps: v.deps,
            files: [],
            stability: "release",
          },
        });
      }
      return delay(ups, 500);
    }
    case "mods_plan_load_order":
      return delay(planLoadOrder(server(a.serverId), a.order as ModKey[]));
    case "mods_set_load_order": {
      const s = server(a.serverId);
      return delay(commit(s, planLoadOrder(s, a.order as ModKey[])), 500);
    }
    case "mods_history": {
      const s = server(a.serverId);
      const limit = Number(a.limit ?? 100);
      return delay(clone(history.filter((h) => h.server_id === s.info.id).reverse().slice(0, limit)));
    }
    case "mods_undo":
      undo(server(a.serverId), String(a.backupDir));
      return delay(undefined, 500);

    case "collections_list":
      return delay(collections.map(summary).sort((x, y) => y.updated_at.localeCompare(x.updated_at)));
    case "collection_get":
      return delay(clone(collection(a.id)));
    case "collection_from_server": {
      const s = server(a.serverId);
      const c = newCollection(String(a.name), s.info.game_id, s.game_version, s.loader, s.mods, s.info.load_order_supported);
      collections.push(c);
      return delay(clone(c));
    }
    case "collection_clone": {
      const src = collection(a.id);
      const now = new Date().toISOString();
      const c = { ...clone(src), id: `col-${collectionSeq++}`, name: String(a.name), created_at: now, updated_at: now };
      collections.push(c);
      return delay(clone(c));
    }
    case "collection_rename": {
      const c = collection(a.id);
      c.name = String(a.name);
      c.updated_at = new Date().toISOString();
      return delay(clone(c));
    }
    case "collection_delete":
      collection(a.id);
      collections = collections.filter((c) => c.id !== a.id);
      return delay(undefined);
    case "collection_export": {
      const c = collection(a.id);
      return delay(`${DOCS}\\${c.name.replace(/[\\/:*?"<>|]/g, "_")}.ugsm-mods.json`, 300);
    }
    case "collection_import": {
      // First import succeeds, the next ones show how a duplicate is reported.
      if (imports++ > 0) err("collection_duplicate", "Fabric quality of life");
      const c = newCollection("Fabric quality of life", "minecraft-java", "1.21.4", "fabric", [fromCatalog(cat("P7dR8mSH")), fromCatalog(cat("9eGKb6K1")), fromCatalog(cat("l6YH9Als"))], false);
      collections.push(c);
      return delay(clone(c), 300);
    }
    case "collection_plan_apply":
      return delay(planCollection(collection(a.id), server(a.serverId)));
    case "collection_apply": {
      const c = collection(a.id);
      const s = server(a.serverId);
      const p = planCollection(c, s);
      if (p.target_issues.some((i) => i.level === "error")) err("mods_plan_blocked", "target");
      return delay(commit(s, p.plan, [{ action: "apply_collection", name: c.name }]), 600);
    }
    default:
      err("unknown_command", cmd);
  }
}

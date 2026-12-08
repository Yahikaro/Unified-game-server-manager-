/* UGSM clickable prototype. Vanilla JS, no build step.
   State lives in one object; every change re-renders the window from templates.
   All copy comes from i18n.js. Sample data is invented and marked in the title bar. */
{
const $ = (s, r = document) => r.querySelector(s);
const esc = (v) => String(v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
const ic = (n, cls = "") => `<svg class="i ${cls}" aria-hidden="true"><use href="#i-${n}"/></svg>`;

/* ---------- i18n ---------- */
let lang = "ru";
try { lang = localStorage.getItem("ugsm-lang") || "ru"; } catch (e) {}
function t(key, vars = {}) {
  let s = (I18N[lang] && I18N[lang][key]) ?? I18N.ru[key];
  if (s == null) { console.warn("missing i18n key", key); return key; }
  if (s.includes("|") && "n" in vars) {
    const forms = s.split("|"), n = Math.abs(vars.n);
    let i;
    if (lang === "ru") i = n % 10 === 1 && n % 100 !== 11 ? 0 : n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 10 || n % 100 >= 20) ? 1 : 2;
    else i = n === 1 ? 0 : 1;
    s = forms[Math.min(i, forms.length - 1)];
  }
  return s.replace(/\{(\w+)\}/g, (_, k) => (k in vars ? vars[k] : `{${k}}`));
}
const nf = (n, d = 1) => n.toLocaleString(lang === "ru" ? "ru-RU" : "en-US", { minimumFractionDigits: d, maximumFractionDigits: d });

/* ---------- Sample data ---------- */
const games = [
  { id: "mc", name: "Minecraft: Java Edition", mono: "MC", hue: "var(--g-minecraft)", hex: "#6cbf5a", art: "blocks",
    caps: { console: true, players: true, mods: true, jvm: true, backup_live: true }, loaders: ["Fabric", "Forge", "NeoForge", "Paper"] },
  { id: "pz", name: "Project Zomboid", mono: "PZ", hue: "var(--g-zomboid)", hex: "#d4644f", art: "grid",
    caps: { console: true, players: true, mods: true, jvm: true, backup_live: true }, loaders: ["Steam Workshop"] },
  { id: "vh", name: "Valheim", mono: "VH", hue: "var(--g-valheim)", hex: "#d6a650", art: "runes",
    caps: { console: false, players: false, mods: true, jvm: false, backup_live: false }, loaders: ["BepInEx"] },
  { id: "tr", name: "Terraria", mono: "TR", hue: "var(--g-terraria)", hex: "#5fa8ec", art: "hills",
    caps: { console: true, players: true, mods: true, jvm: false, backup_live: false }, loaders: ["tModLoader"] },
];
const servers = [
  { id: "mc1", game: "mc", name: "Выживание с друзьями", status: "running", ver: "1.21.4", loader: "Fabric 0.16.9", port: 25565, players: 3, max: 10,
    ram: 4.1, ramMax: 6, cpu: 11, up: "2 ч 14 мин", upEn: "2 h 14 min", address: "192.168.1.24:25565" },
  { id: "mc2", game: "mc", name: "Креатив-песочница", status: "stopped", ver: "1.21.4", loader: "Vanilla", port: 25566, players: 0, max: 8,
    ram: 0, ramMax: 4, cpu: 0, up: "", upEn: "", address: "192.168.1.24:25566" },
  { id: "pz1", game: "pz", name: "Кентукки", status: "running", ver: "Build 41.78.16", loader: "Steam Workshop", port: 16261, players: 5, max: 16,
    ram: 5.0, ramMax: 8, cpu: 18, up: "5 ч 02 мин", upEn: "5 h 02 min", address: "192.168.1.24:16261" },
  { id: "vh1", game: "vh", name: "Мидгард", status: "crashed", ver: "0.219.16", loader: "BepInEx 5.4.23", port: 2456, players: 0, max: 10,
    ram: 0, ramMax: 0, cpu: 0, up: "", upEn: "", address: "192.168.1.24:2456" },
];
const mods = {
  mc1: [
    { id: "fabric-api", name: "Fabric API", ver: "0.110.5", side: "both", on: true, deps: [] },
    { id: "lithium", name: "Lithium", ver: "0.14.3", side: "server", on: true, deps: [["fabric-api", true]], upd: "0.14.4" },
    { id: "ferrite", name: "FerriteCore", ver: "7.1.1", side: "server", on: true, deps: [] },
    { id: "create", name: "Create Fabric", ver: "0.5.1-j", side: "both", on: true, deps: [["fabric-api", true], ["Porting Lib", true]] },
    { id: "voice", name: "Simple Voice Chat", ver: "2.5.26", side: "both", on: true, deps: [["fabric-api", true]] },
    { id: "chunky", name: "Chunky", ver: "1.4.27", side: "server", on: true, deps: [] },
    { id: "sodium", name: "Sodium", ver: "0.6.5", side: "client", on: false, deps: [], warn: "client" },
  ],
};
const players = {
  mc1: [{ n: "Lisichka", m: 82, op: true }, { n: "dimon_2009", m: 47 }, { n: "Ksenon", m: 12 }],
  pz1: [{ n: "survivor_kot", m: 300 }, { n: "Anna_K", m: 180 }, { n: "BaldBob", m: 95 }, { n: "Vovan", m: 40 }, { n: "shtorm", m: 8 }],
};
const consoleLines = {
  mc1: [
    ["d", "[06:12:01] [Server thread/INFO]: Starting minecraft server version 1.21.4"],
    ["d", "[06:12:03] [Server thread/INFO]: Loading 7 mods: fabric-api, lithium, ferritecore, create, voicechat, chunky, sodium"],
    ["w", "[06:12:03] [Server thread/WARN]: Mod 'sodium' is client-only and was skipped"],
    ["", "[06:12:09] [Server thread/INFO]: Preparing level \"world\""],
    ["", "[06:12:21] [Server thread/INFO]: Done (11.874s)! For help, type \"help\""],
    ["", "[07:40:15] [Server thread/INFO]: Lisichka joined the game"],
    ["", "[07:52:44] [Server thread/INFO]: dimon_2009 joined the game"],
    ["", "[08:21:02] [Server thread/INFO]: Ksenon joined the game"],
    ["", "[08:24:30] [Server thread/INFO]: <Lisichka> кто со мной в шахту?"],
  ],
  pz1: [["", "[03:20:11] SERVER STARTED"], ["", "[03:20:11] RCON: listening on port 27015"], ["", "[06:02:40] survivor_kot connected"]],
  vh1: [["", "[05:58:02] Game server connected"], ["e", "[05:58:03] Failed to bind socket on port 2456 (Address already in use)"], ["e", "[05:58:03] Server shutting down: socket error"]],
};
const serverLogs = [
  ["06:12:21", "INFO", "Done (11.874s)!"], ["06:12:03", "WARNING", "Mod 'sodium' is client-only and was skipped"],
  ["07:40:15", "INFO", "Lisichka joined the game"], ["08:01:00", "INFO", "Autosave complete (0.42s)"],
  ["08:11:47", "WARNING", "Can't keep up! Is the server overloaded? Running 2034ms behind"], ["08:16:00", "INFO", "Autosave complete (0.39s)"],
];
const appLogs = [
  ["08:24:12", "INFO", "cat_lifecycle", "mc1 heartbeat ok"], ["06:00:04", "INFO", "cat_app", "Backup mc1 → slot intermediate, 412 MB, sha256 ok"],
  ["05:58:03", "ERROR", "cat_lifecycle", "vh1 exited with code 1 after 1.2s"], ["05:58:04", "INFO", "cat_diag", "Port probe 2456/udp: owned by PID 8812"],
  ["03:20:09", "INFO", "cat_lifecycle", "pz1 started, PID 6120"], ["02:00:00", "WARNING", "cat_updates", "Lithium 0.14.4 available for mc1"],
  ["01:12:40", "INFO", "cat_modding", "mc1: disabled sodium (client-only)"], ["00:00:01", "INFO", "cat_app", "Log rotation: removed 3 files"],
];

/* ---------- State ---------- */
const S = {
  route: "library", game: null, server: null, tab: "overview",
  cfgMode: "basic", cfgRam: 6, cfgDirty: 0, auto: false, autoPick: { ram: true, view: true, prio: true },
  conInput: "", mod: "lithium", modsTab: "installed", modServer: "mc1",
  monInstalled: false, monInstalling: false, monRange: "1h",
  diagFixed: false, dgCat: "all",
  setTab: "appearance", anim: "full", closeAction: "ask",
  wz: { step: 1, game: "mc", name: "", loader: "Fabric", mode: "auto", fw: true, prog: 0 },
  win: "normal", tray: false, dialog: null,
};
const g = (id) => games.find((x) => x.id === id);
const sv = (id) => servers.find((x) => x.id === id);
const running = () => servers.filter((s) => s.status === "running" || s.status === "starting");

/* ---------- Routing (plain #name hashes only) ---------- */
function readHash() {
  const h = location.hash.slice(1);
  if (h.startsWith("game-") && g(h.slice(5))) { S.route = "game"; S.game = h.slice(5); }
  else if (h.startsWith("server-") && sv(h.slice(7))) { S.route = "server"; S.server = h.slice(7); }
  else if (h === "app-settings") S.route = "settings"; // "#settings" is reserved by the artifact host
  else if (["library", "new", "mods", "monitoring", "diagnostics", "backups"].includes(h)) S.route = h;
  else S.route = "library";
}
function go(hash) { if (location.hash.slice(1) === hash) { readHash(); render(); } else location.hash = hash; }

/* ---------- Pieces ---------- */
const statusChip = (st) => `<span class="status ${st}">${st === "crashed" ? ic("fail", "sm") : '<span class="dot" aria-hidden="true"></span>'}${t("st_" + st)}</span>`;
const gtile = (game, cls = "") => `<span class="gtile ${cls}" style="background:${game.hue}" aria-hidden="true">${game.mono}</span>`;
const sideChip = (side) => `<span class="chip ${side}">${t("mods_side_" + side)}</span>`;

function art(game) {
  const c = game.hex, W = 400, H = 168;
  let shapes = "";
  if (game.art === "blocks") {
    for (let y = 0; y < 7; y++) for (let x = 0; x < 17; x++) {
      const h = 3 + Math.round(2 * Math.sin(x * 0.7) + Math.cos(x * 0.31));
      if (y >= h) shapes += `<rect x="${x * 24}" y="${y * 24}" width="23" height="23" fill="${c}" opacity="${(0.25 + ((x * 7 + y * 3) % 5) * 0.12).toFixed(2)}"/>`;
    }
  } else if (game.art === "grid") {
    for (let i = 0; i < 14; i++) shapes += `<path d="M${i * 32} 0 L${i * 32 - 60} ${H}" stroke="${c}" stroke-opacity=".35" stroke-width="1.2"/>`;
    shapes += `<rect x="40" y="50" width="120" height="80" fill="${c}" opacity=".5"/><rect x="200" y="20" width="90" height="120" fill="${c}" opacity=".32"/><rect x="310" y="70" width="70" height="70" fill="${c}" opacity=".45"/>`;
  } else if (game.art === "runes") {
    for (let i = 0; i < 9; i++) { const x = 20 + i * 46; shapes += `<path d="M${x} 30 v100 M${x} ${50 + (i % 3) * 14} l18 -16 M${x} ${90 - (i % 2) * 20} l18 18" stroke="${c}" stroke-opacity="${0.35 + (i % 3) * 0.18}" stroke-width="5" fill="none" stroke-linecap="round"/>`; }
  } else {
    shapes += `<path d="M0 120 Q80 60 160 110 T320 90 T400 100 V168 H0z" fill="${c}" opacity=".35"/><path d="M0 140 Q100 100 200 135 T400 125 V168 H0z" fill="${c}" opacity=".6"/><circle cx="320" cy="44" r="18" fill="${c}" opacity=".7"/>`;
  }
  return `<svg viewBox="0 0 ${W} ${H}" preserveAspectRatio="xMidYMid slice" aria-hidden="true"><rect width="${W}" height="${H}" fill="#121722"/><rect width="${W}" height="${H}" fill="${c}" opacity=".12"/>${shapes}<rect y="${H - 70}" width="${W}" height="70" fill="url(#fade-${game.id})"/><defs><linearGradient id="fade-${game.id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#161b24" stop-opacity="0"/><stop offset="1" stop-color="#161b24" stop-opacity=".9"/></linearGradient></defs></svg>`;
}

/* ---------- Shell ---------- */
function titlebar() {
  const live = running().map((s) => `<a class="live-pill" href="#server-${s.id}"><span class="g" style="background:${g(s.game).hue}" aria-hidden="true"></span>${esc(s.name)} ${statusChip(s.status)}</a>`).join("");
  return `<header class="titlebar">
    <div class="app-mark">${ic("server")}<b>UGSM</b></div>
    <span class="proto-flag">${t("proto_flag")}</span>
    <nav class="live" aria-label="${t("live_label")}">${live}</nav>
    <div class="lang" role="group" aria-label="${t("lang_label")}">
      <button data-a="lang" data-v="ru" aria-pressed="${lang === "ru"}" lang="ru">RU</button>
      <button data-a="lang" data-v="en" aria-pressed="${lang === "en"}" lang="en">EN</button>
    </div>
    <div class="win-ctrls">
      <button data-a="win-min" aria-label="${t("win_min")}" title="${t("win_min")}">${ic("min")}</button>
      <button data-a="win-max" aria-label="${t(S.win === "max" ? "win_restore" : "win_max")}" title="${t(S.win === "max" ? "win_restore" : "win_max")}">${ic("max", "sm")}</button>
      <button class="close" data-a="win-close" aria-label="${t("win_close")}" title="${t("win_close")}">${ic("x")}</button>
    </div>
  </header>`;
}
function rail() {
  const cur = (r) => (S.route === r || (r === "library" && ["game", "server", "new"].includes(S.route)) ? 'aria-current="page"' : "");
  const crashed = servers.filter((s) => s.status === "crashed").length;
  return `<nav class="rail" aria-label="UGSM">
    <a href="#library" ${cur("library")}>${ic("library")}${t("nav_library")}<span class="count">${servers.length}</span></a>
    <a href="#mods" ${cur("mods")}>${ic("mods")}${t("nav_mods")}</a>
    <a href="#monitoring" ${cur("monitoring")}>${ic("monitor")}${t("nav_monitoring")}${S.monInstalled ? "" : `<span class="opt">${t("nav_optional")}</span>`}</a>
    <a href="#diagnostics" ${cur("diagnostics")}>${ic("diag")}${t("nav_diagnostics")}${crashed && !S.diagFixed ? `<span class="count" style="color:var(--c-fail)">1</span>` : ""}</a>
    <a href="#backups" ${cur("backups")}>${ic("backup")}${t("nav_backups")}</a>
    <div class="spacer"></div>
    <a href="#app-settings" ${cur("settings")}>${ic("settings")}${t("nav_settings")}</a>
    <div class="foot">${t("rail_foot", { run: running().length, all: servers.length })}</div>
  </nav>`;
}
function taskbar() {
  const d = new Date();
  return `<span class="task-hint">${t("tray_hint")}</span>
    <button class="tray-btn" data-a="tray" aria-haspopup="menu" aria-expanded="${S.tray}" aria-label="UGSM: ${t("rail_foot", { run: running().length, all: servers.length })}">${ic("server")}${running().length ? '<span class="badge" aria-hidden="true"></span>' : ""}</button>
    <div class="clock">${d.toLocaleTimeString(lang === "ru" ? "ru-RU" : "en-US", { hour: "2-digit", minute: "2-digit" })}<br>${d.toLocaleDateString(lang === "ru" ? "ru-RU" : "en-US")}</div>
    ${S.tray ? trayMenu() : ""}`;
}
function trayMenu() {
  const items = servers.map((s) => `<button role="menuitem" data-a="open-server" data-v="${s.id}">${gtile(g(s.game), "sm")}<span class="srv-i">${esc(s.name)}<small>${t("st_" + s.status)}</small></span>${ic("chev", "sm")}</button>`).join("");
  return `<div class="tray-menu" role="menu" aria-label="UGSM">
    <div class="hd">${ic("server")} UGSM <span class="meta">${t("rail_foot", { run: running().length, all: servers.length })}</span></div>
    <button role="menuitem" data-a="tray-open">${ic("max", "sm")}${t("tray_open")}</button>
    <div class="sep"></div>${items}<div class="sep"></div>
    <button role="menuitem" data-a="stop-all" ${running().length ? "" : "disabled"}>${ic("stop", "sm")}${t("tray_stop_all")}</button>
    <button role="menuitem" class="danger" data-a="win-close">${ic("x", "sm")}${t("tray_quit")}</button>
  </div>`;
}

/* ---------- Screens ---------- */
function screenLibrary() {
  const bays = games.map((game) => {
    const list = servers.filter((s) => s.game === game.id);
    const run = list.filter((s) => s.status === "running").length, bad = list.filter((s) => s.status === "crashed").length;
    const sum = list.length ? [t("lib_servers", { n: list.length }), run ? t("lib_running", { n: run }) : "", bad ? t("lib_crashed", { n: bad }) : ""].filter(Boolean).join(", ") : t("lib_no_servers");
    const lights = list.map((s) => `<li><span>${esc(s.name)}</span>${statusChip(s.status)}</li>`).join("");
    return `<a class="bay" href="#game-${game.id}">
      <div class="bay-art">${art(game)}<span class="mono-g" aria-hidden="true">${game.mono}</span></div>
      <div class="bay-body"><div class="bay-title">${game.name}</div><div class="bay-sum">${sum}</div>
      ${list.length ? `<ul class="bay-list">${lights}</ul>` : ""}</div></a>`;
  }).join("");
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("lib_title")}</h1><p class="lede">${t("lib_lede")}</p></div>
    <a class="btn primary" href="#new">${ic("plus")}${t("lib_new_server")}</a></div>
    <div class="library">${bays}
      <div class="bay add">${ic("box", "lg")}<h2>${t("lib_add_title")}</h2><p class="meta" style="max-width:32ch;margin:0">${t("lib_add_text")}</p>
      <button class="btn sm" data-a="proto">${t("lib_add_btn")}</button></div>
    </div></div>`;
}

function screenGame() {
  const game = g(S.game), list = servers.filter((s) => s.game === game.id);
  const caps = Object.entries(game.caps).map(([k, v]) => `<span class="chip ${v ? "" : "warn"}">${v ? ic("check", "sm") : ic("info", "sm")}${t("cap_" + k)}: ${t(v ? "cap_yes" : "cap_no")}</span>`).join("");
  const rows = list.map((s) => `<li class="srv">
      <div><a class="name" href="#server-${s.id}">${esc(s.name)}</a><div class="sub">${s.ver} · ${s.loader}</div></div>
      <div>${statusChip(s.status)}</div>
      <div class="hide-n meta">${s.status === "running" ? t("gs_players", { n: s.players, max: s.max }) : t("gs_port", { port: s.port })}</div>
      <div class="row">${quickCtrl(s)}<a class="btn sm ghost" href="#server-${s.id}">${t("gs_open")}${ic("chev", "sm")}</a></div></li>`).join("");
  return `<div class="page"><div class="crumbs"><a href="#library">${t("lib_title")}</a>${ic("chev", "sm")}<span>${game.name}</span></div>
    <div class="page-head"><div class="t row" style="gap:16px">${gtile(game)}<div><h1>${t("gs_title", { game: game.name })}</h1></div></div>
    <a class="btn primary" href="#new" data-a="wz-game" data-v="${game.id}">${ic("plus")}${t("gs_create")}</a></div>
    ${list.length ? `<div class="panel"><ul class="list">${rows}</ul></div>` :
      `<div class="panel empty">${ic("server", "lg")}<h2>${t("gs_empty_title", { game: game.name })}</h2><p>${t("gs_empty_text")}</p><a class="btn primary" href="#new" data-a="wz-game" data-v="${game.id}">${ic("plus")}${t("gs_create")}</a></div>`}
    <div style="margin-top:24px" class="stack"><h2>${t("gs_lede_caps")}</h2><div class="row">${caps}</div></div></div>`;
}
function quickCtrl(s) {
  if (s.status === "running") return `<button class="btn sm" data-a="stop" data-v="${s.id}">${ic("stop", "sm")}${t("act_stop")}</button>`;
  if (s.status === "stopped" || s.status === "crashed") return `<button class="btn sm" data-a="start" data-v="${s.id}">${ic("play", "sm")}${t("act_start")}</button>`;
  return `<button class="btn sm" disabled>${statusChip(s.status)}</button>`;
}

function screenServer() {
  const s = sv(S.server), game = g(s.game);
  const busy = s.status === "starting" || s.status === "stopping";
  const tabs = ["overview", "console", "logs", "config", "mods", "backups", "players"].map((k) =>
    `<button role="tab" id="tab-${k}" aria-controls="tp" aria-selected="${S.tab === k}" data-a="tab" data-v="${k}">${t("srv_tab_" + k)}${k === "players" && game.caps.players && s.status === "running" ? `<span class="n">${s.players}</span>` : ""}</button>`).join("");
  const ctrls = `<div class="ctrls">
    ${s.status === "running" || s.status === "stopping" ? `<button class="btn" data-a="stop" data-v="${s.id}" ${busy ? "disabled" : ""}>${ic("stop")}${t("act_stop")}</button>` : `<button class="btn primary" data-a="start" data-v="${s.id}" ${busy ? "disabled" : ""}>${ic("play")}${t("act_start")}</button>`}
    <button class="btn" data-a="restart" data-v="${s.id}" ${s.status !== "running" ? "disabled" : ""}>${ic("restart")}${t("act_restart")}</button>
    <button class="btn danger" data-a="kill" data-v="${s.id}" ${s.status === "stopped" || s.status === "crashed" ? "disabled" : ""}>${ic("kill")}${t("act_kill")}</button></div>`;
  const body = { overview: tabOverview, console: tabConsole, logs: tabLogs, config: tabConfig, mods: tabMods, backups: tabBackups, players: tabPlayers }[S.tab](s, game);
  return `<div class="page"><div class="crumbs"><a href="#library">${t("lib_title")}</a>${ic("chev", "sm")}<a href="#game-${game.id}">${game.name}</a>${ic("chev", "sm")}<span>${esc(s.name)}</span></div>
    <div class="srv-head">${gtile(game)}<div class="t"><h1>${esc(s.name)}</h1><div class="row" style="margin-top:6px">${statusChip(s.status)}<span class="meta">${s.ver} · ${s.loader}</span></div></div>${ctrls}</div>
    <div class="tabs" role="tablist">${tabs}</div><div id="tp" role="tabpanel" aria-labelledby="tab-${S.tab}">${body}</div></div>`;
}
function tabOverview(s, game) {
  const crash = s.status === "crashed" && !S.diagFixed ? `<div class="notice fail" style="margin-bottom:16px">${ic("fail")}<div style="flex:1"><b>${t("srv_crashed_title", { time: "05:58" })}</b><br>${t("srv_crashed_text", { port: s.port })}</div><a class="btn sm" href="#diagnostics">${t("srv_crashed_btn")}</a></div>` : "";
  const on = s.status === "running";
  const facts = [
    [t("srv_address"), `<span class="mono">${s.address}</span> <button class="btn sm ghost icon" data-a="copy" data-v="${s.address}" aria-label="${t("act_copy")}">${ic("copy", "sm")}</button>`],
    [t("srv_uptime"), on ? (lang === "ru" ? s.up : s.upEn) : "–"],
    [t("srv_players"), game.caps.players ? (on ? `${s.players} <small>/ ${s.max}</small>` : `0 <small>/ ${s.max}</small>`) : `<small>${t("cap_no")}</small>`],
    [t("srv_ram"), on ? `${nf(s.ram)} <small>${lang === "ru" ? "ГБ" : "GB"} / ${s.ramMax}</small>` : "–"],
    [t("srv_cpu"), on ? `${s.cpu} <small>%</small>` : "–"],
  ].map(([k, v]) => `<div class="fact"><div class="k">${k}</div><div class="v">${v}</div></div>`).join("");
  const ev = (consoleLines[s.id] || []).slice(-4).reverse().map((l) => `<li class="log-row" style="grid-template-columns:1fr"><span class="mono ${l[0]}" style="color:${l[0] === "e" ? "var(--c-fail)" : l[0] === "w" ? "var(--c-busy)" : "var(--c-ink-2)"}">${esc(l[1])}</span></li>`).join("");
  return `${crash}${s.status === "stopped" ? `<div class="notice info" style="margin-bottom:16px">${ic("info")}${t("srv_stopped_hint")}</div>` : ""}
    <div class="facts">${facts}</div>
    <div class="grid2" style="margin-top:16px">
      <section class="panel"><div class="panel-h"><h2>${t("srv_recent")}</h2><button class="btn sm ghost" data-a="tab" data-v="console">${t("srv_tab_console")}${ic("chev", "sm")}</button></div><ul class="list">${ev}</ul></section>
      <section class="panel"><div class="panel-h"><h2>${t("srv_paths")}</h2></div><div class="panel-b stack">
        <div class="field"><span class="lbl">${t("srv_path_install")}</span><div class="with-btn"><input class="input mono" readonly value="E:\\UGSM\\shared\\${game.id}\\${s.ver}"><button class="btn icon" data-a="proto" aria-label="${t("log_open_folder")}">${ic("folder")}</button></div></div>
        <div class="field"><span class="lbl">${t("srv_path_data")}</span><div class="with-btn"><input class="input mono" readonly value="E:\\UGSM\\servers\\${s.id}"><button class="btn icon" data-a="proto" aria-label="${t("log_open_folder")}">${ic("folder")}</button></div></div>
        <p class="meta" style="margin:0">${t("srv_shared_note")}</p></div></section></div>`;
}
function tabConsole(s, game) {
  const lines = (consoleLines[s.id] || []).map((l) => `<span class="${l[0]}">${esc(l[1])}</span>`).join("\n");
  const canIn = game.caps.console && s.status === "running";
  const note = !game.caps.console ? `<div class="notice info" style="margin-bottom:12px">${ic("info")}${t("con_readonly")}</div>` : s.status !== "running" ? `<div class="notice" style="margin-bottom:12px">${ic("info")}${t("con_offline")}</div>` : "";
  return `${note}<div class="console"><div class="console-out" id="con" tabindex="0" role="log" aria-live="polite" aria-label="${t("srv_tab_console")}">${lines}</div>
    ${game.caps.console ? `<form class="console-in" data-f="con"><span class="mono" style="color:var(--c-accent)" aria-hidden="true">&gt;</span><label class="sr" for="con-in">${t("srv_tab_console")}</label><input id="con-in" autocomplete="off" placeholder="${t("con_placeholder")}" ${canIn ? "" : "disabled"}><button class="btn sm" ${canIn ? "" : "disabled"}>${t("con_send")}</button></form>` : ""}</div>`;
}
function tabLogs(s) {
  const rows = serverLogs.map(([ts, lv, m]) => `<div class="log-row" style="grid-template-columns:76px 96px 1fr"><span class="ts">${ts}</span><span class="lvl ${lv}">${lv}</span><span class="msg mono">${esc(m)}</span></div>`).join("");
  return `<section class="panel"><div class="panel-h"><h2>${t("log_title")}</h2>
    <label class="sr" for="lvl">${t("log_filter_all")}</label><select id="lvl" class="input" style="width:auto"><option>${t("log_filter_all")}</option><option>WARNING+</option><option>ERROR+</option></select>
    <button class="btn sm" data-a="proto">${ic("download", "sm")}${t("act_export")}</button><button class="btn sm ghost" data-a="proto">${ic("folder", "sm")}${t("log_open_folder")}</button></div>
    <div role="table">${rows}</div></section>`;
}
function tabConfig(s, game) {
  const seg = `<div class="seg" role="group" aria-label="${t("srv_tab_config")}"><button data-a="cfg-mode" data-v="basic" aria-pressed="${S.cfgMode === "basic"}">${t("cfg_basic")}</button><button data-a="cfg-mode" data-v="advanced" aria-pressed="${S.cfgMode === "advanced"}">${t("cfg_advanced")}</button></div>`;
  const head = `<div class="row" style="justify-content:space-between;margin-bottom:16px">${seg}<div class="row"><span class="meta">${t("cfg_auto_hint")}</span><button class="btn" data-a="auto" aria-expanded="${S.auto}">${ic("wand")}${t("cfg_auto")}</button></div></div>`;
  const auto = S.auto ? autoPanel(s) : "";
  const total = 32, os = 11.1, other = s.id === "pz1" ? 0 : 5;
  const pct = (v) => ((v / total) * 100).toFixed(1) + "%";
  const basic = `<div class="stack">
    <section class="panel"><div class="panel-b stack">
      <div class="field"><label for="ram">${t("cfg_ram")}: <b style="color:var(--c-ink)">${S.cfgRam} ${lang === "ru" ? "ГБ" : "GB"}</b></label>
        <input type="range" id="ram" min="1" max="16" step="0.5" value="${S.cfgRam}" data-in="ram" aria-describedby="ram-help">
        <div class="budget" aria-hidden="true"><div class="os" style="width:${pct(os)}">${t("cfg_ram_os")}</div>${other ? `<div class="other" style="width:${pct(other)}">${t("cfg_ram_other")}</div>` : ""}<div class="this" style="width:${pct(S.cfgRam)}">${t("cfg_ram_this")}</div><div class="free">${t("cfg_ram_free")} ${nf(total - os - other - S.cfgRam)}</div></div>
        <span class="help" id="ram-help">${t("cfg_ram_help")}</span></div>
    </div></section>
    <section class="panel"><div class="panel-b form">
      <div class="field"><label for="f-pl">${t("cfg_players")}</label><input class="input" id="f-pl" type="number" min="1" value="${s.max}" data-in="dirty"></div>
      <div class="field"><label for="f-port">${t("cfg_port")}</label><input class="input mono" id="f-port" type="number" value="${s.port}" data-in="dirty"><span class="help">${t("cfg_port_help")}</span></div>
      <div class="field"><label for="f-world">${t("cfg_world")}</label><input class="input" id="f-world" value="world" data-in="dirty"></div>
      <div class="field"><label for="f-seed">${t("cfg_seed")}</label><input class="input mono" id="f-seed" placeholder="${t("cfg_seed_help")}" data-in="dirty"></div>
      <div class="field"><label for="f-diff">${t("cfg_difficulty")}</label><select class="input" id="f-diff" data-in="dirty">${["peaceful", "easy", "normal", "hard"].map((d) => `<option ${d === "normal" ? "selected" : ""}>${t("diff_" + d)}</option>`).join("")}</select></div>
      <div class="field"><label for="f-save">${t("cfg_save")}</label><input class="input" id="f-save" type="number" value="5" data-in="dirty"><span class="help">${t("cfg_save_help")}</span></div>
      <div class="field"><label for="f-view">${t("cfg_view")}</label><input class="input" id="f-view" type="number" value="12" data-in="dirty"><span class="help">${t("cfg_view_help")}</span></div>
      <div class="field"><span class="lbl" id="pvp-l">${t("cfg_pvp")}</span><label class="switch"><input type="checkbox" checked aria-labelledby="pvp-l" data-in="dirty"><span></span></label></div>
    </div></section><p class="meta">${ic("info", "sm")} ${t("cfg_unsupported")}</p></div>`;
  const cores = Array.from({ length: 16 }, (_, i) => `<label><input type="checkbox" ${i >= 2 ? "checked" : ""} data-in="dirty">${i}</label>`).join("");
  const adv = `<div class="stack">
    <section class="panel"><div class="panel-b form">
      <div class="field" style="grid-column:1/-1"><label for="a-args">${t("cfg_args")}</label><input class="input mono" id="a-args" value="nogui --port ${s.port}" data-in="dirty"></div>
      ${game.caps.jvm ? `<div class="field" style="grid-column:1/-1"><label for="a-jvm">${t("cfg_jvm")}</label><textarea class="input" id="a-jvm" data-in="dirty">-Xms2G -Xmx${S.cfgRam}G -XX:+UseG1GC -XX:+ParallelRefProcEnabled -XX:MaxGCPauseMillis=200 -XX:+UnlockExperimentalVMOptions -XX:G1NewSizePercent=30</textarea><span class="help">${t("cfg_jvm_help")}</span></div>` : ""}
      <div class="field"><label for="a-prio">${t("cfg_priority")}</label><select class="input" id="a-prio" data-in="dirty">${["low", "normal", "above", "high"].map((p) => `<option ${p === "normal" ? "selected" : ""}>${t("prio_" + p)}</option>`).join("")}</select><span class="help">${t("cfg_priority_help")}</span></div>
      <div class="field"><span class="lbl">${t("cfg_env")}</span><table class="kv"><tbody><tr><td><label class="sr" for="env-k">key</label><input class="input mono" id="env-k" value="JAVA_TOOL_OPTIONS" data-in="dirty"></td><td><label class="sr" for="env-v">value</label><input class="input mono" id="env-v" value="-Dfile.encoding=UTF-8" data-in="dirty"></td></tr></tbody></table><button class="btn sm ghost" data-a="proto" style="align-self:flex-start">${ic("plus", "sm")}${t("cfg_env_add")}</button></div>
    </div></section>
    <section class="panel"><div class="panel-h"><h2>${t("cfg_affinity")}</h2><span class="meta">${t("cfg_affinity_help")}</span></div><div class="panel-b"><div class="cores">${cores}</div></div></section>
    <section class="panel"><div class="panel-h"><h2>${t("cfg_files")}</h2><span class="meta">${t("cfg_files_help")}</span></div><ul class="list">${["server.properties", "config/lithium.properties", "config/voicechat/voicechat-server.properties"].map((f) => `<li class="srv" style="grid-template-columns:1fr auto"><span class="mono">${f}</span><button class="btn sm ghost" data-a="proto">${t("srv_tab_config")}${ic("chev", "sm")}</button></li>`).join("")}</ul></section></div>`;
  const save = S.cfgDirty ? `<div class="savebar" role="region" aria-label="${t("act_save")}">${ic("info")}<span class="meta">${t("cfg_dirty", { n: S.cfgDirty })} ${s.status === "running" ? t("cfg_restart_needed") : ""}</span><button class="btn ghost" data-a="cfg-discard">${t("act_discard")}</button><button class="btn primary" data-a="cfg-save">${t("act_save")}</button></div>` : "";
  return head + auto + (S.cfgMode === "basic" ? basic : adv) + save;
}
function autoPanel(s) {
  const item = (k, label, from, to, why) => `<li><label class="row" style="gap:10px"><input type="checkbox" ${S.autoPick[k] ? "checked" : ""} data-in="pick" data-v="${k}" style="accent-color:var(--c-accent)"> ${label}</label><span class="from">${from}</span><span class="to">${to}</span><span class="why">${why}</span></li>`;
  const gb = lang === "ru" ? "ГБ" : "GB";
  return `<section class="panel reco" style="margin-bottom:16px" aria-labelledby="auto-h"><div class="panel-h"><h2 id="auto-h">${ic("wand")} ${t("auto_title")}</h2><button class="btn sm ghost icon" data-a="auto" aria-label="${t("act_close")}">${ic("x", "sm")}</button></div>
    <div class="panel-b grid2">
      <div><h3 style="margin-bottom:8px">${t("auto_system")}</h3><table class="kv"><tbody>
        <tr><td class="meta">${t("auto_sys_cpu")}</td><td>AMD Ryzen 7 5800X, 8/16</td></tr>
        <tr><td class="meta">${t("auto_sys_ram")}</td><td>32 ${gb}, ${lang === "ru" ? "занято" : "used"} 14,2 ${gb}</td></tr>
        <tr><td class="meta">${t("auto_sys_disk")}</td><td>E: NVMe, 212 ${gb} ${lang === "ru" ? "свободно" : "free"}</td></tr>
        <tr><td class="meta">${t("auto_sys_load")}</td><td>${t("auto_sys_load_v")}</td></tr></tbody></table></div>
      <div><h3 style="margin-bottom:8px">${t("auto_changes")}</h3><ul class="reco-list">
        ${item("ram", t("cfg_ram"), `${S.cfgRam} ${gb}`, `4 ${gb}`, t("auto_why_ram"))}
        ${item("view", t("cfg_view"), "12", "10", t("auto_why_view"))}
        ${item("prio", t("cfg_priority"), t("prio_above"), t("prio_normal"), t("auto_why_prio"))}</ul></div>
    </div>
    <div class="panel-h" style="border-top:1px solid var(--c-seam);border-bottom:0"><span class="meta" style="flex:1">${t("auto_note")}</span><button class="btn ghost" data-a="auto">${t("auto_keep")}</button><button class="btn primary" data-a="auto-apply">${t("auto_apply")}</button></div></section>`;
}
function tabMods(s, game) {
  if (s.id !== "mc1") return `<div class="panel empty">${ic("mods", "lg")}<p>${s.id === "mc2" ? t("mods_no_mods_game") : t("proto_mods_only")}</p><a class="btn" href="#mods">${t("nav_mods")}${ic("chev", "sm")}</a></div>`;
  return modsInstalled(s);
}
function tabBackups(s) { return backupCard(s); }
function tabPlayers(s, game) {
  if (!game.caps.players) return `<div class="notice info">${ic("info")}${t("players_unsupported")}</div>`;
  const list = s.status === "running" ? players[s.id] || [] : [];
  if (!list.length) return `<div class="panel empty">${ic("users", "lg")}<p>${t("players_none")}</p></div>`;
  return `<section class="panel"><ul class="list">${list.map((p) => `<li class="srv" style="grid-template-columns:1fr auto auto"><div><b>${esc(p.n)}</b> ${p.op ? `<span class="chip">${t("players_op")}</span>` : ""}<div class="sub">${t("players_since", { t: t("ago_min", { n: p.m }).replace(/ назад| ago/, "") })}</div></div><button class="btn sm" data-a="proto">${t("players_kick")}</button><button class="btn sm danger" data-a="proto">${t("players_ban")}</button></li>`).join("")}</ul></section>`;
}

/* ---------- Mods ---------- */
function modsInstalled(s) {
  const list = mods[s.id];
  const rows = list.map((m, i) => `<li class="mod ${m.on ? "" : "off"} ${S.mod === m.id ? "sel" : ""}">
    <div class="order" role="group" aria-label="${t("mods_order")}: ${esc(m.name)}"><button data-a="mod-up" data-v="${i}" aria-label="${t("mods_up")}" ${i === 0 ? "disabled" : ""}>${ic("up", "sm")}</button><button data-a="mod-down" data-v="${i}" aria-label="${t("mods_down")}" ${i === list.length - 1 ? "disabled" : ""}>${ic("down", "sm")}</button></div>
    <div><button class="mod-name" data-a="mod-sel" data-v="${m.id}" aria-pressed="${S.mod === m.id}">${esc(m.name)}</button>
      <div class="sub"><span class="mono">${m.ver}</span>${sideChip(m.side)}${m.warn ? `<span class="chip warn">${ic("warn", "sm")}${t("mods_warn_client")}</span>` : ""}${m.upd ? `<span class="chip ok">${ic("download", "sm")}${t("mods_update_avail", { v: m.upd })}</span>` : ""}</div></div>
    <span></span>
    <label class="switch" title="${t("mods_enabled")}"><input type="checkbox" ${m.on ? "checked" : ""} data-in="mod-on" data-v="${i}" aria-label="${t("mods_enabled")}: ${esc(m.name)}"><span></span></label></li>`).join("");
  const need = list.filter((m) => m.on && m.side === "both").map((m) => m.name).join(", ");
  const m = list.find((x) => x.id === S.mod) || list[0];
  const detail = `<aside class="panel" aria-label="${esc(m.name)}"><div class="panel-h"><h2>${esc(m.name)}</h2>${sideChip(m.side)}</div><div class="panel-b stack">
    <p class="meta" style="margin:0">${t("mods_side_" + m.side + "_d")}</p>
    ${m.warn ? `<div class="notice warn">${ic("warn")}<div>${t("mods_warn_client_d")}</div></div>` : ""}
    <div class="field"><label for="mv">${t("mods_versions")}</label><select class="input mono" id="mv"><option>${m.ver}</option>${m.upd ? `<option>${m.upd}</option>` : ""}</select></div>
    <div><h3 style="margin-bottom:4px">${t("mods_deps")}</h3>${m.deps.length ? `<ul class="deps">${m.deps.map(([d, ok]) => `<li>${ok ? `<span class="status running">${ic("check", "sm")}</span>` : `<span class="status crashed">${ic("fail", "sm")}</span>`}<span>${esc(list.find((x) => x.id === d)?.name || d)}</span><span class="meta">${t(ok ? "mods_dep_ok" : "mods_dep_missing")}</span></li>`).join("")}</ul>` : `<p class="meta" style="margin:0">–</p>`}</div>
    <div class="row">${m.upd ? `<button class="btn primary sm" data-a="proto">${t("act_update")}</button>` : ""}<button class="btn sm" data-a="proto">${t("mods_config")}</button><button class="btn sm danger" data-a="proto">${ic("trash", "sm")}${t("act_remove")}</button></div>
  </div></aside>`;
  return `<div class="notice info" style="margin-bottom:12px">${ic("shield")}${t("mods_backup_note")}</div>
    <div class="mods-layout"><section class="panel"><div class="panel-h"><h2>${t("mods_tab_installed")} <span class="meta">${list.length}</span></h2><span class="meta">${t("mods_loader", { loader: s.loader })}</span></div>
      <ul class="list">${rows}</ul>
      <div class="panel-h" style="border-top:1px solid var(--c-seam);border-bottom:0"><span class="meta" style="flex:1">${ic("users", "sm")} ${t("mods_players_need", { list: need })}</span><button class="btn sm" data-a="proto">${ic("box", "sm")}${t("mods_players_pack")}</button></div></section>
    ${detail}</div>`;
}
function screenMods() {
  const s = sv(S.modServer);
  const tabs = ["installed", "find", "coll", "hist"].map((k) => `<button role="tab" aria-selected="${S.modsTab === k}" data-a="mods-tab" data-v="${k}">${t("mods_tab_" + k)}</button>`).join("");
  let body = "";
  if (S.modsTab === "installed") body = modsInstalled(s);
  else if (S.modsTab === "find") {
    const res = [["Spark", "1.10.119", "server", "Профайлер нагрузки сервера"], ["Xaero's Minimap", "24.6.1", "client", "Мини-карта"], ["Farmer's Delight Refabricated", "2.2.4", "both", "Готовка и фермерство"], ["Styled Chat", "2.6.1", null, ""]];
    body = `<div class="stack"><div class="with-btn"><label class="sr" for="ms">${t("mods_search_ph")}</label><input class="input" id="ms" placeholder="${t("mods_search_ph")}"><button class="btn">${ic("search")}</button></div>
      <p class="meta" style="margin:0">${t("mods_search_src")}</p>
      <section class="panel"><ul class="list">${res.map(([n, v, side]) => `<li class="mod" style="grid-template-columns:minmax(0,1fr) auto"><div><b>${n}</b><div class="sub"><span class="mono">${v}</span>${side ? sideChip(side) : `<span class="chip warn">${ic("warn", "sm")}${t("mods_unknown_side")}</span>`}</div>${side ? "" : `<div class="meta" style="margin-top:4px">${t("mods_unknown_side_d")}</div>`}</div><button class="btn sm" data-a="proto">${ic("download", "sm")}${t("act_install")}</button></li>`).join("")}</ul></section></div>`;
  } else if (S.modsTab === "coll") {
    const cs = [["Ванильный+", 12, "Fabric 1.21.4"], ["Техно-сервер", 7, "Fabric 1.21.4"], ["Кентукки: хардкор", 23, "Project Zomboid B41"]];
    body = `<p class="lede" style="margin:0 0 16px">${t("mods_coll_lede")}</p><div class="row" style="margin-bottom:16px"><button class="btn primary" data-a="proto">${ic("plus")}${t("mods_coll_new")}</button><button class="btn" data-a="proto">${ic("upload")}${t("act_import")}</button></div>
      <div class="grid2">${cs.map(([n, c, tg]) => `<section class="panel coll"><div class="row" style="justify-content:space-between"><h2>${n}</h2>${ic("layers")}</div><div class="meta">${t("mods_coll_mods", { n: c })} · ${t("mods_coll_for", { target: tg })}</div><div class="row"><button class="btn sm primary" data-a="proto">${t("mods_coll_apply")}</button><button class="btn sm" data-a="proto">${t("act_clone")}</button><button class="btn sm" data-a="proto">${ic("download", "sm")}${t("act_export")}</button></div></section>`).join("")}</div>`;
  } else {
    const h = [["08:02", "Lithium 0.14.3 → 0.14.4", "cat_updates", false], ["01:12", "Sodium: выключен", "cat_modding", true], ["вчера 21:40", "+ Create Fabric 0.5.1-j, + Porting Lib", "cat_modding", true], ["вчера 21:38", "Бэкап модов перед установкой", "cat_app", true]];
    body = `<p class="lede" style="margin:0 0 16px">${t("mods_hist_lede")}</p><section class="panel"><ul class="list">${h.map(([w, d, c, b]) => `<li class="srv" style="grid-template-columns:110px minmax(0,1fr) auto"><span class="meta mono">${w}</span><div>${esc(d)}<div class="sub">${t(c)}</div></div>${b ? `<button class="btn sm" data-a="proto">${ic("restart", "sm")}${t("mods_hist_restore")}</button>` : `<span class="chip">${t("mods_update_avail", { v: "" }).trim()}</span>`}</li>`).join("")}</ul></section>`;
  }
  const opts = servers.map((x) => `<option value="${x.id}" ${x.id === S.modServer ? "selected" : ""}>${esc(x.name)} (${g(x.game).name})</option>`).join("");
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("mods_title")}</h1><p class="lede">${t("mods_lede")}</p></div>
    <div class="field"><label for="msrv">${t("mods_server_pick")}</label><select class="input" id="msrv" data-in="mod-server" style="min-width:260px">${opts}</select></div></div>
    <section class="panel" style="margin-bottom:16px"><div class="panel-b side-key">
      <div>${sideChip("server")}${t("mods_side_server_d")}</div><div>${sideChip("both")}${t("mods_side_both_d")}</div><div>${sideChip("client")}${t("mods_side_client_d")}</div></div></section>
    <div class="tabs" role="tablist">${tabs}</div>${S.modServer === "mc1" || S.modsTab !== "installed" ? body : `<div class="panel empty">${ic("mods", "lg")}<p>${S.modServer === "mc2" ? t("mods_no_mods_game") : t("proto_mods_only")}</p></div>`}</div>`;
}

/* ---------- Monitoring ---------- */
function series(seed, n, base, amp) { const a = []; let v = base; for (let i = 0; i < n; i++) { v += Math.sin(i * 0.37 + seed) * amp * 0.3 + Math.cos(i * 0.11 + seed * 2) * amp * 0.2; v = Math.max(2, Math.min(98, v)); a.push(v); } return a; }
function chart(lines) {
  const n = lines[0].d.length, path = (d) => d.map((v, i) => `${i ? "L" : "M"}${((i / (n - 1)) * 100).toFixed(2)} ${(100 - v).toFixed(2)}`).join(" ");
  return `<div class="chart"><svg viewBox="0 0 100 100" preserveAspectRatio="none" role="img" aria-label="${lines.map((l) => l.label).join(", ")}">
    ${[25, 50, 75].map((y) => `<line x1="0" x2="100" y1="${y}" y2="${y}" stroke="#2c3443" vector-effect="non-scaling-stroke"/>`).join("")}
    ${lines.map((l) => `<path d="${path(l.d)} L100 100 L0 100z" fill="${l.c}" opacity=".08"/><path d="${path(l.d)}" fill="none" stroke="${l.c}" stroke-width="2" vector-effect="non-scaling-stroke"/>`).join("")}</svg></div>`;
}
function screenMonitoring() {
  if (!S.monInstalled) return `<div class="page"><div class="page-head"><div class="t"><h1>${t("mon_title")}</h1><p class="lede">${t("mon_lede")}</p></div></div>
    <section class="panel empty">${ic("monitor", "lg")}<h2>${t("mon_off_title")}</h2><p>${t("mon_off_text")}</p><p class="meta">${t("mon_off_meta")}</p>
    ${S.monInstalling ? `<div style="max-width:320px;margin:0 auto" class="stack"><div class="progress" role="progressbar" aria-label="${t("mon_installing")}" aria-valuenow="${S.monInstalling}" aria-valuemin="0" aria-valuemax="100"><div style="width:${S.monInstalling}%"></div></div><span class="meta">${t("mon_installing")}</span></div>` : `<button class="btn primary" data-a="mon-install">${ic("download")}${t("mon_install")}</button>`}</section></div>`;
  const N = 60, ranges = ["15m", "1h", "24h"];
  const card = (title, val, lines) => `<section class="panel"><div class="panel-h"><h2>${title}</h2><span class="fact" style="padding:0;background:none"><span class="v" style="font-size:18px">${val}</span></span></div><div class="panel-b">${chart(lines)}</div></section>`;
  const sys = "#a9b2c1", srv = "#8ab4ff";
  const procs = [["Выживание с друзьями", 11, 4.1, "0,4"], ["Кентукки", 18, 5.0, "1,2"], [t("mon_client") + " (javaw.exe)", 22, 3.1, "0,1"], [t("mon_other"), 9, 6.0, "0,3"]];
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("mon_title")}</h1><p class="lede">${t("mon_lede")}</p></div>
    <div class="seg" role="group" aria-label="${t("mon_range")}">${ranges.map((r) => `<button data-a="mon-range" data-v="${r}" aria-pressed="${S.monRange === r}">${t("mon_" + r)}</button>`).join("")}</div></div>
    <div class="series-key" style="margin-bottom:12px"><span><i style="background:${sys}"></i>${t("mon_series_sys")}</span><span><i style="background:${srv}"></i>${t("mon_series_srv")}</span></div>
    <div class="mon-grid">
      ${card(t("mon_cpu"), "38 %", [{ d: series(1, N, 38, 14), c: sys, label: t("mon_series_sys") }, { d: series(4, N, 22, 8), c: srv, label: t("mon_series_srv") }])}
      ${card(t("mon_ram"), lang === "ru" ? "18,2 из 32 ГБ" : "18.2 of 32 GB", [{ d: series(2, N, 57, 3), c: sys, label: t("mon_series_sys") }, { d: series(5, N, 28, 2), c: srv, label: t("mon_series_srv") }])}
      ${card(t("mon_disk"), "12 MB/s", [{ d: series(3, N, 15, 18), c: sys, label: t("mon_series_sys") }])}
      ${card(t("mon_net"), "1,7 MB/s", [{ d: series(7, N, 20, 10), c: sys, label: t("mon_series_sys") }, { d: series(8, N, 12, 6), c: srv, label: t("mon_series_srv") }])}
      ${card(t("mon_temp"), "61 °C", [{ d: series(6, N, 61, 5), c: "#f0b44c", label: t("mon_temp") }])}
    </div>
    <section class="panel" style="margin-top:16px"><div class="panel-h"><h2>${t("mon_by_proc")}</h2></div>
      <div class="proc h"><span>${t("mon_proc")}</span><span class="num">${t("mon_proc_cpu")}</span><span class="num">${t("mon_proc_ram")}</span><span class="num">${t("mon_proc_net")}</span></div>
      ${procs.map(([n, c, r, net]) => `<div class="proc" style="border-top:1px solid var(--c-seam)"><span>${esc(n)}</span><span class="num">${c} %<div class="bar"><div style="width:${c * 2}%"></div></div></span><span class="num">${nf(r)} ${lang === "ru" ? "ГБ" : "GB"}<div class="bar"><div style="width:${(r / 32) * 100 * 2}%"></div></div></span><span class="num">${net} MB/s</span></div>`).join("")}</section>
    <div class="row" style="margin-top:16px;justify-content:space-between"><span class="meta">${t("mon_sample")} ${t("mon_off_meta")}</span><button class="btn sm danger" data-a="mon-remove">${t("mon_remove")}</button></div></div>`;
}

/* ---------- Diagnostics ---------- */
function screenDiagnostics() {
  const checks = [
    !S.diagFixed && ["fail", "dg_port_t", "dg_port_d", "dg_port_fix", "fix-port", "Bind failed: 0.0.0.0:2456/udp (WSAEADDRINUSE 10048)\nOwner: PID 8812 valheim_server.exe (not started by UGSM)"],
    ["warn", "dg_fw_t", "dg_fw_d", "dg_fw_fix", "proto"],
    ["warn", "dg_client_t", "dg_client_d", "dg_client_fix", "proto"],
    S.diagFixed && ["ok", "dg_port_t", null], ["ok", "dg_java_t"], ["ok", "dg_disk_t"], ["ok", "dg_files_t"],
  ].filter(Boolean);
  const cnt = (k) => checks.filter((c) => c[0] === k).length;
  const rows = checks.map(([k, title, desc, fix, act, raw]) => `<li class="diag"><span class="ic ${k}">${ic(k === "ok" ? "check" : k === "warn" ? "warn" : "fail")}</span>
    <div><h3>${k === "ok" && title === "dg_port_t" ? t("fix_done") : t(title)}</h3>${desc ? `<p>${t(desc)}</p>` : ""}${raw ? `<details><summary>${t("dg_raw")}</summary><pre>${esc(raw)}</pre></details>` : ""}</div>
    <div class="act">${fix ? `<button class="btn sm ${k === "fail" ? "primary" : ""}" data-a="${act}">${t(fix)}</button>` : ""}</div></li>`).join("");
  const cats = ["app", "lifecycle", "install", "modding", "updates", "diag", "mon"];
  const logs = appLogs.filter((l) => S.dgCat === "all" || l[2] === "cat_" + S.dgCat).map(([ts, lv, c, m]) => `<div class="log-row"><span class="ts">${ts}</span><span class="lvl ${lv}">${lv}</span><span class="cat meta">${t(c)}</span><span class="msg mono">${esc(m)}</span></div>`).join("");
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("dg_title")}</h1><p class="lede">${t("dg_lede")}</p></div>
    <div class="field"><label for="dg-scope">${t("dg_scope")}</label><select class="input" id="dg-scope"><option>${t("dg_scope_all")}</option>${servers.map((s) => `<option>${esc(s.name)}</option>`).join("")}</select></div>
    <button class="btn" data-a="dg-run">${ic("restart")}${t("dg_run")}</button></div>
    <section class="panel"><div class="panel-h"><h2>${dgSummary(cnt("fail"), cnt("warn"), cnt("ok"))}</h2></div><ul class="list">${rows}</ul></section>
    <section class="panel" style="margin-top:16px"><div class="panel-h"><h2>${t("dg_logs")}</h2>
      <label class="sr" for="dg-cat">${t("dg_log_cat")}</label><select class="input" id="dg-cat" data-in="dg-cat" style="width:auto"><option value="all">${t("dg_log_cat_all")}</option>${cats.map((c) => `<option value="${c}" ${S.dgCat === c ? "selected" : ""}>${t("cat_" + c)}</option>`).join("")}</select>
      <button class="btn sm" data-a="proto">${ic("download", "sm")}${t("act_export")}</button><button class="btn sm ghost" data-a="proto">${ic("trash", "sm")}${t("dg_logs_clean")}</button></div>
      <div class="panel-b" style="padding-bottom:8px"><p class="meta" style="margin:0">${t("dg_logs_lede")} ${t("dg_logs_size")}.</p></div>${logs || `<p class="empty">–</p>`}</section></div>`;
}

function dgSummary(f, w, o) { return [t("dg_n_fail", { n: f }), t("dg_n_warn", { n: w }), t("dg_n_ok", { n: o })].join(", "); }

/* ---------- Backups ---------- */
function backupCard(s) {
  const data = { mc1: [["сегодня 06:00", "today 06:00", "412"], ["вчера 18:00", "yesterday 18:00", "405"]], pz1: [["сегодня 03:00", "today 03:00", "1 870"], null], vh1: [["вчера 23:10", "yesterday 23:10", "96"], ["вчера 11:10", "yesterday 11:10", "95"]], mc2: [null, null] }[s.id];
  const method = { mc: "bk_method_mc", pz: "bk_method_pz", vh: "bk_method_vh", tr: "bk_method_vh" }[s.game];
  const slot = (d, k) => d ? `<div class="slot"><div class="meta">${t(k)}: ${t(k + "_d")}</div><div class="when">${lang === "ru" ? d[0] : d[1]}</div><div class="row"><span class="chip ok">${ic("check", "sm")}${t("bk_verified")}</span><span class="meta">${d[2]} ${lang === "ru" ? "МБ" : "MB"}</span></div><div class="row" style="margin-top:4px"><button class="btn sm" data-a="restore" data-v="${s.id}|${lang === "ru" ? d[0] : d[1]}">${ic("restart", "sm")}${t("bk_restore")}</button><button class="btn sm ghost" data-a="proto">${t("bk_verify")}</button></div></div>`
    : `<div class="slot empty-slot"><div class="meta">${t(k)}</div><div>${t("bk_none")}</div></div>`;
  return `<section class="panel"><div class="panel-h">${gtile(g(s.game), "sm")}<h2>${esc(s.name)}</h2><span class="meta">${t("bk_schedule")}: ${t("bk_every", { h: 6 })}</span><button class="btn sm" data-a="backup" data-v="${s.id}">${ic("backup", "sm")}${t("bk_now")}</button></div>
    <div class="panel-b stack"><div class="slots">${slot(data[0], "bk_primary")}${slot(data[1], "bk_inter")}</div>
    <p class="meta" style="margin:0"><b style="color:var(--c-ink-2)">${t("bk_method")}:</b> ${t(method)}</p></div></section>`;
}
function screenBackups() {
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("bk_title")}</h1><p class="lede">${t("bk_lede")}</p></div></div>
    <div class="notice info" style="margin-bottom:16px">${ic("info")}<div>${t("bk_rot")}<br>${t("bk_auto_before")}</div></div>
    <div class="stack">${servers.map(backupCard).join("")}</div></div>`;
}

/* ---------- Settings ---------- */
function screenSettings() {
  const secs = ["appearance", "behavior", "storage", "maint", "language"];
  const seg = (name, opts, cur) => `<div class="seg" role="group">${opts.map((o) => `<button data-a="${name}" data-v="${o[0]}" aria-pressed="${cur === o[0]}">${o[1]}</button>`).join("")}</div>`;
  const tog = (id, k, d, on = true) => `<div class="toggle-row"><div><label for="${id}">${t(k)}</label>${d ? `<div class="d">${t(d)}</div>` : ""}</div><label class="switch"><input type="checkbox" id="${id}" ${on ? "checked" : ""}><span></span></label></div>`;
  const dir = (k, v) => `<div class="field"><label for="d-${k}">${t(k)}</label><div class="with-btn"><input class="input mono" id="d-${k}" value="${v}"><button class="btn" data-a="proto">${t("act_browse")}</button></div></div>`;
  const body = {
    appearance: `<div class="stack"><div class="field"><span class="lbl">${t("set_theme")}</span>${seg("noop", [["dark", t("theme_dark")]], "dark")}<span class="help">${t("set_theme_help")}</span></div>
      <div class="field"><span class="lbl">${t("set_anim")}</span>${seg("anim", [["full", t("anim_full")], ["reduced", t("anim_reduced")], ["off", t("anim_off")]], S.anim)}<span class="help">${t("set_anim_help")}</span></div></div>`,
    behavior: `<div>${tog("b1", "set_autostart", "set_autostart_d", false)}${tog("b2", "set_autoservers", "set_autoservers_d")}
      <div class="toggle-row"><span>${t("set_close")}</span>${seg("close-act", [["tray", t("close_tray")], ["ask", t("close_ask")], ["quit", t("close_quit")]], S.closeAction)}</div>
      ${tog("b3", "set_notify", "set_notify_d")}${tog("b4", "set_confirm", "set_confirm_d")}</div>`,
    storage: `<div class="form">${dir("set_dir_servers", "E:\\UGSM\\servers")}${dir("set_dir_backups", "E:\\UGSM\\backups")}${dir("set_dir_logs", "%LOCALAPPDATA%\\UGSM\\logs")}${dir("set_dir_temp", "%TEMP%\\UGSM")}</div>`,
    maint: `<div><div class="toggle-row"><div>${t("set_log_ret")}<div class="d">${t("set_log_ret_d")}</div></div><span class="chip">2</span></div>
      <div class="toggle-row"><label for="m-bk">${t("set_bk_default")}</label><select class="input" id="m-bk" style="width:auto">${[3, 6, 12, 24].map((h) => `<option ${h === 6 ? "selected" : ""}>${t("bk_every", { h })}</option>`).join("")}<option>${t("bk_off")}</option></select></div>
      <div class="toggle-row"><span>${t("set_updates")}</span>${seg("noop", [["n", t("upd_notify")], ["a", t("upd_auto")], ["o", t("upd_off")]], "n")}</div>
      <div class="toggle-row"><div>${t("set_cache")}<div class="d">${t("set_cache_d")}</div></div><button class="btn sm" data-a="proto">${t("set_cache_clean")}</button></div></div>`,
    language: `<div class="field"><span class="lbl">${t("set_language")}</span><div class="seg" role="group"><button data-a="lang" data-v="ru" aria-pressed="${lang === "ru"}" lang="ru">Русский</button><button data-a="lang" data-v="en" aria-pressed="${lang === "en"}" lang="en">English</button></div><span class="help">${t("set_lang_help")}</span></div>`,
  }[S.setTab];
  return `<div class="page"><div class="page-head"><div class="t"><h1>${t("set_title")}</h1></div></div>
    <div class="settings"><nav class="subnav" aria-label="${t("set_title")}">${secs.map((k) => `<button data-a="set-tab" data-v="${k}" aria-current="${S.setTab === k}">${t("set_" + k)}</button>`).join("")}</nav>
    <section class="panel"><div class="panel-h"><h2>${t("set_" + S.setTab)}</h2></div><div class="panel-b">${body}</div></section></div></div>`;
}

/* ---------- Wizard ---------- */
function screenWizard() {
  const w = S.wz, game = g(w.game);
  const steps = Array.from({ length: 9 }, (_, i) => `<li class="${i + 1 < w.step ? "done" : ""}" ${i + 1 === w.step ? 'aria-current="step"' : ""}>${t("wz_s" + (i + 1))}</li>`).join("");
  let body = "";
  switch (w.step) {
    case 1: body = `<h2>${t("wz_game_q")}</h2><div class="pick">${games.map((x) => `<button data-a="wz-pick" data-v="${x.id}" aria-pressed="${w.game === x.id}">${gtile(x, "sm")}${x.name}</button>`).join("")}</div>`; break;
    case 2: body = `<h2>${t("wz_name_q")}</h2><div class="field"><label for="wz-name">${t("wz_s2")}</label><input class="input" id="wz-name" data-in="wz-name" value="${esc(w.name)}" placeholder="${t("wz_name_ph")}" aria-describedby="wz-nh"><span class="help" id="wz-nh">${t("wz_name_help")}</span></div>`; break;
    case 3: body = `<h2>${t("wz_dirs_q")}</h2><div class="field"><label for="wz-d1">${t("wz_dir_install")}</label><div class="with-btn"><input class="input mono" id="wz-d1" value="E:\\UGSM\\shared\\${game.id}"><button class="btn" data-a="proto">${t("act_browse")}</button></div><span class="help">${t("wz_dir_install_help")} ${t("wz_disk_free", { free: lang === "ru" ? "212 ГБ" : "212 GB", drive: "E:" })}</span></div>
      <div class="field"><label for="wz-d2">${t("wz_dir_data")}</label><div class="with-btn"><input class="input mono" id="wz-d2" value="E:\\UGSM\\servers\\${esc(slug(w.name) || "new-server")}"><button class="btn" data-a="proto">${t("act_browse")}</button></div></div>`; break;
    case 4: body = `<h2>${t("wz_ver_q")}</h2><div class="form"><div class="field"><label for="wz-v">${t("wz_ver")}</label><select class="input" id="wz-v"><option>1.21.4</option><option>1.21.1</option><option>1.20.1</option></select></div>
      <div class="field"><span class="lbl">${t("wz_loader")}</span><div class="seg" role="group">${[...game.loaders, t("loader_none")].map((l) => `<button data-a="wz-loader" data-v="${esc(l)}" aria-pressed="${w.loader === l}">${esc(l)}</button>`).join("")}</div><span class="help">${t("wz_loader_help")}</span></div></div>`; break;
    case 5: body = `<h2>${t("wz_basic_q")}</h2><div class="form"><div class="field"><label for="w5a">${t("cfg_players")}</label><input class="input" id="w5a" type="number" value="10"></div><div class="field"><label for="w5b">${t("cfg_port")}</label><input class="input mono" id="w5b" type="number" value="25567"></div>
      <div class="field"><label for="w5c">${t("cfg_difficulty")}</label><select class="input" id="w5c">${["peaceful", "easy", "normal", "hard"].map((d) => `<option ${d === "normal" ? "selected" : ""}>${t("diff_" + d)}</option>`).join("")}</select></div><div class="field"><label for="w5d">${t("cfg_seed")}</label><input class="input mono" id="w5d" placeholder="${t("cfg_seed_help")}"></div></div>`; break;
    case 6: body = `<h2>${t("wz_mode_q")}</h2><div class="choice">${["auto", "manual"].map((m) => `<button data-a="wz-mode" data-v="${m}" aria-pressed="${w.mode === m}"><b>${ic(m === "auto" ? "wand" : "settings")} ${t("wz_mode_" + m)}</b><span class="d">${t("wz_mode_" + m + "_d")}</span></button>`).join("")}</div>`; break;
    case 7: body = `<h2>${t("wz_check_q")}</h2><ul class="checks"><li class="ok">${ic("check")}${t("wz_chk_disk")}</li><li class="ok">${ic("check")}${t("wz_chk_port")}</li><li class="ok">${ic("check")}${t("wz_chk_java")}</li><li class="warn">${ic("warn")}<div>${t("wz_chk_fw")}<label class="row" style="margin-top:8px;gap:8px"><input type="checkbox" ${w.fw ? "checked" : ""} data-in="wz-fw" style="accent-color:var(--c-accent)">${t("wz_chk_fw_fix")}</label></div></li></ul>`; break;
    case 8: { const st = [1, 2, 3, 4].map((i) => `<li class="${w.prog >= i * 25 ? "ok" : ""}">${w.prog >= i * 25 ? ic("check") : ic("clock")}${t("wz_inst_" + i)}</li>`).join("");
      body = `<h2>${t("wz_install_q")}</h2><div class="progress" role="progressbar" aria-label="${t("wz_install_q")}" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${w.prog}"><div style="width:${w.prog}%"></div></div><ul class="checks">${st}</ul><p class="meta">${t("wz_proto_note")}</p>`; break; }
    case 9: body = `<div class="empty" style="padding:24px 0">${ic("check", "lg")}<h2>${t("wz_done_q")}</h2><p>${t("wz_done_text", { name: esc(w.name || (lang === "ru" ? "Новый сервер" : "New server")) })}</p><a class="btn primary" href="#game-${w.game}">${t("wz_done_open")}</a></div>`; break;
  }
  const nav = w.step < 8 ? `<div class="row" style="justify-content:space-between;margin-top:24px;border-top:1px solid var(--c-seam);padding-top:16px">
    <button class="btn ghost" data-a="wz-back" ${w.step === 1 ? "disabled" : ""}>${t("act_back")}</button>
    <button class="btn primary" data-a="wz-next" ${w.step === 2 && !w.name.trim() ? "disabled" : ""}>${w.step === 7 ? t("wz_install_btn") : t("act_next")}</button></div>` : "";
  return `<div class="page"><div class="crumbs"><a href="#library">${t("lib_title")}</a>${ic("chev", "sm")}<span>${t("wz_title")}</span></div><div class="page-head"><div class="t"><h1>${t("wz_title")}</h1></div></div>
    <div class="wizard"><ol class="steps" aria-label="${t("wz_title")}">${steps}</ol><section class="panel"><div class="panel-b stack">${body}${nav}</div></section></div></div>`;
}
const slug = (s) => s.toLowerCase().replace(/[^a-zа-я0-9]+/gi, "-").replace(/^-|-$/g, "");

/* ---------- Dialogs ---------- */
function dialog() {
  const d = S.dialog; if (!d) return "";
  let inner = "";
  if (d.type === "close") {
    const list = running().map((s) => `«${esc(s.name)}»`).join(", ");
    inner = `<h2 id="dlg-h">${t("close_title")}</h2>${running().length ? `<p>${t("close_text", { list })}</p>` : ""}
      <div class="opt-list" role="radiogroup" aria-labelledby="dlg-h">${["tray", "stop", "leave"].map((o, i) => `<label><input type="radio" name="cl" value="${o}" ${i === 0 ? "checked" : ""}><div><b>${t("close_opt_" + o)}</b><div class="d">${t("close_opt_" + o + "_d")}</div></div></label>`).join("")}</div>
      <label class="row" style="gap:8px"><input type="checkbox" style="accent-color:var(--c-accent)"> ${t("close_remember")}</label>
      <div class="acts"><button class="btn ghost" data-a="dlg-cancel">${t("act_cancel")}</button><button class="btn primary" data-a="close-go">${t("close_go")}</button></div>`;
  } else if (d.type === "kill") {
    const s = sv(d.id);
    inner = `<h2 id="dlg-h">${t("kill_title", { name: esc(s.name) })}</h2><p>${t("kill_text", { ago: t("ago_min", { n: 4 }) })}</p>
      <div class="acts"><button class="btn ghost" data-a="dlg-cancel">${t("act_cancel")}</button><button class="btn danger-fill" data-a="kill-go" data-v="${s.id}">${t("kill_go")}</button></div>`;
  } else if (d.type === "fix") {
    inner = `<h2 id="dlg-h">${t("fix_confirm_title")}</h2><p>${t("fix_confirm_text")}</p>
      <div class="acts"><button class="btn ghost" data-a="dlg-cancel">${t("act_cancel")}</button><button class="btn primary" data-a="fix-go">${t("dg_port_fix")}</button></div>`;
  } else if (d.type === "restore") {
    const s = sv(d.id);
    inner = `<h2 id="dlg-h">${t("bk_restore_title", { name: esc(s.name), when: d.when })}</h2><p>${t("bk_restore_text")}</p>
      <div class="acts"><button class="btn ghost" data-a="dlg-cancel">${t("act_cancel")}</button><button class="btn primary" data-a="restore-go">${t("bk_restore")}</button></div>`;
  }
  return `<div class="scrim" data-a="dlg-scrim"><div class="dialog" role="dialog" aria-modal="true" aria-labelledby="dlg-h">${inner}</div></div>`;
}

/* ---------- Toasts ---------- */
function toast(msg, kind = "info") {
  const el = document.createElement("div");
  el.className = "toast";
  el.innerHTML = `${ic(kind === "ok" ? "check" : kind === "fail" ? "fail" : "info")}<div>${msg}</div>`;
  el.querySelector("svg").style.color = kind === "ok" ? "var(--c-run)" : kind === "fail" ? "var(--c-fail)" : "var(--c-accent)";
  $("#toasts").appendChild(el);
  setTimeout(() => el.remove(), 4200);
}

/* ---------- Render ---------- */
function render() {
  document.documentElement.lang = lang;
  document.title = lang === "ru" ? "UGSM: прототип интерфейса" : "UGSM: interface prototype";
  const focusKey = document.activeElement && (document.activeElement.id || (document.activeElement.dataset.a ? document.activeElement.dataset.a + "|" + (document.activeElement.dataset.v || "") : ""));
  const screen = { library: screenLibrary, game: screenGame, server: screenServer, new: screenWizard, mods: screenMods, monitoring: screenMonitoring, diagnostics: screenDiagnostics, backups: screenBackups, settings: screenSettings }[S.route]();
  const scroll = $(".content") ? $(".content").scrollTop : 0;
  $("#window").innerHTML = `${titlebar()}<div class="main">${rail()}<main class="content" id="content">${screen}</main></div>`;
  $("#window").classList.toggle("max", S.win === "max");
  $("#desk").classList.toggle("minimized", S.win === "min");
  $("#desk-empty").textContent = t("desk_min_text");
  $("#taskbar").innerHTML = taskbar();
  $("#overlay").innerHTML = dialog();
  document.body.dataset.anim = S.anim;
  if (S.keepScroll) $(".content").scrollTop = scroll;
  S.keepScroll = false;
  const con = $("#con"); if (con) con.scrollTop = con.scrollHeight;
  if (S.dialog) { const f = $(".dialog .btn.primary, .dialog .btn.danger-fill"); f && f.focus(); }
  else if (focusKey) {
    const el = document.getElementById(focusKey) || (focusKey.includes("|") && document.querySelector(`[data-a="${focusKey.split("|")[0]}"][data-v="${CSS.escape(focusKey.split("|")[1])}"]`) || (focusKey.endsWith("|") && document.querySelector(`[data-a="${focusKey.slice(0, -1)}"]`)));
    el && el.focus({ preventScroll: true });
  }
}
function rerender() { S.keepScroll = true; render(); }

/* ---------- Server simulation ---------- */
function setStatus(s, st, after) { s.status = st; rerender(); if (after) setTimeout(after, 1400); }
function start(s) {
  setStatus(s, "starting", () => {
    s.status = "running"; s.ram = s.ramMax ? s.ramMax * 0.55 : 1.8; s.cpu = 7; s.up = "0 мин"; s.upEn = "0 min";
    (consoleLines[s.id] = consoleLines[s.id] || []).push(["", `[${hhmm()}] Server started`]); rerender(); toast(t("t_started", { name: esc(s.name) }), "ok");
  });
}
function stop(s, then) {
  setStatus(s, "stopping", () => { s.status = "stopped"; s.ram = 0; s.cpu = 0; rerender(); toast(t("t_stopped", { name: esc(s.name) })); then && then(); });
}
const hhmm = () => new Date().toTimeString().slice(0, 8);

/* ---------- Events ---------- */
document.addEventListener("click", (e) => {
  const el = e.target.closest("[data-a]"); if (!el) { if (S.tray && !e.target.closest(".tray-menu")) { S.tray = false; render(); } return; }
  const a = el.dataset.a, v = el.dataset.v;
  if (a === "dlg-scrim" && e.target !== el) return;
  if (S.tray && !el.closest(".tray-menu") && a !== "tray") S.tray = false;
  const acts = {
    lang: () => { lang = v; try { localStorage.setItem("ugsm-lang", v); } catch (x) {} },
    "win-min": () => { S.win = "min"; },
    "win-max": () => { S.win = S.win === "max" ? "normal" : "max"; },
    "win-close": () => { S.tray = false; if (S.closeAction === "tray") S.win = "min"; else S.dialog = { type: "close" }; },
    tray: () => { S.tray = !S.tray; },
    "tray-open": () => { S.tray = false; S.win = "normal"; },
    "open-server": () => { S.tray = false; S.win = "normal"; S.tab = "overview"; go("server-" + v); },
    "stop-all": () => { S.tray = false; running().forEach((s) => stop(s)); },
    proto: () => toast(t("proto_action")),
    copy: () => { navigator.clipboard?.writeText(v).then(() => toast(t("act_copied"), "ok")).catch(() => toast(v)); },
    start: () => start(sv(v)),
    stop: () => stop(sv(v)),
    restart: () => stop(sv(v), () => start(sv(v))),
    kill: () => { S.dialog = { type: "kill", id: v }; },
    "kill-go": () => { const s = sv(v); s.status = "stopped"; s.ram = 0; S.dialog = null; toast(t("kill_done", { name: esc(s.name) })); },
    tab: () => { S.tab = v; S.auto = false; },
    "cfg-mode": () => { S.cfgMode = v; },
    auto: () => { S.auto = !S.auto; },
    "auto-apply": () => { if (S.autoPick.ram) S.cfgRam = 4; S.cfgDirty += Object.values(S.autoPick).filter(Boolean).length; S.auto = false; },
    "cfg-save": () => { S.cfgDirty = 0; toast(t("t_saved"), "ok"); },
    "cfg-discard": () => { S.cfgDirty = 0; S.cfgRam = 6; },
    "mod-sel": () => { S.mod = v; },
    "mod-up": () => { const l = mods[S.route === "server" ? S.server : S.modServer]; const i = +v; [l[i - 1], l[i]] = [l[i], l[i - 1]]; },
    "mod-down": () => { const l = mods[S.route === "server" ? S.server : S.modServer]; const i = +v; [l[i + 1], l[i]] = [l[i], l[i + 1]]; },
    "mods-tab": () => { S.modsTab = v; },
    "mon-install": () => { S.monInstalling = 5; const tick = () => { S.monInstalling += 19; if (S.monInstalling >= 100) { S.monInstalling = false; S.monInstalled = true; } rerender(); if (S.monInstalling) setTimeout(tick, 350); }; setTimeout(tick, 350); },
    "mon-remove": () => { S.monInstalled = false; },
    "mon-range": () => { S.monRange = v; },
    "dg-run": () => toast(dgSummary(S.diagFixed ? 0 : 1, 2, S.diagFixed ? 4 : 3)),
    "fix-port": () => { S.dialog = { type: "fix" }; },
    "fix-go": () => { S.diagFixed = true; S.dialog = null; const s = sv("vh1"); s.status = "stopped"; s.port = 2460; s.address = "192.168.1.24:2460"; toast(t("fix_done"), "ok"); },
    backup: () => { const s = sv(v); toast(t("bk_running", { name: esc(s.name) })); setTimeout(() => toast(t("bk_done", { name: esc(s.name) }), "ok"), 1600); },
    restore: () => { const [id, when] = v.split("|"); S.dialog = { type: "restore", id, when }; },
    "restore-go": () => { const s = sv(S.dialog.id); toast(t("bk_restore_done", { name: esc(s.name), when: S.dialog.when }), "ok"); S.dialog = null; },
    "set-tab": () => { S.setTab = v; },
    anim: () => { S.anim = v; },
    "close-act": () => { S.closeAction = v; },
    noop: () => {},
    "dlg-cancel": () => { S.dialog = null; },
    "dlg-scrim": () => { S.dialog = null; },
    "close-go": () => {
      const choice = document.querySelector('input[name="cl"]:checked').value; S.dialog = null;
      if (choice === "tray") S.win = "min";
      else { if (choice === "stop") running().forEach((s) => stop(s)); toast(t("quit_done")); }
    },
    "wz-game": () => { S.wz = { ...S.wz, step: 2, game: v, loader: g(v).loaders[0] }; },
    "wz-pick": () => { S.wz.game = v; S.wz.loader = g(v).loaders[0]; },
    "wz-loader": () => { S.wz.loader = v; },
    "wz-mode": () => { S.wz.mode = v; },
    "wz-back": () => { S.wz.step = Math.max(1, S.wz.step - 1); },
    "wz-next": () => {
      S.wz.step++;
      if (S.wz.step === 8) { S.wz.prog = 0; const tick = () => { S.wz.prog += 25; if (S.wz.prog >= 100) { S.wz.step = 9; } rerender(); if (S.wz.step === 8) setTimeout(tick, 700); }; setTimeout(tick, 500); }
    },
  };
  if (acts[a]) {
    if (el.tagName === "A") { if (a === "wz-game") acts[a](); return; }
    e.preventDefault(); acts[a](); rerender();
  }
});
document.addEventListener("input", (e) => {
  const el = e.target, k = el.dataset.in; if (!k) return;
  if (k === "ram") { S.cfgRam = +el.value; S.cfgDirty = Math.max(S.cfgDirty, 1); rerender(); }
  else if (k === "dirty") { if (!S.cfgDirty) { S.cfgDirty = 1; rerender(); } }
  else if (k === "wz-name") { const had = !!S.wz.name.trim(); S.wz.name = el.value; if (had !== !!el.value.trim()) rerender(); }
});
document.addEventListener("change", (e) => {
  const el = e.target, k = el.dataset.in; if (!k) return;
  if (k === "pick") S.autoPick[el.dataset.v] = el.checked;
  else if (k === "mod-on") mods[S.route === "server" ? S.server : S.modServer][+el.dataset.v].on = el.checked;
  else if (k === "mod-server") S.modServer = el.value;
  else if (k === "dg-cat") S.dgCat = el.value;
  else if (k === "wz-fw") S.wz.fw = el.checked;
  else if (k === "dirty") return;
  rerender();
});
document.addEventListener("submit", (e) => {
  if (e.target.dataset.f !== "con") return;
  e.preventDefault();
  const inp = $("#con-in"), v = inp.value.trim(); if (!v) return;
  const l = consoleLines[S.server];
  l.push(["u", `> ${v}`]);
  if (/^say /.test(v)) l.push(["", `[${hhmm()}] [Server thread/INFO]: [Server] ${v.slice(4)}`]);
  else if (v === "list") l.push(["", `[${hhmm()}] [Server thread/INFO]: There are 3 of a max of 10 players online: Lisichka, dimon_2009, Ksenon`]);
  else l.push(["d", `[${hhmm()}] ${t("proto_action")}`]);
  rerender(); $("#con-in").focus();
});
document.addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  if (S.dialog) { S.dialog = null; render(); } else if (S.tray) { S.tray = false; render(); $(".tray-btn").focus(); }
});
window.addEventListener("hashchange", () => { const prev = S.route + S.server; readHash(); if (S.route === "new" && prev !== "new") {} if (prev !== S.route + S.server) { if (S.route === "server") { S.tab = "overview"; S.cfgDirty = 0; S.auto = false; } $(".content") && ($(".content").scrollTop = 0); } render(); });

readHash(); render();
}

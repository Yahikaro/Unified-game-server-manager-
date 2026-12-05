//! The individual checks. Each one pushes its findings and a [`CheckResult`]
//! into a [`Collector`]. See the module docs of `diagnostics` for the rules.

use super::java::{format_requirement, satisfies};
use super::{CheckResult, CheckStatus, Finding, Fix, Probes, ServerCtx, Severity, kv};
use crate::adapter::maintenance::{DiagnosticsProvider, PortSpec, RequiredKind};
use crate::instance::InstanceManifest;
use crate::paths::AppPaths;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
/// Below this much free space: warning `disk_low`.
pub(super) const DISK_LOW_BYTES: u64 = GIB;
/// Below this much free space: error `disk_critical`.
pub(super) const DISK_CRITICAL_BYTES: u64 = 200 * MIB;
/// How far above a busy port to look for a free one.
const PORT_SEARCH_RANGE: u32 = 100;

#[derive(Default)]
pub(super) struct Collector {
    pub checks: Vec<CheckResult>,
    pub findings: Vec<Finding>,
}

impl Collector {
    fn finish(&mut self, check: &str, findings: Vec<Finding>) {
        let status = match findings.iter().map(|f| f.severity).max() {
            Some(Severity::Error) => CheckStatus::Error,
            Some(Severity::Warning) => CheckStatus::Warning,
            Some(Severity::Info) | None => CheckStatus::Ok,
        };
        self.checks.push(CheckResult {
            id: check.into(),
            status,
        });
        self.findings.extend(findings);
    }

    fn skip(&mut self, check: &str) {
        self.checks.push(CheckResult {
            id: check.into(),
            status: CheckStatus::Skipped,
        });
    }
}

fn finding(
    check: &str,
    code: &str,
    discriminator: Option<&str>,
    severity: Severity,
    params: &[(&str, String)],
    fix: Option<Fix>,
) -> Finding {
    Finding {
        id: match discriminator {
            Some(d) => format!("{code}:{d}"),
            None => code.to_string(),
        },
        check: check.into(),
        code: code.into(),
        severity,
        params: params.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
        fix,
    }
}

fn show(p: &Path) -> String {
    p.display().to_string()
}

/// Relative path for display, always with `/`.
fn show_rel(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Create and delete a uniquely named file in `dir`.
fn probe_write(dir: &Path) -> std::io::Result<()> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = format!(
        ".ugsm-write-probe-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let path = dir.join(name);
    let result = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .and_then(|mut f| f.write_all(b"ugsm"));
    let removed = std::fs::remove_file(&path);
    result?;
    removed
}

// ---------------------------------------------------------------------------
// Application-wide checks
// ---------------------------------------------------------------------------

pub(super) fn app_dirs(out: &mut Collector, paths: &AppPaths) {
    const CHECK: &str = "app_dirs";
    let dirs = [
        ("servers", &paths.servers_dir),
        ("backups", &paths.backups_dir),
        ("logs", &paths.logs_dir),
        ("temp", &paths.temp_dir),
        ("config", &paths.config_dir),
    ];
    let mut findings = Vec::new();
    for (name, dir) in dirs {
        let ok = std::fs::create_dir_all(dir).and_then(|_| probe_write(dir));
        if ok.is_err() {
            findings.push(finding(
                CHECK,
                "dir_not_writable",
                Some(name),
                Severity::Error,
                &[("dir", name.into()), ("path", show(dir))],
                None,
            ));
        }
    }
    out.finish(CHECK, findings);
}

pub(super) fn disk_space(out: &mut Collector, paths: &AppPaths, system: &dyn super::SystemProbe) {
    const CHECK: &str = "disk_space";
    let mut findings = Vec::new();
    for (name, dir) in [("servers", &paths.servers_dir), ("backups", &paths.backups_dir)] {
        let Some(free) = system.free_space(dir) else { continue };
        let (code, severity) = if free < DISK_CRITICAL_BYTES {
            ("disk_critical", Severity::Error)
        } else if free < DISK_LOW_BYTES {
            ("disk_low", Severity::Warning)
        } else {
            continue;
        };
        findings.push(finding(
            CHECK,
            code,
            Some(name),
            severity,
            &[("dir", name.into()), ("path", show(dir)), ("free_bytes", free.to_string())],
            None,
        ));
    }
    out.finish(CHECK, findings);
}

// ---------------------------------------------------------------------------
// Server checks
// ---------------------------------------------------------------------------

pub(super) fn server_checks(out: &mut Collector, paths: &AppPaths, server: &ServerCtx, probes: &Probes) {
    let root_exists = server.root.is_dir();
    instance(out, server, root_exists);
    ram(out, server, probes);

    let diag = server.adapter.diagnostics();
    // Everything below needs the manifest; most also need the files.
    let with_instance = server.instance.zip(diag);
    let with_files = with_instance.filter(|_| root_exists);

    match with_files {
        Some((inst, diag)) => files(out, server, inst, diag),
        None => out.skip("files"),
    }
    if root_exists {
        permissions(out, server, with_instance);
    } else {
        out.skip("permissions");
    }
    match with_files {
        Some((inst, diag)) if !server.running => ports(out, server, inst, diag, probes),
        _ => out.skip("ports"),
    }
    match with_instance.and_then(|(inst, diag)| diag.java(inst)) {
        Some(req) => java(out, paths, &req, probes),
        None => out.skip("java"),
    }
    match with_files {
        Some((inst, diag)) => adapter(out, server, inst, diag),
        None => out.skip("adapter"),
    }
}

fn instance(out: &mut Collector, server: &ServerCtx, root_exists: bool) {
    const CHECK: &str = "instance";
    let mut findings = Vec::new();
    if !root_exists {
        findings.push(finding(
            CHECK,
            "server_root_missing",
            None,
            Severity::Error,
            &[("path", show(server.root))],
            None,
        ));
    } else if server.instance.is_none() {
        findings.push(finding(
            CHECK,
            "instance_unreadable",
            None,
            Severity::Error,
            &[("path", show(&InstanceManifest::path_in(server.root)))],
            None,
        ));
    }
    out.finish(CHECK, findings);
}

fn ram(out: &mut Collector, server: &ServerCtx, probes: &Probes) {
    const CHECK: &str = "ram";
    let total_mb = probes.system.total_ram_mb();
    if total_mb == 0 {
        out.skip(CHECK);
        return;
    }
    let req = server.adapter.descriptor().requirements;
    let (code, need, severity) = if total_mb < u64::from(req.min_ram_mb) {
        ("ram_below_min", req.min_ram_mb, Severity::Error)
    } else if total_mb < u64::from(req.recommended_ram_mb) {
        ("ram_below_recommended", req.recommended_ram_mb, Severity::Warning)
    } else {
        out.finish(CHECK, Vec::new());
        return;
    };
    let f = finding(
        CHECK,
        code,
        None,
        severity,
        &[("total_mb", total_mb.to_string()), ("need_mb", need.to_string())],
        None,
    );
    out.finish(CHECK, vec![f]);
}

fn files(out: &mut Collector, server: &ServerCtx, inst: &InstanceManifest, diag: &dyn DiagnosticsProvider) {
    const CHECK: &str = "files";
    let mut findings = Vec::new();
    for req in diag.required_paths(inst) {
        let abs = server.root.join(&req.path);
        let present = match req.kind {
            RequiredKind::File => abs.is_file(),
            RequiredKind::Directory => abs.is_dir(),
        };
        if present {
            continue;
        }
        let kind = match req.kind {
            RequiredKind::File => "file",
            RequiredKind::Directory => "directory",
        };
        // Only offer to create a directory where nothing is in the way.
        let fix = (req.creatable && req.kind == RequiredKind::Directory && !abs.exists())
            .then(|| Fix::CreateDirectory { path: abs.clone() });
        let rel = show_rel(&req.path);
        findings.push(finding(
            CHECK,
            "required_missing",
            Some(&rel),
            Severity::Error,
            &[("path", rel.clone()), ("kind", kind.into())],
            fix,
        ));
    }
    out.finish(CHECK, findings);
}

fn permissions(out: &mut Collector, server: &ServerCtx, with_instance: Option<(&InstanceManifest, &dyn DiagnosticsProvider)>) {
    const CHECK: &str = "permissions";
    let mut findings = Vec::new();
    if probe_write(server.root).is_err() {
        findings.push(finding(
            CHECK,
            "dir_not_writable",
            Some("server"),
            Severity::Error,
            &[("dir", "server".into()), ("path", show(server.root))],
            None,
        ));
    }

    if let Some((inst, diag)) = with_instance {
        // Files the server (or our fixes) must be able to write.
        let mut candidates: BTreeSet<PathBuf> = diag
            .required_paths(inst)
            .into_iter()
            .filter(|r| r.kind == RequiredKind::File)
            .map(|r| r.path)
            .collect();
        candidates.extend(
            diag.ports(inst, server.root)
                .into_iter()
                .filter_map(|p| p.setting)
                .map(|s| s.file),
        );
        let readonly: Vec<PathBuf> = candidates
            .into_iter()
            .filter(|rel| {
                std::fs::metadata(server.root.join(rel))
                    .map(|m| m.is_file() && m.permissions().readonly())
                    .unwrap_or(false)
            })
            .collect();
        if let Some(first) = readonly.first() {
            findings.push(finding(
                CHECK,
                "readonly_files",
                None,
                Severity::Warning,
                &[("count", readonly.len().to_string()), ("example", show_rel(first))],
                Some(Fix::ClearReadOnly {
                    paths: readonly.iter().map(|rel| server.root.join(rel)).collect(),
                }),
            ));
        }
    }

    if is_protected_location(server.root) {
        findings.push(finding(
            CHECK,
            "protected_location",
            None,
            Severity::Warning,
            &[("path", show(server.root))],
            None,
        ));
    }
    out.finish(CHECK, findings);
}

/// Whether `root` lies under `Program Files`, where Windows blocks writes
/// without elevation (or silently virtualizes them).
fn is_protected_location(root: &Path) -> bool {
    let env: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .collect();
    is_under_program_files(&root.to_string_lossy(), &env)
}

fn is_under_program_files(path: &str, env_dirs: &[String]) -> bool {
    fn norm(s: &str) -> String {
        let s = s.replace('/', "\\").to_lowercase();
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        s.trim_end_matches('\\').to_string()
    }
    let path = norm(path);
    let mut protected = vec![r"c:\program files".to_string(), r"c:\program files (x86)".to_string()];
    protected.extend(env_dirs.iter().map(|d| norm(d)).filter(|d| !d.is_empty()));
    protected
        .iter()
        .any(|p| path == *p || path.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with('\\')))
}

fn proto(udp: bool) -> &'static str {
    if udp { "udp" } else { "tcp" }
}

fn ports(out: &mut Collector, server: &ServerCtx, inst: &InstanceManifest, diag: &dyn DiagnosticsProvider, probes: &Probes) {
    const CHECK: &str = "ports";
    let specs = diag.ports(inst, server.root);
    let own: BTreeSet<u16> = specs.iter().map(|s| s.port).collect();
    let mut seen = BTreeSet::new();
    let mut findings = Vec::new();
    for spec in &specs {
        if !seen.insert((spec.port, spec.udp)) {
            continue;
        }
        let key = format!("{}/{}", spec.port, proto(spec.udp));
        let others: Vec<&str> = server
            .other_ports
            .iter()
            .filter(|(_, p, u)| *p == spec.port && *u == spec.udp)
            .map(|(name, _, _)| name.as_str())
            .collect();
        if !others.is_empty() {
            findings.push(finding(
                CHECK,
                "port_conflict_server",
                Some(&key),
                Severity::Warning,
                &[
                    ("port", spec.port.to_string()),
                    ("proto", proto(spec.udp).into()),
                    ("other", others.join(", ")),
                ],
                None,
            ));
        }
        if !probes.ports.is_free(spec.port, spec.udp) {
            findings.push(finding(
                CHECK,
                "port_busy",
                Some(&key),
                Severity::Error,
                &[
                    ("port", spec.port.to_string()),
                    ("proto", proto(spec.udp).into()),
                    ("purpose", spec.purpose_key.clone()),
                ],
                port_fix(server, spec, &own, probes),
            ));
        }
    }
    out.finish(CHECK, findings);
}

/// Move a busy port to the next free one, if the adapter knows where it is set.
fn port_fix(server: &ServerCtx, spec: &PortSpec, own: &BTreeSet<u16>, probes: &Probes) -> Option<Fix> {
    let setting = spec.setting.as_ref()?;
    let file = server.root.join(&setting.file);
    if !file.is_file() {
        return None;
    }
    let bytes = std::fs::read(&file).ok()?;
    let from = kv::get_value(&bytes, &setting.key).unwrap_or_default();
    let start = u32::from(spec.port) + 1;
    let to = (start..=u32::from(spec.port) + PORT_SEARCH_RANGE)
        .filter_map(|p| u16::try_from(p).ok())
        .find(|&p| {
            !own.contains(&p) && !server.other_ports.iter().any(|(_, op, _)| *op == p) && probes.ports.is_free(p, spec.udp)
        })?;
    Some(Fix::EditKeyValue {
        file,
        key: setting.key.clone(),
        from,
        to: to.to_string(),
    })
}

fn java(out: &mut Collector, paths: &AppPaths, req: &crate::adapter::maintenance::JavaRequirement, probes: &Probes) {
    const CHECK: &str = "java";
    let installs = probes.java.installations(&paths.runtimes_dir);
    let need = format_requirement(req);
    let f = if installs.is_empty() {
        Some(finding(CHECK, "java_missing", None, Severity::Error, &[("need", need)], None))
    } else if !installs.iter().any(|i| satisfies(req, i.major)) {
        let majors: BTreeSet<u32> = installs.iter().map(|i| i.major).collect();
        let found = majors.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        Some(finding(
            CHECK,
            "java_mismatch",
            None,
            Severity::Error,
            &[("found", found), ("need", need)],
            None,
        ))
    } else {
        None
    };
    out.finish(CHECK, f.into_iter().collect());
}

fn adapter(out: &mut Collector, server: &ServerCtx, inst: &InstanceManifest, diag: &dyn DiagnosticsProvider) {
    const CHECK: &str = "adapter";
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    let findings = diag
        .extra_checks(inst, server.root)
        .into_iter()
        .map(|f| {
            let n = counts.entry(f.code.clone()).or_default();
            *n += 1;
            let id = if *n == 1 {
                format!("adapter:{}", f.code)
            } else {
                format!("adapter:{}:{n}", f.code)
            };
            Finding {
                id,
                check: CHECK.into(),
                code: f.code,
                severity: f.severity,
                params: f.params,
                fix: None,
            }
        })
        .collect();
    out.finish(CHECK, findings);
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::adapter::lifecycle::Lifecycle;
    use crate::adapter::maintenance::{AdapterFinding, JavaRequirement, RequiredPath};
    use crate::adapter::test_game::TestGame;
    use crate::adapter::{GameAdapter, GameDescriptor};
    use std::cell::RefCell;
    use std::collections::HashSet;

    // --- fakes -------------------------------------------------------------

    #[derive(Default)]
    struct FakePorts {
        busy: HashSet<(u16, bool)>,
        asked: RefCell<Vec<(u16, bool)>>,
    }
    impl PortProbe for FakePorts {
        fn is_free(&self, port: u16, udp: bool) -> bool {
            self.asked.borrow_mut().push((port, udp));
            !self.busy.contains(&(port, udp))
        }
    }

    #[derive(Default)]
    struct FakeJava(Vec<JavaInstall>);
    impl JavaProbe for FakeJava {
        fn installations(&self, _: &Path) -> Vec<JavaInstall> {
            self.0.clone()
        }
    }

    struct FakeSystem {
        ram_mb: u64,
        free: Option<u64>,
    }
    impl Default for FakeSystem {
        fn default() -> Self {
            Self {
                ram_mb: 16 * 1024,
                free: Some(100 * GIB),
            }
        }
    }
    impl SystemProbe for FakeSystem {
        fn total_ram_mb(&self) -> u64 {
            self.ram_mb
        }
        fn free_space(&self, _: &Path) -> Option<u64> {
            self.free
        }
    }

    /// TestGame with a Java requirement and adapter findings.
    struct JavaGame {
        inner: TestGame,
        java: Option<JavaRequirement>,
        extra: Vec<AdapterFinding>,
    }
    impl GameAdapter for JavaGame {
        fn descriptor(&self) -> &GameDescriptor {
            self.inner.descriptor()
        }
        fn lifecycle(&self) -> &dyn Lifecycle {
            self.inner.lifecycle()
        }
        fn diagnostics(&self) -> Option<&dyn DiagnosticsProvider> {
            Some(self)
        }
    }
    impl DiagnosticsProvider for JavaGame {
        fn ports(&self, i: &InstanceManifest, r: &Path) -> Vec<PortSpec> {
            self.inner.ports(i, r)
        }
        fn required_paths(&self, i: &InstanceManifest) -> Vec<RequiredPath> {
            self.inner.required_paths(i)
        }
        fn java(&self, _: &InstanceManifest) -> Option<JavaRequirement> {
            self.java
        }
        fn extra_checks(&self, _: &InstanceManifest, _: &Path) -> Vec<AdapterFinding> {
            self.extra.clone()
        }
    }

    // --- fixture -----------------------------------------------------------

    struct Env {
        _tmp: tempfile::TempDir,
        paths: AppPaths,
        root: PathBuf,
        manifest: InstanceManifest,
    }

    fn env() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let paths = AppPaths {
            config_dir: base.join("config"),
            runtimes_dir: base.join("runtimes"),
            modules_dir: base.join("modules"),
            logs_dir: base.join("logs"),
            temp_dir: base.join("temp"),
            servers_dir: base.join("servers"),
            backups_dir: base.join("backups"),
        };
        let root = paths.servers_dir.join("srv");
        std::fs::create_dir_all(root.join("world")).unwrap();
        std::fs::write(root.join("fake-server"), "bin").unwrap();
        std::fs::write(root.join("server.properties"), "max-players=10\nport=27000\n").unwrap();
        let manifest: InstanceManifest = serde_json::from_value(serde_json::json!({
            "schema_version": 1, "id": "srv", "game_id": "test-game", "name": "Srv", "created_at": "now"
        }))
        .unwrap();
        Env {
            _tmp: tmp,
            paths,
            root,
            manifest,
        }
    }

    #[derive(Default)]
    struct Fakes {
        ports: FakePorts,
        java: FakeJava,
        system: FakeSystem,
    }
    impl Fakes {
        fn probes(&self) -> Probes<'_> {
            Probes {
                ports: &self.ports,
                java: &self.java,
                system: &self.system,
            }
        }
    }

    fn server<'a>(env: &'a Env, adapter: &'a dyn GameAdapter) -> ServerCtx<'a> {
        ServerCtx {
            id: "srv",
            name: "Srv",
            root: &env.root,
            instance: Some(&env.manifest),
            adapter,
            running: false,
            other_ports: vec![],
        }
    }

    fn run_with(env: &Env, server: Option<ServerCtx>, fakes: &Fakes) -> Report {
        run(
            &DiagContext {
                paths: &env.paths,
                server,
            },
            &fakes.probes(),
        )
    }

    fn status(r: &Report, id: &str) -> CheckStatus {
        r.checks
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("no check {id}: {r:?}"))
            .status
    }

    fn by_code<'r>(r: &'r Report, code: &str) -> Vec<&'r Finding> {
        r.findings.iter().filter(|f| f.code == code).collect()
    }

    fn params(f: &Finding) -> Vec<(&str, &str)> {
        f.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }

    // --- tests -------------------------------------------------------------

    #[test]
    fn healthy_server_is_all_ok() {
        let env = env();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert!(r.findings.is_empty(), "{:?}", r.findings);
        assert_eq!(r.server_id.as_deref(), Some("srv"));
        let ids: Vec<_> = r.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "app_dirs",
                "disk_space",
                "instance",
                "ram",
                "files",
                "permissions",
                "ports",
                "java",
                "adapter"
            ]
        );
        assert_eq!(status(&r, "java"), CheckStatus::Skipped, "TestGame has no Java requirement");
        assert_eq!(status(&r, "ports"), CheckStatus::Ok);
        assert!(r.ran_at.contains('T') && r.ran_at.ends_with('Z'), "{}", r.ran_at);
        // Report round-trips through JSON (the Tauri layer sends it as is).
        let json = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Report>(&json).unwrap(), r);
    }

    #[test]
    fn app_only_run_creates_dirs_and_leaves_no_probe_files() {
        let env = env();
        let fakes = Fakes::default();
        let r = run_with(&env, None, &fakes);
        assert_eq!(r.server_id, None);
        assert_eq!(r.checks.len(), 2);
        assert_eq!(status(&r, "app_dirs"), CheckStatus::Ok);
        for d in [
            &env.paths.logs_dir,
            &env.paths.temp_dir,
            &env.paths.config_dir,
            &env.paths.backups_dir,
        ] {
            assert!(d.is_dir());
            assert_eq!(std::fs::read_dir(d).unwrap().count(), 0, "probe file left in {d:?}");
        }
    }

    #[test]
    fn app_dir_not_writable() {
        let mut env = env();
        // A regular file where a directory should be: cannot be created or written.
        let blocker = env.paths.servers_dir.parent().unwrap().join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        env.paths.logs_dir = blocker.join("logs");
        let fakes = Fakes::default();
        let r = run_with(&env, None, &fakes);
        assert_eq!(status(&r, "app_dirs"), CheckStatus::Error);
        let f = by_code(&r, "dir_not_writable");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].id, "dir_not_writable:logs");
        assert_eq!(f[0].params["dir"], "logs");
        assert_eq!(f[0].params["path"], env.paths.logs_dir.display().to_string());
    }

    #[test]
    fn disk_space_thresholds() {
        let env = env();
        let mut fakes = Fakes::default();
        fakes.system.free = Some(500 * MIB);
        let r = run_with(&env, None, &fakes);
        assert_eq!(status(&r, "disk_space"), CheckStatus::Warning);
        let low = by_code(&r, "disk_low");
        assert_eq!(low.len(), 2);
        assert_eq!(low[0].id, "disk_low:servers");
        assert_eq!(low[1].id, "disk_low:backups");
        assert_eq!(low[0].params["free_bytes"], (500 * MIB).to_string());
        assert_eq!(low[0].params["path"], env.paths.servers_dir.display().to_string());

        fakes.system.free = Some(100 * MIB);
        let r = run_with(&env, None, &fakes);
        assert_eq!(status(&r, "disk_space"), CheckStatus::Error);
        assert_eq!(by_code(&r, "disk_critical").len(), 2);

        fakes.system.free = None;
        let r = run_with(&env, None, &fakes);
        assert_eq!(status(&r, "disk_space"), CheckStatus::Ok);
    }

    #[test]
    fn ram_thresholds() {
        let env = env();
        let game = TestGame::new(); // min 64, recommended 128
        let mut fakes = Fakes::default();
        fakes.system.ram_mb = 100;
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "ram"), CheckStatus::Warning);
        let f = by_code(&r, "ram_below_recommended");
        assert_eq!(params(f[0]), [("need_mb", "128"), ("total_mb", "100")]);

        fakes.system.ram_mb = 32;
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "ram"), CheckStatus::Error);
        assert_eq!(
            params(by_code(&r, "ram_below_min")[0]),
            [("need_mb", "64"), ("total_mb", "32")]
        );

        fakes.system.ram_mb = 0;
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "ram"), CheckStatus::Skipped);
    }

    #[test]
    fn instance_unreadable_skips_dependent_checks() {
        let env = env();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let mut s = server(&env, &game);
        s.instance = None;
        let r = run_with(&env, Some(s), &fakes);
        assert_eq!(status(&r, "instance"), CheckStatus::Error);
        let f = by_code(&r, "instance_unreadable");
        assert_eq!(
            f[0].params["path"],
            InstanceManifest::path_in(&env.root).display().to_string()
        );
        for c in ["files", "ports", "java", "adapter"] {
            assert_eq!(status(&r, c), CheckStatus::Skipped, "{c}");
        }
        assert_eq!(status(&r, "permissions"), CheckStatus::Ok);
    }

    #[test]
    fn server_root_missing() {
        let env = env();
        std::fs::remove_dir_all(&env.root).unwrap();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "instance"), CheckStatus::Error);
        assert_eq!(
            by_code(&r, "server_root_missing")[0].params["path"],
            env.root.display().to_string()
        );
        assert!(by_code(&r, "instance_unreadable").is_empty());
        for c in ["files", "permissions", "ports", "adapter"] {
            assert_eq!(status(&r, c), CheckStatus::Skipped, "{c}");
        }
    }

    #[test]
    fn required_files_missing() {
        let env = env();
        std::fs::remove_file(env.root.join("fake-server")).unwrap();
        std::fs::remove_dir(env.root.join("world")).unwrap();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "files"), CheckStatus::Error);
        let f = by_code(&r, "required_missing");
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].id, "required_missing:fake-server");
        assert_eq!(params(f[0]), [("kind", "file"), ("path", "fake-server")]);
        assert_eq!(f[0].fix, None, "binaries are not creatable");
        assert_eq!(f[1].id, "required_missing:world");
        assert_eq!(params(f[1]), [("kind", "directory"), ("path", "world")]);
        assert_eq!(
            f[1].fix,
            Some(Fix::CreateDirectory {
                path: env.root.join("world")
            })
        );
    }

    #[test]
    fn required_directory_blocked_by_file_has_no_fix() {
        let env = env();
        std::fs::remove_dir(env.root.join("world")).unwrap();
        std::fs::write(env.root.join("world"), "oops").unwrap();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        let f = by_code(&r, "required_missing");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].fix, None);
    }

    #[test]
    fn readonly_files_found_with_fix() {
        let env = env();
        for name in ["fake-server", "server.properties"] {
            let p = env.root.join(name);
            let mut perm = std::fs::metadata(&p).unwrap().permissions();
            perm.set_readonly(true);
            std::fs::set_permissions(&p, perm).unwrap();
        }
        let game = TestGame::new();
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "permissions"), CheckStatus::Warning);
        let f = by_code(&r, "readonly_files");
        assert_eq!(params(f[0]), [("count", "2"), ("example", "fake-server")]);
        assert_eq!(
            f[0].fix,
            Some(Fix::ClearReadOnly {
                paths: vec![env.root.join("fake-server"), env.root.join("server.properties")]
            })
        );
        // No probe file left behind in the server root.
        let names: Vec<_> = std::fs::read_dir(&env.root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn program_files_detection() {
        assert!(is_under_program_files(r"C:\Program Files\UGSM\srv", &[]));
        assert!(is_under_program_files(r"c:\PROGRAM FILES (X86)\x", &[]));
        assert!(is_under_program_files(r"\\?\C:\Program Files\x", &[]));
        assert!(is_under_program_files("C:/Program Files", &[]));
        assert!(is_under_program_files(r"D:\Apps\srv", &[r"D:\Apps\".into()]));
        assert!(!is_under_program_files(r"C:\Program Files Extra\srv", &[]));
        assert!(!is_under_program_files(r"C:\Games\srv", &[]));
        assert!(!is_under_program_files("/home/u/srv", &[String::new()]));
    }

    #[test]
    fn busy_port_with_fix_skipping_taken_ports() {
        let env = env();
        let game = TestGame::new();
        let mut fakes = Fakes::default();
        fakes.ports.busy = HashSet::from([(27000, false), (27001, false)]);
        let mut s = server(&env, &game);
        s.other_ports = vec![("Other".into(), 27002, true)];
        let r = run_with(&env, Some(s), &fakes);
        assert_eq!(status(&r, "ports"), CheckStatus::Error);
        let f = by_code(&r, "port_busy");
        assert_eq!(f[0].id, "port_busy:27000/tcp");
        assert_eq!(
            params(f[0]),
            [("port", "27000"), ("proto", "tcp"), ("purpose", "diag.port_purpose.game")]
        );
        assert_eq!(
            f[0].fix,
            Some(Fix::EditKeyValue {
                file: env.root.join("server.properties"),
                key: "port".into(),
                from: "27000".into(),
                to: "27003".into(),
            })
        );
        assert_eq!(find_fix(&r, "port_busy:27000/tcp"), f[0].fix);
        assert_eq!(find_fix(&r, "port_busy:1/tcp"), None);
    }

    #[test]
    fn busy_port_without_settings_file_has_no_fix() {
        let env = env();
        std::fs::remove_file(env.root.join("server.properties")).unwrap();
        let game = TestGame::new();
        let mut fakes = Fakes::default();
        fakes.ports.busy = HashSet::from([(27000, false)]);
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        let f = by_code(&r, "port_busy");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].fix, None);
    }

    #[test]
    fn port_conflict_with_other_server() {
        let env = env();
        let game = TestGame::new();
        let fakes = Fakes::default();
        let mut s = server(&env, &game);
        s.other_ports = vec![("Alpha".into(), 27000, false), ("Beta".into(), 27000, true)];
        let r = run_with(&env, Some(s), &fakes);
        assert_eq!(status(&r, "ports"), CheckStatus::Warning);
        let f = by_code(&r, "port_conflict_server");
        assert_eq!(f.len(), 1, "udp entry must not match a tcp port");
        assert_eq!(f[0].id, "port_conflict_server:27000/tcp");
        assert_eq!(params(f[0]), [("other", "Alpha"), ("port", "27000"), ("proto", "tcp")]);
    }

    #[test]
    fn ports_skipped_while_running() {
        let env = env();
        let game = TestGame::new();
        let mut fakes = Fakes::default();
        fakes.ports.busy = HashSet::from([(27000, false)]);
        let mut s = server(&env, &game);
        s.running = true;
        let r = run_with(&env, Some(s), &fakes);
        assert_eq!(status(&r, "ports"), CheckStatus::Skipped);
        assert!(fakes.ports.asked.borrow().is_empty());
    }

    fn java_game(min: u32, max: Option<u32>) -> JavaGame {
        JavaGame {
            inner: TestGame::new(),
            java: Some(JavaRequirement {
                min_major: min,
                max_major: max,
            }),
            extra: vec![],
        }
    }

    fn install(major: u32) -> JavaInstall {
        JavaInstall {
            path: PathBuf::from(format!("/jdk{major}/bin/java")),
            major,
            version: format!("{major}.0.1"),
        }
    }

    #[test]
    fn java_missing_mismatch_and_ok() {
        let env = env();
        let game = java_game(17, Some(21));
        let mut fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "java"), CheckStatus::Error);
        assert_eq!(params(by_code(&r, "java_missing")[0]), [("need", "17\u{2013}21")]);

        fakes.java = FakeJava(vec![install(11), install(8), install(25), install(11)]);
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(
            params(by_code(&r, "java_mismatch")[0]),
            [("found", "8, 11, 25"), ("need", "17\u{2013}21")]
        );

        fakes.java = FakeJava(vec![install(8), install(21)]);
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "java"), CheckStatus::Ok);

        let open = java_game(17, None);
        fakes.java = FakeJava(vec![]);
        let r = run_with(&env, Some(server(&env, &open)), &fakes);
        assert_eq!(by_code(&r, "java_missing")[0].params["need"], "17+");
    }

    #[test]
    fn adapter_findings_pass_through() {
        let env = env();
        let mut game = java_game(8, None);
        game.java = None;
        let f = |sev| AdapterFinding {
            code: "eula_not_accepted".into(),
            severity: sev,
            params: BTreeMap::from([("file".into(), "eula.txt".into())]),
        };
        game.extra = vec![f(Severity::Info), f(Severity::Warning)];
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "adapter"), CheckStatus::Warning);
        let got = by_code(&r, "eula_not_accepted");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].id, "adapter:eula_not_accepted");
        assert_eq!(got[1].id, "adapter:eula_not_accepted:2");
        assert_eq!(got[0].check, "adapter");
        assert_eq!(got[0].params["file"], "eula.txt");
        assert!(got.iter().all(|f| f.fix.is_none()));
    }

    #[test]
    fn info_only_findings_leave_check_ok() {
        let env = env();
        let mut game = java_game(8, None);
        game.java = None;
        game.extra = vec![AdapterFinding {
            code: "hint".into(),
            severity: Severity::Info,
            params: BTreeMap::new(),
        }];
        let fakes = Fakes::default();
        let r = run_with(&env, Some(server(&env, &game)), &fakes);
        assert_eq!(status(&r, "adapter"), CheckStatus::Ok);
    }
}

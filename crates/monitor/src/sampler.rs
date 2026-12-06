//! Owns the `sysinfo` state and produces snapshots. Used from one thread only.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sysinfo::{
    Components, DiskRefreshKind, Disks, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate,
    System, UpdateKind,
};
use ugsm_monitor_proto::{
    Capability, GroupTotals, Groups, ProcessKind, ProcessMetrics, SensorKind, Snapshot, SystemMetrics, Temperature,
    WatchedProcess,
};

use crate::clients;
use crate::history::{self, Values};

/// Full process-list scan for client detection at most this often.
const SCAN_EVERY: Duration = Duration::from_secs(5);
/// Temperature sensors at most this often.
const TEMPS_EVERY: Duration = Duration::from_secs(5);
/// Re-list disks (mounts may change) this often.
const DISK_LIST_EVERY: Duration = Duration::from_secs(60);

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Sums per-key counter deltas; a key seen for the first time contributes 0.
#[derive(Default)]
struct Counters {
    prev: HashMap<String, (u64, u64)>,
}

impl Counters {
    fn update(&mut self, items: impl Iterator<Item = (String, u64, u64)>) -> (u64, u64) {
        let mut next = HashMap::with_capacity(self.prev.len());
        let (mut a, mut b) = (0u64, 0u64);
        for (k, x, y) in items {
            if let Some(&(px, py)) = self.prev.get(&k) {
                a += x.saturating_sub(px);
                b += y.saturating_sub(py);
            }
            next.insert(k, (x, y));
        }
        self.prev = next;
        (a, b)
    }
}

struct ProcPrev {
    start_time: u64,
    cpu_ms: u64,
    read: u64,
    written: u64,
    at: Instant,
    /// Exited (or pid reused); stays dead until unwatched.
    dead: bool,
}

pub struct Sampler {
    sys: System,
    cores: u32,
    disks: Option<Disks>,
    /// Indices into `disks` with unique device names.
    disk_idx: Vec<usize>,
    disk_listed: Instant,
    disk_counters: Counters,
    nets: Option<Networks>,
    net_counters: Counters,
    comps: Option<Components>,
    temps: Vec<Temperature>,
    temps_at: Option<Instant>,
    last_at: Instant,
    scan_at: Option<Instant>,
    /// pid -> (start time, name hash, matched rule index). The name is part of
    /// the key because a forked child keeps its pid and start time across
    /// `exec`, so a launcher that forks and then execs `java` must be re-checked.
    detected: HashMap<u32, (u64, u64, Option<usize>)>,
    procs: HashMap<u32, ProcPrev>,
    capabilities: Vec<Capability>,
}

impl Sampler {
    pub fn new() -> Result<Self, String> {
        let mut sys = System::new().map_err(|e| format!("sysinfo unavailable: {e:?}"))?;
        sys.refresh_cpu_usage();
        sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        let cores = sys.cpus().len().max(1) as u32;

        let mut s = Self {
            sys,
            cores,
            disks: None,
            disk_idx: Vec::new(),
            disk_listed: Instant::now(),
            disk_counters: Counters::default(),
            nets: None,
            net_counters: Counters::default(),
            comps: None,
            temps: Vec::new(),
            temps_at: None,
            last_at: Instant::now(),
            scan_at: None,
            detected: HashMap::new(),
            procs: HashMap::new(),
            capabilities: Vec::new(),
        };

        if let Ok(d) = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_io_usage()) {
            s.disks = Some(d);
            s.dedupe_disks();
            let any = s.disk_items().iter().any(|(_, r, w)| r + w > 0);
            if any {
                s.disk_counters.update(s.disk_items().into_iter());
            } else {
                s.disks = None;
            }
        }
        if let Ok(n) = Networks::new_with_refreshed_list()
            && n.keys().any(|k| counted_interface(&k.to_string_lossy()))
        {
            s.nets = Some(n);
            let items = s.net_items();
            s.net_counters.update(items.into_iter());
        }
        if let Ok(c) = Components::new_with_refreshed_list() {
            s.comps = Some(c);
            s.read_temps();
            if s.temps.is_empty() {
                // Nothing readable: don't keep querying (WMI on Windows is not free).
                s.comps = None;
            }
        }

        let mut caps = vec![Capability::System, Capability::Process, Capability::History];
        if !s.temps.is_empty() {
            caps.push(Capability::Temperature);
        }
        if s.disks.is_some() {
            caps.push(Capability::DiskIo);
        }
        if s.nets.is_some() {
            caps.push(Capability::Network);
        }
        caps.push(Capability::GameClients);
        s.capabilities = caps;
        Ok(s)
    }

    pub fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    fn dedupe_disks(&mut self) {
        let mut seen = HashSet::new();
        self.disk_idx = self
            .disks
            .iter()
            .flat_map(|d| d.iter().enumerate())
            .filter(|(_, d)| seen.insert(d.name().to_os_string()))
            .map(|(i, _)| i)
            .collect();
        self.disk_listed = Instant::now();
    }

    fn disk_items(&self) -> Vec<(String, u64, u64)> {
        let Some(disks) = &self.disks else { return Vec::new() };
        self.disk_idx
            .iter()
            .filter_map(|&i| disks.get(i))
            .map(|d| {
                let u = d.usage();
                (
                    d.name().to_string_lossy().into_owned(),
                    u.total_read_bytes,
                    u.total_written_bytes,
                )
            })
            .collect()
    }

    fn net_items(&self) -> Vec<(String, u64, u64)> {
        let Some(nets) = &self.nets else { return Vec::new() };
        nets.iter()
            .map(|(k, n)| (k.to_string_lossy().into_owned(), n.total_received(), n.total_transmitted()))
            .filter(|(k, _, _)| counted_interface(k))
            .collect()
    }

    fn read_temps(&mut self) {
        let Some(c) = self.comps.as_mut() else { return };
        if self.temps_at.is_some() {
            c.refresh(false);
        }
        self.temps_at = Some(Instant::now());
        self.temps = c
            .iter()
            .filter_map(|c| {
                let t = c.temperature().filter(|t| t.is_finite() && *t > -50.0 && *t < 200.0)?;
                Some(Temperature {
                    label: c.label().to_string(),
                    kind: classify_sensor(c.label()),
                    celsius: t,
                })
            })
            .collect();
    }

    /// Refresh the process list and classify new processes. Cheap: names only,
    /// exe and command line are read once per new candidate.
    fn scan_clients(&mut self, watched: &BTreeMap<u32, WatchedProcess>) {
        self.sys
            .refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().without_tasks());
        let mut candidates = Vec::new();
        let mut present = HashSet::new();
        for (pid, p) in self.sys.processes() {
            let pid = pid.as_u32();
            if watched.contains_key(&pid) || p.thread_kind().is_some() {
                continue;
            }
            present.insert(pid);
            let start = p.start_time();
            let name = name_hash(p.name());
            if self.detected.get(&pid).is_some_and(|(s, n, _)| *s == start && *n == name) {
                continue;
            }
            if clients::is_candidate(&p.name().to_string_lossy()) {
                candidates.push(Pid::from_u32(pid));
            } else {
                self.detected.insert(pid, (start, name, None));
            }
        }
        if !candidates.is_empty() {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&candidates),
                false,
                ProcessRefreshKind::nothing()
                    .without_tasks()
                    .with_exe(UpdateKind::Always)
                    .with_cmd(UpdateKind::Always),
            );
            for pid in candidates {
                let Some(p) = self.sys.process(pid) else { continue };
                let exe = p
                    .exe()
                    .and_then(|e| e.file_name())
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.name().to_string_lossy().into_owned());
                let cmd: Vec<String> = p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect();
                let rule = clients::match_client(&exe, &cmd).map(|r| clients::RULES.iter().position(|x| std::ptr::eq(x, r)));
                self.detected
                    .insert(pid.as_u32(), (p.start_time(), name_hash(p.name()), rule.flatten()));
            }
        }
        self.detected.retain(|pid, _| present.contains(pid));
        self.scan_at = Some(Instant::now());
    }

    /// Take one reading. `watched` are the processes registered by UGSM.
    pub fn sample(&mut self, watched: &BTreeMap<u32, WatchedProcess>) -> Snapshot {
        let now = Instant::now();
        let dt = now.duration_since(self.last_at).as_secs_f64().max(0.001);
        self.last_at = now;

        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());

        // Disks.
        let (disk_read_bps, disk_write_bps) = if self.disks.is_some() {
            if self.disk_listed.elapsed() >= DISK_LIST_EVERY {
                if let Some(d) = self.disks.as_mut() {
                    d.refresh_specifics(true, DiskRefreshKind::nothing().with_io_usage());
                }
                self.dedupe_disks();
            } else if let Some(d) = self.disks.as_mut() {
                for &i in &self.disk_idx {
                    if let Some(disk) = d.get_mut(i) {
                        disk.refresh_specifics(DiskRefreshKind::nothing().with_io_usage());
                    }
                }
            }
            let (r, w) = self.disk_counters.update(self.disk_items().into_iter());
            (Some((r as f64 / dt) as u64), Some((w as f64 / dt) as u64))
        } else {
            (None, None)
        };

        // Network.
        let (net_rx_bps, net_tx_bps) = if let Some(n) = self.nets.as_mut() {
            n.refresh(true);
            let (rx, tx) = self.net_counters.update(self.net_items().into_iter());
            (Some((rx as f64 / dt) as u64), Some((tx as f64 / dt) as u64))
        } else {
            (None, None)
        };

        if self.comps.is_some() && self.temps_at.is_none_or(|t| t.elapsed() >= TEMPS_EVERY) {
            self.read_temps();
        }

        if self.scan_at.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            self.scan_clients(watched);
        }
        let client_pids: Vec<(u32, usize)> = self
            .detected
            .iter()
            .filter(|(pid, _)| !watched.contains_key(pid))
            .filter_map(|(pid, (_, _, r))| r.map(|r| (*pid, r)))
            .collect();

        // Watched processes and clients: only these get cpu/mem/disk refreshed.
        let pids: Vec<Pid> = watched
            .keys()
            .copied()
            .chain(client_pids.iter().map(|(p, _)| *p))
            .map(Pid::from_u32)
            .collect();
        if !pids.is_empty() {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                true,
                ProcessRefreshKind::nothing()
                    .without_tasks()
                    .with_cpu()
                    .with_memory()
                    .with_disk_usage(),
            );
        }

        let mut processes = Vec::with_capacity(pids.len());
        for (pid, w) in watched {
            let mut m = self.process_metrics(*pid, ProcessKind::Server, w.label.clone(), now);
            m.server_id = w.server_id.clone();
            m.game = w.game.clone();
            processes.push(m);
        }
        let mut clients_sorted = client_pids;
        clients_sorted.sort_unstable();
        for (pid, rule) in clients_sorted {
            let r = &clients::RULES[rule];
            let mut m = self.process_metrics(pid, ProcessKind::Client, r.label.to_string(), now);
            if !m.alive {
                self.detected.remove(&pid);
                continue;
            }
            m.game = Some(r.game.to_string());
            processes.push(m);
        }
        let keep: HashSet<u32> = processes.iter().map(|p| p.pid).collect();
        self.procs.retain(|pid, _| keep.contains(pid));

        let system = SystemMetrics {
            cpu_percent: self.sys.global_cpu_usage().clamp(0.0, 100.0),
            cpu_logical_cores: self.cores,
            mem_used_bytes: self.sys.used_memory(),
            mem_total_bytes: self.sys.total_memory(),
            disk_read_bps,
            disk_write_bps,
            net_rx_bps,
            net_tx_bps,
            temperatures: self.temps.clone(),
        };
        let groups = groups(&system, &processes);
        Snapshot {
            ts_ms: now_ms(),
            system,
            processes,
            groups,
        }
    }

    fn process_metrics(&mut self, pid: u32, kind: ProcessKind, label: String, now: Instant) -> ProcessMetrics {
        let mut m = ProcessMetrics {
            pid,
            kind,
            label,
            server_id: None,
            game: None,
            alive: false,
            cpu_percent: 0.0,
            mem_bytes: 0,
            disk_read_bps: 0,
            disk_write_bps: 0,
            net_rx_bps: None,
            net_tx_bps: None,
        };
        let p = self
            .sys
            .process(Pid::from_u32(pid))
            .filter(|p| !matches!(p.status(), ProcessStatus::Zombie | ProcessStatus::Dead));
        let prev = self.procs.get_mut(&pid);
        let Some(p) = p else {
            if let Some(prev) = prev {
                prev.dead = true;
            } else {
                self.procs.insert(pid, dead_prev(now));
            }
            return m;
        };
        let (cpu_ms, du) = (p.accumulated_cpu_time(), p.disk_usage());
        match prev {
            Some(prev) if prev.dead => return m,
            Some(prev) if prev.start_time != p.start_time() => {
                // Pid reused by another process.
                prev.dead = true;
                return m;
            }
            Some(prev) => {
                let dt_ms = now.duration_since(prev.at).as_millis().max(1) as f64;
                let cpu = cpu_ms.saturating_sub(prev.cpu_ms) as f64 / dt_ms / f64::from(self.cores) * 100.0;
                m.cpu_percent = (cpu as f32).clamp(0.0, 100.0);
                m.disk_read_bps = (du.total_read_bytes.saturating_sub(prev.read) as f64 * 1000.0 / dt_ms) as u64;
                m.disk_write_bps = (du.total_written_bytes.saturating_sub(prev.written) as f64 * 1000.0 / dt_ms) as u64;
                prev.cpu_ms = cpu_ms;
                prev.read = du.total_read_bytes;
                prev.written = du.total_written_bytes;
                prev.at = now;
            }
            None => {
                self.procs.insert(
                    pid,
                    ProcPrev {
                        start_time: p.start_time(),
                        cpu_ms,
                        read: du.total_read_bytes,
                        written: du.total_written_bytes,
                        at: now,
                        dead: false,
                    },
                );
            }
        }
        m.alive = true;
        m.mem_bytes = p.memory();
        m
    }
}

fn dead_prev(now: Instant) -> ProcPrev {
    ProcPrev {
        start_time: 0,
        cpu_ms: 0,
        read: 0,
        written: 0,
        at: now,
        dead: true,
    }
}

/// Interfaces whose traffic is counted: no loopback or virtual bridges/veth pairs
/// (their traffic is already counted on the physical interface).
fn counted_interface(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !(n == "lo"
        || n.starts_with("loopback")
        || n.starts_with("veth")
        || n.starts_with("docker")
        || n.starts_with("br-")
        || n.starts_with("virbr"))
}

/// Sensor kind from its label.
pub fn classify_sensor(label: &str) -> SensorKind {
    let l = label.to_ascii_lowercase();
    const GPU: [&str; 6] = ["gpu", "nvidia", "amdgpu", "radeon", "nouveau", "geforce"];
    const CPU: [&str; 8] = ["cpu", "package", "core", "tctl", "tdie", "k10temp", "coretemp", "zenpower"];
    if GPU.iter().any(|m| l.contains(m)) {
        SensorKind::Gpu
    } else if CPU.iter().any(|m| l.contains(m)) {
        SensorKind::Cpu
    } else {
        SensorKind::Other
    }
}

pub fn groups(system: &SystemMetrics, processes: &[ProcessMetrics]) -> Groups {
    let sum = |kind: ProcessKind| {
        processes
            .iter()
            .filter(|p| p.kind == kind && p.alive)
            .fold(GroupTotals::default(), |mut g, p| {
                g.cpu_percent += p.cpu_percent;
                g.mem_bytes += p.mem_bytes;
                g.disk_read_bps += p.disk_read_bps;
                g.disk_write_bps += p.disk_write_bps;
                g
            })
    };
    let servers = sum(ProcessKind::Server);
    let clients = sum(ProcessKind::Client);
    let other = GroupTotals {
        cpu_percent: (system.cpu_percent - servers.cpu_percent - clients.cpu_percent).clamp(0.0, 100.0),
        mem_bytes: system
            .mem_used_bytes
            .saturating_sub(servers.mem_bytes)
            .saturating_sub(clients.mem_bytes),
        disk_read_bps: system
            .disk_read_bps
            .unwrap_or(0)
            .saturating_sub(servers.disk_read_bps)
            .saturating_sub(clients.disk_read_bps),
        disk_write_bps: system
            .disk_write_bps
            .unwrap_or(0)
            .saturating_sub(servers.disk_write_bps)
            .saturating_sub(clients.disk_write_bps),
    };
    Groups { servers, clients, other }
}

/// History values in `series::ALL` order.
pub fn history_values(s: &Snapshot) -> Values {
    let opt = |v: Option<u64>| v.map_or(f32::NAN, |v| v as f32);
    let temp_cpu = s
        .system
        .temperatures
        .iter()
        .filter(|t| t.kind == SensorKind::Cpu)
        .map(|t| t.celsius)
        .fold(f32::NAN, f32::max);
    let g = &s.groups;
    let v: Values = [
        s.system.cpu_percent,
        s.system.mem_used_bytes as f32,
        opt(s.system.disk_read_bps),
        opt(s.system.disk_write_bps),
        opt(s.system.net_rx_bps),
        opt(s.system.net_tx_bps),
        temp_cpu,
        g.servers.cpu_percent,
        g.servers.mem_bytes as f32,
        g.servers.disk_read_bps as f32,
        g.servers.disk_write_bps as f32,
        g.clients.cpu_percent,
        g.clients.mem_bytes as f32,
    ];
    debug_assert_eq!(v.len(), history::N);
    v
}

fn name_hash(name: &std::ffi::OsStr) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugsm_monitor_proto::series;

    #[test]
    fn sensor_classification() {
        assert_eq!(classify_sensor("k10temp Tctl"), SensorKind::Cpu);
        assert_eq!(classify_sensor("coretemp Package id 0"), SensorKind::Cpu);
        assert_eq!(classify_sensor("CPU Temperature"), SensorKind::Cpu);
        assert_eq!(classify_sensor("amdgpu edge"), SensorKind::Gpu);
        assert_eq!(classify_sensor("NVIDIA GeForce RTX"), SensorKind::Gpu);
        assert_eq!(classify_sensor("nvme Composite"), SensorKind::Other);
        assert_eq!(classify_sensor("acpitz temp1"), SensorKind::Other);
    }

    #[test]
    fn counters_ignore_new_keys() {
        let mut c = Counters::default();
        assert_eq!(c.update([("a".to_string(), 100, 10)].into_iter()), (0, 0));
        assert_eq!(
            c.update([("a".to_string(), 150, 12), ("b".to_string(), 9999, 9999)].into_iter()),
            (50, 2)
        );
        // Counter reset does not underflow.
        assert_eq!(
            c.update([("a".to_string(), 1, 1), ("b".to_string(), 10_000, 10_000)].into_iter()),
            (1, 1)
        );
    }

    #[test]
    fn interface_filter() {
        assert!(counted_interface("eth0"));
        assert!(counted_interface("Ethernet"));
        assert!(!counted_interface("lo"));
        assert!(!counted_interface("Loopback Pseudo-Interface 1"));
        assert!(!counted_interface("veth12ab"));
    }

    fn pm(kind: ProcessKind, alive: bool, cpu: f32, mem: u64) -> ProcessMetrics {
        ProcessMetrics {
            pid: 1,
            kind,
            label: String::new(),
            server_id: None,
            game: None,
            alive,
            cpu_percent: cpu,
            mem_bytes: mem,
            disk_read_bps: 5,
            disk_write_bps: 5,
            net_rx_bps: None,
            net_tx_bps: None,
        }
    }

    #[test]
    fn group_totals() {
        let system = SystemMetrics {
            cpu_percent: 30.0,
            cpu_logical_cores: 4,
            mem_used_bytes: 1000,
            mem_total_bytes: 4000,
            disk_read_bps: Some(8),
            disk_write_bps: None,
            net_rx_bps: None,
            net_tx_bps: None,
            temperatures: vec![
                Temperature {
                    label: "Tctl".into(),
                    kind: SensorKind::Cpu,
                    celsius: 50.0,
                },
                Temperature {
                    label: "core 1".into(),
                    kind: SensorKind::Cpu,
                    celsius: 60.0,
                },
                Temperature {
                    label: "gpu".into(),
                    kind: SensorKind::Gpu,
                    celsius: 90.0,
                },
            ],
        };
        let procs = [
            pm(ProcessKind::Server, true, 10.0, 300),
            pm(ProcessKind::Server, false, 50.0, 300),
            pm(ProcessKind::Client, true, 25.0, 900),
        ];
        let g = groups(&system, &procs);
        assert_eq!(g.servers.cpu_percent, 10.0);
        assert_eq!(g.servers.mem_bytes, 300);
        assert_eq!(g.clients.mem_bytes, 900);
        assert_eq!(g.other.cpu_percent, 0.0);
        assert_eq!(g.other.mem_bytes, 0);
        assert_eq!(g.other.disk_read_bps, 0);
        let snap = Snapshot {
            ts_ms: 0,
            system,
            processes: procs.to_vec(),
            groups: g,
        };
        let v = history_values(&snap);
        assert_eq!(v[history::series_index(series::SYSTEM_TEMP_CPU).unwrap()], 60.0);
        assert!(v[history::series_index(series::SYSTEM_DISK_WRITE).unwrap()].is_nan());
        assert_eq!(v[history::series_index(series::CLIENTS_CPU).unwrap()], 25.0);
    }

    #[test]
    fn samples_this_machine() {
        let mut s = Sampler::new().unwrap();
        let me = std::process::id();
        let mut watched = BTreeMap::new();
        watched.insert(
            me,
            WatchedProcess {
                pid: me,
                label: "me".into(),
                server_id: None,
                game: None,
            },
        );
        // A pid that cannot exist.
        watched.insert(
            u32::MAX - 7,
            WatchedProcess {
                pid: u32::MAX - 7,
                label: "gone".into(),
                server_id: None,
                game: None,
            },
        );
        let _ = s.sample(&watched);
        std::thread::sleep(Duration::from_millis(300));
        let snap = s.sample(&watched);
        assert!(snap.system.mem_total_bytes > 0);
        assert!((0.0..=100.0).contains(&snap.system.cpu_percent));
        let mine = snap.processes.iter().find(|p| p.pid == me).unwrap();
        assert!(mine.alive && mine.mem_bytes > 0);
        let gone = snap.processes.iter().find(|p| p.pid == u32::MAX - 7).unwrap();
        assert!(!gone.alive && gone.mem_bytes == 0);
        assert!(s.capabilities().contains(&Capability::System));
        assert!(!s.capabilities().contains(&Capability::ProcessNetwork));
    }
}

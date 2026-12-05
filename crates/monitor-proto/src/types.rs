//! Payload types of protocol v1.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ---------- hello ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HelloParams {
    /// `ugsm/<version>`.
    pub client: String,
    /// Protocol versions the client speaks, e.g. `["1.0"]`.
    pub protocol: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HelloResult {
    /// `ugsm-monitor/<version>`.
    pub module: String,
    /// Chosen protocol version.
    pub protocol: String,
    /// What actually works on this machine right now.
    pub capabilities: Vec<Capability>,
}

/// A capability is announced only if it works on this machine; the UI hides
/// or explains whatever is missing instead of drawing empty charts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// System CPU and memory.
    System,
    /// Per-process CPU, memory and disk for watched processes.
    Process,
    /// `history.query`.
    History,
    /// At least one temperature sensor is readable.
    Temperature,
    /// System disk read/write throughput.
    DiskIo,
    /// System network throughput.
    Network,
    /// Game clients are detected automatically.
    GameClients,
    /// Per-process network traffic. Not implemented in module 0.1.
    ProcessNetwork,
}

// ---------- snapshot / metrics ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    /// Unix time, ms.
    pub ts_ms: u64,
    pub system: SystemMetrics,
    /// Watched servers and detected game clients.
    pub processes: Vec<ProcessMetrics>,
    pub groups: Groups,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SystemMetrics {
    /// Whole machine, 0..=100.
    pub cpu_percent: f32,
    pub cpu_logical_cores: u32,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    /// `null` if disk counters are unavailable.
    pub disk_read_bps: Option<u64>,
    pub disk_write_bps: Option<u64>,
    /// `null` if network counters are unavailable.
    pub net_rx_bps: Option<u64>,
    pub net_tx_bps: Option<u64>,
    /// Readable sensors only; empty if none.
    pub temperatures: Vec<Temperature>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Temperature {
    /// Sensor label as the OS reports it.
    pub label: String,
    pub kind: SensorKind,
    pub celsius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SensorKind {
    Cpu,
    Gpu,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProcessKind {
    /// A game server started by UGSM (registered with `process.watch`).
    Server,
    /// A game client detected by the module.
    Client,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessMetrics {
    pub pid: u32,
    pub kind: ProcessKind,
    /// Server name from UGSM, or the client's display name.
    pub label: String,
    /// UGSM server id for servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// Game id (adapter id for servers, detection id for clients).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
    /// False if the process has exited; metrics are then zero.
    pub alive: bool,
    /// Share of the whole machine, 0..=100.
    pub cpu_percent: f32,
    pub mem_bytes: u64,
    pub disk_read_bps: u64,
    pub disk_write_bps: u64,
    /// `null` unless the `process_network` capability is present.
    pub net_rx_bps: Option<u64>,
    pub net_tx_bps: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Groups {
    pub servers: GroupTotals,
    pub clients: GroupTotals,
    /// Whole system minus servers and clients.
    pub other: GroupTotals,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct GroupTotals {
    pub cpu_percent: f32,
    pub mem_bytes: u64,
    pub disk_read_bps: u64,
    pub disk_write_bps: u64,
}

// ---------- process.watch ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchParams {
    /// Added or updated by pid.
    pub processes: Vec<WatchedProcess>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchedProcess {
    pub pid: u32,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UnwatchParams {
    pub pids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WatchResult {
    /// Pids watched after the call.
    pub watched: Vec<u32>,
}

// ---------- history ----------

/// Names of stored series.
pub mod series {
    pub const SYSTEM_CPU: &str = "system.cpu";
    pub const SYSTEM_MEM: &str = "system.mem";
    pub const SYSTEM_DISK_READ: &str = "system.disk_read";
    pub const SYSTEM_DISK_WRITE: &str = "system.disk_write";
    pub const SYSTEM_NET_RX: &str = "system.net_rx";
    pub const SYSTEM_NET_TX: &str = "system.net_tx";
    pub const SYSTEM_TEMP_CPU: &str = "system.temp_cpu";
    pub const SERVERS_CPU: &str = "servers.cpu";
    pub const SERVERS_MEM: &str = "servers.mem";
    pub const SERVERS_DISK_READ: &str = "servers.disk_read";
    pub const SERVERS_DISK_WRITE: &str = "servers.disk_write";
    pub const CLIENTS_CPU: &str = "clients.cpu";
    pub const CLIENTS_MEM: &str = "clients.mem";

    pub const ALL: &[&str] = &[
        SYSTEM_CPU,
        SYSTEM_MEM,
        SYSTEM_DISK_READ,
        SYSTEM_DISK_WRITE,
        SYSTEM_NET_RX,
        SYSTEM_NET_TX,
        SYSTEM_TEMP_CPU,
        SERVERS_CPU,
        SERVERS_MEM,
        SERVERS_DISK_READ,
        SERVERS_DISK_WRITE,
        CLIENTS_CPU,
        CLIENTS_MEM,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryQuery {
    /// Names from `series::ALL`.
    pub series: Vec<String>,
    /// Unix ms, inclusive.
    pub from_ms: u64,
    /// Unix ms, exclusive.
    pub to_ms: u64,
    /// Desired bucket size. The module may pick a larger one (its storage
    /// resolution for that age: 1 s, 10 s or 60 s) and reports what it used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryResult {
    /// Start of the first bucket, aligned to `step_ms`.
    pub start_ms: u64,
    pub step_ms: u64,
    pub series: Vec<HistorySeries>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HistorySeries {
    pub name: String,
    /// Bucket averages; `null` where nothing was recorded.
    pub values: Vec<Option<f64>>,
}

// ---------- subscribe ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeParams {
    /// At least `MIN_INTERVAL_MS`.
    pub interval_ms: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubscribeResult {
    /// Interval actually used.
    pub interval_ms: u32,
}

// ---------- module.configure ----------

/// Module settings, persisted by the module. In a request every field is
/// optional and only given fields change; the result is the full effective set.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ModuleConfig {
    /// Keep sampling history (every 10 s) while no client is connected.
    /// When false the module exits shortly after the last client leaves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_history: Option<bool>,
    /// Cap for the history file, MB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_max_mb: Option<u32>,
}

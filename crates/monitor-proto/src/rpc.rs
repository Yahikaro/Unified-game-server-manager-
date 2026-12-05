//! JSON-RPC 2.0 envelopes and method names.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const JSONRPC: &str = "2.0";

/// Method names of protocol v1.
pub mod method {
    /// Handshake. Must be the first request. Params `HelloParams`, result `HelloResult`.
    pub const HELLO: &str = "hello";
    /// One-off reading. No params, result `Snapshot`.
    pub const SYSTEM_SNAPSHOT: &str = "system.snapshot";
    /// Add or update processes to watch (servers). Params `WatchParams`, result `WatchResult`.
    pub const PROCESS_WATCH: &str = "process.watch";
    /// Stop watching processes. Params `UnwatchParams`, result `WatchResult`.
    pub const PROCESS_UNWATCH: &str = "process.unwatch";
    /// Stored history. Params `HistoryQuery`, result `HistoryResult`.
    pub const HISTORY_QUERY: &str = "history.query";
    /// Periodic `metrics` notifications on this connection. Params `SubscribeParams`, result `SubscribeResult`.
    pub const SUBSCRIBE: &str = "subscribe";
    /// Stop notifications on this connection. No params, result `null`.
    pub const UNSUBSCRIBE: &str = "unsubscribe";
    /// Module settings. Params `ModuleConfig` (all fields optional), result `ModuleConfig` (effective).
    pub const MODULE_CONFIGURE: &str = "module.configure";
    /// Ask the module to exit now (before update or removal). No params, result `null`.
    pub const MODULE_SHUTDOWN: &str = "module.shutdown";
    /// Notification from module to client. Params `Snapshot`.
    pub const METRICS: &str = "metrics";
}

/// A request (with `id`) or a notification (without).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Request {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

impl Request {
    pub fn new(id: u64, method: &str, params: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC.into(),
            id: Some(id),
            method: method.into(),
            params,
        }
    }

    pub fn notification(method: &str, params: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC.into(),
            id: None,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Response {
    pub jsonrpc: String,
    /// `null` only when the request could not be parsed.
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Response {
    pub fn ok(id: Option<u64>, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC.into(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<u64>, error: RpcError) -> Self {
        Self {
            jsonrpc: JSONRPC.into(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Anything a peer can receive on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Message {
    // Order matters: a request always has `method`, a response never does.
    Request(Request),
    Response(Response),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Error codes. Negative ones come from JSON-RPC 2.0.
pub mod code {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL: i32 = -32603;
    /// A method was called before a successful `hello`.
    pub const HELLO_REQUIRED: i32 = 1;
    /// No common protocol version.
    pub const UNSUPPORTED_PROTOCOL: i32 = 2;
    /// The capability needed by this call is not available on this machine.
    pub const CAPABILITY_UNAVAILABLE: i32 = 3;
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

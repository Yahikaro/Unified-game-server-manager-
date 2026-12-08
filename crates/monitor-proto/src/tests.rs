use super::*;
use serde_json::{Value, json};
use std::path::PathBuf;

fn docs_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol")
}

/// The schema published in docs, generated from the Rust types.
fn generated_schema() -> Value {
    let mut s = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://github.com/Yahikaro/Unified-game-server-manager-/docs/protocol/monitor-v1.schema.json",
        "title": "UGSM monitoring protocol v1",
        "description": "JSON-RPC 2.0 messages, one per line. Payload types are under $defs; params/result of each method are listed in x-methods.",
        "$defs": {},
        "anyOf": [{ "$ref": "#/$defs/Request" }, { "$ref": "#/$defs/Response" }],
        "x-methods": {
            "hello": { "params": "HelloParams", "result": "HelloResult" },
            "system.snapshot": { "params": null, "result": "Snapshot" },
            "process.watch": { "params": "WatchParams", "result": "WatchResult" },
            "process.unwatch": { "params": "UnwatchParams", "result": "WatchResult" },
            "history.query": { "params": "HistoryQuery", "result": "HistoryResult" },
            "subscribe": { "params": "SubscribeParams", "result": "SubscribeResult" },
            "unsubscribe": { "params": null, "result": null },
            "module.configure": { "params": "ModuleConfig", "result": "ModuleConfig" },
            "module.shutdown": { "params": null, "result": null },
            "metrics": { "notification": true, "params": "Snapshot" }
        }
    });
    let mut generator = schemars::SchemaGenerator::default();
    macro_rules! add {
        ($($t:ty),*) => {$( generator.subschema_for::<$t>(); )*};
    }
    add!(
        Request,
        Response,
        RpcError,
        HelloParams,
        HelloResult,
        Snapshot,
        WatchParams,
        UnwatchParams,
        WatchResult,
        HistoryQuery,
        HistoryResult,
        SubscribeParams,
        SubscribeResult,
        ModuleConfig
    );
    let defs = generator.take_definitions(true);
    s["$defs"] = Value::Object(defs.into_iter().collect());
    s
}

#[test]
fn schema_file_is_up_to_date() {
    let path = docs_dir().join("monitor-v1.schema.json");
    let want = serde_json::to_string_pretty(&generated_schema()).unwrap() + "\n";
    if std::env::var_os("UGSM_BLESS").is_some() {
        std::fs::create_dir_all(docs_dir()).unwrap();
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(
        have == want,
        "docs/protocol/monitor-v1.schema.json is stale; run `UGSM_BLESS=1 cargo test -p ugsm-monitor-proto`"
    );
}

/// Every example in docs/protocol/examples validates against the schema and
/// round-trips through the Rust types named in its file name.
#[test]
fn examples_match_schema_and_types() {
    let schema = generated_schema();
    let dir = docs_dir().join("examples");
    let mut n = 0;
    for entry in std::fs::read_dir(&dir).expect("examples dir") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let msg: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        // Envelope.
        let validator = jsonschema::validator_for(&schema).unwrap();
        assert!(
            validator.is_valid(&msg),
            "{name}: envelope invalid: {:?}",
            validator.iter_errors(&msg).map(|e| e.to_string()).collect::<Vec<_>>()
        );
        let parsed: Message = serde_json::from_value(msg.clone()).unwrap();
        // Payload: file name is `<method or 'resp'>.<TypeName>.json`.
        let ty = name.rsplit('.').next().unwrap();
        let payload = match &parsed {
            Message::Request(r) => r.params.clone(),
            Message::Response(r) => r
                .result
                .clone()
                .or_else(|| r.error.as_ref().map(|e| serde_json::to_value(e).unwrap())),
        }
        .unwrap_or(Value::Null);
        let mut sub = schema.clone();

        sub.as_object_mut().unwrap().remove("anyOf");
        sub["$ref"] = json!(format!("#/$defs/{ty}"));
        let v = jsonschema::validator_for(&sub).unwrap();
        assert!(
            v.is_valid(&payload),
            "{name}: payload invalid as {ty}: {:?}",
            v.iter_errors(&payload).map(|e| e.to_string()).collect::<Vec<_>>()
        );
        macro_rules! rt {
            ($($t:ident),*) => {
                match ty {
                    $(stringify!($t) => { let x: $t = serde_json::from_value(payload.clone()).unwrap(); assert_eq!(serde_json::to_value(&x).unwrap(), payload, "{name}: round trip"); })*
                    other => panic!("{name}: unknown type {other}"),
                }
            };
        }
        rt!(
            HelloParams,
            HelloResult,
            Snapshot,
            WatchParams,
            UnwatchParams,
            WatchResult,
            HistoryQuery,
            HistoryResult,
            SubscribeParams,
            SubscribeResult,
            ModuleConfig,
            RpcError
        );
        n += 1;
    }
    assert!(n >= 8, "expected examples, found {n}");
}

#[test]
fn compatibility() {
    assert!(is_compatible("1.0"));
    assert!(is_compatible("1.7"));
    assert!(!is_compatible("2.0"));
    assert!(!is_compatible("x"));
}

#[test]
fn endpoint_contains_major() {
    assert!(endpoint_name("S-1-5-21-1").contains("ugsm-monitor-v1-S-1-5-21-1"));
}

#[test]
fn default_endpoint_is_per_user() {
    let e = endpoint::default_endpoint().unwrap();
    assert!(e.contains(&endpoint::current_user_id().unwrap()));
}

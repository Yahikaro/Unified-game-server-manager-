//! `ugsm-host --spec <file.json>`
//!
//! Runs one game server and serves its console over a local socket until the
//! server exits. See `docs/architecture/05-process-management.md`.

mod decode;
mod host;
mod platform;

use std::process::ExitCode;
use ugsm_core::host_protocol::HostSpec;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let spec_path = match (args.next().as_deref(), args.next()) {
        (Some("--spec"), Some(p)) => p,
        _ => {
            eprintln!("usage: ugsm-host --spec <file.json>");
            return ExitCode::from(2);
        }
    };
    let spec: HostSpec = match std::fs::read(&spec_path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot read spec {spec_path}: {e}");
            return ExitCode::from(2);
        }
    };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cannot start runtime: {e}");
            return ExitCode::from(1);
        }
    };
    match rt.block_on(host::run(spec)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ugsm-host: {e}");
            ExitCode::from(1)
        }
    }
}

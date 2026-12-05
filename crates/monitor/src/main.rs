//! `ugsm-monitor`: optional monitoring module for UGSM (protocol v1).
//!
//! Usage: `ugsm-monitor [--data-dir <dir>] [--endpoint <addr>] [--idle-exit-secs <n>] [--version]`

#![cfg_attr(windows, windows_subsystem = "windows")]

mod clients;
mod config;
mod history;
mod logger;
mod sampler;
mod server;
mod transport;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use config::Config;
use history::History;
use server::Shared;

const DEFAULT_IDLE_EXIT_SECS: u64 = 30;
const SAVE_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq)]
struct Args {
    data_dir: Option<PathBuf>,
    endpoint: Option<String>,
    /// 0 disables idle exit.
    idle_exit_secs: u64,
}

enum Cli {
    Run(Args),
    Version,
    Help,
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut a = Args {
        data_dir: None,
        endpoint: None,
        idle_exit_secs: DEFAULT_IDLE_EXIT_SECS,
    };
    while let Some(arg) = it.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = |name: &str| inline.clone().or_else(|| it.next()).ok_or(format!("{name} needs a value"));
        match key.as_str() {
            "--version" | "-V" => return Ok(Cli::Version),
            "--help" | "-h" => return Ok(Cli::Help),
            "--data-dir" => a.data_dir = Some(PathBuf::from(value("--data-dir")?)),
            "--endpoint" => a.endpoint = Some(value("--endpoint")?),
            "--idle-exit-secs" => {
                let v = value("--idle-exit-secs")?;
                a.idle_exit_secs = v.parse().map_err(|_| format!("invalid --idle-exit-secs: {v}"))?;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok(Cli::Run(a))
}

fn default_data_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("..").join("data")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

fn main() {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Cli::Run(a)) => a,
        Ok(Cli::Version) => {
            println!(
                "ugsm-monitor {} protocol {}",
                env!("CARGO_PKG_VERSION"),
                ugsm_monitor_proto::PROTOCOL_VERSION
            );
            return;
        }
        Ok(Cli::Help) => {
            println!("usage: ugsm-monitor [--data-dir <dir>] [--endpoint <addr>] [--idle-exit-secs <n>] [--version]");
            return;
        }
        Err(e) => {
            eprintln!("ugsm-monitor: {e}");
            std::process::exit(2);
        }
    };
    std::process::exit(run(args));
}

fn run(args: Args) -> i32 {
    let data_dir = args.data_dir.unwrap_or_else(default_data_dir);
    if let Err(e) = std::fs::create_dir_all(&data_dir) {
        eprintln!("ugsm-monitor: cannot create data dir {}: {e}", data_dir.display());
        return 1;
    }
    logger::init(&data_dir);
    std::panic::set_hook(Box::new(|info| log_warn!("panic: {info}")));

    let endpoint = match args.endpoint.map_or_else(ugsm_monitor_proto::endpoint::default_endpoint, Ok) {
        Ok(e) => e,
        Err(e) => {
            log_warn!("cannot determine endpoint: {e}");
            return 1;
        }
    };
    let listener = match transport::bind(&endpoint) {
        Ok(transport::Bound::Listening(l)) => Arc::new(l),
        Ok(transport::Bound::AlreadyRunning) => {
            log_info!("another instance is already listening on {endpoint}; exiting");
            return 0;
        }
        Err(e) => {
            log_warn!("cannot listen on {endpoint}: {e}");
            return 1;
        }
    };

    let config = Config::load(&data_dir);
    let history = History::load(&data_dir.join("history.bin"));
    // The sampler is created on its own thread: on Windows sensor access goes
    // through COM, which is initialised per thread.
    let (caps_tx, caps_rx) = std::sync::mpsc::channel();
    let (shared_tx, shared_rx) = std::sync::mpsc::channel::<Arc<Shared>>();
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || match sampler::Sampler::new() {
            Ok(s) => {
                let _ = caps_tx.send(Ok(s.capabilities().to_vec()));
                if let Ok(shared) = shared_rx.recv() {
                    server::run_sampler(shared, s);
                }
            }
            Err(e) => {
                let _ = caps_tx.send(Err(e));
            }
        })
        .expect("spawn sampler");
    let capabilities = match caps_rx.recv() {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            log_warn!("{e}");
            listener.cleanup();
            return 1;
        }
        Err(_) => {
            log_warn!("sampler thread failed to start");
            listener.cleanup();
            return 1;
        }
    };
    let shared = Shared::new(data_dir, config, history, capabilities);
    let _ = shared_tx.send(shared.clone());
    log_info!(
        "ugsm-monitor {} started on {endpoint} (pid {}), capabilities {:?}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        shared.capabilities
    );

    {
        let shared = shared.clone();
        let listener = listener.clone();
        std::thread::Builder::new()
            .name("accept".into())
            .spawn(move || {
                loop {
                    match listener.accept() {
                        Ok((r, w)) => {
                            let shared = shared.clone();
                            let spawned = std::thread::Builder::new()
                                .name("conn".into())
                                .spawn(move || server::handle_connection(shared, r, w));
                            if let Err(e) = spawned {
                                log_warn!("cannot spawn connection thread: {e}");
                            }
                        }
                        Err(e) => {
                            log_warn!("accept failed: {e}");
                            std::thread::sleep(Duration::from_millis(200));
                        }
                    }
                }
            })
            .expect("spawn accept");
    }

    let idle = Duration::from_secs(args.idle_exit_secs);
    let mut last_save = Instant::now();
    loop {
        {
            let st = shared.lock();
            let st = shared
                .wake_main
                .wait_timeout(st, Duration::from_millis(500))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if st.shutdown {
                break;
            }
            if !idle.is_zero() && st.connections == 0 && !st.config.background_history && st.idle_since.elapsed() >= idle {
                log_info!("no clients for {}s; exiting", idle.as_secs());
                break;
            }
        }
        if last_save.elapsed() >= SAVE_EVERY {
            shared.save_history();
            last_save = Instant::now();
        }
    }
    shared.request_shutdown();
    shared.save_history();
    listener.cleanup();
    log_info!("stopped");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: &[&str]) -> Result<Cli, String> {
        parse_args(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn cli() {
        let Ok(Cli::Run(a)) = parse(&["--data-dir", "/d", "--endpoint=/e.sock", "--idle-exit-secs", "5"]) else {
            panic!()
        };
        assert_eq!(
            a,
            Args {
                data_dir: Some("/d".into()),
                endpoint: Some("/e.sock".into()),
                idle_exit_secs: 5
            }
        );
        let Ok(Cli::Run(a)) = parse(&[]) else { panic!() };
        assert_eq!(a.idle_exit_secs, DEFAULT_IDLE_EXIT_SECS);
        assert!(matches!(parse(&["--version"]), Ok(Cli::Version)));
        assert!(parse(&["--idle-exit-secs", "x"]).is_err());
        assert!(parse(&["--endpoint"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
    }
}

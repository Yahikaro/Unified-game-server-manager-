//! A tiny stand-in for a game server, used by tests.
//!
//! - prints `READY` after `--delay-ms` (default 50)
//! - echoes `echo <text>` as `<text>`
//! - `stop` on stdin: prints `SAVING`, exits 0
//! - Ctrl+C / SIGINT: prints `SAVING`, exits 0 (like servers that save on Ctrl+C)
//! - `crash`: exits with code 3
//! - `ignore-stop` flag: ignores `stop` and Ctrl+C (to test timeouts and kill)

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};

static IGNORE: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn on_sigint(_: i32) {
    // Only async-signal-safe calls here: println! could re-enter the stdout lock
    // held by the main thread and abort the process.
    if !IGNORE.load(Ordering::SeqCst) {
        let msg = b"SAVING\n";
        unsafe {
            libc::write(1, msg.as_ptr().cast(), msg.len());
            libc::_exit(0);
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
    if IGNORE.load(Ordering::SeqCst) {
        return 1;
    }
    println!("SAVING");
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    IGNORE.store(args.iter().any(|a| a == "ignore-stop"), Ordering::SeqCst);
    let delay = args
        .iter()
        .position(|a| a == "--delay-ms")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(50u64);

    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGINT, on_sigint as *const () as libc::sighandler_t);
    }
    #[cfg(windows)]
    unsafe {
        SetConsoleCtrlHandler(Some(on_ctrl), 1);
    }

    std::thread::sleep(std::time::Duration::from_millis(delay));
    println!("READY");
    eprintln!("warn: this is stderr");
    let _ = std::io::stdout().flush();

    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        match line.trim() {
            "stop" if !IGNORE.load(Ordering::SeqCst) => {
                println!("SAVING");
                std::process::exit(0);
            }
            "crash" => std::process::exit(3),
            l if l.starts_with("echo ") => println!("{}", &l[5..]),
            _ => {}
        }
        let _ = std::io::stdout().flush();
    }
    // stdin closed: keep running like a real server would.
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

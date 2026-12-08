//! Recognizing events in the dedicated server's output.
//!
//! The lines below come from the server's own log; Valheim 1.0 changed the
//! world-save line, so both the old and the new one are recognized. The
//! dedicated server never logs a player's name when they leave (only a socket
//! or object id), so "player left" is not reported rather than guessed.

use crate::adapter::console::OutputEvent;

/// Readiness marker: the server finished starting and accepts players.
pub const READY_MARKER: &str = "Game server connected";

pub fn parse_line(line: &str) -> Option<OutputEvent> {
    // `12/05/2026 10:00:00: Got character ZDOID from Ragnar : 123456789:1`
    // The id is `0:0` when the character died; that is not a join.
    if let Some(rest) = after(line, "Got character ZDOID from ") {
        let (name, id) = rest.rsplit_once(" : ")?;
        let name = name.trim();
        if name.is_empty() || id.trim().starts_with("0:") {
            return None;
        }
        return Some(OutputEvent::PlayerJoined { name: name.to_string() });
    }
    // Pre-1.0: `World saved ( 1234.5ms )`; 1.0+: `World save (5/5) done. Total time [2,760ms]`.
    if line.contains("World saved (") || (line.contains("World save (") && line.contains(") done.")) {
        return Some(OutputEvent::Saved);
    }
    for marker in [
        "Terminating, failed to host",
        "Failed to load world file",
        "Failed to initialize PlayFab",
        "PlayFab login failed",
        "SteamAPI_Init() failed",
    ] {
        if line.contains(marker) {
            return Some(OutputEvent::Error {
                message: strip_timestamp(line).to_string(),
            });
        }
    }
    // BepInEx: `[Error  :   BepInEx] ...`, `[Fatal  : MyPlugin] ...`
    let t = strip_timestamp(line);
    if t.starts_with("[Error") || t.starts_with("[Fatal") {
        return Some(OutputEvent::Error { message: t.to_string() });
    }
    None
}

/// Crossplay join code: `Session "Name" with join code 123456 and IP ... is active ...`.
pub fn join_code(line: &str) -> Option<String> {
    let rest = after(line, "with join code ")?;
    let code: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    (!code.is_empty()).then_some(code)
}

fn after<'a>(line: &'a str, needle: &str) -> Option<&'a str> {
    line.find(needle).map(|i| &line[i + needle.len()..])
}

/// Drop the `MM/DD/YYYY HH:MM:SS: ` prefix the server puts on each line.
fn strip_timestamp(line: &str) -> &str {
    let t = line.trim();
    let b = t.as_bytes();
    if b.len() > 21 && b[2] == b'/' && b[5] == b'/' && b[19] == b':' {
        t[20..].trim_start()
    } else {
        t
    }
}

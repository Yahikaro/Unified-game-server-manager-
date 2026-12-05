//! Recognizes events in the server console output (`stdout` / `server-console.txt`).
//!
//! B42 log line format (verified on 42.22.2):
//! `LOG  : General      f:251642 st:75,730,522> Saving finish`
//! i.e. `<LEVEL> : <Category> <frame> <time>> <message>`. Older builds use
//! `LOG  : General     , 1650000000000> message`. We only rely on the part after the first `> `.
//!
//! Markers marked *verified* were seen in a real 42.22.2 log; the others come from community
//! documentation and must be confirmed on a dedicated B42 server (see the spec, "Open checks").

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum OutputEvent {
    /// `version=42.22.2 3d39148846 ...` (verified)
    Version {
        version: String,
    },
    /// Server is ready to accept players. Marker `SERVER STARTED` (documented, to be confirmed on B42 DS).
    Ready,
    /// `Shutdown handling started` (verified)
    ShutdownStarted,
    /// `Shutdown handling finished` (verified)
    ShutdownFinished,
    /// `Saving finish` / `SaveAll took N ms` (verified) — world flushed to disk.
    SaveFinished,
    /// `username="x" is joining` (verified on coop host) / `[fully-connected] ... username="x"` (DS, documented)
    PlayerJoined {
        username: String,
    },
    PlayerLeft {
        username: String,
    },
    /// `Workshop: GetItemState()=... ID=...` / `Workshop: item state ... -> Ready ID=...` (verified)
    WorkshopItemReady {
        item: u64,
    },
    /// `Workshop: ... installed to <path>` (verified)
    WorkshopItemInstalled {
        item: u64,
    },
    WorkshopError {
        message: String,
    },
    /// `BindException` / `Address already in use`
    PortInUse {
        message: String,
    },
    OutOfMemory,
    /// `Server has stopped during launch` and similar fatal start errors.
    StartFailed {
        message: String,
    },
    /// RCON listener up: `RCON: listening on port N` (documented)
    RconListening {
        port: u16,
    },
    /// First start without `-adminpassword`: the server asks on stdin.
    AdminPasswordPrompt,
    /// Java exception / Lua error line worth surfacing in diagnostics.
    Error {
        message: String,
    },
}

/// The human message part of a console line.
pub fn message_of(line: &str) -> &str {
    let l = line.trim_end_matches(['\r', '\n']);
    if l.starts_with("LOG")
        || l.starts_with("WARN")
        || l.starts_with("ERROR")
        || l.starts_with("DEBUG")
        || l.starts_with("TRACE")
    {
        if let Some(i) = l.find("> ") {
            return &l[i + 2..];
        }
    }
    l
}

fn level_of(line: &str) -> Option<&str> {
    let head = line.split(':').next()?.trim();
    matches!(head, "LOG" | "WARN" | "ERROR" | "DEBUG" | "TRACE").then_some(head)
}

fn quoted_after<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let i = s.find(key)? + key.len();
    let rest = &s[i..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn item_id(msg: &str) -> Option<u64> {
    if let Some(i) = msg.find("ID=") {
        let d: String = msg[i + 3..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        return d.parse().ok();
    }
    let rest = msg.strip_prefix("Workshop: ")?;
    let d: String = rest.chars().take_while(char::is_ascii_digit).collect();
    d.parse().ok()
}

pub fn parse_line(line: &str) -> Option<OutputEvent> {
    let msg = message_of(line).trim();
    if msg.is_empty() {
        return None;
    }
    if let Some(v) = msg.strip_prefix("version=") {
        return Some(OutputEvent::Version {
            version: v.split_whitespace().next().unwrap_or("").to_string(),
        });
    }
    if msg.contains("SERVER STARTED") {
        return Some(OutputEvent::Ready);
    }
    if msg.starts_with("Shutdown handling started") {
        return Some(OutputEvent::ShutdownStarted);
    }
    if msg.starts_with("Shutdown handling finished") {
        return Some(OutputEvent::ShutdownFinished);
    }
    if msg == "Saving finish" || msg.starts_with("SaveAll took") {
        return Some(OutputEvent::SaveFinished);
    }
    if let Some(u) = quoted_after(msg, "username=\"") {
        if msg.contains("is joining") || msg.contains("fully-connected") {
            return Some(OutputEvent::PlayerJoined {
                username: u.to_string(),
            });
        }
        if msg.contains("disconnect") {
            return Some(OutputEvent::PlayerLeft {
                username: u.to_string(),
            });
        }
    }
    if msg.starts_with("Workshop:") {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("failed") {
            return Some(OutputEvent::WorkshopError {
                message: msg.to_string(),
            });
        }
        if msg.contains("-> Ready") {
            return item_id(msg).map(|item| OutputEvent::WorkshopItemReady { item });
        }
        if msg.contains(" installed to ") {
            return item_id(msg).map(|item| OutputEvent::WorkshopItemInstalled { item });
        }
        return None;
    }
    if msg.contains("BindException") || msg.contains("Address already in use") {
        return Some(OutputEvent::PortInUse {
            message: msg.to_string(),
        });
    }
    if msg.contains("OutOfMemoryError") {
        return Some(OutputEvent::OutOfMemory);
    }
    if msg.contains("Server has stopped during launch") {
        return Some(OutputEvent::StartFailed {
            message: msg.to_string(),
        });
    }
    if let Some(rest) = msg.strip_prefix("RCON: listening on port ") {
        return rest
            .trim()
            .parse()
            .ok()
            .map(|port| OutputEvent::RconListening { port });
    }
    if msg.contains("Enter new administrator password") {
        return Some(OutputEvent::AdminPasswordPrompt);
    }
    if level_of(line) == Some("ERROR")
        || msg.starts_with("Exception in thread")
        || (msg.contains("Exception:") && msg.starts_with("java."))
    {
        return Some(OutputEvent::Error {
            message: msg.to_string(),
        });
    }
    None
}

/// Parse the reply to the `players` console/RCON command:
/// ```text
/// Players connected (2):
/// -alice
/// -bob
/// ```
pub fn parse_players(output: &str) -> Option<Vec<String>> {
    let mut lines = output.lines().map(|l| message_of(l).trim());
    let header = lines
        .by_ref()
        .find(|l| l.starts_with("Players connected"))?;
    let count: usize = header
        .split(['(', ')'])
        .nth(1)
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(usize::MAX);
    let names: Vec<String> = lines
        .take_while(|l| l.starts_with('-'))
        .map(|l| l[1..].trim().to_string())
        .take(count)
        .collect();
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Lines taken verbatim from a real 42.22.2 coop host log (usernames anonymized).
    const REAL: &[&str] = &[
        "LOG  : General      f:0 st:49,539,224> version=42.22.2 3d39148846 integrity=pending demo=false",
        "LOG  : General      f:0 st:49,550,197> Workshop: item state CheckItemState -> Ready ID=3619862853",
        "LOG  : General      f:0 st:49,550,344> Workshop: 3619862853 installed to C:\\Steam\\steamapps\\workshop\\content\\108600\\3619862853",
        "LOG  : Multiplayer  f:167979 st:67,179,285> coop player=1/4 username=\"player2\" is joining",
        "LOG  : General      f:251642 st:75,730,270> Shutdown handling started",
        "LOG  : General      f:251642 st:75,730,522> SaveAll took 251.2831 ms",
        "LOG  : General      f:251642 st:75,730,679> Saving finish",
        "LOG  : General      f:251642 st:75,740,459> Shutdown handling finished",
    ];

    #[test]
    fn real_lines() {
        let ev: Vec<_> = REAL.iter().map(|l| parse_line(l)).collect();
        assert_eq!(
            ev[0],
            Some(OutputEvent::Version {
                version: "42.22.2".into()
            })
        );
        assert_eq!(
            ev[1],
            Some(OutputEvent::WorkshopItemReady { item: 3619862853 })
        );
        assert_eq!(
            ev[2],
            Some(OutputEvent::WorkshopItemInstalled { item: 3619862853 })
        );
        assert_eq!(
            ev[3],
            Some(OutputEvent::PlayerJoined {
                username: "player2".into()
            })
        );
        assert_eq!(ev[4], Some(OutputEvent::ShutdownStarted));
        assert_eq!(ev[5], Some(OutputEvent::SaveFinished));
        assert_eq!(ev[6], Some(OutputEvent::SaveFinished));
        assert_eq!(ev[7], Some(OutputEvent::ShutdownFinished));
    }

    #[test]
    fn documented_lines() {
        assert_eq!(
            parse_line("LOG  : General     , 1650000000000> *** SERVER STARTED ****"),
            Some(OutputEvent::Ready)
        );
        assert_eq!(
            parse_line(
                "LOG  : Network     , 1> [disconnect] ConnectionManager: id=1 username=\"bob\""
            ),
            Some(OutputEvent::PlayerLeft {
                username: "bob".into()
            })
        );
        assert!(matches!(
            parse_line("java.net.BindException: Address already in use"),
            Some(OutputEvent::PortInUse { .. })
        ));
        assert_eq!(
            parse_line("RCON: listening on port 27015"),
            Some(OutputEvent::RconListening { port: 27015 })
        );
        assert_eq!(
            parse_line("LOG  : General      f:0 st:1> SLF4J(W): No SLF4J providers were found."),
            None
        );
    }

    #[test]
    fn players() {
        let out = "Players connected (2): \n-alice\n-bob\n";
        assert_eq!(parse_players(out).unwrap(), vec!["alice", "bob"]);
        assert_eq!(
            parse_players("Players connected (0): \n").unwrap(),
            Vec::<String>::new()
        );
        assert!(parse_players("Unknown command").is_none());
    }
}

//! Source RCON client (the protocol PZ implements on `RCONPort`, TCP).
//!
//! Packet: `i32 size | i32 id | i32 type | body\0 | \0` (little-endian, size excludes itself).
//! Types: 3 = AUTH, 2 = AUTH_RESPONSE / EXECCOMMAND, 0 = RESPONSE_VALUE.
//! RCON is disabled in PZ when `RCONPassword` is empty.
//!
//! The client is synchronous and blocking with timeouts; the core runs it on a worker thread.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const SERVERDATA_AUTH: i32 = 3;
const SERVERDATA_EXECCOMMAND: i32 = 2;
const SERVERDATA_AUTH_RESPONSE: i32 = 2;
const MAX_BODY: usize = 4096 * 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub id: i32,
    pub kind: i32,
    pub body: String,
}

pub fn encode(p: &Packet) -> Vec<u8> {
    let body = p.body.as_bytes();
    let size = (4 + 4 + body.len() + 2) as i32;
    let mut out = Vec::with_capacity(size as usize + 4);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&p.id.to_le_bytes());
    out.extend_from_slice(&p.kind.to_le_bytes());
    out.extend_from_slice(body);
    out.extend_from_slice(&[0, 0]);
    out
}

pub fn read_packet(r: &mut impl Read) -> crate::Result<Packet> {
    let mut b4 = [0u8; 4];
    r.read_exact(&mut b4)
        .map_err(|e| crate::Error::Rcon(format!("read: {e}")))?;
    let size = i32::from_le_bytes(b4);
    if !(10..=(MAX_BODY as i32 + 10)).contains(&size) {
        return Err(crate::Error::Rcon(format!("bad packet size {size}")));
    }
    let mut buf = vec![0u8; size as usize];
    r.read_exact(&mut buf)
        .map_err(|e| crate::Error::Rcon(format!("read: {e}")))?;
    let id = i32::from_le_bytes(buf[0..4].try_into().unwrap());
    let kind = i32::from_le_bytes(buf[4..8].try_into().unwrap());
    let body_bytes = &buf[8..buf.len().saturating_sub(2)];
    let body = String::from_utf8_lossy(body_bytes)
        .trim_end_matches('\0')
        .to_string();
    Ok(Packet { id, kind, body })
}

pub struct RconClient {
    stream: TcpStream,
    next_id: i32,
}

impl RconClient {
    pub fn connect(addr: SocketAddr, password: &str, timeout: Duration) -> crate::Result<Self> {
        if password.is_empty() {
            return Err(crate::Error::Rcon(
                "RCON is disabled: RCONPassword is empty".into(),
            ));
        }
        let stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| crate::Error::Rcon(format!("connect {addr}: {e}")))?;
        stream.set_read_timeout(Some(timeout)).ok();
        stream.set_write_timeout(Some(timeout)).ok();
        let mut c = Self { stream, next_id: 1 };
        let id = c.send(SERVERDATA_AUTH, password)?;
        // Servers may send an empty RESPONSE_VALUE before AUTH_RESPONSE.
        for _ in 0..2 {
            let p = read_packet(&mut c.stream)?;
            if p.kind == SERVERDATA_AUTH_RESPONSE {
                if p.id == -1 {
                    return Err(crate::Error::Rcon(
                        "authentication failed (wrong RCONPassword)".into(),
                    ));
                }
                if p.id == id {
                    return Ok(c);
                }
            }
        }
        Err(crate::Error::Rcon("no auth response".into()))
    }

    fn send(&mut self, kind: i32, body: &str) -> crate::Result<i32> {
        if body.len() > MAX_BODY {
            return Err(crate::Error::Rcon("command too long".into()));
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.stream
            .write_all(&encode(&Packet {
                id,
                kind,
                body: body.to_string(),
            }))
            .map_err(|e| crate::Error::Rcon(format!("write: {e}")))?;
        Ok(id)
    }

    /// Execute a console command (no leading `/`). PZ answers with a single packet.
    pub fn exec(&mut self, command: &str) -> crate::Result<String> {
        let id = self.send(SERVERDATA_EXECCOMMAND, command)?;
        loop {
            let p = read_packet(&mut self.stream)?;
            if p.id == id {
                return Ok(p.body);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn fake_server(password: &'static str) -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let auth = read_packet(&mut s).unwrap();
            assert_eq!(auth.kind, SERVERDATA_AUTH);
            let ok = auth.body == password;
            s.write_all(&encode(&Packet {
                id: auth.id,
                kind: 0,
                body: String::new(),
            }))
            .unwrap();
            s.write_all(&encode(&Packet {
                id: if ok { auth.id } else { -1 },
                kind: SERVERDATA_AUTH_RESPONSE,
                body: String::new(),
            }))
            .unwrap();
            if !ok {
                return;
            }
            while let Ok(p) = read_packet(&mut s) {
                let reply = match p.body.as_str() {
                    "players" => "Players connected (1): \n-alice\n".to_string(),
                    other => format!("Unknown command {other}"),
                };
                s.write_all(&encode(&Packet {
                    id: p.id,
                    kind: 0,
                    body: reply,
                }))
                .unwrap();
            }
        });
        addr
    }

    #[test]
    fn roundtrip() {
        let p = Packet {
            id: 7,
            kind: 2,
            body: "players".into(),
        };
        let bytes = encode(&p);
        assert_eq!(read_packet(&mut bytes.as_slice()).unwrap(), p);
    }

    #[test]
    fn talks_to_server() {
        let addr = fake_server("pw");
        let mut c = RconClient::connect(addr, "pw", Duration::from_secs(5)).unwrap();
        let out = c.exec("players").unwrap();
        assert_eq!(crate::output::parse_players(&out).unwrap(), vec!["alice"]);
    }

    #[test]
    fn wrong_password() {
        let addr = fake_server("pw");
        let e = RconClient::connect(addr, "nope", Duration::from_secs(5))
            .err()
            .unwrap();
        assert!(e.to_string().contains("authentication failed"));
        assert!(RconClient::connect(addr, "", Duration::from_secs(1)).is_err());
    }
}

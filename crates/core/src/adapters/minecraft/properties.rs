//! Reading and patching `server.properties` without losing comments, order or
//! keys we do not know about.

use std::collections::BTreeMap;

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('u') => {
                let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => out.push_str(&hex),
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Escape a value the way java.util.Properties expects. Non-ASCII is written
/// as \uXXXX so the file reads correctly on old and new server versions.
pub fn escape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for (i, c) in v.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            ' ' if i == 0 => out.push_str("\\ "),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn split_line(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
        return None;
    }
    let idx = t.find(['=', ':'])?;
    Some((t[..idx].trim(), t[idx + 1..].trim_start()))
}

pub fn parse(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(split_line)
        .map(|(k, v)| (k.to_string(), unescape(v)))
        .collect()
}

/// Replace values of existing keys in place and append new keys at the end.
/// Line endings follow the original file.
pub fn patch(text: &str, values: &BTreeMap<String, String>) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut remaining = values.clone();
    let mut out: Vec<String> = text
        .lines()
        .map(|line| match split_line(line) {
            Some((k, _)) if remaining.contains_key(k) => {
                let v = remaining.remove(k).expect("checked");
                format!("{k}={}", escape(&v))
            }
            _ => line.to_string(),
        })
        .collect();
    for (k, v) in remaining {
        out.push(format!("{k}={}", escape(&v)));
    }
    let mut s = out.join(eol);
    s.push_str(eol);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_keeps_comments_order_and_unknown_keys() {
        let src =
            "#Minecraft server properties\r\n#Fri Dec 05\r\nmax-players=20\r\nmotd=A Minecraft Server\r\ncustom-plugin-key=1\r\n";
        let mut v = BTreeMap::new();
        v.insert("max-players".into(), "8".into());
        v.insert("server-port".into(), "25570".into());
        let out = patch(src, &v);
        assert_eq!(
            out,
            "#Minecraft server properties\r\n#Fri Dec 05\r\nmax-players=8\r\nmotd=A Minecraft Server\r\ncustom-plugin-key=1\r\nserver-port=25570\r\n"
        );
    }

    #[test]
    fn non_ascii_roundtrips_through_unicode_escapes() {
        let mut v = BTreeMap::new();
        v.insert("motd".into(), "Сервер друзей §a✓".into());
        let out = patch("", &v);
        assert!(out.is_ascii(), "{out}");
        assert_eq!(parse(&out)["motd"], "Сервер друзей §a✓");
    }

    #[test]
    fn parses_colon_separator_and_escapes() {
        let p = parse("level-name:my\\:world\nlevel-seed=\n! comment\n");
        assert_eq!(p["level-name"], "my:world");
        assert_eq!(p["level-seed"], "");
        assert_eq!(p.len(), 2);
    }
}

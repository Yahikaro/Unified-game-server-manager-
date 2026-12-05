//! Byte-preserving editing of `key=value` files (`.properties`, `.ini`, `.cfg`).
//!
//! Works on raw bytes so files in any ASCII-compatible encoding survive
//! untouched: only the value of the edited key changes. Comments, blank
//! lines, spacing around `=`, line endings (LF/CRLF) and a UTF-8 BOM are kept.
//! Lines starting with `#`, `;` or `!` are comments. INI sections are not
//! interpreted: a key is matched wherever it appears.

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Split into lines, each keeping its terminator.
fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes.split_inclusive(|&b| b == b'\n').collect()
}

fn is_blank(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if is_blank(*first) {
            s = rest;
        } else {
            break;
        }
    }
    while let [rest @ .., last] = s {
        if is_blank(*last) {
            s = rest;
        } else {
            break;
        }
    }
    s
}

/// For a line `key = value`, the byte range of `value` (without surrounding
/// blanks and the line terminator) if the line defines `key`.
fn value_range(line: &[u8], key: &[u8]) -> Option<(usize, usize)> {
    let body_end = line.len() - line.iter().rev().take_while(|&&b| b == b'\n' || b == b'\r').count();
    let body = &line[..body_end];
    let first = body.iter().position(|&b| !is_blank(b))?;
    if matches!(body[first], b'#' | b';' | b'!') {
        return None;
    }
    let eq = body.iter().position(|&b| b == b'=')?;
    if trim(&body[..eq]) != key {
        return None;
    }
    let mut start = eq + 1;
    while start < body_end && is_blank(body[start]) {
        start += 1;
    }
    let mut end = body_end;
    while end > start && is_blank(body[end - 1]) {
        end -= 1;
    }
    Some((start, end))
}

/// Current value of `key` (the last definition wins, as in `.properties`).
pub fn get_value(bytes: &[u8], key: &str) -> Option<String> {
    let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
    lines(bytes)
        .into_iter()
        .filter_map(|line| value_range(line, key.as_bytes()).map(|(s, e)| String::from_utf8_lossy(&line[s..e]).into_owned()))
        .next_back()
}

/// Set `key` to `value`: every definition of the key is rewritten in place;
/// if there is none, `key=value` is appended using the file's line ending.
pub fn set_value(bytes: &[u8], key: &str, value: &str) -> Vec<u8> {
    let (bom, body) = match bytes.strip_prefix(BOM) {
        Some(rest) => (BOM, rest),
        None => (&[][..], bytes),
    };
    let mut out = Vec::with_capacity(bytes.len() + key.len() + value.len() + 2);
    out.extend_from_slice(bom);
    let mut replaced = false;
    for line in lines(body) {
        match value_range(line, key.as_bytes()) {
            Some((s, e)) => {
                out.extend_from_slice(&line[..s]);
                out.extend_from_slice(value.as_bytes());
                out.extend_from_slice(&line[e..]);
                replaced = true;
            }
            None => out.extend_from_slice(line),
        }
    }
    if !replaced {
        let eol: &[u8] = if body.windows(2).any(|w| w == b"\r\n") {
            b"\r\n"
        } else {
            b"\n"
        };
        if !body.is_empty() && !body.ends_with(b"\n") {
            out.extend_from_slice(eol);
        }
        out.extend_from_slice(key.as_bytes());
        out.push(b'=');
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(eol);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values() {
        let text = b"# port=1\nport = 27000 \r\nname=x\n";
        assert_eq!(get_value(text, "port").as_deref(), Some("27000"));
        assert_eq!(get_value(text, "name").as_deref(), Some("x"));
        assert_eq!(get_value(text, "missing"), None);
        assert_eq!(get_value(b"a=1\na=2\n", "a").as_deref(), Some("2"));
        assert_eq!(get_value(b"\xEF\xBB\xBFport=5\n", "port").as_deref(), Some("5"));
        assert_eq!(get_value(b"port=\n", "port").as_deref(), Some(""));
        // A key that merely starts with the name does not match.
        assert_eq!(get_value(b"port2=9\n", "port"), None);
    }

    #[test]
    fn preserves_everything_else_lf() {
        let text = b"# comment port=1\n\nmax-players=10\nport=27000\nmotd=a=b\n";
        let out = set_value(text, "port", "27001");
        assert_eq!(out, b"# comment port=1\n\nmax-players=10\nport=27001\nmotd=a=b\n");
    }

    #[test]
    fn preserves_crlf_bom_spacing_and_comments() {
        let text = b"\xEF\xBB\xBF; ini comment\r\n[Server]\r\n  Port = 7777  \r\n!bang=1\r\nName=Srv";
        let out = set_value(text, "Port", "7778");
        assert_eq!(
            out,
            b"\xEF\xBB\xBF; ini comment\r\n[Server]\r\n  Port = 7778  \r\n!bang=1\r\nName=Srv"
        );
        // Last line without a terminator keeps having none.
        let out = set_value(text, "Name", "Other");
        assert!(out.ends_with(b"Name=Other"));
    }

    #[test]
    fn appends_missing_key_with_file_line_ending() {
        assert_eq!(set_value(b"a=1\r\nb=2", "port", "1"), b"a=1\r\nb=2\r\nport=1\r\n");
        assert_eq!(set_value(b"a=1\n", "port", "1"), b"a=1\nport=1\n");
        assert_eq!(set_value(b"", "port", "1"), b"port=1\n");
        assert_eq!(set_value(b"\xEF\xBB\xBF", "port", "1"), b"\xEF\xBB\xBFport=1\n");
        // Commented-out definitions are not edited.
        assert_eq!(set_value(b"#port=1\n", "port", "2"), b"#port=1\nport=2\n");
    }

    #[test]
    fn non_utf8_bytes_survive() {
        let text = b"motd=caf\xE9\nport=1\n";
        assert_eq!(set_value(text, "port", "2"), b"motd=caf\xE9\nport=2\n");
    }

    #[test]
    fn rewrites_every_definition() {
        assert_eq!(set_value(b"a=1\na=2\n", "a", "3"), b"a=3\na=3\n");
    }
}

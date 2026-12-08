//! Minimal editor for `key=value` and INI files. Reads values and rewrites
//! only the lines whose value changes; comments, order and unknown keys stay
//! as they were. Missing keys are appended (into their section for INI).

use std::collections::BTreeMap;

/// `(section, key)`; section is `None` for flat files and keys above the
/// first section header.
pub type Key = (Option<String>, String);

fn is_comment(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#') || t.starts_with(';')
}

fn section_of(line: &str) -> Option<String> {
    let t = line.trim();
    (t.starts_with('[') && t.ends_with(']') && t.len() > 2).then(|| t[1..t.len() - 1].trim().to_string())
}

fn split(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    Some((k.trim(), v.trim()))
}

pub fn parse(text: &str) -> BTreeMap<Key, String> {
    let mut out = BTreeMap::new();
    let mut section = None;
    for line in text.lines() {
        if is_comment(line) {
            continue;
        }
        if let Some(s) = section_of(line) {
            section = Some(s);
            continue;
        }
        if let Some((k, v)) = split(line) {
            out.insert((section.clone(), k.to_string()), v.to_string());
        }
    }
    out
}

/// Values may not contain line breaks: they would inject extra keys.
pub fn is_safe_value(v: &str) -> bool {
    !v.contains(['\n', '\r'])
}

pub fn patch(text: &str, values: &BTreeMap<Key, String>) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut pending: BTreeMap<&Key, &String> = values.iter().collect();
    let mut section: Option<String> = None;
    // Index after the last line of each section, to append missing keys there.
    let mut section_end: BTreeMap<Option<String>, usize> = BTreeMap::new();
    section_end.insert(None, 0);
    for (i, line) in lines.iter_mut().enumerate() {
        if let Some(s) = section_of(line) {
            section = Some(s);
            section_end.insert(section.clone(), i + 1);
            continue;
        }
        if !line.trim().is_empty() {
            section_end.insert(section.clone(), i + 1);
        }
        if is_comment(line) {
            continue;
        }
        let Some((k, old)) = split(line) else { continue };
        let key = (section.clone(), k.to_string());
        if let Some(v) = pending.remove(&key)
            && old != v.as_str()
        {
            let raw_key = line.split_once('=').map(|(k, _)| k.to_string()).unwrap_or_default();
            *line = format!("{raw_key}={v}");
        }
    }
    // Append what is still missing, section by section, bottom-up so indexes stay valid.
    let mut by_section: BTreeMap<Option<String>, Vec<(String, String)>> = BTreeMap::new();
    for ((s, k), v) in pending {
        by_section.entry(s.clone()).or_default().push((k.clone(), v.clone()));
    }
    let mut inserts: Vec<(usize, Vec<String>)> = Vec::new();
    for (s, kvs) in by_section {
        let new_lines: Vec<String> = kvs.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
        match section_end.get(&s) {
            Some(&at) if s.is_some() || !section_end.keys().any(Option::is_some) => inserts.push((at, new_lines)),
            // Flat keys in a file that has sections go above the first header.
            Some(_) if s.is_none() => {
                let first = lines.iter().position(|l| section_of(l).is_some()).unwrap_or(lines.len());
                inserts.push((first, new_lines));
            }
            _ => {
                let mut block = vec![String::new(), format!("[{}]", s.unwrap_or_default())];
                block.extend(new_lines);
                inserts.push((usize::MAX, block));
            }
        }
    }
    inserts.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, block) in inserts {
        let at = at.min(lines.len());
        lines.splice(at..at, block);
    }
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: Option<&str>, key: &str) -> Key {
        (s.map(str::to_string), key.to_string())
    }

    #[test]
    fn flat_files_keep_comments_and_change_only_values() {
        let text = "# Terraria\nmaxplayers=8\n#port=1\nport=7777\nmotd=Hi: all\n";
        let parsed = parse(text);
        assert_eq!(parsed[&k(None, "port")], "7777");
        assert_eq!(parsed[&k(None, "motd")], "Hi: all");
        assert!(!parsed.contains_key(&k(None, "#port")));
        let out = patch(
            text,
            &[(k(None, "port"), "7778".into()), (k(None, "password"), "p=w".into())].into(),
        );
        assert_eq!(
            out,
            "# Terraria\nmaxplayers=8\n#port=1\nport=7778\nmotd=Hi: all\npassword=p=w\n"
        );
        assert_eq!(parse(&out)[&k(None, "password")], "p=w");
    }

    #[test]
    fn ini_sections_and_crlf() {
        let text = "[Server]\r\nName=A\r\n\r\n[World]\r\nSize=1\r\n";
        let out = patch(
            text,
            &[
                (k(Some("Server"), "Name"), "B".into()),
                (k(Some("Server"), "Port"), "9".into()),
                (k(Some("Other"), "X"), "1".into()),
            ]
            .into(),
        );
        assert_eq!(
            out,
            "[Server]\r\nName=B\r\nPort=9\r\n\r\n[World]\r\nSize=1\r\n\r\n[Other]\r\nX=1\r\n"
        );
    }

    #[test]
    fn unchanged_values_leave_text_identical() {
        let text = "a = 1\n";
        assert_eq!(patch(text, &[(k(None, "a"), "1".into())].into()), text);
        assert!(!is_safe_value("x\nmaxplayers=255"));
    }
}

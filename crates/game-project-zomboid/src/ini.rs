//! Lossless editor for `<server>.ini`.
//!
//! The server rewrites this file itself, with comments localized into the UI
//! language (UTF-8, CRLF on Windows). We must never reformat it: every line that
//! we do not change is reproduced byte-for-byte, including comments, blank lines,
//! line endings and an optional UTF-8 BOM. Keys are case-sensitive in PZ and the
//! format has no sections.
//!
//! Writes are *planned*: [`IniDocument::plan_set`] returns a [`ChangePlan`] with
//! the new file text and a human-readable diff, which the core shows to the user
//! and then writes atomically. Nothing here touches the disk.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    /// Comment, blank or anything that is not `key=value`. Stored verbatim (without EOL).
    Other(String),
    KeyValue {
        key: String,
        value: String,
    },
}

#[derive(Debug, Clone)]
pub struct IniDocument {
    bom: bool,
    eol: &'static str,
    trailing_eol: bool,
    lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValueChange {
    pub key: String,
    /// `None` = key did not exist and will be appended.
    pub old: Option<String>,
    pub new: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePlan {
    pub changes: Vec<ValueChange>,
    /// Full new file content to be written atomically by the core.
    pub new_content: String,
}

impl ChangePlan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

impl IniDocument {
    pub fn parse(text: &str) -> Self {
        let (bom, body) = match text.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_eol = body.ends_with('\n');
        let mut lines = Vec::new();
        let mut iter: Vec<&str> = body.split('\n').collect();
        if trailing_eol {
            iter.pop();
        }
        for raw in iter {
            let raw = raw.strip_suffix('\r').unwrap_or(raw);
            lines.push(parse_line(raw));
        }
        Self {
            bom,
            eol,
            trailing_eol,
            lines,
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        // PZ reads the last occurrence if a key is duplicated; mirror that.
        self.lines.iter().rev().find_map(|l| match l {
            Line::KeyValue { key: k, value } if k == key => Some(value.as_str()),
            _ => None,
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.lines.iter().filter_map(|l| match l {
            Line::KeyValue { key, .. } => Some(key.as_str()),
            _ => None,
        })
    }

    pub fn entries(&self) -> Vec<(String, String)> {
        self.lines
            .iter()
            .filter_map(|l| match l {
                Line::KeyValue { key, value } => Some((key.clone(), value.clone())),
                _ => None,
            })
            .collect()
    }

    /// Keys that appear more than once (diagnostic: PZ silently uses the last one).
    pub fn duplicate_keys(&self) -> Vec<String> {
        let mut seen = std::collections::HashMap::<&str, usize>::new();
        for k in self.keys() {
            *seen.entry(k).or_default() += 1;
        }
        let mut d: Vec<String> = seen
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(k, _)| k.to_string())
            .collect();
        d.sort();
        d
    }

    /// Plan setting several values at once. Values equal to the current ones are skipped.
    /// New keys are appended at the end (the server will move them on its next rewrite).
    pub fn plan_set(&self, updates: &[(&str, &str)]) -> crate::Result<ChangePlan> {
        let mut doc = self.clone();
        let mut changes = Vec::new();
        for (key, new) in updates {
            validate_key(key)?;
            if new.contains('\n') || new.contains('\r') {
                return Err(crate::Error::InvalidValue {
                    key: key.to_string(),
                    msg: "value must be a single line".into(),
                });
            }
            let old = doc.get(key).map(str::to_string);
            if old.as_deref() == Some(*new) {
                continue;
            }
            doc.set_in_place(key, new);
            changes.push(ValueChange {
                key: key.to_string(),
                old,
                new: new.to_string(),
            });
        }
        Ok(ChangePlan {
            changes,
            new_content: doc.render(),
        })
    }

    fn set_in_place(&mut self, key: &str, new: &str) {
        let mut found = false;
        for l in self.lines.iter_mut().rev() {
            if let Line::KeyValue { key: k, value } = l {
                if k == key {
                    *value = new.to_string();
                    found = true;
                    break;
                }
            }
        }
        if !found {
            self.lines.push(Line::KeyValue {
                key: key.to_string(),
                value: new.to_string(),
            });
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        if self.bom {
            out.push('\u{feff}');
        }
        let n = self.lines.len();
        for (i, l) in self.lines.iter().enumerate() {
            match l {
                Line::Other(s) => out.push_str(s),
                Line::KeyValue { key, value } => {
                    out.push_str(key);
                    out.push('=');
                    out.push_str(value);
                }
            }
            if i + 1 < n || self.trailing_eol {
                out.push_str(self.eol);
            }
        }
        out
    }
}

fn parse_line(raw: &str) -> Line {
    let t = raw.trim_start();
    if t.is_empty() || t.starts_with('#') || t.starts_with(';') {
        return Line::Other(raw.to_string());
    }
    match raw.split_once('=') {
        // PZ ini lines are written as `Key=Value` with no surrounding spaces.
        // Anything with whitespace in the key is not something the game wrote; keep verbatim.
        Some((k, v)) if !k.is_empty() && !k.contains(char::is_whitespace) => Line::KeyValue {
            key: k.to_string(),
            value: v.to_string(),
        },
        _ => Line::Other(raw.to_string()),
    }
}

fn validate_key(key: &str) -> crate::Result<()> {
    if key.is_empty() || key.contains(['=', '\n', '\r', '#']) || key.contains(char::is_whitespace) {
        return Err(crate::Error::InvalidValue {
            key: key.to_string(),
            msg: "invalid ini key".into(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}# Игроки могут ранить и убивать других игроков\r\nPVP=false\r\n\r\n# comment\r\nMods=A;B\r\nPublicName=My PZ Server\r\n";

    #[test]
    fn roundtrip_is_byte_exact() {
        let d = IniDocument::parse(SAMPLE);
        assert_eq!(d.render(), SAMPLE);
        let lf = "a=1\n#x\nb=\n";
        assert_eq!(IniDocument::parse(lf).render(), lf);
        let no_trailing = "a=1\r\nb=2";
        assert_eq!(IniDocument::parse(no_trailing).render(), no_trailing);
    }

    #[test]
    fn get_and_plan() {
        let d = IniDocument::parse(SAMPLE);
        assert_eq!(d.get("PVP"), Some("false"));
        assert_eq!(d.get("Mods"), Some("A;B"));
        assert_eq!(d.get("pvp"), None, "keys are case-sensitive");
        let plan = d
            .plan_set(&[
                ("PVP", "true"),
                ("PublicName", "My PZ Server"),
                ("NewKey", "x=y"),
            ])
            .unwrap();
        assert_eq!(plan.changes.len(), 2);
        assert_eq!(plan.changes[0].old.as_deref(), Some("false"));
        assert_eq!(plan.changes[1].old, None);
        assert!(plan.new_content.contains("\r\nPVP=true\r\n"));
        assert!(plan.new_content.contains("# Игроки могут ранить"));
        assert!(plan.new_content.ends_with("NewKey=x=y\r\n"));
        let again = IniDocument::parse(&plan.new_content);
        assert_eq!(again.get("NewKey"), Some("x=y"));
    }

    #[test]
    fn rejects_bad_input() {
        let d = IniDocument::parse(SAMPLE);
        assert!(d.plan_set(&[("PVP", "a\nb")]).is_err());
        assert!(d.plan_set(&[("Bad Key", "1")]).is_err());
    }

    #[test]
    fn duplicates_use_last() {
        let d = IniDocument::parse("A=1\nA=2\n");
        assert_eq!(d.get("A"), Some("2"));
        assert_eq!(d.duplicate_keys(), vec!["A".to_string()]);
        let p = d.plan_set(&[("A", "3")]).unwrap();
        assert_eq!(p.new_content, "A=1\nA=3\n");
    }
}

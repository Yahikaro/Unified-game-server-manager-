//! Lossless editor for `<server>_SandboxVars.lua` (world/gameplay settings).
//!
//! The file is a single Lua table literal written by the game:
//! ```lua
//! SandboxVars = {
//!     VERSION = 6,
//!     -- comment (localized)
//!     Zombies = 4,
//!     ZombieLore = {
//!         Speed = 2,
//!     },
//! }
//! ```
//! Mods add their own nested tables (e.g. `BlackDivisionGear = { ... }`). We support exactly the
//! shape the game writes (one `key = value,` per line, nested `Name = {` / `},`), keep every other
//! line verbatim, and refuse to edit anything we cannot parse rather than guessing.
//! Values are addressed by dotted path: `Zombies`, `ZombieLore.Speed`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LuaValue {
    Bool(bool),
    Number(f64),
    Str(String),
}

impl LuaValue {
    fn parse(raw: &str) -> Option<Self> {
        let r = raw.trim();
        match r {
            "true" => return Some(LuaValue::Bool(true)),
            "false" => return Some(LuaValue::Bool(false)),
            _ => {}
        }
        if let Some(s) = r.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return Some(LuaValue::Str(s.replace("\\\"", "\"").replace("\\\\", "\\")));
        }
        r.parse::<f64>().ok().map(LuaValue::Number)
    }

    fn render(&self) -> String {
        match self {
            LuaValue::Bool(b) => b.to_string(),
            LuaValue::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            LuaValue::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
        }
    }
}

#[derive(Debug, Clone)]
struct Entry {
    line: usize,
    path: String,
    value: LuaValue,
    /// Byte range of the value inside the line.
    span: (usize, usize),
}

#[derive(Debug, Clone)]
pub struct SandboxDocument {
    text_lines: Vec<String>,
    eol: &'static str,
    trailing_eol: bool,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SandboxChange {
    pub path: String,
    pub old: LuaValue,
    pub new: LuaValue,
}

/// Split `key = value,` respecting quoted strings; returns (key, value_start, value_end).
fn split_assignment(line: &str) -> Option<(&str, usize, usize)> {
    let eq = line.find('=')?;
    let key = line[..eq].trim();
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let after = &line[eq + 1..];
    let lead = after.len() - after.trim_start().len();
    let vstart = eq + 1 + lead;
    let rest = &line[vstart..];
    let vlen = if rest.starts_with('"') {
        let mut esc = false;
        let mut end = None;
        for (i, c) in rest.char_indices().skip(1) {
            if esc {
                esc = false;
                continue;
            }
            match c {
                '\\' => esc = true,
                '"' => {
                    end = Some(i + 1);
                    break;
                }
                _ => {}
            }
        }
        end?
    } else {
        // bare value: up to ',' or a trailing `--` comment, whitespace trimmed
        let end = rest.find(',').unwrap_or(rest.len());
        let end = rest[..end].find(" --").unwrap_or(end);
        rest[..end].trim_end().len()
    };
    Some((key, vstart, vstart + vlen))
}

impl SandboxDocument {
    pub fn parse(text: &str) -> crate::Result<Self> {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let trailing_eol = text.ends_with('\n');
        let mut text_lines: Vec<String> = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect();
        if trailing_eol {
            text_lines.pop();
        }
        let mut stack: Vec<String> = Vec::new();
        let mut entries = Vec::new();
        let mut opened_root = false;
        for (i, raw) in text_lines.iter().enumerate() {
            let code = raw.trim();
            if code.is_empty() || code.starts_with("--") {
                continue;
            }
            if code.starts_with('}') {
                if stack.pop().is_none() && !opened_root {
                    return Err(crate::Error::parse(
                        "SandboxVars.lua",
                        format!("unbalanced '}}' at line {}", i + 1),
                    ));
                }
                continue;
            }
            if code.ends_with('{') {
                let name = code
                    .trim_end_matches('{')
                    .trim()
                    .trim_end_matches('=')
                    .trim();
                if !opened_root {
                    if name != "SandboxVars" {
                        return Err(crate::Error::parse(
                            "SandboxVars.lua",
                            "expected `SandboxVars = {`",
                        ));
                    }
                    opened_root = true;
                    stack.push(String::new());
                } else {
                    stack.push(name.to_string());
                }
                continue;
            }
            let Some((key, s, e)) = split_assignment(raw) else {
                return Err(crate::Error::parse(
                    "SandboxVars.lua",
                    format!("unsupported syntax at line {}", i + 1),
                ));
            };
            let Some(value) = LuaValue::parse(&raw[s..e]) else {
                return Err(crate::Error::parse(
                    "SandboxVars.lua",
                    format!("unsupported value at line {}", i + 1),
                ));
            };
            let mut path: Vec<&str> = stack
                .iter()
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            path.push(key);
            entries.push(Entry {
                line: i,
                path: path.join("."),
                value,
                span: (s, e),
            });
        }
        if !opened_root {
            return Err(crate::Error::parse(
                "SandboxVars.lua",
                "no SandboxVars table",
            ));
        }
        Ok(Self {
            text_lines,
            eol,
            trailing_eol,
            entries,
        })
    }

    pub fn get(&self, path: &str) -> Option<&LuaValue> {
        self.entries
            .iter()
            .find(|e| e.path == path)
            .map(|e| &e.value)
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.path.as_str())
    }

    /// Plan changes; only existing keys can be changed (the game owns the schema, mods add theirs).
    /// Type must match the existing value's type.
    pub fn plan_set(
        &self,
        updates: &[(&str, LuaValue)],
    ) -> crate::Result<(Vec<SandboxChange>, String)> {
        let mut lines = self.text_lines.clone();
        let mut changes = Vec::new();
        for (path, new) in updates {
            let e = self
                .entries
                .iter()
                .find(|e| e.path == *path)
                .ok_or_else(|| crate::Error::NotFound(format!("sandbox option {path}")))?;
            if std::mem::discriminant(&e.value) != std::mem::discriminant(new) {
                return Err(crate::Error::InvalidValue {
                    key: path.to_string(),
                    msg: "type mismatch".into(),
                });
            }
            if &e.value == new {
                continue;
            }
            let line = &lines[e.line];
            let rendered = new.render();
            // Spans refer to the original line; each entry is on its own line, so they stay valid.
            lines[e.line] = format!("{}{}{}", &line[..e.span.0], rendered, &line[e.span.1..]);
            changes.push(SandboxChange {
                path: path.to_string(),
                old: e.value.clone(),
                new: new.clone(),
            });
        }
        let mut out = lines.join(self.eol);
        if self.trailing_eol {
            out.push_str(self.eol);
        }
        Ok((changes, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: &str = "SandboxVars = {\r\n    VERSION = 6,\r\n    -- Количество зомби. 1 = Безумно много\r\n    Zombies = 4,\r\n    StartTime = 2.5,\r\n    Name = \"a \\\"b\\\"\",\r\n    Neg = -1,\r\n    ZombieVoronoiNoise = true,\r\n    ZombieLore = {\r\n        -- speed\r\n        Speed = 2,\r\n    },\r\n    Mod = {\r\n        X = false,\r\n    },\r\n}\r\n";

    #[test]
    fn parse_and_get() {
        let d = SandboxDocument::parse(S).unwrap();
        assert_eq!(d.get("Zombies"), Some(&LuaValue::Number(4.0)));
        assert_eq!(d.get("ZombieLore.Speed"), Some(&LuaValue::Number(2.0)));
        assert_eq!(d.get("Mod.X"), Some(&LuaValue::Bool(false)));
        assert_eq!(d.get("Name"), Some(&LuaValue::Str("a \"b\"".into())));
        assert_eq!(d.get("Neg"), Some(&LuaValue::Number(-1.0)));
        assert_eq!(d.get("StartTime"), Some(&LuaValue::Number(2.5)));
    }

    #[test]
    fn edit_keeps_everything_else() {
        let d = SandboxDocument::parse(S).unwrap();
        let (ch, out) = d
            .plan_set(&[
                ("ZombieLore.Speed", LuaValue::Number(1.0)),
                ("Zombies", LuaValue::Number(4.0)),
                ("Neg", LuaValue::Number(-3.0)),
            ])
            .unwrap();
        assert_eq!(ch.len(), 2);
        assert_eq!(
            out,
            S.replace("Speed = 2,", "Speed = 1,")
                .replace("Neg = -1,", "Neg = -3,")
        );
        assert!(d.plan_set(&[("Zombies", LuaValue::Bool(true))]).is_err());
        assert!(d.plan_set(&[("Nope", LuaValue::Bool(true))]).is_err());
    }

    #[test]
    fn rejects_unknown_syntax() {
        assert!(SandboxDocument::parse("x = 1").is_err());
        assert!(SandboxDocument::parse("SandboxVars = {\n  a = f(1),\n}\n").is_err());
    }
}

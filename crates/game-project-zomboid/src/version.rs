//! Game version detection.
//!
//! The server writes `<cachedir>/version.txt` (e.g. `42.22.2 3d39148846 agents=2`)
//! and the first log lines contain `version=42.22.2 3d39148846 ...`.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PzVersion {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl PzVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parse `42`, `42.13`, `42.22.2`, also tolerates a trailing revision (`42.22.2 3d39148846`).
    pub fn parse(s: &str) -> Option<Self> {
        let token = s.split_whitespace().next()?;
        let mut parts = token.split('.');
        let major = parts.next()?.trim().parse().ok()?;
        let minor = match parts.next() {
            Some(p) => p.trim().parse().ok()?,
            None => 0,
        };
        let patch = match parts.next() {
            Some(p) => p.trim().parse().ok()?,
            None => 0,
        };
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// Parse the content of `version.txt` or a `version=...` log line.
    pub fn from_version_file(content: &str) -> Option<Self> {
        let line = content.lines().find(|l| !l.trim().is_empty())?;
        let line = line.trim();
        let line = line.strip_prefix("version=").unwrap_or(line);
        Self::parse(line)
    }

    pub fn is_b41(&self) -> bool {
        self.major == 41
    }
    pub fn is_b42_or_later(&self) -> bool {
        self.major >= 42
    }
}

impl PartialOrd for PzVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for PzVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

impl fmt::Display for PzVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// How `Mods=` entries are written in `<server>.ini`.
///
/// Early Build 42 multiplayer builds (42.0 – 42.18) required each Mod ID to be
/// prefixed with a backslash (`Mods=\ModA;\ModB`). Build 41 and current Build 42
/// (verified on 42.22.2) use plain IDs. The game strips the backslash when reading
/// in all versions we know of, so *reading* always accepts both forms; *writing*
/// follows [`ModListStyle::for_version`] or keeps whatever the file already uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModListStyle {
    Plain,
    Backslash,
}

impl ModListStyle {
    /// Boundary is conservative: 42.19 is the first build where community hosting
    /// guides document plain IDs; 42.22.2 verified on a real install.
    pub fn for_version(v: PzVersion) -> Self {
        if v.major == 42 && v.minor < 19 {
            ModListStyle::Backslash
        } else {
            ModListStyle::Plain
        }
    }

    /// Detect from an existing `Mods=` value. `None` if the list is empty.
    pub fn detect(raw: &str) -> Option<Self> {
        let first = raw.split(';').map(str::trim).find(|s| !s.is_empty())?;
        Some(if first.starts_with('\\') {
            ModListStyle::Backslash
        } else {
            ModListStyle::Plain
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_file() {
        let v = PzVersion::from_version_file("42.22.2 3d39148846 agents=2\r\n").unwrap();
        assert_eq!(v, PzVersion::new(42, 22, 2));
        assert!(v.is_b42_or_later());
        assert_eq!(
            PzVersion::parse("41.78.16").unwrap(),
            PzVersion::new(41, 78, 16)
        );
        assert_eq!(PzVersion::parse("42").unwrap(), PzVersion::new(42, 0, 0));
        assert_eq!(
            PzVersion::from_version_file("version=42.13.1 abc"),
            Some(PzVersion::new(42, 13, 1))
        );
        assert!(PzVersion::parse("abc").is_none());
    }

    #[test]
    fn style_per_version() {
        assert_eq!(
            ModListStyle::for_version(PzVersion::new(41, 78, 16)),
            ModListStyle::Plain
        );
        assert_eq!(
            ModListStyle::for_version(PzVersion::new(42, 13, 1)),
            ModListStyle::Backslash
        );
        assert_eq!(
            ModListStyle::for_version(PzVersion::new(42, 22, 2)),
            ModListStyle::Plain
        );
        assert_eq!(
            ModListStyle::detect("\\A;\\B"),
            Some(ModListStyle::Backslash)
        );
        assert_eq!(ModListStyle::detect("A;B"), Some(ModListStyle::Plain));
        assert_eq!(ModListStyle::detect(""), None);
    }
}

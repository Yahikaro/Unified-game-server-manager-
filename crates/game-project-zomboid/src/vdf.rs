//! Minimal parser for Valve KeyValues text (`.acf`, `app_info_print` output).
//!
//! Used to read `appworkshop_108600.acf` (installed Workshop items with their
//! `timeupdated`) and `appmanifest_380870.acf` (installed build id / branch).

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Obj(BTreeMap<String, Vdf>),
}

impl Vdf {
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(m) => m.get(key).or_else(|| {
                m.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, v)| v)
            }),
            Vdf::Str(_) => None,
        }
    }
    pub fn path(&self, keys: &[&str]) -> Option<&Vdf> {
        keys.iter().try_fold(self, |v, k| v.get(k))
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }
    pub fn as_obj(&self) -> Option<&BTreeMap<String, Vdf>> {
        match self {
            Vdf::Obj(m) => Some(m),
            Vdf::Str(_) => None,
        }
    }
}

/// Parse a document: a sequence of `"key" value` pairs at top level, returned as one object.
pub fn parse(text: &str) -> crate::Result<Vdf> {
    let tokens = tokenize(text)?;
    let mut pos = 0;
    let obj = parse_obj(&tokens, &mut pos, true)?;
    Ok(obj)
}

#[derive(Debug, PartialEq)]
enum Tok {
    S(String),
    Open,
    Close,
}

fn tokenize(text: &str) -> crate::Result<Vec<Tok>> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '/' => {
                chars.next();
                if chars.peek() == Some(&'/') {
                    for c in chars.by_ref() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
            }
            '{' => {
                chars.next();
                out.push(Tok::Open);
            }
            '}' => {
                chars.next();
                out.push(Tok::Close);
            }
            '"' => {
                chars.next();
                let mut s = String::new();
                loop {
                    match chars.next() {
                        Some('\\') => match chars.next() {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some(o) => s.push(o),
                            None => return Err(crate::Error::parse("vdf", "unterminated escape")),
                        },
                        Some('"') => break,
                        Some(o) => s.push(o),
                        None => return Err(crate::Error::parse("vdf", "unterminated string")),
                    }
                }
                out.push(Tok::S(s));
            }
            _ => {
                let mut s = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || c == '{' || c == '}' || c == '"' {
                        break;
                    }
                    s.push(c);
                    chars.next();
                }
                out.push(Tok::S(s));
            }
        }
    }
    Ok(out)
}

fn parse_obj(t: &[Tok], pos: &mut usize, top: bool) -> crate::Result<Vdf> {
    let mut m = BTreeMap::new();
    loop {
        match t.get(*pos) {
            None if top => return Ok(Vdf::Obj(m)),
            None => return Err(crate::Error::parse("vdf", "unexpected end of input")),
            Some(Tok::Close) if !top => {
                *pos += 1;
                return Ok(Vdf::Obj(m));
            }
            Some(Tok::S(k)) => {
                *pos += 1;
                let v = match t.get(*pos) {
                    Some(Tok::S(v)) => {
                        *pos += 1;
                        Vdf::Str(v.clone())
                    }
                    Some(Tok::Open) => {
                        *pos += 1;
                        parse_obj(t, pos, false)?
                    }
                    _ => {
                        return Err(crate::Error::parse(
                            "vdf",
                            format!("missing value for key {k}"),
                        ))
                    }
                };
                m.insert(k.clone(), v);
            }
            Some(other) => {
                return Err(crate::Error::parse(
                    "vdf",
                    format!("unexpected token {other:?}"),
                ))
            }
        }
    }
}

/// One installed Workshop item from `appworkshop_108600.acf`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AcfWorkshopItem {
    pub id: u64,
    pub size: u64,
    /// Unix time of the version on disk. Compare with Steam's `time_updated` to detect updates.
    pub time_updated: u64,
    pub manifest: String,
}

pub fn workshop_items_from_acf(text: &str) -> crate::Result<Vec<AcfWorkshopItem>> {
    let doc = parse(text)?;
    let Some(items) = doc
        .path(&["AppWorkshop", "WorkshopItemsInstalled"])
        .and_then(Vdf::as_obj)
    else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (k, v) in items {
        let Ok(id) = k.parse::<u64>() else { continue };
        let num = |key: &str| {
            v.get(key)
                .and_then(Vdf::as_str)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0)
        };
        out.push(AcfWorkshopItem {
            id,
            size: num("size"),
            time_updated: num("timeupdated"),
            manifest: v
                .get("manifest")
                .and_then(Vdf::as_str)
                .unwrap_or_default()
                .to_string(),
        });
    }
    Ok(out)
}

/// Installed build and branch from `appmanifest_380870.acf`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppManifestInfo {
    pub build_id: Option<String>,
    /// `None` = default (`public`) branch.
    pub beta_key: Option<String>,
    /// SteamCMD `StateFlags`; 4 = fully installed.
    pub state_flags: Option<u32>,
}

pub fn app_manifest_info(text: &str) -> crate::Result<AppManifestInfo> {
    let doc = parse(text)?;
    let st = doc.get("AppState");
    let s = |path: &[&str]| {
        st.and_then(|v| v.path(path))
            .and_then(Vdf::as_str)
            .map(str::to_string)
    };
    Ok(AppManifestInfo {
        build_id: s(&["buildid"]),
        beta_key: s(&["UserConfig", "BetaKey"])
            .or_else(|| s(&["MountedConfig", "BetaKey"]))
            .filter(|b| !b.is_empty()),
        state_flags: s(&["StateFlags"]).and_then(|v| v.parse().ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACF: &str = r#""AppWorkshop"
{
	"appid"		"108600"
	"SizeOnDisk"		"13319738939"
	"WorkshopItemsInstalled"
	{
		"2142622992"
		{
			"size"		"57680"
			"timeupdated"		"1785664447"
			"manifest"		"2813289696658968053"
		}
		"2335368829"
		{
			"size"		"877800015"
			"timeupdated"		"1793409459"
			"manifest"		"9144689313007547017"
		}
	}
	"WorkshopItemDetails" { }
}
"#;

    #[test]
    fn parses_workshop_acf() {
        let items = workshop_items_from_acf(ACF).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, 2142622992);
        assert_eq!(items[1].time_updated, 1793409459);
        assert_eq!(items[1].size, 877800015);
    }

    #[test]
    fn parses_app_manifest() {
        let t = r#""AppState" { "appid" "380870" "StateFlags" "4" "buildid" "20800000"
            "UserConfig" { "BetaKey" "legacy41" } }"#;
        let i = app_manifest_info(t).unwrap();
        assert_eq!(i.build_id.as_deref(), Some("20800000"));
        assert_eq!(i.beta_key.as_deref(), Some("legacy41"));
        assert_eq!(i.state_flags, Some(4));
    }

    #[test]
    fn errors() {
        assert!(parse("\"a\" { \"b\" ").is_err());
        assert!(parse("\"a\"").is_err());
    }
}

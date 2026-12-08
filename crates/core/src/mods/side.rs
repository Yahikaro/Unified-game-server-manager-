//! Honest server/client/both classification of mods.
//!
//! Only explicit evidence counts. A mod is never assumed to be server-side
//! just because it is listed in a public repository: when the evidence is
//! missing or inconclusive the answer is [`Side::Unknown`].

use crate::mods::model::{ClientDelivery, EnvSupport, InstalledMod, ModIssue, Side, SideEvidence, WarningLevel};

/// Classify a mod from the evidence an adapter collected.
///
/// Precedence:
///
/// 1. `user_override` wins over everything (the game rule below does not touch it).
/// 2. `server_only_platform` (Paper/Hangar plugin…) → [`Side::Server`].
/// 3. Declared server support `Unsupported` → [`Side::Client`] (the mod cannot
///    run on a dedicated server at all, whatever the client says).
/// 4. Declared `(client, server)` support, with Modrinth semantics
///    (`required` = must be present, `optional` = works with or without it,
///    `unsupported` = does not work there):
///
///    | client \ server | required | optional | unsupported | unknown / none |
///    |-----------------|----------|----------|-------------|----------------|
///    | required        | Both     | Both     | Client      | Unknown        |
///    | optional        | Server   | Server   | Client      | Unknown        |
///    | unsupported     | Server   | Server   | Client      | Unknown        |
///    | unknown / none  | Unknown  | Unknown  | Client      | Unknown        |
///
///    * `(optional, required)` → Server: the server needs it, vanilla clients
///      can still join; players may add it for extras but are not required to.
///    * `(required, optional)` → Both: the server can run without it, but once
///      installed there every player needs it too, so on a server it is Both.
///    * `(optional, optional)` → Server: by the source's own declaration it
///      works on the server alone and vanilla clients can join, which is what
///      matters for a server manager. Players may install it, nobody must.
///    * Any pair with an unknown/missing side that is not decided by
///      `server = unsupported` stays Unknown: absence of evidence is not evidence.
/// 5. `game_requires_client_copy` (Project Zomboid: every enabled mod must be
///    on clients) turns Server into Both and Unknown into Both (the game rule
///    alone is decisive); Client stays Client.
pub fn classify(e: &SideEvidence) -> Side {
    if let Some(side) = e.user_override {
        return side;
    }
    let base = if e.server_only_platform {
        Side::Server
    } else {
        from_env(e.client, e.server)
    };
    if e.game_requires_client_copy {
        match base {
            Side::Server | Side::Unknown | Side::Both => Side::Both,
            Side::Client => Side::Client,
        }
    } else {
        base
    }
}

fn from_env(client: Option<EnvSupport>, server: Option<EnvSupport>) -> Side {
    use EnvSupport::*;
    match (client, server) {
        (_, Some(Unsupported)) => Side::Client,
        (Some(Required), Some(Required | Optional)) => Side::Both,
        (Some(Optional | Unsupported), Some(Required | Optional)) => Side::Server,
        _ => Side::Unknown,
    }
}

/// How a mod of the given side reaches players.
///
/// `game_auto_delivers` = the game hands mods out on join (PZ Workshop items).
pub fn client_delivery(side: Side, game_auto_delivers: bool) -> ClientDelivery {
    match side {
        Side::Server => ClientDelivery::NotNeeded,
        Side::Client | Side::Both if game_auto_delivers => ClientDelivery::Automatic,
        Side::Client | Side::Both => ClientDelivery::Manual,
        Side::Unknown => ClientDelivery::Unknown,
    }
}

/// Side-related notes about one mod. Disabled mods produce none.
///
/// * Client-only mod enabled on the server → Warning `client_only_on_server`.
/// * Both + manual delivery → Info `players_must_install`.
/// * Unknown side → Info `side_unknown`.
///
/// Param `mod` = display name.
pub fn side_issues(m: &InstalledMod) -> Vec<ModIssue> {
    if !m.enabled {
        return Vec::new();
    }
    let issue = match m.side {
        Side::Client => Some(ModIssue::new(WarningLevel::Warning, "client_only_on_server")),
        Side::Both if m.client_delivery == ClientDelivery::Manual => {
            Some(ModIssue::new(WarningLevel::Info, "players_must_install"))
        }
        Side::Unknown => Some(ModIssue::new(WarningLevel::Info, "side_unknown")),
        Side::Both | Side::Server => None,
    };
    issue.map(|i| i.with("mod", m.display_name.clone())).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::model::{ModRef, ModSourceId, Origin};
    use EnvSupport::*;

    fn ev(client: Option<EnvSupport>, server: Option<EnvSupport>) -> SideEvidence {
        SideEvidence {
            client,
            server,
            ..Default::default()
        }
    }

    const ALL: [Option<EnvSupport>; 5] = [
        Some(Required),
        Some(Optional),
        Some(Unsupported),
        Some(EnvSupport::Unknown),
        None,
    ];

    #[test]
    fn decision_table() {
        let cases = [
            (Some(Required), Some(Required), Side::Both),
            (Some(Required), Some(Optional), Side::Both),
            (Some(Optional), Some(Required), Side::Server),
            (Some(Optional), Some(Optional), Side::Server),
            (Some(Unsupported), Some(Required), Side::Server),
            (Some(Unsupported), Some(Optional), Side::Server),
            (Some(Required), Some(Unsupported), Side::Client),
            (Some(Optional), Some(Unsupported), Side::Client),
            (Some(Unsupported), Some(Unsupported), Side::Client),
            (None, Some(Unsupported), Side::Client),
            (Some(EnvSupport::Unknown), Some(Unsupported), Side::Client),
            (Some(EnvSupport::Unknown), Some(Required), Side::Unknown),
            (None, Some(Required), Side::Unknown),
            (None, Some(Optional), Side::Unknown),
            (Some(Required), None, Side::Unknown),
            (Some(Unsupported), None, Side::Unknown),
            (Some(Required), Some(EnvSupport::Unknown), Side::Unknown),
            (Some(Unsupported), Some(EnvSupport::Unknown), Side::Unknown),
            (None, None, Side::Unknown),
        ];
        for (c, s, want) in cases {
            assert_eq!(classify(&ev(c, s)), want, "client={c:?} server={s:?}");
        }
    }

    #[test]
    fn no_evidence_is_unknown_never_server() {
        assert_eq!(classify(&SideEvidence::default()), Side::Unknown);
    }

    #[test]
    fn user_override_wins_over_everything() {
        for c in ALL {
            for s in ALL {
                for side in [Side::Server, Side::Client, Side::Both, Side::Unknown] {
                    let e = SideEvidence {
                        client: c,
                        server: s,
                        server_only_platform: true,
                        game_requires_client_copy: true,
                        user_override: Some(side),
                    };
                    assert_eq!(classify(&e), side);
                }
            }
        }
    }

    #[test]
    fn server_only_platform_is_server() {
        let e = SideEvidence {
            server_only_platform: true,
            ..ev(Some(Required), Some(Unsupported))
        };
        assert_eq!(classify(&e), Side::Server);
        let e = SideEvidence {
            server_only_platform: true,
            ..Default::default()
        };
        assert_eq!(classify(&e), Side::Server);
    }

    #[test]
    fn game_requires_client_copy() {
        let pz = |c, s| SideEvidence {
            game_requires_client_copy: true,
            ..ev(c, s)
        };
        assert_eq!(classify(&pz(None, None)), Side::Both);
        assert_eq!(classify(&pz(Some(Optional), Some(Required))), Side::Both);
        assert_eq!(classify(&pz(Some(Required), Some(Required))), Side::Both);
        assert_eq!(classify(&pz(Some(Required), Some(Unsupported))), Side::Client);
        let e = SideEvidence {
            server_only_platform: true,
            ..pz(None, None)
        };
        assert_eq!(classify(&e), Side::Both);
    }

    #[test]
    fn delivery() {
        assert_eq!(client_delivery(Side::Server, true), ClientDelivery::NotNeeded);
        assert_eq!(client_delivery(Side::Server, false), ClientDelivery::NotNeeded);
        assert_eq!(client_delivery(Side::Client, true), ClientDelivery::Automatic);
        assert_eq!(client_delivery(Side::Both, true), ClientDelivery::Automatic);
        assert_eq!(client_delivery(Side::Client, false), ClientDelivery::Manual);
        assert_eq!(client_delivery(Side::Both, false), ClientDelivery::Manual);
        assert_eq!(client_delivery(Side::Unknown, true), ClientDelivery::Unknown);
        assert_eq!(client_delivery(Side::Unknown, false), ClientDelivery::Unknown);
    }

    fn installed(side: Side, delivery: ClientDelivery, enabled: bool) -> InstalledMod {
        InstalledMod {
            r#ref: ModRef {
                source: ModSourceId::new("modrinth"),
                project: "p".into(),
                version: None,
            },
            display_name: "Mod P".into(),
            version_label: None,
            files: vec![],
            side,
            client_delivery: delivery,
            enabled,
            deps: vec![],
            origin: Origin::Ugsm,
            load_after: vec![],
            load_before: vec![],
        }
    }

    fn codes(m: &InstalledMod) -> Vec<(WarningLevel, String)> {
        side_issues(m).into_iter().map(|i| (i.level, i.code)).collect()
    }

    #[test]
    fn issues() {
        let m = installed(Side::Client, ClientDelivery::Manual, true);
        let is = side_issues(&m);
        assert_eq!(is.len(), 1);
        assert_eq!(is[0].level, WarningLevel::Warning);
        assert_eq!(is[0].code, "client_only_on_server");
        assert_eq!(is[0].params.get("mod").map(String::as_str), Some("Mod P"));

        assert_eq!(
            codes(&installed(Side::Both, ClientDelivery::Manual, true)),
            vec![(WarningLevel::Info, "players_must_install".to_string())]
        );
        assert!(codes(&installed(Side::Both, ClientDelivery::Automatic, true)).is_empty());
        assert!(codes(&installed(Side::Server, ClientDelivery::NotNeeded, true)).is_empty());
        assert_eq!(
            codes(&installed(Side::Unknown, ClientDelivery::Unknown, true)),
            vec![(WarningLevel::Info, "side_unknown".to_string())]
        );
    }

    #[test]
    fn disabled_mods_have_no_side_issues() {
        for side in [Side::Client, Side::Both, Side::Unknown] {
            assert!(side_issues(&installed(side, ClientDelivery::Manual, false)).is_empty());
        }
    }
}

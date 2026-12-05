//! Version sources: Mojang (vanilla, Java version), PaperMC Fill v3, Fabric meta.

use crate::adapter::versions::GameVersion;
use crate::net::{Fetcher, NetError, get_json};
use serde::Deserialize;
use std::collections::BTreeMap;

pub const MOJANG_MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const PAPER_PROJECT: &str = "https://fill.papermc.io/v3/projects/paper";
pub const FABRIC_META: &str = "https://meta.fabricmc.net/v2";

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub latest: Latest,
    pub versions: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
pub struct Latest {
    pub release: String,
}

#[derive(Debug, Deserialize)]
pub struct ManifestEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct VersionJson {
    pub downloads: Downloads,
    #[serde(rename = "javaVersion")]
    pub java_version: Option<JavaVersion>,
}

#[derive(Debug, Deserialize)]
pub struct Downloads {
    pub server: Option<Artifact>,
}

#[derive(Debug, Deserialize)]
pub struct Artifact {
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
pub struct JavaVersion {
    #[serde(rename = "majorVersion")]
    pub major_version: u32,
}

/// What a vanilla version needs: server jar and Java major.
pub struct VanillaRelease {
    pub server: Artifact,
    pub java_major: u32,
}

pub async fn vanilla_versions(f: &dyn Fetcher) -> Result<Vec<GameVersion>, NetError> {
    let m: Manifest = get_json(f, MOJANG_MANIFEST).await?;
    // Only versions with a dedicated server download: releases and snapshots.
    Ok(m.versions
        .into_iter()
        .filter(|v| v.kind == "release" || v.kind == "snapshot")
        .map(|v| GameVersion {
            stable: v.kind == "release",
            id: v.id,
        })
        .collect())
}

pub async fn vanilla_release(f: &dyn Fetcher, version: &str) -> Result<VanillaRelease, NetError> {
    let m: Manifest = get_json(f, MOJANG_MANIFEST).await?;
    let entry = m
        .versions
        .into_iter()
        .find(|v| v.id == version)
        .ok_or_else(|| NetError::Decode {
            url: MOJANG_MANIFEST.into(),
            message: format!("version {version} not found"),
        })?;
    let v: VersionJson = get_json(f, &entry.url).await?;
    let server = v.downloads.server.ok_or_else(|| NetError::Decode {
        url: entry.url.clone(),
        message: "no server download".into(),
    })?;
    // Versions before the field existed run on Java 8.
    Ok(VanillaRelease {
        server,
        java_major: v.java_version.map_or(8, |j| j.major_version),
    })
}

#[derive(Debug, Deserialize)]
struct PaperProject {
    versions: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct PaperBuild {
    pub id: u64,
    pub channel: String,
    pub downloads: BTreeMap<String, PaperDownload>,
}

#[derive(Debug, Deserialize)]
pub struct PaperDownload {
    pub name: String,
    pub url: String,
    pub checksums: PaperChecksums,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
pub struct PaperChecksums {
    pub sha256: String,
}

/// Compare dotted versions numerically ("1.21.10" > "1.21.9"); pre-release
/// suffixes sort before the release.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> (Vec<u64>, bool) {
        let (core, pre) = match s.split_once(['-', '_']) {
            Some((c, _)) => (c, true),
            None => (s, false),
        };
        (core.split('.').map(|p| p.parse().unwrap_or(0)).collect(), pre)
    };
    let (pa, prea) = parts(a);
    let (pb, preb) = parts(b);
    pa.cmp(&pb).then(preb.cmp(&prea))
}

fn is_stable_id(v: &str) -> bool {
    !v.contains('-') && !v.contains("pre") && !v.contains("rc")
}

pub async fn paper_versions(f: &dyn Fetcher) -> Result<Vec<GameVersion>, NetError> {
    let p: PaperProject = get_json(f, PAPER_PROJECT).await?;
    let mut v: Vec<String> = p.versions.into_values().flatten().collect();
    v.sort_by(|a, b| version_cmp(b, a));
    Ok(v.into_iter()
        .map(|id| GameVersion {
            stable: is_stable_id(&id),
            id,
        })
        .collect())
}

/// Latest stable Paper build for a Minecraft version.
pub async fn paper_build(f: &dyn Fetcher, version: &str) -> Result<PaperDownload, NetError> {
    let url = format!("{PAPER_PROJECT}/versions/{version}/builds");
    let builds: Vec<PaperBuild> = get_json(f, &url).await?;
    builds
        .into_iter()
        .filter(|b| b.channel.eq_ignore_ascii_case("STABLE"))
        .max_by_key(|b| b.id)
        .and_then(|mut b| b.downloads.remove("server:default"))
        .ok_or(NetError::Decode {
            url,
            message: format!("no stable Paper build for {version}"),
        })
}

#[derive(Debug, Deserialize)]
struct FabricGame {
    version: String,
    stable: bool,
}

#[derive(Debug, Deserialize)]
struct FabricLoaderEntry {
    loader: FabricVersion,
}

#[derive(Debug, Deserialize)]
struct FabricVersion {
    version: String,
    stable: bool,
}

pub async fn fabric_versions(f: &dyn Fetcher) -> Result<Vec<GameVersion>, NetError> {
    let g: Vec<FabricGame> = get_json(f, &format!("{FABRIC_META}/versions/game")).await?;
    Ok(g.into_iter()
        .map(|v| GameVersion {
            id: v.version,
            stable: v.stable,
        })
        .collect())
}

/// Fabric server launcher jar URL for a game version (latest stable loader
/// and installer). Fabric meta publishes no checksum for this jar.
pub async fn fabric_server_jar(f: &dyn Fetcher, version: &str) -> Result<(String, String), NetError> {
    let loaders: Vec<FabricLoaderEntry> = get_json(f, &format!("{FABRIC_META}/versions/loader/{version}")).await?;
    let loader = loaders
        .into_iter()
        .map(|l| l.loader)
        .find(|l| l.stable)
        .ok_or_else(|| NetError::Decode {
            url: FABRIC_META.into(),
            message: format!("no stable Fabric loader for {version}"),
        })?;
    let installers: Vec<FabricVersion> = get_json(f, &format!("{FABRIC_META}/versions/installer")).await?;
    let installer = installers.into_iter().find(|i| i.stable).ok_or_else(|| NetError::Decode {
        url: FABRIC_META.into(),
        message: "no stable Fabric installer".into(),
    })?;
    let url = format!(
        "{FABRIC_META}/versions/loader/{version}/{}/{}/server/jar",
        loader.version, installer.version
    );
    Ok((url, loader.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn version_ordering() {
        assert_eq!(version_cmp("1.21.10", "1.21.9"), Ordering::Greater);
        assert_eq!(version_cmp("1.21", "1.21.1"), Ordering::Less);
        assert_eq!(version_cmp("1.21.4-rc1", "1.21.4"), Ordering::Less);
        assert_eq!(version_cmp("26.1", "1.21.11"), Ordering::Greater);
    }
}

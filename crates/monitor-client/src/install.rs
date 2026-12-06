//! Install or update the module from a release:
//! download → verify SHA-256 and minisign signature → stop the running
//! module → extract into `<version>.tmp/` and rename to `<version>/` →
//! handshake with the new exe → switch `current.txt` → delete old versions.

use crate::http::Fetcher;
use crate::releases::Release;
use crate::{Client, EXE_NAME, Error, Result, Store, Version, launcher};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Download,
    Verify,
    Extract,
    Handshake,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub stage: Stage,
    pub done_bytes: u64,
    pub total_bytes: Option<u64>,
}

fn report(progress: &mut dyn FnMut(Progress), stage: Stage, done_bytes: u64, total_bytes: Option<u64>) {
    progress(Progress {
        stage,
        done_bytes,
        total_bytes,
    });
}

/// A verified package waiting to be extracted.
pub struct Verified {
    pub version: Version,
    zip: TempFile,
}

/// Downloads the release zip and checks its checksum and signature against
/// `public_key` (base64 minisign key, normally [`crate::PUBLIC_KEY`]).
/// The temporary file is deleted on failure or when the result is dropped.
pub fn download_and_verify(
    store: &Store,
    fetcher: &dyn Fetcher,
    release: &Release,
    public_key: &str,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<Verified> {
    let dir = store.download_dir();
    fs::create_dir_all(&dir)?;
    let zip = TempFile(dir.join(format!("{}.part", release.zip.name)));
    let digest = {
        let mut out = HashingWriter {
            inner: BufWriter::new(File::create(&zip.0)?),
            hasher: Sha256::new(),
        };
        let size_hint = (release.zip.size > 0).then_some(release.zip.size);
        let mut on_chunk = |done, total: Option<u64>| report(progress, Stage::Download, done, total.or(size_hint));
        fetcher.download(&release.zip.url, &mut out, &mut on_chunk, cancel)?;
        out.inner.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        out.hasher.finalize()
    };

    report(progress, Stage::Verify, 0, None);
    let expected = parse_sha256(&fetcher.get_text(&release.sha256.url)?)?;
    let actual = hex(&digest);
    if expected != actual {
        return Err(Error::Checksum(format!("expected {expected}, got {actual}")));
    }
    let signature = fetcher.get_text(&release.minisig.url)?;
    verify_signature(public_key, &fs::read(&zip.0)?, &signature)?;
    Ok(Verified {
        version: release.version,
        zip,
    })
}

/// Extracts `ugsm-monitor.exe` into `<root>/<version>/` via a `.tmp` dir.
/// Any entry with an unsafe path (absolute, `..`) rejects the whole package.
pub fn extract(store: &Store, verified: &Verified) -> Result<PathBuf> {
    extract_zip(store, verified.version, &verified.zip.0)
}

fn extract_zip(store: &Store, version: Version, zip_path: &Path) -> Result<PathBuf> {
    let bad = |e: zip::result::ZipError| Error::BadPackage(e.to_string());
    let mut archive = zip::ZipArchive::new(File::open(zip_path)?).map_err(bad)?;
    let mut exe_index = None;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(bad)?;
        let Some(path) = entry.enclosed_name() else {
            return Err(Error::BadPackage(format!("unsafe path in archive: {:?}", entry.name())));
        };
        if !entry.is_dir() && path == Path::new(EXE_NAME) {
            exe_index = Some(i);
        }
    }
    let exe_index = exe_index.ok_or_else(|| Error::BadPackage(format!("{EXE_NAME} not found in the archive")))?;

    let tmp = store.root().join(format!("{version}.tmp"));
    let _ = fs::remove_dir_all(&tmp);
    let result = (|| -> Result<PathBuf> {
        fs::create_dir_all(&tmp)?;
        let mut entry = archive.by_index(exe_index).map_err(bad)?;
        let tmp_exe = tmp.join(EXE_NAME);
        {
            let mut out = File::create(&tmp_exe)?;
            io::copy(&mut entry, &mut out).map_err(|e| Error::BadPackage(e.to_string()))?;
            out.sync_all()?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp_exe, fs::Permissions::from_mode(0o755))?;
        }
        let target = store.version_dir(version);
        if target.exists() {
            remove_dir_retry(&target)?;
        }
        fs::rename(&tmp, &target)?;
        Ok(target.join(EXE_NAME))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

/// Full install/update. `running` is an open connection to the current
/// module, if the caller has one; otherwise a running module is found via
/// `endpoint`. Returns a handshaken connection to the new module.
#[allow(clippy::too_many_arguments)]
pub fn install(
    store: &Store,
    fetcher: &dyn Fetcher,
    release: &Release,
    public_key: &str,
    endpoint: &str,
    client_name: &str,
    running: Option<&Client>,
    progress: &mut dyn FnMut(Progress),
    cancel: &AtomicBool,
) -> Result<Client> {
    let verified = download_and_verify(store, fetcher, release, public_key, progress, cancel)?;
    let version = verified.version;

    report(progress, Stage::Extract, 0, None);
    // Windows cannot replace a running exe; versioned dirs avoid that except
    // when reinstalling the same version, and the new exe needs the endpoint.
    launcher::stop_running(endpoint, client_name, running)?;
    let exe = extract(store, &verified)?;
    drop(verified);

    report(progress, Stage::Handshake, 0, None);
    let was_current = store.current()?.is_some_and(|c| c.version == version);
    let client = match launcher::start_and_connect(&exe, &store.data_dir(), endpoint, client_name) {
        Ok(c) => c,
        Err(e) => {
            if !was_current {
                let _ = fs::remove_dir_all(store.version_dir(version));
            }
            return Err(e);
        }
    };
    store.set_current(version)?;
    // Best effort: leftovers are removed again on the next update.
    let _ = store.remove_other_versions(version);
    let _ = fs::remove_dir(store.download_dir());
    Ok(client)
}

/// Accepts `<hex>` or `<hex>  <file name>` (sha256sum format).
pub fn parse_sha256(text: &str) -> Result<String> {
    let hex = text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::Checksum("malformed .sha256 file".into()));
    }
    Ok(hex)
}

/// Verifies a minisign signature (prehashed or legacy) over `data`.
pub fn verify_signature(public_key: &str, data: &[u8], signature: &str) -> Result<()> {
    let pk = minisign_verify::PublicKey::from_base64(public_key).map_err(|e| Error::Signature(format!("public key: {e}")))?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|e| Error::Signature(e.to_string()))?;
    pk.verify(data, &sig, true).map_err(|e| Error::Signature(e.to_string()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn remove_dir_retry(dir: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::remove_dir_all(dir) {
            Err(e) if e.kind() != io::ErrorKind::NotFound && attempt < 15 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            r => return r,
        }
    }
}

struct HashingWriter<W> {
    inner: W,
    hasher: Sha256,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Deleted on drop.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    //! Fixtures in `tests/fixtures` were made with the minisign CLI and a
    //! throwaway passwordless key (`minisign -G -W`); only `test.pub` is kept.
    //! To regenerate: create a new key, re-sign the zips with
    //! `minisign -S -s <key> -m <zip>`, and replace `test.pub`.

    use super::*;
    use crate::releases::Asset;
    use std::sync::atomic::Ordering;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
    }

    fn test_key() -> String {
        fs::read_to_string(fixtures().join("test.pub"))
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .to_owned()
    }

    /// Serves `file:<name>` URLs from the fixtures directory.
    struct LocalFetcher;

    impl LocalFetcher {
        fn path(url: &str) -> PathBuf {
            fixtures().join(url.strip_prefix("file:").unwrap())
        }
    }

    impl Fetcher for LocalFetcher {
        fn get_text(&self, url: &str) -> Result<String> {
            Ok(fs::read_to_string(Self::path(url))?)
        }

        fn download(
            &self,
            url: &str,
            out: &mut dyn Write,
            progress: &mut dyn FnMut(u64, Option<u64>),
            cancel: &AtomicBool,
        ) -> Result<u64> {
            let mut f = File::open(Self::path(url))?;
            let len = f.metadata()?.len();
            crate::http::copy_with_progress(&mut f, out, Some(len), progress, cancel)
        }
    }

    fn release(zip: &str, sha: &str, sig: &str) -> Release {
        let asset = |n: &str| Asset {
            name: n.to_owned(),
            url: format!("file:{n}"),
            size: 0,
        };
        Release {
            version: Version::new(0, 1, 0),
            tag: "monitor-v0.1.0".into(),
            published_at: String::new(),
            html_url: String::new(),
            zip: asset(zip),
            sha256: asset(sha),
            minisig: asset(sig),
        }
    }

    fn run(store: &Store, r: &Release, key: &str) -> (Result<PathBuf>, Vec<Progress>) {
        let mut seen = Vec::new();
        let cancel = AtomicBool::new(false);
        let res =
            download_and_verify(store, &LocalFetcher, r, key, &mut |p| seen.push(p), &cancel).and_then(|v| extract(store, &v));
        (res, seen)
    }

    fn no_leftovers(store: &Store) {
        let dl = store.download_dir();
        assert!(
            !dl.exists() || fs::read_dir(&dl).unwrap().next().is_none(),
            "download dir not clean"
        );
        assert!(store.versions().unwrap().is_empty());
        assert!(!store.root().join("0.1.0.tmp").exists());
    }

    #[test]
    fn happy_path() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let (res, seen) = run(
            &store,
            &release("good.zip", "good.zip.sha256", "good.zip.minisig"),
            &test_key(),
        );
        let exe = res.unwrap();
        assert_eq!(exe, store.exe_path(Version::new(0, 1, 0)));
        assert!(fs::read(&exe).unwrap().starts_with(b"MZ fake module binary"));
        // Only the exe is extracted.
        assert_eq!(fs::read_dir(store.version_dir(Version::new(0, 1, 0))).unwrap().count(), 1);
        assert!(fs::read_dir(store.download_dir()).unwrap().next().is_none());
        assert_eq!(seen.first().unwrap().stage, Stage::Download);
        let last_dl = seen.iter().rfind(|p| p.stage == Stage::Download).unwrap();
        assert_eq!(Some(last_dl.done_bytes), last_dl.total_bytes);
        assert!(seen.iter().any(|p| p.stage == Stage::Verify));
    }

    #[test]
    fn checksum_mismatch() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let (res, _) = run(
            &store,
            &release("good.zip", "slip.zip.sha256", "good.zip.minisig"),
            &test_key(),
        );
        assert_eq!(res.unwrap_err().code(), "monitor_checksum");
        no_leftovers(&store);
    }

    #[test]
    fn bad_signature() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        // Signature of another file.
        let (res, _) = run(
            &store,
            &release("good.zip", "good.zip.sha256", "slip.zip.minisig"),
            &test_key(),
        );
        assert_eq!(res.unwrap_err().code(), "monitor_signature");
        no_leftovers(&store);
        // Right signature, wrong key (the embedded production key).
        let (res, _) = run(
            &store,
            &release("good.zip", "good.zip.sha256", "good.zip.minisig"),
            crate::PUBLIC_KEY,
        );
        assert_eq!(res.unwrap_err().code(), "monitor_signature");
        no_leftovers(&store);
    }

    #[test]
    fn zip_slip_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(&tmp.path().join("modules"));
        let (res, _) = run(
            &store,
            &release("slip.zip", "slip.zip.sha256", "slip.zip.minisig"),
            &test_key(),
        );
        assert!(matches!(res, Err(Error::BadPackage(_))), "{res:?}");
        assert!(!tmp.path().join("modules/ugsm-monitor.exe").exists());
        assert!(!tmp.path().join("ugsm-monitor.exe").exists());
        no_leftovers(&store);
    }

    #[test]
    fn exe_must_be_at_top_level() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let (res, _) = run(
            &store,
            &release("noexe.zip", "noexe.zip.sha256", "noexe.zip.minisig"),
            &test_key(),
        );
        assert!(matches!(res, Err(Error::BadPackage(_))), "{res:?}");
        no_leftovers(&store);
    }

    #[test]
    fn cancel_cleans_up() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path());
        let cancel = AtomicBool::new(false);
        cancel.store(true, Ordering::Relaxed);
        let r = release("good.zip", "good.zip.sha256", "good.zip.minisig");
        let res = download_and_verify(&store, &LocalFetcher, &r, &test_key(), &mut |_| {}, &cancel);
        assert!(matches!(res, Err(Error::Cancelled)));
        no_leftovers(&store);
    }

    #[test]
    fn sha256_formats() {
        let h = "5E85AB7042C536DDB7B74A3806FCE2F34A1EF02755A99822AB5786F9E5F07D3A";
        assert_eq!(parse_sha256(h).unwrap(), h.to_ascii_lowercase());
        assert_eq!(parse_sha256(&format!("{h}  file.zip\r\n")).unwrap(), h.to_ascii_lowercase());
        assert!(parse_sha256("abc").is_err());
        assert!(parse_sha256("").is_err());
    }

    #[test]
    fn embedded_key_parses() {
        assert!(minisign_verify::PublicKey::from_base64(crate::PUBLIC_KEY).is_ok());
    }
}

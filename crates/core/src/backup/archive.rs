//! ZIP archive format: writing, reading the manifest, verifying.

use super::util::{nanos_to_unix_secs, system_time_nanos};
use super::walk::Snapshot;
use super::{BackupManifest, FileEntry, MANIFEST_ENTRY, VerifyReport};
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use time::OffsetDateTime;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const BUF: usize = 64 * 1024;
/// Refuse absurd manifests (a corrupted or foreign archive).
const MAX_MANIFEST_BYTES: u64 = 256 * 1024 * 1024;

pub(crate) type Reader = ZipArchive<BufReader<File>>;

fn zip_err(path: &Path, e: zip::result::ZipError) -> Error {
    Error::io(path, io::Error::other(e))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn zip_time(mtime_unix: i64) -> zip::DateTime {
    OffsetDateTime::from_unix_timestamp(mtime_unix)
        .ok()
        .and_then(|t| {
            zip::DateTime::from_date_and_time(
                u16::try_from(t.year()).ok()?,
                u8::from(t.month()),
                t.day(),
                t.hour(),
                t.minute(),
                t.second(),
            )
            .ok()
        })
        .unwrap_or_default()
}

/// Read `reader` to the end, feeding every byte to `sink`; returns (size, sha256).
pub(crate) fn hash_copy(mut reader: impl Read, mut sink: impl Write) -> io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; BUF];
    let mut size = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        sink.write_all(&buf[..n])?;
        size += n as u64;
    }
    Ok((size, hex(&hasher.finalize())))
}

/// Write `files` into a new ZIP at `dest` (fsynced) and return the manifest
/// (header from `manifest`, `files`/`total_bytes` filled in from what was
/// actually read). Files that vanish before they are opened are skipped.
pub(crate) fn write_archive(dest: &Path, files: &Snapshot, mut manifest: BackupManifest) -> Result<BackupManifest> {
    let out = File::create(dest).map_err(|e| Error::io(dest, e))?;
    let mut zip = ZipWriter::new(BufWriter::new(out));
    manifest.files.clear();
    for f in files.values() {
        let src = match File::open(&f.abs) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(Error::io(&f.abs, e)),
        };
        let meta = src.metadata().map_err(|e| Error::io(&f.abs, e))?;
        let mtime_unix = nanos_to_unix_secs(meta.modified().map(system_time_nanos).unwrap_or(f.mtime_ns));
        #[allow(unused_mut)]
        let mut opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(zip_time(mtime_unix))
            .large_file(meta.len().max(f.size) >= 1 << 31);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            opts = opts.unix_permissions(meta.permissions().mode() & 0o7777);
        }
        zip.start_file(f.rel.as_str(), opts).map_err(|e| zip_err(dest, e))?;
        let (size, sha256) = hash_copy(BufReader::new(src), &mut zip).map_err(|e| Error::io(&f.abs, e))?;
        manifest.files.push(FileEntry {
            path: f.rel.clone(),
            size,
            sha256,
            mtime_unix,
        });
    }
    manifest.total_bytes = manifest.files.iter().map(|f| f.size).sum();
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| Error::Json {
        path: dest.to_path_buf(),
        source: e,
    })?;
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip_time(OffsetDateTime::now_utc().unix_timestamp()));
    zip.start_file(MANIFEST_ENTRY, opts).map_err(|e| zip_err(dest, e))?;
    zip.write_all(&json).map_err(|e| Error::io(dest, e))?;
    let buf = zip.finish().map_err(|e| zip_err(dest, e))?;
    let file = buf.into_inner().map_err(|e| Error::io(dest, e.into_error()))?;
    file.sync_all().map_err(|e| Error::io(dest, e))?;
    Ok(manifest)
}

pub(crate) fn open(path: &Path) -> Result<Reader> {
    let f = File::open(path).map_err(|e| Error::io(path, e))?;
    ZipArchive::new(BufReader::new(f)).map_err(|e| zip_err(path, e))
}

fn manifest_from(zip: &mut Reader, path: &Path) -> Result<BackupManifest> {
    let entry = zip.by_name(MANIFEST_ENTRY).map_err(|e| zip_err(path, e))?;
    let mut bytes = Vec::new();
    entry
        .take(MAX_MANIFEST_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::io(path, e))?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Json {
        path: path.to_path_buf(),
        source: e,
    })
}

/// Read only the manifest entry of an archive.
pub(crate) fn read_manifest(path: &Path) -> Result<BackupManifest> {
    let mut zip = open(path)?;
    manifest_from(&mut zip, path)
}

/// Fully read every entry (the zip crate checks each CRC-32) and compare size
/// and SHA-256 with the manifest. Never fails: problems end up in the report.
pub(crate) fn verify_archive(path: &Path) -> (VerifyReport, Option<BackupManifest>) {
    let mut problems = Vec::new();
    let mut checked = 0u32;
    let mut zip = match open(path) {
        Ok(z) => z,
        Err(e) => {
            problems.push(format!("cannot open archive: {e}"));
            return (report(checked, problems), None);
        }
    };
    let manifest = match manifest_from(&mut zip, path) {
        Ok(m) => m,
        Err(e) => {
            problems.push(format!("cannot read {MANIFEST_ENTRY}: {e}"));
            return (report(checked, problems), None);
        }
    };
    if manifest.format_version > super::FORMAT_VERSION {
        problems.push(format!("unsupported format version {}", manifest.format_version));
    }
    let mut expected: HashSet<&str> = HashSet::with_capacity(manifest.files.len() + 1);
    expected.insert(MANIFEST_ENTRY);
    for f in &manifest.files {
        if !expected.insert(&f.path) {
            problems.push(format!("{}: listed twice in the manifest", f.path));
            continue;
        }
        if super::util::safe_rel_path(&f.path).is_none() {
            problems.push(format!("{}: unsafe path", f.path));
            continue;
        }
        checked += 1;
        let entry = match zip.by_name(&f.path) {
            Ok(e) => e,
            Err(e) => {
                problems.push(format!("{}: missing from archive ({e})", f.path));
                continue;
            }
        };
        match hash_copy(entry, io::sink()) {
            Ok((size, sha)) => {
                if size != f.size {
                    problems.push(format!("{}: size {size} != {}", f.path, f.size));
                } else if sha != f.sha256 {
                    problems.push(format!("{}: SHA-256 mismatch", f.path));
                }
            }
            Err(e) => problems.push(format!("{}: unreadable ({e})", f.path)),
        }
    }
    let total: u64 = manifest.files.iter().map(|f| f.size).sum();
    if total != manifest.total_bytes {
        problems.push(format!("total_bytes {} != sum of files {total}", manifest.total_bytes));
    }
    for name in zip.file_names() {
        match name {
            Ok(n) if !expected.contains(n.as_ref()) => problems.push(format!("{n}: not listed in the manifest")),
            Ok(_) => {}
            Err(e) => problems.push(format!("bad entry name: {e}")),
        }
    }
    (report(checked, problems), Some(manifest))
}

fn report(checked_files: u32, problems: Vec<String>) -> VerifyReport {
    VerifyReport {
        ok: problems.is_empty(),
        checked_files,
        problems,
    }
}

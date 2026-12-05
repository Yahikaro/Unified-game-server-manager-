//! Downsampled metric history: 1 s for 15 min, 10 s for 24 h, 60 s for 30 days.
//!
//! Each tier is a ring of fixed-size slots indexed by `bucket % capacity`;
//! a slot holds the running average of the samples that fell into its bucket.
//! Rings are zero-initialised so untouched memory is not committed by the OS.

use std::path::Path;

use ugsm_monitor_proto::{HistoryQuery, HistoryResult, HistorySeries, series};

/// Number of series, in the order of `series::ALL`.
pub const N: usize = series::ALL.len();
pub type Values = [f32; N];

pub const MAX_BUCKETS: u64 = 2000;

/// (resolution ms, retention ms)
pub const TIERS: [(u64, u64); 3] = [(1_000, 15 * 60_000), (10_000, 24 * 3_600_000), (60_000, 30 * 86_400_000)];

const MAGIC: &[u8; 8] = b"UGSMHST\0";
const FORMAT_VERSION: u32 = 1;
const RECORD_BYTES: usize = 8 + 4 * N;

pub fn series_index(name: &str) -> Option<usize> {
    series::ALL.iter().position(|s| *s == name)
}

pub fn empty_values() -> Values {
    [f32::NAN; N]
}

struct Tier {
    res_ms: u64,
    keep_ms: u64,
    cap: u64,
    /// `bucket + 1` per slot; 0 = empty.
    ids: Vec<u64>,
    vals: Vec<f32>,
    /// `newest bucket + 1`; 0 = nothing stored.
    newest: u64,
    acc_bucket: u64,
    acc_sum: [f64; N],
    acc_cnt: [u32; N],
}

impl Tier {
    fn new(res_ms: u64, keep_ms: u64) -> Self {
        let cap = keep_ms / res_ms;
        Self {
            res_ms,
            keep_ms,
            cap,
            ids: vec![0; cap as usize],
            vals: vec![0.0; (cap as usize) * N],
            newest: 0,
            acc_bucket: u64::MAX,
            acc_sum: [0.0; N],
            acc_cnt: [0; N],
        }
    }

    fn pos(&self, bucket: u64) -> usize {
        (bucket % self.cap) as usize
    }

    /// Oldest bucket that is still retained (inclusive).
    fn oldest_valid(&self) -> u64 {
        self.newest.saturating_sub(self.cap)
    }

    fn get(&self, bucket: u64) -> Option<&[f32]> {
        if self.newest == 0 || bucket < self.oldest_valid() || bucket >= self.newest {
            return None;
        }
        let p = self.pos(bucket);
        (self.ids[p] == bucket + 1).then(|| &self.vals[p * N..(p + 1) * N])
    }

    fn put(&mut self, bucket: u64, values: &[f32]) {
        // A large backwards clock jump restarts the ring instead of hiding new data.
        if bucket + 1 > self.newest || self.newest - (bucket + 1) >= self.cap {
            self.newest = bucket + 1;
        }
        let p = self.pos(bucket);
        self.ids[p] = bucket + 1;
        self.vals[p * N..(p + 1) * N].copy_from_slice(values);
    }

    fn push(&mut self, ts_ms: u64, values: &Values) {
        let bucket = ts_ms / self.res_ms;
        if bucket != self.acc_bucket {
            self.acc_bucket = bucket;
            self.acc_sum = [0.0; N];
            self.acc_cnt = [0; N];
        }
        let mut avg = empty_values();
        for i in 0..N {
            if !values[i].is_nan() {
                self.acc_sum[i] += f64::from(values[i]);
                self.acc_cnt[i] += 1;
            }
            if self.acc_cnt[i] > 0 {
                avg[i] = (self.acc_sum[i] / f64::from(self.acc_cnt[i])) as f32;
            }
        }
        self.put(bucket, &avg);
    }

    fn valid_buckets(&self) -> impl Iterator<Item = u64> + '_ {
        (self.oldest_valid()..self.newest).filter(|b| self.ids[self.pos(*b)] == b + 1)
    }

    fn len(&self) -> usize {
        self.valid_buckets().count()
    }

    fn clear_bucket(&mut self, bucket: u64) {
        let p = self.pos(bucket);
        self.ids[p] = 0;
    }
}

pub struct History {
    tiers: Vec<Tier>,
    pub dirty: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            tiers: TIERS.iter().map(|&(r, k)| Tier::new(r, k)).collect(),
            dirty: false,
        }
    }

    /// Record one sample (values in `series::ALL` order, NaN = missing).
    pub fn push(&mut self, ts_ms: u64, values: &Values) {
        for t in &mut self.tiers {
            t.push(ts_ms, values);
        }
        self.dirty = true;
    }

    pub fn query(&self, q: &HistoryQuery, now_ms: u64) -> Result<HistoryResult, String> {
        if q.to_ms <= q.from_ms {
            return Err("to_ms must be greater than from_ms".into());
        }
        let idx: Vec<usize> = if q.series.is_empty() {
            (0..N).collect()
        } else {
            q.series
                .iter()
                .map(|s| series_index(s).ok_or_else(|| format!("unknown series: {s}")))
                .collect::<Result<_, _>>()?
        };
        let req_step = q.step_ms.unwrap_or(0);
        // Step needed to stay under the bucket cap; picking the tier with it avoids reading fine data needlessly.
        let want = req_step.max((q.to_ms - q.from_ms).div_ceil(MAX_BUCKETS));
        let age = now_ms.saturating_sub(q.from_ms);
        let covering: Vec<&Tier> = self.tiers.iter().filter(|t| age <= t.keep_ms).collect();
        let tier = if covering.is_empty() {
            self.tiers.last().expect("tiers")
        } else {
            // Coarsest covering tier that still honours the requested step; else the finest covering one.
            covering
                .iter()
                .rev()
                .find(|t| t.res_ms <= want)
                .copied()
                .unwrap_or(covering[0])
        };
        let res = tier.res_ms;
        let round = |s: u64| s.max(res).div_ceil(res) * res;
        let mut step = round(want);
        let (mut start, mut n);
        loop {
            start = q.from_ms / step * step;
            n = (q.to_ms - start).div_ceil(step);
            if n <= MAX_BUCKETS {
                break;
            }
            step = round((q.to_ms - start).div_ceil(MAX_BUCKETS));
        }
        let n = n as usize;
        let mut sum = vec![0f64; n * idx.len()];
        let mut cnt = vec![0u32; n * idx.len()];
        let end = start + n as u64 * step;
        let first = (start / res).max(tier.oldest_valid());
        let last = (end.div_ceil(res)).min(tier.newest);
        for b in first..last {
            let Some(vals) = tier.get(b) else { continue };
            let ts = b * res;
            if ts < start || ts >= end {
                continue;
            }
            let i = ((ts - start) / step) as usize;
            for (k, &s) in idx.iter().enumerate() {
                let v = vals[s];
                if !v.is_nan() {
                    sum[k * n + i] += f64::from(v);
                    cnt[k * n + i] += 1;
                }
            }
        }
        let series = idx
            .iter()
            .enumerate()
            .map(|(k, &s)| HistorySeries {
                name: series::ALL[s].to_string(),
                values: (0..n)
                    .map(|i| (cnt[k * n + i] > 0).then(|| sum[k * n + i] / f64::from(cnt[k * n + i])))
                    .collect(),
            })
            .collect();
        Ok(HistoryResult {
            start_ms: start,
            step_ms: step,
            series,
        })
    }

    fn header_bytes() -> usize {
        8 + 4 + 2 + series::ALL.iter().map(|s| 1 + s.len()).sum::<usize>() + 1 + TIERS.len() * 12 + 8
    }

    /// Size of the encoded file.
    pub fn encoded_len(&self) -> usize {
        Self::header_bytes() + self.tiers.iter().map(|t| t.len() * RECORD_BYTES).sum::<usize>()
    }

    /// Drop the oldest data (coarsest tier first) until the file fits in `max_bytes`.
    pub fn trim_to(&mut self, max_bytes: usize) -> usize {
        let mut excess = self.encoded_len().saturating_sub(max_bytes).div_ceil(RECORD_BYTES);
        let dropped = excess;
        for t in self.tiers.iter_mut().rev() {
            if excess == 0 {
                break;
            }
            let victims: Vec<u64> = t.valid_buckets().take(excess).collect();
            excess -= victims.len();
            for b in victims {
                t.clear_bucket(b);
            }
        }
        if dropped > 0 {
            self.dirty = true;
        }
        dropped - excess
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(N as u16).to_le_bytes());
        for s in series::ALL {
            out.push(s.len() as u8);
            out.extend_from_slice(s.as_bytes());
        }
        out.push(self.tiers.len() as u8);
        for t in &self.tiers {
            out.extend_from_slice(&t.res_ms.to_le_bytes());
            out.extend_from_slice(&(t.len() as u32).to_le_bytes());
            for b in t.valid_buckets() {
                out.extend_from_slice(&b.to_le_bytes());
                let p = t.pos(b);
                for v in &t.vals[p * N..(p + 1) * N] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        let sum = fnv1a(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        out
    }

    pub fn decode(data: &[u8]) -> Result<Self, String> {
        if data.len() < MAGIC.len() + 8 {
            return Err("file too short".into());
        }
        let (body, sum) = data.split_at(data.len() - 8);
        if fnv1a(body).to_le_bytes() != sum {
            return Err("checksum mismatch".into());
        }
        let mut r = Reader { data: body, pos: 0 };
        if r.take(8)? != MAGIC {
            return Err("bad magic".into());
        }
        let ver = r.u32()?;
        if ver != FORMAT_VERSION {
            return Err(format!("unsupported format version {ver}"));
        }
        let ns = r.u16()? as usize;
        let mut map = Vec::with_capacity(ns);
        for _ in 0..ns {
            let len = r.take(1)?[0] as usize;
            let name = std::str::from_utf8(r.take(len)?).map_err(|_| "bad series name")?;
            map.push(series_index(name));
        }
        let mut h = Self::new();
        let nt = r.take(1)?[0];
        for _ in 0..nt {
            let res = r.u64()?;
            let count = r.u32()?;
            let tier = h.tiers.iter_mut().find(|t| t.res_ms == res);
            let mut tier = tier;
            for _ in 0..count {
                let bucket = r.u64()?;
                let mut vals = empty_values();
                for dst in &map {
                    let v = f32::from_le_bytes(r.take(4)?.try_into().expect("4 bytes"));
                    if let Some(i) = dst {
                        vals[*i] = v;
                    }
                }
                if let Some(t) = tier.as_deref_mut() {
                    t.put(bucket, &vals);
                }
            }
        }
        if r.pos != body.len() {
            return Err("trailing bytes".into());
        }
        Ok(h)
    }

    /// Load `path`; a missing file gives an empty history, a corrupt one is logged and discarded.
    pub fn load(path: &Path) -> Self {
        match std::fs::read(path) {
            Ok(data) => match Self::decode(&data) {
                Ok(h) => h,
                Err(e) => {
                    crate::log_warn!("discarding corrupt history file {}: {e}", path.display());
                    Self::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::new(),
            Err(e) => {
                crate::log_warn!("cannot read history file {}: {e}", path.display());
                Self::new()
            }
        }
    }
}

/// Write encoded history atomically.
pub fn write_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

fn fnv1a(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|e| *e <= self.data.len())
            .ok_or("unexpected end of file")?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2")))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4")))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_800_000_000_000; // aligned to 60 s

    fn vals(cpu: f32) -> Values {
        let mut v = empty_values();
        v[0] = cpu;
        v
    }

    fn q(from: u64, to: u64, step: Option<u64>) -> HistoryQuery {
        HistoryQuery {
            series: vec![series::SYSTEM_CPU.into(), series::SYSTEM_TEMP_CPU.into()],
            from_ms: from,
            to_ms: to,
            step_ms: step,
        }
    }

    #[test]
    fn aggregation_into_tiers() {
        let mut h = History::new();
        for s in 0..20u64 {
            h.push(T0 + s * 1000, &vals(s as f32));
        }
        // 1 s tier keeps every sample.
        assert_eq!(h.tiers[0].get(T0 / 1000 + 5).unwrap()[0], 5.0);
        // 10 s tier averages 0..=9 and 10..=19.
        assert_eq!(h.tiers[1].get(T0 / 10_000).unwrap()[0], 4.5);
        assert_eq!(h.tiers[1].get(T0 / 10_000 + 1).unwrap()[0], 14.5);
        // 60 s tier averages all.
        assert_eq!(h.tiers[2].get(T0 / 60_000).unwrap()[0], 9.5);
        // Missing values stay missing.
        assert!(h.tiers[2].get(T0 / 60_000).unwrap()[1].is_nan());
    }

    #[test]
    fn query_bucketing() {
        let mut h = History::new();
        for s in 0..20u64 {
            h.push(T0 + s * 1000, &vals(s as f32));
        }
        let now = T0 + 20_000;
        let r = h.query(&q(T0, T0 + 20_000, Some(5_000)), now).unwrap();
        assert_eq!(r.step_ms, 5_000);
        assert_eq!(r.start_ms, T0);
        assert_eq!(r.series[0].values, vec![Some(2.0), Some(7.0), Some(12.0), Some(17.0)]);
        assert_eq!(r.series[1].values, vec![None; 4]);
        // No step: the finest covering tier (1 s), with empty buckets as null.
        let r = h.query(&q(T0 + 18_000, T0 + 22_000, None), now).unwrap();
        assert_eq!(r.step_ms, 1_000);
        assert_eq!(r.series[0].values, vec![Some(18.0), Some(19.0), None, None]);
        // Step of 10 s uses the 10 s tier.
        let r = h.query(&q(T0, T0 + 20_000, Some(10_000)), now).unwrap();
        assert_eq!(r.series[0].values, vec![Some(4.5), Some(14.5)]);
        // Older than 15 min: the 1 s tier no longer covers it, step grows to 10 s.
        let r = h.query(&q(T0, T0 + 20_000, Some(1_000)), T0 + 3_600_000).unwrap();
        assert_eq!(r.step_ms, 10_000);
        // Bucket cap.
        let r = h.query(&q(T0, T0 + 86_400_000, Some(1_000)), now).unwrap();
        assert!(r.series[0].values.len() as u64 <= MAX_BUCKETS);
        assert_eq!(r.step_ms % 10_000, 0);
        // Errors.
        assert!(h.query(&q(T0, T0, None), now).is_err());
        let mut bad = q(T0, T0 + 1, None);
        bad.series = vec!["nope".into()];
        assert!(h.query(&bad, now).is_err());
    }

    #[test]
    fn ring_expiry() {
        let mut h = History::new();
        h.push(T0, &vals(1.0));
        h.push(T0 + 16 * 60_000, &vals(2.0));
        assert!(h.tiers[0].get(T0 / 1000).is_none());
        assert!(h.tiers[1].get(T0 / 10_000).is_some());
        assert_eq!(h.tiers[0].len(), 1);
    }

    #[test]
    fn persistence_round_trip() {
        let mut h = History::new();
        for s in 0..120u64 {
            let mut v = vals(s as f32);
            v[2] = 1e9;
            h.push(T0 + s * 1000, &v);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.bin");
        let bytes = h.encode();
        assert_eq!(bytes.len(), h.encoded_len());
        write_file(&path, &bytes).unwrap();
        let back = History::load(&path);
        let now = T0 + 120_000;
        for step in [None, Some(10_000), Some(60_000)] {
            let a = h.query(&q(T0, now, step), now).unwrap();
            let b = back.query(&q(T0, now, step), now).unwrap();
            assert_eq!(a, b);
        }
        assert_eq!(back.encode(), bytes);
    }

    #[test]
    fn corrupt_files_are_discarded() {
        let mut h = History::new();
        h.push(T0, &vals(3.0));
        let mut bytes = h.encode();
        let n = bytes.len();
        bytes[n / 2] ^= 0xff;
        assert!(History::decode(&bytes).is_err());
        assert!(History::decode(b"short").is_err());
        assert!(History::decode(&h.encode()[..n - 3]).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.bin");
        std::fs::write(&path, &bytes).unwrap();
        let loaded = History::load(&path);
        assert_eq!(loaded.encoded_len(), History::header_bytes());
        // Missing file: empty.
        assert_eq!(History::load(&dir.path().join("none")).encoded_len(), History::header_bytes());
    }

    #[test]
    fn trimming_drops_oldest_coarse_data() {
        let mut h = History::new();
        for m in 0..100u64 {
            h.push(T0 + m * 60_000, &vals(m as f32));
        }
        let before = h.tiers[2].len();
        let limit = h.encoded_len() - 10 * RECORD_BYTES;
        assert_eq!(h.trim_to(limit), 10);
        assert!(h.encoded_len() <= limit);
        assert_eq!(h.tiers[2].len(), before - 10);
        assert!(h.tiers[2].get(T0 / 60_000).is_none());
        assert!(h.tiers[2].get(T0 / 60_000 + 10).is_some());
        assert_eq!(h.trim_to(usize::MAX), 0);
    }
}

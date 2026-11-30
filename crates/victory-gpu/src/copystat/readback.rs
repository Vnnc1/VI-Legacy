//! Ranges involved in GPU-to-title traffic, ranked within each operation.
//! Addresses identify memory only within the current process.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) enum Kind {
    RelayFetch,
    CardFetch,
    TextureReadback,
    WaitValue,
    CopyRequest,
    CopySource,
    CopyDestination,
    UploadSource,
    TextureSource,
}

// Operation, shadow id (zero for raw title memory), title address, span.
type Key = (Kind, u64, usize, usize);

#[derive(Default)]
struct Traffic {
    events: u64,
    bytes: u64,
    landed: u64,
}

static MAP: LazyLock<Option<Mutex<HashMap<Key, Traffic>>>> = LazyLock::new(|| {
    (std::env::var_os("VICTORY_READBACK_MAP").is_some_and(|v| v == "1")).then(Mutex::default)
});

/// A fetch of `bytes` at offset `at` of the copy, `landed` of which changed
/// title memory. With `VICTORY_READBACK_TOUCH=1` the piece's pages are then
/// guarded to see who reads them ([`super::touch`]).
pub(crate) fn fetched(kind: Kind, shadow: &crate::shadow::Shadow, at: usize, bytes: usize, landed: usize) {
    let (start, span) = shadow.span();
    if MAP.is_some() {
        use std::sync::atomic::Ordering::Relaxed;
        let class = crate::spaces::class_of(start as usize + at, bytes);
        BY_CLASS[class][0].fetch_add(bytes as u64, Relaxed);
        BY_CLASS[class][1].fetch_add(landed as u64, Relaxed);
    }
    if landed > 0 && super::touch::on() {
        crate::watch::serialized(|| super::touch::arm(shadow.id(), start as usize + at, bytes));
    }
    record(
        kind,
        shadow.id(),
        start as usize,
        span as usize,
        bytes,
        landed,
    );
}

pub(crate) fn record(
    kind: Kind,
    id: u64,
    address: usize,
    span: usize,
    bytes: usize,
    landed: usize,
) {
    if let Some(map) = &*MAP {
        let mut map = map.lock().unwrap_or_else(|e| e.into_inner());
        let traffic = map.entry((kind, id, address, span)).or_default();
        traffic.events += 1;
        traffic.bytes += bytes as u64;
        traffic.landed += landed as u64;
    }
}

/// The first blocking step of a submission may overlap several pending writes.
/// Source dependencies and destination ordering hazards get separate rows.
pub(crate) fn blocking(kind: Kind, written: &[(usize, usize)], at: usize, len: usize) {
    if MAP.is_none() {
        return;
    }
    for (start, end) in overlaps(written, at, len) {
        record(kind, 0, start, end - start, end - start, 0);
    }
}

fn overlaps(
    written: &[(usize, usize)],
    at: usize,
    len: usize,
) -> impl Iterator<Item = (usize, usize)> + '_ {
    let end = at.saturating_add(len);
    let first = written.partition_point(|&(_, hi)| hi <= at);
    written[first..]
        .iter()
        .take_while(move |&&(lo, _)| lo < end)
        .map(move |&(lo, hi)| (lo.max(at), hi.min(end)))
        .filter(|&(lo, hi)| lo < hi)
}

/// Bytes fetched back from the card and bytes landed in title memory, by
/// the class of the reservation the copy's piece lies in (`crate::spaces`).
static BY_CLASS: [[std::sync::atomic::AtomicU64; 2]; crate::spaces::CLASSES] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; crate::spaces::CLASSES];

pub(super) fn log(frames: f64) {
    let Some(map) = &*MAP else { return };
    {
        use std::sync::atomic::Ordering::Relaxed;
        let census = crate::spaces::census();
        let parts: Vec<String> = (0..crate::spaces::CLASSES)
            .map(|c| {
                format!(
                    "{} fetched {:.2} MB/frame landed {:.2} MB/frame (reserved {} in {:.0} MB)",
                    crate::spaces::NAMES[c],
                    BY_CLASS[c][0].swap(0, Relaxed) as f64 / frames / 1e6,
                    BY_CLASS[c][1].swap(0, Relaxed) as f64 / frames / 1e6,
                    census[c].0,
                    census[c].1 as f64 / 1e6,
                )
            })
            .collect();
        tracing::info!("readback by space: {}", parts.join("; "));
    }
    let mut rows: Vec<_> = std::mem::take(&mut *map.lock().unwrap_or_else(|e| e.into_inner()))
        .into_iter()
        .collect();
    rows.sort_unstable_by_key(|&(key, ref traffic)| (key.0, std::cmp::Reverse(traffic.bytes), key));
    for group in rows.chunk_by(|a, b| a.0.0 == b.0.0) {
        for &((kind, id, address, span), ref traffic) in group.iter().take(8) {
            tracing::info!(
                "readback map {kind:?} id={id} range={address:#x}+{span:#x} events/frame={:.1} bytes/frame={:.0} landed_bytes/frame={:.0}",
                traffic.events as f64 / frames,
                traffic.bytes as f64 / frames,
                traffic.landed as f64 / frames,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_to_pending_writes_and_excludes_touching_ranges() {
        let ranges = [(10, 20), (30, 40), (45, 60)];
        let hits = |at, len| overlaps(&ranges, at, len).collect::<Vec<_>>();
        assert_eq!(hits(16, 35), [(16, 20), (30, 40), (45, 51)]);
        assert!(hits(20, 10).is_empty());
        assert!(hits(15, 0).is_empty());
    }
}

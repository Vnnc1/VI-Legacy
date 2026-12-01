//! Optional samples during the first scene, including long gaps between presents.
use std::collections::BTreeMap;
use std::panic::Location;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

static ACTIVE: AtomicBool = AtomicBool::new(false);
pub(crate) static PREFIX_LOOKUPS: AtomicU64 = AtomicU64::new(0);

/// The first nonempty heap pass after the scene probe starts, before its
/// consuming draw is issued. A busy window table leaves the next pass eligible.
pub(crate) fn recorded_buffer_ranges(frame: u64, views: u32, copies: usize) {
    static REPORTED: AtomicBool = AtomicBool::new(false);
    if views == 0 || !ACTIVE.load(Relaxed) || REPORTED.load(Relaxed) { return; }
    if let Some(owners) = crate::shadow::window_retention()
        && !REPORTED.swap(true, Relaxed)
    {
        let [also_rust, also_native, also_recent, only_cache] = owners.cache;
        let [recorded_with_cache, recorded_without_cache] = owners.refresh;
        tracing::info!(frame, views, copies, shadow_owners = owners.reasons[0], also_rust,
            also_native, also_recent, only_cache, recorded_with_cache, recorded_without_cache,
            "scene buffer ranges before consuming draw");
    }
}

type Site = (&'static str, &'static Location<'static>);
static SITES: Mutex<BTreeMap<Site, (u64, u64)>> = Mutex::new(BTreeMap::new());

#[track_caller]
pub(crate) fn allocated(kind: &'static str, bytes: u64) {
    if ACTIVE.load(Relaxed) {
        let mut sites = SITES.lock().unwrap_or_else(|e| e.into_inner());
        let totals = sites.entry((kind, Location::caller())).or_default();
        totals.0 += 1;
        totals.1 += bytes;
    }
}

pub(crate) fn first_card() {
    static START: Once = Once::new();
    START.call_once(|| {
        if std::env::var_os("VICTORY_SCENE_MEMORY").is_some_and(|v| v == "1") {
            ACTIVE.store(true, Relaxed);
            if let Err(error) = std::thread::Builder::new()
                .name("scene-memory".into())
                .spawn(sample)
            {
                ACTIVE.store(false, Relaxed);
                tracing::warn!(%error, "could not start scene memory sampling");
            }
        }
    });
}

fn sample() {
    let start = Instant::now();
    let mut next_retention = start;
    while start.elapsed() < Duration::from_secs(60) {
        let (resident, private) = super::process_memory();
        let (free, _) = super::system_memory();
        let rust_bytes: u64 = super::OWN[..4].iter().map(|n| n.load(Relaxed)).sum();
        let alive = &crate::host::ALIVE;
        let kept = crate::pipeline::kept();
        let frame = crate::frame::current();
        let video = crate::host::host().and_then(|h| h.video_memory());
        tracing::info!(
            frame,
            resident,
            private,
            free,
            rust_bytes,
            ?video,
            lists = alive[0].load(Relaxed),
            scratch = alive[2].load(Relaxed),
            list_upload = alive[7].load(Relaxed),
            texture_bytes = crate::resource::HOST_TEXTURES[1].load(Relaxed),
            shader_bytes = kept[1] + kept[3],
            prefix_lookups = PREFIX_LOOKUPS.load(Relaxed),
            "scene memory sample"
        );
        let sites = std::mem::take(&mut *SITES.lock().unwrap_or_else(|e| e.into_inner()));
        for ((kind, location), (count, bytes)) in sites {
            tracing::info!(frame, kind, site = %location, count, bytes, "scene allocation interval");
        }
        if Instant::now() >= next_retention {
            if let Some(owners) = crate::shadow::window_retention() {
                let [shadow_owners, resource_owners, too_recent, eligible] = owners.reasons;
                let [also_rust, also_native, also_recent, only_cache] = owners.cache;
                let [recorded_with_cache, recorded_without_cache] = owners.refresh;
                tracing::info!(frame, shadow_owners, resource_owners, too_recent, eligible, "scene window retention bytes");
                tracing::info!(frame, also_rust, also_native, also_recent, only_cache, recorded_with_cache,
                    recorded_without_cache, "scene heap range pin bytes");
            }
            next_retention = Instant::now() + Duration::from_secs(1);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    ACTIVE.store(false, Relaxed);
}

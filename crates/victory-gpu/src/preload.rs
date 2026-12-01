//! Admission for optional work during light frames in loading screens and transitions.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PRELOAD_ASSETS").is_some_and(|v| v == "1"))
}

fn enough_host(ram: u64, commit: u64) -> bool {
    const MIB: u64 = 1 << 20;
    ram > (5120 + 64) * MIB && commit > (6144 + 64) * MIB
}

pub fn host_room() -> bool {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: a writable, correctly sized output buffer.
    unsafe {
        let mut info: MEMORYSTATUSEX = std::mem::zeroed();
        info.dwLength = size_of_val(&info) as u32;
        GlobalMemoryStatusEx(&mut info) != 0
            && enough_host(info.ullAvailPhys, info.ullAvailPageFile)
    }
}

fn video_room([local, used, shared, shared_used]: [u64; 4]) -> bool {
    local.saturating_sub(used) >= 256 << 20
        && used < local / 10 * 8
        && (shared_used == 0 || shared_used < shared / 10 * 8)
}

pub(crate) fn room() -> bool {
    host_room()
        && crate::host::host()
            .and_then(|h| h.video_memory())
            .is_some_and(video_room)
}

static LAST_DRAWS: AtomicU64 = AtomicU64::new(0);
static LAST_DISPATCHES: AtomicU64 = AtomicU64::new(0);
static LIGHT_FRAMES: AtomicU64 = AtomicU64::new(0);
static CAN_PREPARE: AtomicBool = AtomicBool::new(false);
static WAITED_US: AtomicU64 = AtomicU64::new(0);
static LAST_PRESENT_MS: AtomicU64 = AtomicU64::new(0);
static FAST_FRAMES: AtomicU64 = AtomicU64::new(0);

fn light(draws: u64, dispatches: u64) -> bool {
    draws <= 8 && dispatches <= 8
}

pub(crate) fn presented() {
    if !enabled() {
        return;
    }
    let draws = crate::draw::drawn();
    let dispatches = crate::draw::dispatched();
    let now = crate::host::now_ms();
    let previous = LAST_PRESENT_MS.swap(now, Relaxed);
    if previous != 0 && (1..=32).contains(&now.saturating_sub(previous)) {
        FAST_FRAMES.fetch_add(1, Relaxed);
    } else {
        FAST_FRAMES.store(0, Relaxed);
    }
    let delta = draws.saturating_sub(LAST_DRAWS.swap(draws, Relaxed));
    let compute = dispatches.saturating_sub(LAST_DISPATCHES.swap(dispatches, Relaxed));
    if light(delta, compute) {
        let n = LIGHT_FRAMES.fetch_add(1, Relaxed);
        let prepare = n >= 1 && room();
        CAN_PREPARE.store(prepare, Relaxed);
        let left = 2_000_000u64.saturating_sub(WAITED_US.load(Relaxed));
        if prepare && left > 0 && crate::pipeline::making() >= 4 {
            let elapsed =
                crate::pipeline::loading_slice(std::time::Duration::from_micros(left.min(24_000)));
            let us = elapsed.as_micros() as u64;
            let previous = WAITED_US.fetch_add(us, Relaxed);
            if us > 0 && (previous == 0 || previous / 100_000 != (previous + us) / 100_000) {
                tracing::info!(
                    waited_us = previous + us,
                    pending = crate::pipeline::making(),
                    "pipeline preparation during light frames"
                );
            }
        }
    } else {
        LIGHT_FRAMES.store(0, Relaxed);
        WAITED_US.store(0, Relaxed);
        CAN_PREPARE.store(false, Relaxed);
    }
}

pub(crate) fn loading() -> bool {
    enabled()
        && CAN_PREPARE.load(Relaxed)
        && light(
            crate::draw::drawn().saturating_sub(LAST_DRAWS.load(Relaxed)),
            crate::draw::dispatched().saturating_sub(LAST_DISPATCHES.load(Relaxed)),
        )
}

pub(crate) fn texture_slice() -> Option<(u64, u64)> {
    if !enabled() {
        return None;
    }
    if loading() {
        return Some((64, 16 << 20));
    }
    // Two recent fast presents leave room for a small upload toward a 50 ms frame.
    let elapsed = crate::host::now_ms().saturating_sub(LAST_PRESENT_MS.load(Relaxed));
    (FAST_FRAMES.load(Relaxed) >= 2 && elapsed < 32).then_some((3, 2 << 20))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speculation_needs_a_light_frame_and_both_memory_budgets() {
        const G: u64 = 1 << 30;
        assert!(light(1, 0) && !light(500, 1) && !light(1, 100));
        assert!(enough_host(6 * G, 7 * G));
        assert!(!enough_host(5 * G, 8 * G) && !enough_host(9 * G, 6 * G));
        assert!(video_room([8 * G, 5 * G, 8 * G, 2 * G]));
        assert!(!video_room([8 * G, 7 * G, 8 * G, 0]));
        assert!(!video_room([8 * G, 5 * G, 8 * G, 7 * G]));
        assert!(!video_room([0, 0, 0, 0]));
    }
}

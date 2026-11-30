//! The title's address-space reservations by the class of their console
//! protection (`victory-hle` xmem `XMemVirtualAlloc` tells each one).
//!
//! The title reserves big ranges for views of its physical pages, each with a
//! protection that says who reaches them on the console: GPU access without
//! CPU access (0x800, asked as 0x801), write-combined (0x400, as 0x2404), GPU
//! access cached (0x2000, as 0x2004), or plain CPU memory (0x4). A page seen
//! only through a GPU-only space is one no CPU code of the title reads or
//! writes: on the console an access there faults. So what shaders write
//! there needs no copy back into title memory for the title's sake. (After
//! VKtory's `viewspace.rs`, which places such pages in VRAM with no CPU
//! mapping.)
//!
//! Here only told, and used by diagnostics to see how much of the traffic
//! back from the card lands in each class (`copystat::readback`). The host
//! protection is the title's with the console bits dropped, as before.

use std::collections::BTreeMap;
use std::sync::RwLock;

/// Classes of a reservation, by its console protection.
pub(crate) const CPU_CACHED: usize = 0;
pub(crate) const GPU_ONLY: usize = 1;
pub(crate) const WRITE_COMBINED: usize = 2;
pub(crate) const GPU_CACHED: usize = 3;
/// Not in a reservation the title told of, asked as no access (the title
/// sets the protection later), or a range across two reservations.
pub(crate) const UNKNOWN: usize = 4;
pub(crate) const CLASSES: usize = 5;
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) const NAMES: [&str; CLASSES] = ["cpu_cached", "gpu_only", "write_combined", "gpu_cached", "unknown"];

/// Console protection bits: GPU access without CPU access, write-combined,
/// GPU access (cached).
const P_GPU_NO_CPU: u32 = 0x800;
const P_WRITE_COMBINE: u32 = 0x400;
const P_GPU: u32 = 0x2000;

/// The class of a reservation asked for with console protection `protect`.
pub(crate) fn class(protect: u32) -> usize {
    if protect & P_GPU_NO_CPU != 0 {
        GPU_ONLY
    } else if protect & P_WRITE_COMBINE != 0 {
        WRITE_COMBINED
    } else if protect & P_GPU != 0 {
        GPU_CACHED
    } else if protect & 0xff == 0x01 {
        UNKNOWN
    } else {
        CPU_CACHED
    }
}

/// Reservations: start -> (bytes, class).
static SPACES: RwLock<BTreeMap<usize, (usize, usize)>> = RwLock::new(BTreeMap::new());

/// The title reserved `[at, at + len)` with console protection `protect`
/// (`victory-hle` xmem). A reservation at the same start replaces the one
/// noted before (the title freed it and reserved again).
pub fn title_space_reserved(at: usize, len: usize, protect: u32) {
    if at == 0 || len == 0 {
        return;
    }
    let mut spaces = SPACES.write().unwrap_or_else(|e| e.into_inner());
    spaces.insert(at, (len, class(protect)));
}

fn class_in(spaces: &BTreeMap<usize, (usize, usize)>, at: usize) -> usize {
    match spaces.range(..=at).next_back() {
        Some((&start, &(len, class))) if at < start.saturating_add(len) => class,
        _ => UNKNOWN,
    }
}

/// The class of `[at, at + len)`: that of the reservation both ends lie in,
/// [`UNKNOWN`] if they lie in different ones or none.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn class_of(at: usize, len: usize) -> usize {
    if len == 0 {
        return UNKNOWN;
    }
    let spaces = SPACES.read().unwrap_or_else(|e| e.into_inner());
    let first = class_in(&spaces, at);
    let last = class_in(&spaces, at.saturating_add(len - 1));
    if first == last { first } else { UNKNOWN }
}

/// The class of the reservation `at` lies in, without waiting for the
/// table's lock ([`UNKNOWN`] while a reservation is being noted): for an
/// exception handler, which must not wait.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn class_now(at: usize) -> usize {
    match SPACES.try_read() {
        Ok(spaces) => class_in(&spaces, at),
        Err(std::sync::TryLockError::Poisoned(e)) => class_in(&e.into_inner(), at),
        Err(std::sync::TryLockError::WouldBlock) => UNKNOWN,
    }
}

/// Bytes reserved per class, and how many reservations.
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn census() -> [(u64, u64); CLASSES] {
    let spaces = SPACES.read().unwrap_or_else(|e| e.into_inner());
    let mut out = [(0u64, 0u64); CLASSES];
    for &(len, class) in spaces.values() {
        out[class].0 += 1;
        out[class].1 += len as u64;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_follow_the_console_protection() {
        assert_eq!(class(0x801), GPU_ONLY);
        assert_eq!(class(0x2404), WRITE_COMBINED);
        assert_eq!(class(0x2004), GPU_CACHED);
        assert_eq!(class(0x4), CPU_CACHED);
        assert_eq!(class(0x1), UNKNOWN);
    }

    #[test]
    fn ranges_take_the_class_of_their_reservation() {
        // Addresses no other test uses: the table is the process's.
        let gpu = 0x7a_0000_0000usize;
        let cpu = gpu + (1 << 30);
        title_space_reserved(gpu, 1 << 30, 0x801);
        title_space_reserved(cpu, 1 << 20, 0x4);
        assert_eq!(class_of(gpu, 64 << 10), GPU_ONLY);
        assert_eq!(class_of(gpu + (1 << 30) - 16, 16), GPU_ONLY);
        assert_eq!(class_of(cpu, 4), CPU_CACHED);
        // Across two reservations, outside them, or empty: unknown.
        assert_eq!(class_of(gpu + (1 << 30) - 16, 32), UNKNOWN);
        assert_eq!(class_of(cpu + (1 << 20), 4), UNKNOWN);
        assert_eq!(class_of(gpu, 0), UNKNOWN);
    }
}

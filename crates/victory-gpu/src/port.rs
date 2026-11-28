//! Renderer port #1: the title's 32-bit graphics heap as the card's own
//! memory (`VICTORY_PORT_CONSTANTS=1`, off by default).
//!
//! Adapted from `rodrion-vi` (`Belobug` / `gleaf-6`) for RX 580 + Windows 10/11:
//! - Uses `OpenExistingHeapFromFileMapping` (`ID3D12Device3`, supported on RX 580
//!   without `ID3D12Device13`) when `xmem` created a committed section, falling
//!   back to `From::Part` / `From::Region` on a dedicated `MapViewOfFile` view.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::Win32::System::Memory as mem;

use crate::inplace::{Placed, cover, is_section_committed, stretch};

const K64: u64 = 64 << 10;
const LOW: u64 = 1 << 32;
const MOST: u64 = 512 << 20;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_PORT_CONSTANTS").is_ok_and(|v| v.trim() == "1"))
}

struct Region {
    start: u64,
    end: u64,
    heap: ID3D12Heap,
    sec_base_offset: u64,
}

// SAFETY: D3D12 heaps are free-threaded.
unsafe impl Send for Region {}

static REGIONS: Mutex<Vec<Region>> = Mutex::new(Vec::new());
static BOUNDS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static STATS: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];

pub(crate) fn wanted(at: u64, len: u64) -> bool {
    on() && in_low_32bit(at, len)
}

#[inline]
fn in_low_32bit(at: u64, len: u64) -> bool {
    len > 0 && at.checked_add(len).is_some_and(|end| end <= LOW)
}

pub(crate) fn place_for(start: u64, len: u64, window: bool) -> Option<Placed> {
    if !wanted(start, len) {
        return None;
    }
    let host = crate::host::host()?;
    match place_in(&host.device, start, len) {
        Ok(placed) => {
            let n = STATS[2].fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 16 || n.is_power_of_two() {
                tracing::info!(
                    start = format_args!("{start:#x}"),
                    len,
                    window,
                    "renderer port 1: 32-bit graphics memory placed zero-copy on RX 580"
                );
            }
            Some(placed)
        }
        Err((at, why)) => {
            let n = STATS[at].fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 6 || n.is_power_of_two() {
                tracing::warn!(
                    start = format_args!("{start:#x}"),
                    len,
                    window,
                    why,
                    "renderer port 1: falling back to host copy"
                );
            }
            None
        }
    }
}

fn place_in(device: &ID3D12Device, start: u64, len: u64) -> Result<Placed, (usize, String)> {
    let at = start & !(K64 - 1);
    let end = (start + len.max(1)).next_multiple_of(K64);
    let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    let i = match regions.iter().position(|r| r.start <= at && end <= r.end) {
        Some(i) => i,
        None => {
            let region = open_region(device, at, end)?;
            regions.push(region);
            let n = regions.len() - 1;
            let r = &regions[n];
            STATS[0].fetch_add(1, Ordering::Relaxed);
            STATS[1].fetch_add(r.end - r.start, Ordering::Relaxed);
            bounds(&regions);
            n
        }
    };
    let region = &regions[i];
    let heap_offset = region.sec_base_offset + (at - region.start);
    let buffer = crate::inplace::place(device, &region.heap, heap_offset, end - at)
        .map_err(|e| (6, format!("no buffer placed in region: {e}")))?;
    // SAFETY: live placed buffer.
    let gpu = unsafe { buffer.GetGPUVirtualAddress() } + (start - at);
    Ok(Placed {
        buffer,
        heap: region.heap.clone(),
        gpu,
        bias: start - at,
    })
}

fn open_region(device: &ID3D12Device, at: u64, end: u64) -> Result<Region, (usize, String)> {
    let Some((first, bytes, section, offset)) = stretch(at as usize, (end - at) as usize) else {
        return Err((
            3,
            format!(
                "not one stretch of a section: {:?}",
                cover(at as usize, (end - at) as usize)
            ),
        ));
    };
    let (mut first, mut bytes, mut offset) = (first as u64, bytes as u64, offset);
    if first < LOW && first + bytes > LOW {
        bytes = LOW.saturating_sub(first);
    }
    if bytes > MOST {
        offset += at - first;
        (first, bytes) = (at, end - at);
    }
    if bytes > MOST {
        return Err((3, format!("{bytes:#x} bytes, over region cap")));
    }
    if first > at || first + bytes < end || offset % K64 != 0 {
        return Err((3, format!("stretch {first:#x}+{bytes:#x} does not cover ask")));
    }

    // Fast path for Windows 10 + RX 580 (`ID3D12Device3::OpenExistingHeapFromFileMapping`):
    // opens the `SEC_COMMIT` section directly with 0 extra VA views and 0 extra working set!
    if is_section_committed(section)
        && let Ok(heap) = crate::inplace::open(device, crate::inplace::From::Section(section))
    {
        tracing::info!(
            start = format_args!("{first:#x}"),
            bytes,
            section = format_args!("{section:#x}"),
            offset = format_args!("{offset:#x}"),
            "renderer port 1: committed 32-bit graphics section opened directly via OpenExistingHeapFromFileMapping"
        );
        return Ok(Region {
            start: first,
            end: first + bytes,
            heap,
            sec_base_offset: offset,
        });
    }

    // Fallback: dedicated `MapViewOfFile` view opened via `From::Part` or `From::Region`.
    let view = unsafe {
        mem::MapViewOfFile(
            section as _,
            mem::FILE_MAP_WRITE,
            (offset >> 32) as u32,
            offset as u32,
            bytes as usize,
        )
    }
    .Value as usize;
    if view == 0 {
        return Err((5, format!("MapViewOfFile failed: {}", std::io::Error::last_os_error())));
    }
    let unmap = || unsafe {
        mem::UnmapViewOfFile(mem::MEMORY_MAPPED_VIEW_ADDRESS { Value: view as *mut _ });
    };
    if !committed(view, bytes as usize) {
        unmap();
        return Err((4, "pages of stretch are not committed".to_owned()));
    }
    let opened = crate::inplace::open(device, crate::inplace::From::Part(view, bytes as usize))
        .or_else(|_| crate::inplace::open(device, crate::inplace::From::Region(view)));
    match opened {
        Ok(heap) => {
            tracing::info!(
                start = format_args!("{first:#x}"),
                bytes,
                view = format_args!("{view:#x}"),
                "renderer port 1: 32-bit graphics view opened as host heap"
            );
            Ok(Region {
                start: first,
                end: first + bytes,
                heap,
                sec_base_offset: 0,
            })
        }
        Err(e) => {
            unmap();
            Err((5, format!("refused by host: {e}")))
        }
    }
}

fn committed(at: usize, len: usize) -> bool {
    let mut here = at;
    while here < at + len {
        let mut info: mem::MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { mem::VirtualQuery(here as *const _, &mut info, size_of_val(&info)) } == 0
            || info.State != mem::MEM_COMMIT
        {
            return false;
        }
        here = (info.BaseAddress as usize).saturating_add(info.RegionSize);
    }
    true
}

fn bounds(regions: &[Region]) {
    let lo = regions.iter().map(|r| r.start).min().unwrap_or(0);
    let hi = regions.iter().map(|r| r.end).max().unwrap_or(0);
    BOUNDS[0].store(lo, Ordering::Relaxed);
    BOUNDS[1].store(hi, Ordering::Relaxed);
}

pub(crate) fn forget(at: usize, len: usize) {
    let (at, end) = (at as u64, (at as u64).saturating_add(len as u64));
    if BOUNDS[1].load(Ordering::Relaxed) <= at || BOUNDS[0].load(Ordering::Relaxed) >= end {
        return;
    }
    let mut regions = REGIONS.lock().unwrap_or_else(|e| e.into_inner());
    let before = regions.len();
    regions.retain(|r| r.end <= at || r.start >= end);
    STATS[7].fetch_add((before - regions.len()) as u64, Ordering::Relaxed);
    bounds(&regions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_memory_below_4_gib_is_eligible() {
        assert!(in_low_32bit(0x34e1_0000, 0xae0_0000));
        assert!(!in_low_32bit(0x34e1_0000, 0));
        assert!(!in_low_32bit(0xffff_0000, 0x2_0000));
        assert!(!in_low_32bit(0xe_1c80_0000, 0x1000));
    }
}

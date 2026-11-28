//! Host textures placed in reusable 64 MiB `ID3D12Heap`s instead of committed
//! one by one (`VICTORY_PLACEMENT_HEAPS`, on by default unless `=0`).
//!
//! Adapted from Marvisak/VIctory `11e9a544` & `rodrion-vi`:
//! - Creating 300 textures individually via `CreateCommittedResource` costs
//!   ~255 ms on AMD WDDM drivers and leaves ~230 MB per GB of system-RAM commit
//!   retained after release on RX 580 (`card_commit_probe`).
//! - Placing non-RT/DS/UAV textures (up to a quarter of a heap) inside 64 MiB
//!   `D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES` heaps reduces creation to
//!   ~3 ms and releases with 0 MB retained commit.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Bytes of one texture heap (64 MiB).
const HEAP: u64 = 64 << 20;
/// Empty heaps kept warm for incoming streaming bursts.
const SPARE: usize = 2;
/// Placement alignment of standard non-MSAA, non-RT/DS textures.
const ALIGN: u64 = 64 << 10;

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_PLACEMENT_HEAPS").is_none_or(|v| v != "0"))
}

/// Where a placed texture lies: heap id, byte offset, and byte size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Placement {
    heap: u64,
    offset: u64,
    size: u64,
}

impl Placement {
    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
}

struct Heap {
    heap: ID3D12Heap,
    id: u64,
    free: BTreeMap<u64, u64>,
}

#[derive(Default)]
struct Heaps {
    heaps: Vec<Heap>,
    next: u64,
    pending: Vec<(ID3D12Resource, Placement)>,
}

// SAFETY: D3D12 heaps and resources are free-threaded; guarded by `HEAPS` mutex.
unsafe impl Send for Heaps {}

static HEAPS: Mutex<Option<Heaps>> = Mutex::new(None);

fn take(free: &mut BTreeMap<u64, u64>, size: u64, align: u64) -> Option<u64> {
    let (&start, &len, at) = free.iter().find_map(|(s, l)| {
        let at = s.next_multiple_of(align);
        (at + size <= s + l).then_some((s, l, at))
    })?;
    free.remove(&start);
    if at > start {
        free.insert(start, at - start);
    }
    if at + size < start + len {
        free.insert(at + size, start + len - at - size);
    }
    Some(at)
}

fn give(free: &mut BTreeMap<u64, u64>, offset: u64, size: u64) {
    let (mut start, mut end) = (offset, offset + size);
    if let Some((&s, &l)) = free.range(..start).next_back()
        && s + l == start
    {
        free.remove(&s);
        start = s;
    }
    if let Some(&l) = free.get(&end) {
        free.remove(&end);
        end += l;
    }
    free.insert(start, end - start);
}

fn last_holder(resource: &ID3D12Resource) -> bool {
    // SAFETY: live COM object; AddRef + Release leaves refcount unchanged.
    unsafe {
        let raw = resource.as_raw();
        let unknown = &*(raw as *const *const windows::core::IUnknown_Vtbl);
        ((**unknown).AddRef)(raw);
        ((**unknown).Release)(raw) == 1
    }
}

impl Heaps {
    fn reap(&mut self) {
        let mut i = 0;
        while i < self.pending.len() {
            if last_holder(&self.pending[i].0) {
                let (_, p) = self.pending.swap_remove(i);
                if let Some(h) = self.heaps.iter_mut().find(|h| h.id == p.heap) {
                    give(&mut h.free, p.offset, p.size);
                }
            } else {
                i += 1;
            }
        }
        let empty = |h: &Heap| h.free.get(&0) == Some(&HEAP);
        let mut spare = 0;
        self.heaps.retain(|h| {
            if !empty(h) {
                return true;
            }
            spare += 1;
            spare <= SPARE
        });
    }

    fn allocate(&mut self, device: &ID3D12Device, size: u64, align: u64) -> Option<(ID3D12Heap, Placement)> {
        for h in &mut self.heaps {
            if let Some(offset) = take(&mut h.free, size, align) {
                return Some((h.heap.clone(), Placement { heap: h.id, offset, size }));
            }
        }
        let desc = D3D12_HEAP_DESC {
            SizeInBytes: HEAP,
            Properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            Alignment: ALIGN,
            Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
        };
        let mut heap: Option<ID3D12Heap> = None;
        // SAFETY: plain heap creation on live device.
        unsafe { device.CreateHeap(&desc, &mut heap) }.ok()?;
        let heap = heap?;
        crate::host::name(&heap, || "texture placement heap (64 MiB)".into());
        let id = self.next;
        self.next += 1;
        let mut free = BTreeMap::new();
        free.insert(0, HEAP);
        let offset = take(&mut free, size, align)?;
        self.heaps.push(Heap {
            heap: heap.clone(),
            id,
            free,
        });
        Some((heap, Placement { heap: id, offset, size }))
    }
}

pub(crate) fn fits(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> bool {
    const USES: i32 = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0
        | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0
        | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0
        | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS.0;
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
        || desc.Flags.0 & USES != 0
        || desc.SampleDesc.Count > 1
    {
        return false;
    }
    // SAFETY: plain allocation info query.
    let info = unsafe { device.GetResourceAllocationInfo(0, &[*desc]) };
    info.SizeInBytes != u64::MAX && info.SizeInBytes <= HEAP / 4 && info.Alignment <= ALIGN
}

pub(crate) fn place(device: &ID3D12Device, desc: &D3D12_RESOURCE_DESC) -> Option<(ID3D12Heap, Placement)> {
    // SAFETY: plain allocation info query.
    let info = unsafe { device.GetResourceAllocationInfo(0, &[*desc]) };
    let size = info.SizeInBytes.next_multiple_of(ALIGN);
    let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
    let heaps = heaps.get_or_insert_with(Heaps::default);
    heaps.reap();
    heaps.allocate(device, size, info.Alignment.max(ALIGN))
}

pub(crate) fn unplace(p: Placement) {
    let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = heaps.as_mut().and_then(|hs| hs.heaps.iter_mut().find(|h| h.id == p.heap)) {
        give(&mut h.free, p.offset, p.size);
    }
}

pub(crate) fn free(resource: ID3D12Resource, p: Placement) {
    let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(h) = heaps.as_mut() {
        h.pending.push((resource, p));
        h.reap();
    }
}

pub(crate) fn free_bytes() -> u64 {
    let mut heaps = HEAPS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(h) = heaps.as_mut() else {
        return 0;
    };
    h.reap();
    h.heaps.iter().flat_map(|h| h.free.values()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_is_reused_only_once_nothing_holds_its_texture() {
        use windows::Win32::Graphics::Dxgi::Common::*;
        let Some(host) = crate::host::host() else {
            return;
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256,
            Height: 256,
            DepthOrArraySize: 1,
            MipLevels: 9,
            Format: DXGI_FORMAT_BC1_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        assert!(fits(&host.device, &desc));
        let (heap, first) = place(&host.device, &desc).unwrap();
        let mut tex: Option<ID3D12Resource> = None;
        unsafe {
            host.device
                .CreatePlacedResource(
                    &heap,
                    first.offset(),
                    &desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &mut tex,
                )
                .unwrap();
        }
        let tex = tex.unwrap();
        let held = tex.clone();
        free(tex, first);
        let (_, second) = place(&host.device, &desc).unwrap();
        assert_ne!((second.heap, second.offset), (first.heap, first.offset));
        unplace(second);
        drop(held);
        let (_, third) = place(&host.device, &desc).unwrap();
        assert_eq!((third.heap, third.offset), (first.heap, first.offset));
        unplace(third);
    }
}

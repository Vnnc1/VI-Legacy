//! One-way placement of small buffers. Each physical range is used once.
//! A descriptor or command list may outlive both its Shadow and the current heap.
use std::sync::{Mutex, OnceLock};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::GUID;

const HEAP_BYTES: u64 = 8 << 20;
const OWNER: GUID = GUID::from_u128(0x689ebbd7_52d8_49fe_b501_221b7a2723df);

#[derive(Default)]
pub(super) struct BufferHeaps {
    local: Mutex<Option<(ID3D12Heap, u64)>>,
    shared: Mutex<Option<(ID3D12Heap, u64)>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    #[test]
    fn buffers_retain_their_own_range_after_heap_rotation() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let pool = BufferHeaps::default();
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: HEAP_BYTES / 4,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ..Default::default()
        };
        let local = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let shared = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        };
        let buffers: Vec<_> = (0..5)
            .map(|_| {
                (
                    pool.place(&host.device, &shared, &desc)
                        .expect("shared placement"),
                    pool.place(&host.device, &local, &desc)
                        .expect("local placement"),
                )
            })
            .collect();
        drop(pool);
        let write = host.new_list().unwrap();
        let back = host.read_back_buffer(80).unwrap();
        for (i, (source, dest)) in buffers.iter().enumerate() {
            let mut ptr = std::ptr::null_mut();
            // SAFETY: the source is CPU visible, the destination has 16 bytes
            // at this offset, and both resources live through execution.
            unsafe {
                source.Map(0, None, Some(&mut ptr)).unwrap();
                ptr.cast::<u8>().write_bytes(i as u8 + 1, 16);
                source.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 16 }));
                write.list.CopyBufferRegion(dest, 32, source, 0, 16);
            }
        }
        write.close();
        host.execute(&[&write]);
        let read = host.new_list().unwrap();
        for (i, (_, dest)) in buffers.iter().enumerate() {
            unsafe {
                read.list
                    .CopyBufferRegion(&back, (16 * i) as u64, dest, 32, 16)
            };
        }
        read.close();
        host.execute(&[&read]);
        let mut ptr = std::ptr::null_mut();
        unsafe {
            back.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 80 }), Some(&mut ptr))
                .unwrap();
            for (i, chunk) in std::slice::from_raw_parts(ptr.cast::<u8>(), 80)
                .chunks_exact(16)
                .enumerate()
            {
                assert_eq!(chunk, &[i as u8 + 1; 16]);
            }
            back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        }
    }
}

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_BUFFER_HEAPS").is_some_and(|v| v == "1"))
}

impl BufferHeaps {
    pub(super) fn place(
        &self,
        device: &ID3D12Device,
        properties: &D3D12_HEAP_PROPERTIES,
        desc: &D3D12_RESOURCE_DESC,
    ) -> Option<ID3D12Resource> {
        if desc.Width > HEAP_BYTES / 4 {
            return None;
        }
        let slot = if properties.Type == D3D12_HEAP_TYPE_DEFAULT {
            &self.local
        } else {
            &self.shared
        };
        // SAFETY: the host supplies a complete, row-major buffer description.
        let layout = unsafe { device.GetResourceAllocationInfo(0, &[*desc]) };
        if layout.SizeInBytes == 0
            || layout.SizeInBytes > HEAP_BYTES / 4
            || !layout.Alignment.is_power_of_two()
            || layout.Alignment > D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64
        {
            return None;
        }
        let mut current = slot.lock().unwrap_or_else(|e| e.into_inner());
        if current.as_ref().is_none_or(|(_, end)| {
            end.next_multiple_of(layout.Alignment) + layout.SizeInBytes > HEAP_BYTES
        }) {
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: HEAP_BYTES,
                Properties: *properties,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                ..Default::default()
            };
            let mut heap = None;
            unsafe { device.CreateHeap(&desc, &mut heap) }.ok()?;
            *current = Some((heap?, 0));
            #[cfg(feature = "diagnostics")]
            crate::copystat::scene::allocated(
                if properties.Type == D3D12_HEAP_TYPE_DEFAULT {
                    "local_heap"
                } else {
                    "shared_heap"
                },
                HEAP_BYTES,
            );
        }
        let (heap, end) = current.as_mut()?;
        let offset = end.next_multiple_of(layout.Alignment);
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: distinct, aligned ranges, never recycled. Each resource
        // holds a COM reference to its heap until its own last reference goes.
        unsafe {
            device.CreatePlacedResource(
                &*heap,
                offset,
                desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut resource,
            )
        }
        .ok()?;
        let resource = resource?;
        unsafe { resource.SetPrivateDataInterface(&OWNER, &*heap) }.ok()?;
        *end = offset + layout.SizeInBytes;
        Some(resource)
    }
}

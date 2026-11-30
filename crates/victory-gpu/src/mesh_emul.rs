//! Host GPU scratch buffers and command-recording helpers for SM 6.5 software
//! mesh-shader emulation (`victory_shader::emit::emulate_mesh`).

use std::sync::OnceLock;

use victory_shader::emit::{MESH_CTRL_ARGS_OFFSET, MESH_IDX_CAP, MESH_VTX_CAP_DWORDS};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT;

use crate::host::{HostList, host, name, transition};

pub(crate) struct MeshScratch {
    pub(crate) ctrl_buf: ID3D12Resource,
    pub(crate) vtx_buf: ID3D12Resource,
    pub(crate) idx_buf: ID3D12Resource,
    init_upload: ID3D12Resource,
    pub(crate) ctrl_gpu: u64,
    pub(crate) vtx_gpu: u64,
    pub(crate) idx_gpu: u64,
}

// SAFETY: D3D12 resources are free-threaded.
unsafe impl Send for MeshScratch {}
// SAFETY: as above.
unsafe impl Sync for MeshScratch {}

const INIT_BYTES: u64 = 36;

/// Control blocks in the ring of [`lean`]: each emulated draw of a list uses
/// the next one, zeroed with all of them at the list's first such draw (and
/// when the ring comes round), instead of a copy and two barriers of its own.
const RING: u32 = 256;
/// Bytes of one control block (the cursor and the draw's arguments, 36 of
/// them used).
const BLOCK: u64 = 64;

/// Whether emulated mesh draws record fewer barriers (`VICTORY_MESH_LEAN=1`;
/// off by default). Each draw was a copy resetting the control block, then
/// four batches of barriers: to UAV, after the copy, from the compute
/// pre-pass to the draw's read states, and back to `COMMON`; on GCN a
/// barrier between compute and graphics drains the pipe. With 4,200 such
/// draws a frame they were 75% of the card's time (2026-11-30, timing run).
/// Here a draw takes a zeroed block of a ring ([`RING`]) and leaves the
/// scratch buffers in their read states; the next draw moves them straight
/// to UAV, and the list returns them to `COMMON` before it closes
/// ([`settle`]). Two batches a draw, in the same order of commands.
pub(crate) fn lean() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_MESH_LEAN").is_some_and(|v| v == "1"))
}

/// The GPU address of the control block the list's current emulated draw
/// uses (the only one without [`lean`]).
pub(crate) fn ctrl_gpu(list: &HostList, s: &MeshScratch) -> u64 {
    s.ctrl_gpu + u64::from(list.mesh_block()) * BLOCK
}

pub(crate) fn scratch() -> Option<&'static MeshScratch> {
    static SCRATCH: OnceLock<Option<MeshScratch>> = OnceLock::new();
    SCRATCH.get_or_init(make).as_ref()
}

fn make() -> Option<MeshScratch> {
    let h = host()?;
    let vtx_bytes = u64::from(MESH_VTX_CAP_DWORDS) * 4;
    let idx_bytes = u64::from(MESH_IDX_CAP) * 4;
    let ctrl_buf = h.uav_buffer(u64::from(RING) * BLOCK)?;
    let vtx_buf = h.uav_buffer(vtx_bytes)?;
    let idx_buf = h.uav_buffer(idx_bytes)?;
    let (init_upload, ptr) = h.upload_buffer(u64::from(RING) * BLOCK)?;
    name(&ctrl_buf, || "mesh emul ctrl".into());
    name(&vtx_buf, || "mesh emul vertices".into());
    name(&idx_buf, || "mesh emul indices".into());
    name(&init_upload, || "mesh emul init".into());
    // Bytes 0..16: `[vtx_cursor=0, 0, 0, 0]`.
    // Bytes 16..36: `D3D12_DRAW_INDEXED_ARGUMENTS { IndexCountPerInstance: 0,
    // InstanceCount: 1, StartIndexLocation: 0, BaseVertexLocation: 0,
    // StartInstanceLocation: 0 }`.
    let words: [u32; 9] = [0, 0, 0, 0, 0, 1, 0, 0, 0];
    // Every block of the ring starts so ([`lean`]).
    for block in 0..RING as usize {
        // SAFETY: `upload_buffer` handed back `RING * BLOCK` writable bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), ptr.add(block * BLOCK as usize), size_of_val(&words));
        }
    }
    // SAFETY: live D3D12 buffer resources.
    let (ctrl_gpu, vtx_gpu, idx_gpu) = unsafe {
        (
            ctrl_buf.GetGPUVirtualAddress(),
            vtx_buf.GetGPUVirtualAddress(),
            idx_buf.GetGPUVirtualAddress(),
        )
    };
    tracing::info!(
        vtx_mb = vtx_bytes >> 20,
        idx_mb = idx_bytes >> 20,
        "SM 6.5 software mesh-shader scratch buffers allocated"
    );
    Some(MeshScratch {
        ctrl_buf,
        vtx_buf,
        idx_buf,
        init_upload,
        ctrl_gpu,
        vtx_gpu,
        idx_gpu,
    })
}

fn uav_barrier(resource: &ID3D12Resource) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                // SAFETY: borrowed pointer, never released by the barrier.
                pResource: unsafe { std::mem::transmute_copy(resource) },
            }),
        },
    }
}

/// Resets `ctrl_buf` and transitions `ctrl_buf`, `vtx_buf`, `idx_buf` from
/// `COMMON` into `UNORDERED_ACCESS` ahead of the emulated mesh compute pass.
pub(crate) fn begin_compute(list: &HostList, s: &MeshScratch) {
    if lean() {
        begin_lean(list, s);
        return;
    }
    let l = &list.list;
    // SAFETY: open command list and live scratch resources resting in COMMON.
    unsafe {
        l.ResourceBarrier(&[
            transition(&s.ctrl_buf, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST),
            transition(
                &s.vtx_buf,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ),
            transition(
                &s.idx_buf,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ),
        ]);
        l.CopyBufferRegion(&s.ctrl_buf, 0, &s.init_upload, 0, INIT_BYTES);
        l.ResourceBarrier(&[transition(
            &s.ctrl_buf,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        )]);
    }
}

/// [`begin_compute`] with [`lean`]: the list's next control block; the
/// buffers move to UAV from where the last draw left them, in one batch,
/// with the ring zeroed first when the list starts it or comes round.
fn begin_lean(list: &HostList, s: &MeshScratch) {
    let l = &list.list;
    let block = list.next_mesh_block(RING);
    let read = list.take_mesh_read();
    let (ctrl, vtx, idx) = if read {
        (
            D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            D3D12_RESOURCE_STATE_INDEX_BUFFER,
        )
    } else {
        (D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COMMON)
    };
    let uav = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
    // SAFETY: open command list and live scratch resources in the states
    // this list left them in.
    unsafe {
        if block == 0 {
            l.ResourceBarrier(&[
                transition(&s.ctrl_buf, ctrl, D3D12_RESOURCE_STATE_COPY_DEST),
                transition(&s.vtx_buf, vtx, uav),
                transition(&s.idx_buf, idx, uav),
            ]);
            l.CopyBufferRegion(&s.ctrl_buf, 0, &s.init_upload, 0, u64::from(RING) * BLOCK);
            l.ResourceBarrier(&[transition(&s.ctrl_buf, D3D12_RESOURCE_STATE_COPY_DEST, uav)]);
        } else {
            l.ResourceBarrier(&[
                transition(&s.ctrl_buf, ctrl, uav),
                transition(&s.vtx_buf, vtx, uav),
                transition(&s.idx_buf, idx, uav),
            ]);
        }
    }
}

/// With [`lean`]: returns the scratch buffers to `COMMON` if the list's
/// last emulated draw left them in their read states. Before the list
/// closes (the next list assumes `COMMON`), and before anything else of
/// ours reads them.
pub(crate) fn settle(list: &HostList) {
    if !list.take_mesh_read() {
        return;
    }
    if let Some(s) = scratch() {
        abort_graphics(list, s);
    }
}

/// Transitions `ctrl_buf`, `vtx_buf`, `idx_buf` from `UNORDERED_ACCESS` into
/// their graphics read states (`INDIRECT_ARGUMENT`, `NON_PIXEL_SHADER_RESOURCE`,
/// `INDEX_BUFFER`) and binds the index buffer + triangle-list topology.
pub(crate) fn compute_to_graphics(list: &HostList, s: &MeshScratch) {
    let l = &list.list;
    let ibv = D3D12_INDEX_BUFFER_VIEW {
        BufferLocation: s.idx_gpu,
        SizeInBytes: MESH_IDX_CAP * 4,
        Format: DXGI_FORMAT_R32_UINT,
    };
    // SAFETY: open command list and live scratch resources in UNORDERED_ACCESS.
    unsafe {
        l.ResourceBarrier(&[
            uav_barrier(&s.ctrl_buf),
            uav_barrier(&s.vtx_buf),
            uav_barrier(&s.idx_buf),
            transition(
                &s.ctrl_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            ),
            transition(
                &s.vtx_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            ),
            transition(
                &s.idx_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_INDEX_BUFFER,
            ),
        ]);
        l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        l.IASetIndexBuffer(Some(&ibv));
    }
}

/// Executes the indirect indexed draw from `ctrl_buf + 16` and returns all
/// scratch buffers to `COMMON` for the next emulated mesh draw.
pub(crate) fn finish_graphics(
    list: &HostList,
    s: &MeshScratch,
    indexed_sig: &ID3D12CommandSignature,
) {
    let l = &list.list;
    // SAFETY: open command list, live signature and scratch buffers.
    unsafe {
        l.ExecuteIndirect(
            indexed_sig,
            1,
            &s.ctrl_buf,
            u64::from(list.mesh_block()) * BLOCK + u64::from(MESH_CTRL_ARGS_OFFSET),
            None::<&ID3D12Resource>,
            0,
        );
    }
    if lean() {
        // Left in the read states: the next draw, or the list's close, moves them.
        list.set_mesh_read();
    } else {
        abort_graphics(list, s);
    }
}

/// Read the indirect arguments and a prefix of each output after the indexed draw.
#[cfg(feature = "diagnostics")]
pub(crate) fn capture_output(
    list: &HostList,
    s: &MeshScratch,
    pipeline: &str,
    indirect_args: Option<(&ID3D12Resource, u64)>,
    decoration: bool,
) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    static ENABLED: OnceLock<bool> = OnceLock::new();
    let frame = crate::queue::presented() + 1;
    let (prefix, n) = if decoration {
        static MATERIAL: AtomicUsize = AtomicUsize::new(0);
        let n = MATERIAL.fetch_add(1, Ordering::Relaxed);
        if n >= 4 { return; }
        (format!("material-mesh-{frame}-{n:02}"), n)
    } else {
        if !*ENABLED.get_or_init(|| std::env::var_os("VICTORY_MESH_OUTPUT_PROBE").is_some_and(|v| v == "1"))
            || !crate::capture::target_frame(frame) { return; }
        // `VICTORY_MESH_PROBE_ONLY=<hash>,...`: only the draws of pipelines
        // that name one of these shaders.
        static ONLY: OnceLock<Vec<String>> = OnceLock::new();
        let only = ONLY.get_or_init(|| std::env::var("VICTORY_MESH_PROBE_ONLY").unwrap_or_default()
            .split(',').map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).collect());
        if !only.is_empty() && !only.iter().any(|h| pipeline.contains(h.as_str())) {
            return;
        }
        static MAX: OnceLock<usize> = OnceLock::new();
        let max = *MAX.get_or_init(|| std::env::var("VICTORY_MESH_PROBE_MAX").ok()
            .and_then(|v| v.parse().ok()).unwrap_or(32));
        // Counted per frame, so several listed frames each get samples.
        static AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if AT.swap(frame, Ordering::Relaxed) != frame {
            COUNT.store(0, Ordering::Relaxed);
        }
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        if n >= max { return; }
        (format!("mesh-{frame}-{n:02}"), n)
    };
    tracing::info!(frame, sample = n, pipeline, "capturing emulated mesh output");
    // The copies below take the outputs from `COMMON`.
    settle(list);
    if let Some((args, offset)) = indirect_args {
        let indirect = D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT;
        let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
        // SAFETY: indirect::bound leaves the clamped argument buffer in INDIRECT_ARGUMENT.
        unsafe { list.list.ResourceBarrier(&[transition(args, indirect, copy)]) };
        crate::capture::draw_buffer(list, format!("{prefix}-dispatch"), args, offset, 12);
        // SAFETY: the caller will return the argument buffer to its resting state.
        unsafe { list.list.ResourceBarrier(&[transition(args, copy, indirect)]) };
    }
    for (kind, source, len) in [
        ("args", &s.ctrl_buf, u64::from(list.mesh_block()) * BLOCK + 36),
        ("indices", &s.idx_buf, 256 * 1024),
        ("vertices", &s.vtx_buf, 1024 * 1024),
    ] {
        let common = D3D12_RESOURCE_STATE_COMMON;
        let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
        // SAFETY: finish_graphics restored COMMON on each live output.
        unsafe { list.list.ResourceBarrier(&[transition(source, common, copy)]) };
        crate::capture::draw_buffer(list, format!("{prefix}-{kind}"), source, 0, len);
        // SAFETY: draw_buffer only reads the selected region.
        unsafe { list.list.ResourceBarrier(&[transition(source, copy, common)]) };
    }
}

/// Restore the scratch state even when binding the graphics PSO failed.
pub(crate) fn abort_graphics(list: &HostList, s: &MeshScratch) {
    // SAFETY: begin_graphics put each live buffer into this read state.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(
                &s.ctrl_buf,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
                D3D12_RESOURCE_STATE_COMMON,
            ),
            transition(
                &s.vtx_buf,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            ),
            transition(
                &s.idx_buf,
                D3D12_RESOURCE_STATE_INDEX_BUFFER,
                D3D12_RESOURCE_STATE_COMMON,
            ),
        ]);
    }
}

/// Aborts an emulated mesh draw after [`begin_compute`] if binding failed,
/// returning all scratch buffers cleanly to `COMMON`.
pub(crate) fn abort_compute(list: &HostList, s: &MeshScratch) {
    // SAFETY: open command list and live scratch resources in UNORDERED_ACCESS.
    unsafe {
        list.list.ResourceBarrier(&[
            transition(
                &s.ctrl_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            ),
            transition(
                &s.vtx_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            ),
            transition(
                &s.idx_buf,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COMMON,
            ),
        ]);
    }
}

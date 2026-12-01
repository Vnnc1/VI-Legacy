//! Draws on the host GPU (decision 0007, step 3). A list keeps the state
//! the title sets for its draws (pipeline, descriptor heaps, root
//! arguments, vertex and index buffers, targets); each draw then brings the
//! host list up to date: the host pipeline and our root signature, the
//! user data the translated shaders read, the host copies of the buffers
//! and descriptors they read, and the states of the textures involved.
//! State the host keeps across draws (viewports, scissors, blend factor,
//! stencil reference, topology, targets) is set on the host list as the
//! title sets it.

use std::sync::atomic::{AtomicU64, Ordering};

use victory_shader::{ResourceType, RootType, UsedResource};

use crate::descriptor::View;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::core::Interface;

use crate::host::HostList;
use crate::object::This;
use crate::pipeline::host::HostPipeline;

// Indices read by the corresponding pixel shader from table 0 + 0xac0,
// relative to the byte offset in graphics root 4, dword 1.
fn material_fields(shader: &str) -> Option<(&'static [usize], bool)> {
    let (words, ped): (&[usize], bool) = match shader {
        "09eb0a73df63b87d" | "b0e293b1b8fa5a77" => (&[0, 1, 3, 4, 5], false),
        "53b1f64ee07ecce4" | "78024f1b6bbce527" => (&[0, 1, 2, 3, 4], false),
        "b8df138593588098" => (&[0, 1, 3, 4, 5, 6], false),
        "94d281151ca58b4f" | "818a9a0ec6a53abb" => (&[2], true),
        "398971d1222d8f95" => (&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11], true),
        "6695d7f5e3f6d351" => (&[0, 1, 2, 3, 4, 5, 6, 7, 8], true),
        "7fe75645c406cac6" | "9106dcae9c22bb51" | "a402e650d0acbc92" => (&[0, 1, 2, 3, 4, 5, 6], true),
        _ => return None,
    };
    Some((words, ped))
}

/// Verified fields in the same material record for terrain, foliage and opaque props.
fn world_fields(shader: &str) -> Option<&'static [usize]> {
    match shader {
        "d9fcb8a4425fc59b" | "43fc2af1f70920f1" |
        "64ea0f3428db6a24" | "6539386abadf88c7" => Some(&[0, 1, 2]),
        "271a87c54ac648a5" => Some(&[0, 1, 3, 4]),
        "6590393ed93ff071" | "43e24028d4a1faef" |
        "47ec43235084505f" | "b8e4a3f98d0d271e" => Some(&[0, 1, 3, 4, 5]),
        "794198ca2f7c9b67" => Some(&[0, 1, 3, 4, 5, 6]),
        "4a45195a99ac14f7" => Some(&[0, 1, 2, 3, 4]),
        _ => None,
    }
}

/// A root argument as the title set it.
#[derive(Debug, Clone, Default)]
enum Root {
    #[default]
    None,
    /// A descriptor table's first descriptor (an address in a heap).
    Table(u64),
    Constants(Vec<u32>),
    /// A root view's GPU address.
    View(u64),
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct VertexView {
    address: u64,
    size: u32,
    stride: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct IndexView {
    address: u64,
    size: u32,
    format: u32,
}

/// Host states of a depth target, and of a texture shaders read.
const DEPTH_WRITE: u32 = 0x10;
const DEPTH_READ: u32 = 0x20;
const SHADER_RESOURCE: u32 = 0x40 | 0x80;

thread_local! {
    /// While a draw is prepared (`State::bind`, then its targets' states):
    /// the depth target the draw only tests (0: none, or one it writes),
    /// and whether a view its shaders read is of that same texture.
    static TESTED_DEPTH: std::cell::Cell<(usize, bool)> =
        const { std::cell::Cell::new((0, false)) };
    /// While a stage's tables are walked (`State::tables`): whether that
    /// stage's shader can store to buffers (`Translated::stores`).
    static STORES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// While `State::early_textures` runs the texture pass: the
    /// milliseconds and the bytes that run may take, in place of the
    /// pass's own per frame.
    static PASS_BUDGET: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

/// The milliseconds of every frame the pass that uploads textures picked
/// by index takes before a shader that picks by index has asked for it
/// (`VICTORY_EARLY_TEXTURES_MS`, 12; 0: never, as before), and the
/// milliseconds it may take just before a draw of the title's decoration
/// bake (`VICTORY_BAKE_TEXTURES_MS`, 1500; 0: nothing special).
///
/// The pass ran only from the first world frame on, where it met some
/// 24,000 slots at once and needed 60-80 frames for them. The title bakes
/// its characters' skin and decorations into textures of its own while it
/// loads, 159-1,165 frames before that (runs 156-174), with a pixel shader
/// that picks its sources by index: whatever was not on the card then was
/// baked as nothing, once, for the run. On the console a texture is there
/// when its bytes are.
fn early_budgets() -> (u64, u64) {
    static MS: std::sync::OnceLock<(u64, u64)> = std::sync::OnceLock::new();
    *MS.get_or_init(|| {
        let ms = |name: &str, default: u64| {
            std::env::var(name).ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(default)
        };
        (ms("VICTORY_EARLY_TEXTURES_MS", 12), ms("VICTORY_BAKE_TEXTURES_MS", 1500))
    })
}

/// The pixel shaders of the title's multi-layer atlas bake pass, identified
/// by the first 16 hex digits of their container BLAKE3 hash. They draw into
/// a 256x256 corner of 2048x2048 targets and name no texture in a table.
const BAKE_PIXEL_SHADERS: [&str; 4] =
    ["c0a7fe77b1862e10", "0d1575a396dfe513", "b7cfd8dda91ebb6b", "280967ad158cee0b"];

/// The family of [`State::decoration_texture_slots`] for a bake pixel
/// shader recognised by what it reads rather than by hash ([`bake_tables`]).
const BAKE_GENERIC: usize = BAKE_PIXEL_SHADERS.len();

/// Where a pixel shader of the decoration bake finds what it samples: the
/// root slot of its one table and, in that table, the dword offsets of its
/// buffer of 304-byte records and of its constants.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BakeTables {
    slot: u8,
    records: u32,
    constants: u32,
}

/// [`BakeTables`] of `p`, if its pixel shader reads through tables only a
/// buffer of 304-byte records and a constant buffer, in one table: the
/// title's bake programs (hundreds of them; the four of
/// `BAKE_PIXEL_SHADERS` are among them). Their constants name up to five
/// textures by view heap index and the records they walk five more each.
/// `VICTORY_BAKE_ANY=0` keeps to the four known by hash.
/// After victory-ka1qux 08bb7e6 (fxceless/victory-fork PR #1264, UwUCammie).
fn bake_tables(p: &HostPipeline) -> Option<BakeTables> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("VICTORY_BAKE_ANY").is_none_or(|v| v != "0")) {
        return None;
    }
    thread_local! {
        static KNOWN: std::cell::RefCell<std::collections::HashMap<String, Option<BakeTables>>> =
            std::cell::RefCell::new(std::collections::HashMap::new());
    }
    let stage = p.stages.iter().find(|s| s.shader.stage == "pixel")?;
    let read = || {
        let mut tabled = stage.translated().used.iter().filter(|u| u.root == RootType::Table);
        let (a, b) = (tabled.next()?, tabled.next()?);
        if tabled.next().is_some() {
            return None;
        }
        let (records, constants) = if a.kind == ResourceType::Srv { (a, b) } else { (b, a) };
        (records.kind == ResourceType::Srv
            && records.stride == 304
            && constants.kind == ResourceType::Cbv
            && records.slot == constants.slot)
            .then_some(BakeTables {
                slot: records.slot,
                records: records.table_offset_dwords,
                constants: constants.table_offset_dwords,
            })
    };
    KNOWN.with_borrow_mut(|known| match known.get(stage.shader.hash.as_str()) {
        Some(&t) => t,
        None => {
            let t = read();
            known.insert(stage.shader.hash.clone(), t);
            t
        }
    })
}

/// Since the start: early runs of the texture pass, and those of them
/// made for a bake draw.
pub(crate) static EARLY_TEXTURE_PASSES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether a buffer range a shader names through an unordered access view
/// is given to shaders as written (snapshot before the submission, compare
/// and write back after) only if that shader's code can store to buffers.
/// The title binds buffers its shaders only read through such views, and
/// every range declared costs a snapshot and a compare of its bytes: 3.97
/// GB a frame in 31 submissions, 0.49 s of snapshots and 0.28 s of
/// comparing (run 28). On by default; `VICTORY_WRITE_SKIP=0` declares
/// every such range, as before.
fn write_skip() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_WRITE_SKIP").is_none_or(|v| v != "0"))
}

/// A run of indirect records clamped in one pass ([`windows`]): the host
/// copy they came from (its number), their kind and stride, the offset of
/// the first in that copy, how many, and the list's scratch buffer that
/// holds them clamped, record `i` at `i * step`.
#[derive(Clone)]
struct Window {
    copy: u64,
    kind: u32,
    stride: u32,
    /// How far apart the records are in the copy, and in the scratch
    /// buffer: what the title walks them by ([`windows`]).
    step: u32,
    base: u64,
    records: u32,
    scratch: ID3D12Resource,
}

/// The most records clamped in one pass ([`windows`]).
const WINDOW_MOST: u64 = 64;

/// Whether indirect draws that read record after record of one argument
/// buffer are clamped a window at a time (`VICTORY_INDIRECT_WINDOW=1`; off
/// by default).
///
/// The title issues its mesh draws one record per call, each from the next
/// slot of the same argument buffer: 3,460 a frame in gameplay, and before
/// each our clamp ran as a compute dispatch of its own between two waits,
/// so the card went from drawing to compute and back for every record. In
/// the timing run of the lit scene (run 79) a shadow draw of next to
/// nothing cost 14-16 microseconds, 4,126 records a frame.
///
/// With the switch, when a draw asks for a record a short step after the
/// one drawn before, the clamp takes that record and the ones that step
/// apart after it (16, then twice as many each time, [`WINDOW_MOST`] at
/// most, never past the buffer) into
/// the list's scratch buffer in one pass, and the draws that follow read
/// their record there with no pass of ours, until one of these: a compute
/// dispatch, a direct draw, an indirect call with a count buffer or more
/// than one record, a draw whose shaders can store to buffers, a record
/// outside the window, another host list.
///
/// The step is the one the title is seen to take, not the stride its
/// command signature names: it draws one record a call, for which the
/// stride means nothing, and the title names 12 bytes (the three
/// words of a mesh dispatch) for records it keeps 32 bytes apart (2,173 of
/// a frame's 3,349 mesh records in run 87's listed frame; 283 are 16
/// apart, which ends a window). Walked by the named stride the window
/// never opened: run 87, with the switch, still clamped 5,068 records a
/// frame one at a time.
///
/// What it costs the guard against garbage records: nothing against a
/// hang (every record is bounded as before and charged to the list's
/// budget as before), but the budget is charged when a window is clamped,
/// so also for records of the window's tail that are never drawn. Those
/// hold garbage in this title (slots of all ones: run 93 spent lists'
/// budgets on them and emptied the draws after), so in a window a record
/// that asks for more than can run is left empty and charges nothing
/// (`crate::indirect::bound_ahead`); a tail record that looks real is
/// charged what it asks, a few thousand of 2^27. And arguments the title's CPU side changes are seen as
/// before, at the next submission.
fn windows() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_INDIRECT_WINDOW").is_some_and(|v| v == "1"))
}

/// What one title list has set, and what its host list was last given.
#[derive(Default)]
pub(crate) struct State {
    pipeline: usize,
    /// View heap, sampler heap.
    heaps: [usize; 2],
    graphics: Vec<Root>,
    compute: Vec<Root>,
    vertex: [VertexView; 32],
    index: IndexView,
    /// Bound render target and depth resources, for their host states.
    targets: Vec<usize>,
    /// Resource actually bound at color slot zero, including a null slot.
    color0: usize,
    color1: usize,
    color0_srgb: bool,
    depth: usize,
    /// The host state the bound depth view needs ([`depth_state`]).
    depth_state: u32,
    /// The title's primitive topology (the host's may differ).
    topology: u32,
    /// What the title set that goes straight onto the host list, kept for
    /// the host list that continues this one after a cut ([`State::replay`]):
    /// whether a topology was set, the render target and depth handles, the
    /// viewports, the scissors, the blend factor and the stencil reference.
    topology_set: bool,
    target_handles: Vec<u64>,
    depth_handle: u64,
    targets_set: bool,
    viewports: Vec<D3D12_VIEWPORT>,
    scissors: Vec<RECT>,
    blend: Option<[f32; 4]>,
    stencil: Option<u32>,
    depth_bounds: Option<[f32; 2]>,
    /// The render target and depth views last set on the host list, and the
    /// view counts when they were made ([`crate::host::Host::views_fresh`]):
    /// set again after a pass of ours inside the title's list
    /// ([`State::after_own_pass`]).
    host_om: Option<(Vec<D3D12_CPU_DESCRIPTOR_HANDLE>, Option<D3D12_CPU_DESCRIPTOR_HANDLE>, [u32; 2])>,
    /// The indirect records clamped last, if later draws may still read
    /// them ([`windows`]).
    window: Option<Window>,
    /// What the host list has: pipeline, root signature, heaps.
    host_pipeline: usize,
    /// Graphics, compute.
    host_roots: [usize; 2],
    host_heaps: [usize; 2],
    /// Tables made afresh in this list: (table, slot count, contents) → first
    /// dynamic slot.
    fresh_tables: std::collections::HashMap<(u64, u32, u64), u32>,
    /// Upload buffer and range in each dynamic constant descriptor. Kept
    /// alongside fresh_tables so the probe also sees reused descriptors.
    #[cfg(feature = "diagnostics")]
    capture_constants: std::collections::HashMap<(usize, u32), crate::capture::DrawConstant>,
    #[cfg(feature = "diagnostics")]
    capture_draw: Option<(u64, u32, u32)>, // recording frame, first vertex, count
    /// The dynamic slots the list holds: title heap, first, count; given
    /// back when the list has run, is reset or released.
    dynamic: Vec<(usize, u32, u32)>,
    /// Root SRVs bound as one-view tables in this list: (title heap, title
    /// address; 0 for none) → dynamic slot, and the host copy the slot
    /// shows: later draws of the list bring that one up to date, whatever
    /// copy the address would find by then (`shadow.rs` `tails`).
    root_srv_slots: std::collections::HashMap<(usize, u64), RootSlot>,
    /// Root UAVs bound as one-view tables in this list, likewise.
    root_uav_slots: std::collections::HashMap<(usize, u64), RootSlot>,
    /// The list ran and its dynamic slots were given back.
    tables_gone: bool,
}

impl Drop for State {
    fn drop(&mut self) {
        for &(heap, first, n) in &self.dynamic {
            crate::descriptor::release_dynamic(heap, first, n);
        }
    }
}

impl State {
    /// The list's submission has run (submissions are waited for): the
    /// dynamic slots its tables were made in are given back, not kept
    /// until the title resets the list. A frame of the opening cutscene
    /// asks for 12,500 tables; held until the resets they ran the 131,072
    /// slots out, and up to 4,900 draws a frame went without their tables.
    /// shortcut: a list the title runs a second time without a reset then
    /// reads slots others may have taken (logged once).
    pub(crate) fn tables_done(&mut self) {
        if self.tables_gone && self.dynamic.is_empty() {
            return;
        }
        if self.tables_gone {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!("a list ran again after its descriptor tables were given back"));
        }
        for (heap, first, n) in self.dynamic.drain(..) {
            crate::descriptor::release_dynamic(heap, first, n);
        }
        self.fresh_tables.clear();
        #[cfg(feature = "diagnostics")]
        self.capture_constants.clear();
        self.root_srv_slots.clear();
        self.root_uav_slots.clear();
        self.tables_gone = true;
    }
}

/// An experiment on the title's scissor rectangles (`VICTORY_SCISSOR_TEST=full`):
/// they are all widened to the whole target. The title's room at
/// the start of the prologue lost its walls in five runs of seven, and in
/// those runs the player's body and the world outside were cut by one
/// rectangle around the window (run 85, frame 2046): one run with this on
/// says whether the walls are drawn and cut away by such a rectangle, or
/// not drawn at all. Off by default: a rectangle the title sets is part of
/// its picture.
fn scissor_test() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_SCISSOR_TEST").as_deref() == Ok("full"))
}

/// An experiment on mesh draws (`VICTORY_MESH_TEST`): 1 for `skip` (none
/// is issued), 2 for `scissor` (each runs its shaders but rasterises one
/// pixel), 0 otherwise. It tells a card hung by a mesh shader from one hung
/// by what the shader's triangles cover.
fn mesh_test() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("VICTORY_MESH_TEST").as_deref() {
        Ok("skip") => 1,
        Ok("scissor") => 2,
        _ => 0,
    })
}

/// `VICTORY_MESH_TEST=keep:<hex digits>[:<hex digits>]`: only the mesh
/// draws whose mesh shader's hash ends in one of the first digits (and
/// whose digit before it is one of the second, if given) are issued: a
/// search for the shaders that stop the card.
fn mesh_kept(pipeline: usize) -> bool {
    static KEEP: std::sync::OnceLock<Option<(String, String)>> = std::sync::OnceLock::new();
    let Some((last, before)) = KEEP.get_or_init(|| {
        let value = std::env::var("VICTORY_MESH_TEST").ok()?;
        let mut parts = value.strip_prefix("keep:")?.split(':');
        Some((parts.next()?.to_owned(), parts.next().unwrap_or("").to_owned()))
    }) else {
        return true;
    };
    let Some(p) = crate::pipeline::host_pipeline(pipeline as This) else {
        return true;
    };
    let Some(at) = p.name.find("mesh ") else {
        return true;
    };
    let hash = p.name[at + 5..].as_bytes();
    if hash.len() < 16 {
        return true;
    }
    last.as_bytes().contains(&hash[15]) && (before.is_empty() || before.as_bytes().contains(&hash[14]))
}

/// Draws recorded on the host GPU since the last frame line.
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// Draws run on the host so far.
pub(crate) fn drawn() -> u64 {
    DRAWN.load(Ordering::Relaxed)
}

/// The draws traced since the last present (diagnostics builds, with
/// debug logging for this module): logged when the frame comes out black.
#[cfg(feature = "diagnostics")]
static FRAME: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The draws traced since the last call.
#[cfg(feature = "diagnostics")]
pub(crate) fn take_frame() -> Vec<String> {
    std::mem::take(&mut *FRAME.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Draws, mesh dispatches and dispatches recorded but not run on the host
/// (no host pipeline) since the last call.
pub(crate) fn take_dropped() -> u64 {
    DROPPED.swap(0, Ordering::Relaxed)
}
/// A root SRV's dynamic slot in a list, and the host copy it shows.
type RootSlot = (u32, Option<std::sync::Arc<crate::shadow::Shadow>>);

/// Buffer views of the heap whose slot showed another host buffer than
/// the copy the pass brought up to date for them, since the start
/// (diagnostics; for the memory line). It stays 0 while the pass and the
/// slots agree; with `VICTORY_VIEW_EXTENT=0` it counts the views that were
/// read stale.
#[cfg(feature = "diagnostics")]
pub(crate) static HEAP_VIEWS_ELSEWHERE: AtomicU64 = AtomicU64::new(0);
/// Passes over the view heap's buffer views for shaders that pick them by
/// index ([`State::heap_buffers`]), and the microseconds they took.
pub(crate) static HEAP_BUFFER_PASSES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_BUFFER_MICROS: AtomicU64 = AtomicU64::new(0);
/// Textures brought up to date for shaders that pick them by index
/// ([`State::heap_textures`]), the bytes of their memory, and the slots
/// still waiting.
pub(crate) static HEAP_TEXTURES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURE_BYTES: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURES_WAITING: AtomicU64 = AtomicU64::new(0);
/// Passes that made no texture because the card had no room
/// (`crate::resource::room`), for the memory line.
pub(crate) static HEAP_TEXTURES_FULL: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURES_REFUSED: AtomicU64 = AtomicU64::new(0);
pub(crate) static HEAP_TEXTURES_SHORT: AtomicU64 = AtomicU64::new(0);

/// Frames after a whole upload of a texture picked by index at which its
/// memory is looked at again, each counted from the look before.
const RECHECK_FRAMES: [u64; 5] = [4, 12, 40, 120, 400];

/// Looks at uploaded textures picked by index that found the memory as it
/// was, and that found it changed (uploaded again), since the start.
pub(crate) static HEAP_TEXTURES_RECHECKED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// With `VICTORY_HEAP_GUARD=1` (`crate::watch::heap_guard`), since the
/// start: whole uploads whose memory was guarded (no fingerprint looks
/// after them), and whole uploads whose memory could not be (looked at by
/// fingerprint, as before).
pub(crate) static HEAP_TEXTURES_GUARDED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether textures picked by index are looked at again after their upload
/// (`VICTORY_HEAP_RECHECK=0`: no).
fn heap_recheck() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_RECHECK").is_none_or(|v| v != "0"))
}
/// Times a placed texture's slot was passed over because its memory is not
/// mapped.
pub(crate) static HEAP_TEXTURES_AWAY: AtomicU64 = AtomicU64::new(0);
/// Slots the pass found up to date already: their texture is uploaded by
/// the draws that read it through a table (it has a staging buffer).
pub(crate) static HEAP_TEXTURES_TABLED: AtomicU64 = AtomicU64::new(0);
/// The queue of textures picked by index at the last pass
/// (`TextureQueue::census`): slots in it, due, waiting for their memory,
/// uploaded in part, and the frames the oldest due one has waited.
pub(crate) static HEAP_TEXTURES_QUEUE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
/// Since the start: looks at a slot uploaded in part that found no more of
/// its memory mapped; uploads of textures not all mapped; and of those,
/// the ones whose first page was not there (asked by the first page alone,
/// as before, they counted as not there at all).
pub(crate) static HEAP_TEXTURES_PARTLY: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static DROPPED: AtomicU64 = AtomicU64::new(0);

/// Marks the last traced draw as not run on the host.
#[cfg(feature = "diagnostics")]
fn dropped(pipeline: usize) {
    crate::pipeline::note_drop(pipeline as This);
    if let Some(last) = FRAME.lock().unwrap_or_else(|e| e.into_inner()).last_mut() {
        last.push_str(" DROPPED");
    }
}

/// Dispatches run on the host so far.
static DISPATCHED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn dispatched() -> u64 {
    DISPATCHED.load(Ordering::Relaxed)
}

/// The host address of a root view: its buffer's host copy, or for a
/// constant buffer not 256-byte aligned there (the console needs 16) a
/// copy in upload memory.
/// shortcut: a root view has no size; constant buffers are taken as 64 KiB
/// (cut at their buffer's end), other views as all that is left of their
/// buffer. (They were taken as 1 MiB: 1,452 of the 2,021 mesh vertex
/// streams of a cutscene frame reach further, and what lay past the first
/// megabyte was never brought up to date - meshes without bodies, exploded
/// triangles. `VICTORY_ROOT_VIEW_MB` sets a limit again.)
fn root_view(list: &HostList, address: u64, srv: bool) -> Option<u64> {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let limit = *LIMIT.get_or_init(|| {
        std::env::var("VICTORY_ROOT_VIEW_MB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(u64::MAX, |mb| mb << 20)
    });
    let shadow = crate::shadow::find(address, 1)?;
    let len = shadow
        .left(address)
        .min(if srv { limit } else { 1 << 16 });
    let gpu = shadow.gpu(address);
    if srv || gpu % 256 == 0 {
        shadow.refresh(list, address, len);
        return Some(gpu);
    }
    list.constant_snapshot(address, len)
}

macro_rules! once {
    ($($arg:tt)*) => {{
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!($($arg)*));
    }};
}

fn set(roots: &mut Vec<Root>, slot: u32, root: Root) {
    let slot = slot as usize;
    if roots.len() <= slot {
        roots.resize(slot + 1, Root::None);
    }
    roots[slot] = root;
}

impl State {
    pub(crate) fn reset(&mut self, pipeline: This) {
        *self = State::default();
        self.pipeline = pipeline as usize;
    }

    /// The title's topology; console-only ones become host lists (see
    /// [`crate::primitive`]).
    pub(crate) fn set_topology(&mut self, list: &HostList, topology: u32) {
        self.topology = topology;
        self.topology_set = true;
        let host = match topology {
            RECTANGLES => 4,
            TRIANGLE_FAN | LINE_LOOP | QUADS | QUAD_STRIP => {
                once!(topology, "console topology drawn as a triangle list");
                4
            }
            t => t,
        };
        // SAFETY: an open list.
        unsafe {
            list.list
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(host as i32))
        };
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: This) {
        self.pipeline = pipeline as usize;
    }

    pub(crate) fn set_heaps(&mut self, heaps: &[This]) {
        self.heaps = [0; 2];
        for &h in heaps {
            if !h.is_null() {
                let samplers = crate::descriptor::heap(h).samplers();
                self.heaps[usize::from(samplers)] = h as usize;
            }
        }
    }

    fn roots(&mut self, compute: bool) -> &mut Vec<Root> {
        if compute {
            &mut self.compute
        } else {
            &mut self.graphics
        }
    }

    pub(crate) fn set_table(&mut self, compute: bool, slot: u32, handle: u64) {
        set(self.roots(compute), slot, Root::Table(handle));
    }

    pub(crate) fn set_view(&mut self, compute: bool, slot: u32, address: u64) {
        set(self.roots(compute), slot, Root::View(address));
    }

    pub(crate) fn set_constants(&mut self, compute: bool, slot: u32, values: &[u32], offset: u32) {
        let roots = self.roots(compute);
        let s = slot as usize;
        if !matches!(roots.get(s), Some(Root::Constants(_))) {
            set(roots, slot, Root::Constants(Vec::new()));
        }
        if let Root::Constants(c) = &mut roots[s] {
            let end = offset as usize + values.len();
            if c.len() < end {
                c.resize(end, 0);
            }
            c[offset as usize..end].copy_from_slice(values);
        }
    }

    pub(crate) fn set_vertex_buffers(&mut self, start: u32, views: &[VertexView]) {
        for (i, v) in views.iter().enumerate() {
            if let Some(slot) = self.vertex.get_mut(start as usize + i) {
                *slot = *v;
            }
        }
    }

    pub(crate) fn clear_vertex_buffers(&mut self, start: u32, count: u32) {
        for slot in self.vertex.iter_mut().skip(start as usize).take(count as usize) {
            *slot = VertexView::default();
        }
    }

    pub(crate) fn set_index_buffer(&mut self, view: Option<&IndexView>) {
        self.index = view.copied().unwrap_or_default();
    }

    /// Render targets and depth, set on the host list at once.
    pub(crate) fn set_targets(&mut self, list: &HostList, handles: &[u64], depth: u64) {
        let Some(host) = crate::host::host() else {
            return;
        };
        self.target_handles.clear();
        self.target_handles.extend_from_slice(handles);
        self.depth_handle = depth;
        self.targets_set = true;
        self.targets.clear();
        self.color0 = 0;
        self.color1 = 0;
        self.color0_srgb = false;
        let mut rtvs = Vec::new();
        let mut max_rtv = (0u32, 0u32);
        for (slot, &h) in handles.iter().enumerate() {
            let Some(record) = crate::descriptor::rtv_record(h) else {
                once!(
                    handle = format_args!("{h:#x}"),
                    "render target without a recorded view"
                );
                continue;
            };
            let desc = record.desc();
            let Some(texture) = crate::resource::host_resource(record.resource) else {
                // A typed null view (or a target without a host copy) still
                // takes its slot: left out, the next live target would move
                // into it and the pixel shader's outputs reach the wrong
                // targets.
                // shortcut: a view without a description or a format has no
                // null view to stand for it and is left out, as before.
                let null = desc.filter(|d| d.Format.0 != 0 && d.ViewDimension.0 != 0);
                if let Some(desc) = null {
                    rtvs.push(host.rtv(None, Some(&desc)));
                }
                continue;
            };
            if depth != 0 && let Some((w, h)) = rtv_extent(texture, desc.as_ref()) {
                max_rtv = (max_rtv.0.max(w), max_rtv.1.max(h));
            }
            self.targets.push(record.resource as usize);
            if slot == 0 {
                self.color0 = record.resource as usize;
                self.color0_srgb = desc.as_ref().is_some_and(|v| v.Format.0 == 29);
            } else if slot == 1 {
                self.color1 = record.resource as usize;
            }
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            rtvs.push(host.rtv(Some(texture), desc.as_ref()));
        }
        self.depth = 0;
        self.depth_state = DEPTH_WRITE;
        let mut padded_depth = false;
        let dsv = crate::descriptor::dsv_record(depth).and_then(|record| {
            let texture = crate::resource::host_resource(record.resource)?;
            let dsv_desc = record.depth_desc();
            let (dsv_w, dsv_h) = dsv_extent(texture, dsv_desc.as_ref());
            if max_rtv.0 > 0 && (dsv_w < max_rtv.0 || dsv_h < max_rtv.1) {
                if let Some(padded) = padded_small_dsv(
                    host,
                    list,
                    record.resource,
                    texture,
                    dsv_desc.as_ref(),
                    (dsv_w, dsv_h),
                    max_rtv,
                ) {
                    padded_depth = true;
                    return Some(padded);
                }
                once!(
                    rtv_w = max_rtv.0,
                    rtv_h = max_rtv.1,
                    dsv_w,
                    dsv_h,
                    "depth view smaller than render target: left unbound on the host"
                );
                return None;
            }
            self.depth = record.resource as usize;
            self.depth_state = depth_state(texture, dsv_desc.as_ref());
            if crate::resource::depth_and_unordered(record.resource) {
                crate::resource::DEPTH_UNORDERED[1].fetch_add(1, Ordering::Relaxed);
            }
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(record.resource);
            Some(host.dsv(texture, dsv_desc.as_ref()))
        });
        if padded_depth {
            self.restore_draw_state(list);
        }
        // SAFETY: an open list; the views were just made.
        unsafe {
            list.list.OMSetRenderTargets(
                rtvs.len() as u32,
                (!rtvs.is_empty()).then_some(rtvs.as_ptr()),
                false,
                dsv.as_ref().map(std::ptr::from_ref),
            )
        };
        self.host_om = Some((rtvs, dsv, host.view_ticks()));
    }

    /// Before a draw or dispatch: depth planes are given what this list
    /// wrote to their twins (`HostList::twin_planes_now`), and what the
    /// title set is set again over our pass. Not done if the target views
    /// could not be set again as they were (made too long ago): the planes
    /// then wait for the list's close, as before.
    fn plane_before_draw(&mut self, list: &HostList) {
        let Some(host) = crate::host::host() else { return };
        match &self.host_om {
            Some(om) if !host.views_fresh(om.2) => return,
            None if self.targets_set => return,
            _ => {}
        }
        if list.twin_planes_now() {
            self.after_own_pass(list);
        }
    }

    /// A pass of ours was recorded inside the title's list: what the title
    /// set that the pass changed is set again (the pipeline, the root
    /// signatures and the heaps by the next `bind`).
    fn restore_draw_state(&mut self, list: &HostList) {
        self.host_pipeline = 0;
        self.host_roots = [0; 2];
        self.host_heaps = [0; 2];
        if self.topology_set {
            self.set_topology(list, self.topology);
        }
        if !self.viewports.is_empty() {
            crate::draw::viewports(list, &self.viewports);
        }
        if !self.scissors.is_empty() {
            let rects = self.scissors.clone();
            self.set_scissors(list, &rects);
        }
        if let Some(factor) = self.blend {
            crate::draw::blend_factor(list, Some(&factor));
        }
        if let Some(reference) = self.stencil {
            crate::draw::stencil_ref(list, reference);
        }
        if let Some([min, max]) = self.depth_bounds {
            crate::draw::depth_bounds(list, min, max);
        }
    }

    fn after_own_pass(&mut self, list: &HostList) {
        self.restore_draw_state(list);
        if let Some((rtvs, dsv, _)) = &self.host_om {
            // SAFETY: an open list; the views are as they were made
            // (`plane_before_draw` checked).
            unsafe {
                list.list.OMSetRenderTargets(
                    rtvs.len() as u32,
                    (!rtvs.is_empty()).then_some(rtvs.as_ptr()),
                    false,
                    dsv.as_ref().map(std::ptr::from_ref),
                )
            };
        }
    }

    /// Viewports, scissors, the blend factor and the stencil reference: set
    /// on the host list at once, and kept for [`State::replay`].
    pub(crate) fn set_viewports(&mut self, list: &HostList, viewports: &[D3D12_VIEWPORT]) {
        self.viewports.clear();
        self.viewports.extend_from_slice(viewports);
        crate::draw::viewports(list, viewports);
    }

    pub(crate) fn set_scissors(&mut self, list: &HostList, rects: &[RECT]) {
        self.scissors.clear();
        self.scissors.extend_from_slice(rects);
        if scissor_test() {
            // The experiment: every rectangle the title sets is widened to
            // the largest target there is, so nothing is cut by one. What
            // the listing shows (`op_text`) stays the title's own.
            let full = RECT {
                left: 0,
                top: 0,
                right: 16384,
                bottom: 16384,
            };
            crate::draw::scissors(list, &vec![full; rects.len()]);
            return;
        }
        crate::draw::scissors(list, rects);
    }

    pub(crate) fn set_blend_factor(&mut self, list: &HostList, factor: Option<&[f32; 4]>) {
        self.blend = factor.copied();
        crate::draw::blend_factor(list, factor);
    }

    pub(crate) fn set_stencil_ref(&mut self, list: &HostList, reference: u32) {
        self.stencil = Some(reference);
        crate::draw::stencil_ref(list, reference);
    }

    pub(crate) fn set_depth_bounds(&mut self, list: &HostList, min: f32, max: f32) {
        self.depth_bounds = Some([min, max]);
        crate::draw::depth_bounds(list, min, max);
    }

    /// `list` is a new host list that continues the title's list (it was
    /// cut at a wait for a memory value, `crate::list::cut`): a new host
    /// list has nothing set, so what the title set so far is set again.
    /// The pipeline, the root signatures and the heaps are set by the next
    /// draw or dispatch (`bind`, which is told here that the host list has
    /// none); root arguments, vertex and index buffers are set by every
    /// draw anyway. The dynamic descriptor slots and the tables made in
    /// them stay: the parts before the cut have not run yet, and they are
    /// given back when the title's list is reset.
    /// shortcut: the render target views are made again from the handles'
    /// descriptors as they are now, not as they were when the title set
    /// the targets (a descriptor rewritten in between names another view).
    pub(crate) fn replay(&mut self, list: &HostList) {
        self.host_pipeline = 0;
        self.host_roots = [0; 2];
        self.host_heaps = [0; 2];
        if self.topology_set {
            self.set_topology(list, self.topology);
        }
        if self.targets_set {
            let handles = std::mem::take(&mut self.target_handles);
            self.set_targets(list, &handles, self.depth_handle);
        }
        if !self.viewports.is_empty() {
            crate::draw::viewports(list, &self.viewports);
        }
        if !self.scissors.is_empty() {
            let rects = std::mem::take(&mut self.scissors);
            self.set_scissors(list, &rects);
        }
        if let Some(factor) = self.blend {
            crate::draw::blend_factor(list, Some(&factor));
        }
        if let Some(reference) = self.stencil {
            crate::draw::stencil_ref(list, reference);
        }
        if let Some([min, max]) = self.depth_bounds {
            crate::draw::depth_bounds(list, min, max);
        }
    }

    /// The user-data value of a root argument, as translated shaders read
    /// it: a table's byte offset in its heap, a constant's value.
    fn user_value(&self, compute: bool, slot: u8, root: RootType, dword: u32) -> u32 {
        match (self.roots_ref(compute).get(usize::from(slot)), root) {
            (Some(Root::Table(handle)), RootType::Table) => match self.heap_of(*handle) {
                Some(heap) => (handle - heap.start) as u32,
                None => {
                    once!(
                        handle = format_args!("{handle:#x}"),
                        "descriptor table outside the bound heaps"
                    );
                    0
                }
            },
            (Some(Root::Constants(c)), RootType::Constants) => {
                c.get(dword as usize).copied().unwrap_or(0)
            }
            // The host's own ([`Self::host_word`]): no root argument.
            (_, RootType::Other(_)) => 0,
            _ => {
                once!(
                    slot,
                    ?root,
                    "a shader reads a root argument the title did not set"
                );
                0
            }
        }
    }

    /// A user-data dword the host computes for a translated shader
    /// (`victory_shader::emit::USER_MEMORY_BASE`, `USER_VIEW_ADDRESS`).
    fn host_word(
        &self,
        compute: bool,
        kind: u32,
        slot: u8,
        dword: u32,
        memory: Option<&crate::memory::Ready>,
    ) -> u32 {
        use victory_shader::emit::{USER_MEMORY_BASE, USER_VIEW_ADDRESS, USER_VIEW_BIAS};
        if kind == USER_MEMORY_BASE {
            return memory.map_or(0, |m| m.base);
        }
        if kind == USER_VIEW_BIAS {
            // The view begins on 16 bytes of the copy the address finds
            // (`root_uav`, `root_srv_table`).
            // shortcut: found again here, not taken from the list's slot.
            return match self.roots_ref(compute).get(usize::from(slot)) {
                Some(&Root::View(address)) => crate::shadow::find(address, 1).map_or(0, |s| {
                    // SAFETY: a live buffer.
                    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                    ((s.gpu(address) - base) & 15) as u32
                }),
                _ => 0,
            };
        }
        if kind != USER_VIEW_ADDRESS && kind != USER_VIEW_ADDRESS + 1 {
            once!(kind, "a shader reads a host value this build does not know");
            return 0;
        }
        // The title address of the buffer view at that dword of the table.
        let address = match self.roots_ref(compute).get(usize::from(slot)) {
            Some(&Root::Table(table)) => crate::descriptor::view(table + u64::from(dword) * 4)
                .and_then(|view| crate::descriptor::host::buffer_range(&view))
                .map_or(0, |range| range.0),
            _ => 0,
        };
        if address == 0 {
            once!(slot, dword, "a shader takes the address of a buffer view that is not there: it reads 0");
        }
        if kind == USER_VIEW_ADDRESS {
            address as u32
        } else {
            (address >> 32) as u32
        }
    }

    /// For a shader that reads title memory by address
    /// ([`crate::memory`]): its directory, fault notes and view slots,
    /// with the pages of the root views the list has set made ready.
    fn memory_ready(&self, list: &HostList, compute: bool, writes: bool) -> Option<crate::memory::Ready> {
        let heap = match self.heaps[0] {
            0 => None,
            h => crate::descriptor::heap(h as This).host(),
        }?;
        let (mut addresses, mut constants) = (Vec::new(), Vec::new());
        for root in self.roots_ref(compute) {
            match root {
                Root::View(address) => addresses.push(*address),
                Root::Constants(values) => constants.extend_from_slice(values),
                _ => {}
            }
        }
        crate::memory::ready(list, heap, &addresses, &constants, writes)
    }

    /// The bound heap holding `handle`.
    fn heap_of(&self, handle: u64) -> Option<&'static crate::descriptor::Heap> {
        self.heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| h.index(handle).is_some())
    }

    /// Brings the host list up to date for a draw; false if the draw cannot
    /// run on the host.
    fn prepare(&mut self, list: &HostList, indexed: bool) -> bool {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return false;
        };
        self.prepare_for(list, p, indexed, false)
    }

    /// As [`State::prepare`], for draws (`mesh` false) or mesh dispatches.
    fn prepare_for(&mut self, list: &HostList, p: &HostPipeline, indexed: bool, mesh: bool) -> bool {
        if crate::pipeline::is_skipped(self.pipeline as This) {
            return false;
        }
        if p.compute || p.mesh != mesh || p.emulated_mesh.is_some() {
            once!(mesh, "a draw or mesh dispatch with another kind of pipeline");
            return false;
        }
        if p.rects && self.topology != RECTANGLES {
            // Its geometry stage would turn each triangle into a rectangle.
            once!("a rectangle pipeline drawn with another topology");
        }
        self.plane_before_draw(list);
        if !self.bind(list, p, false) {
            return false;
        }
        let l = &list.list;
        // Vertex buffers the input layout reads.
        let mut views = [D3D12_VERTEX_BUFFER_VIEW::default(); 32];
        let mut count = 0;
        for (slot, (view, &v)) in views.iter_mut().zip(&self.vertex).enumerate() {
            if p.slots & 1 << slot == 0 {
                continue;
            }
            count = slot + 1;
            if v.address == 0 || v.size == 0 {
                continue;
            }
            let Some(shadow) = crate::shadow::find_any(v.address, u64::from(v.size)) else {
                continue;
            };
            shadow.refresh(list, v.address, u64::from(v.size));
            *view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: shadow.gpu(v.address),
                SizeInBytes: v.size,
                StrideInBytes: v.stride,
            };
            #[cfg(feature = "diagnostics")]
            if let Some((frame, first, vertices)) = self.capture_draw
                && p.inputs.iter().any(|i| i.slot == slot as u32 && !i.per_instance)
            {
                let start = u64::from(first) * u64::from(v.stride);
                let len = (u64::from(vertices) * u64::from(v.stride)).min(u64::from(v.size).saturating_sub(start));
                tracing::info!(frame, slot, first, stride = v.stride, layout = ?p.inputs, "draw vertex input");
                if len > 0 {
                    crate::capture::draw_buffer(list, format!("frame-{frame}-draw-vb{slot}-stride{}", v.stride),
                        &shadow.buffer, shadow.offset(v.address) + start, len);
                }
            }
        }
        // SAFETY: an open list; the views name live host buffers.
        unsafe {
            if count > 0 {
                l.IASetVertexBuffers(0, Some(&views[..count]));
            }
        }
        if indexed {
            let v = self.index;
            let Some(shadow) = crate::shadow::find_any(v.address, u64::from(v.size)) else {
                return false;
            };
            shadow.refresh(list, v.address, u64::from(v.size));
            let view = D3D12_INDEX_BUFFER_VIEW {
                BufferLocation: shadow.gpu(v.address),
                SizeInBytes: v.size,
                Format: DXGI_FORMAT(v.format as i32),
            };
            // SAFETY: an open list; the view names a live host buffer.
            unsafe { l.IASetIndexBuffer(Some(&view)) };
        }
        self.ensure_targets(list, p);
        true
    }

    /// Transitions bound render targets and depth target to their draw states.
    fn ensure_targets(&self, list: &HostList, pipeline: &HostPipeline) {
        const RENDER_TARGET: u32 = 0x4;
        if self.color0 != 0 {
            if pipeline.stages.iter().any(|s| s.shader.draws_sky) {
                crate::ambient::sky_drawn(self.color0 as This);
            }
            let ps_hash = pipeline
                .stages
                .iter()
                .find(|s| s.shader.stage == "pixel")
                .map(|s| s.shader.hash.as_str());
            // This group of mesh pixel programs writes the opaque base color to MRT0.
            // Later the forward HDR producer binds the same depth for this view.
            if crate::host::display::opaque_enabled() && self.depth != 0 && self.targets.len() >= 3
                && ((Self::all_surface_textures() && self.color0_srgb)
                    || ps_hash.is_some_and(|ps| material_fields(ps).is_some()
                        || (crate::host::display::material_light() != 0 && world_fields(ps).is_some())))
            {
                list.opaque_surfaces(None, self.color0 as This, self.depth as This, self.color1 as This, self.color0_srgb);
            }
            if pipeline.spatial_scene {
                list.spatial_scene(self.color0 as This, self.depth as This, self.viewports.first(), true, ps_hash);
            } else if crate::host::display::spatial_auto()
                && self.targets.len() == 1
                && !pipeline.compute
            {
                list.spatial_scene(self.color0 as This, self.depth as This, self.viewports.first(), false, ps_hash);
            }
        }
        for &t in &self.targets {
            crate::list::ensure_state(list, t as This, RENDER_TARGET);
        }
        if self.depth != 0 {
            list.twin_use(self.depth as This, false, true);
            let state = if self.depth_state == DEPTH_READ {
                let (tested, read) = TESTED_DEPTH.get();
                if read && tested == self.depth {
                    DEPTH_READ | SHADER_RESOURCE
                } else {
                    DEPTH_READ
                }
            } else {
                DEPTH_WRITE
            };
            crate::list::ensure_state(list, self.depth as This, state);
        }
    }

    /// Runs a software-emulated mesh draw (`cs_6_5` compute pre-pass writing
    /// vertices/indices + `vs_6_5` passthrough graphics draw) when the host GPU
    /// has no native mesh shaders.
    fn run_emulated_mesh(
        &mut self,
        list: &HostList,
        p: &HostPipeline,
        emul: &crate::pipeline::host::EmulatedMeshPipeline,
        #[cfg(feature = "diagnostics")] indirect_args: Option<(&ID3D12Resource, u64)>,
        dispatch_op: impl FnOnce(&ID3D12GraphicsCommandList),
    ) -> bool {
        if crate::pipeline::is_skipped(self.pipeline as This) {
            return false;
        }
        let Some(scratch) = crate::mesh_emul::scratch() else {
            return false;
        };
        let Some(indexed_sig) = host_signature(1, 20) else {
            return false;
        };
        self.plane_before_draw(list);
        crate::mesh_emul::begin_compute(list, scratch);
        // Compute pre-pass binds on the compute pipe (`pipe_compute = true`)
        // while reading the title's graphics root arguments (`roots_compute = false`).
        if !self.bind_stages(
            list,
            &emul.pso,
            &emul.root,
            std::slice::from_ref(&emul.stage),
            &p.name,
            true,
            false,
        ) {
            crate::mesh_emul::abort_compute(list, scratch);
            self.host_pipeline = 0;
            self.host_roots = [0; 2];
            return false;
        }
        dispatch_op(&list.list);
        crate::mesh_emul::compute_to_graphics(list, scratch);
        if !self.bind_stages(list, &p.pso, &p.root, &p.stages, &p.name, false, false) {
            self.host_pipeline = 0;
            self.host_roots = [0; 2];
            // Still transition scratch buffers back to COMMON without drawing.
            crate::mesh_emul::abort_graphics(list, scratch);
            if self.topology_set {
                self.set_topology(list, self.topology);
            }
            return false;
        }
        self.ensure_targets(list, p);
        self.mesh_scissor(list, true);
        crate::mesh_emul::finish_graphics(list, scratch, &indexed_sig);
        #[cfg(feature = "diagnostics")]
        self.capture_decoration(list);
        #[cfg(feature = "diagnostics")]
        crate::mesh_emul::capture_output(list, scratch, &p.name, indirect_args,
            crate::capture::decoration_enabled() && p.stages.iter().any(|s| s.shader.hash == BAKE_PIXEL_SHADERS[0]));
        self.mesh_scissor(list, false);
        // Compute root signature / PSO and IA topology were overwritten above.
        self.host_roots[1] = 0;
        if self.topology_set && self.topology != 4 {
            self.set_topology(list, self.topology);
        }
        true
    }

    /// A descriptor a shader reads through a table: its host slot made if
    /// it changed, constant data copied, textures made readable.
    /// What draws and dispatches share: heaps, our root signature, the
    /// pipeline, and per stage the user data, root views and the
    /// descriptors its tables hold.
    /// False if the draw or dispatch must not run: a root SRV it reads
    /// could not be given a view.
    pub(crate) fn bind(&mut self, list: &HostList, p: &HostPipeline, compute: bool) -> bool {
        self.early_textures(list, p, compute);
        self.bind_stages(list, &p.pso, &p.root, &p.stages, &p.name, compute, compute)
    }

    #[allow(clippy::too_many_arguments)]
    fn bind_stages(
        &mut self,
        list: &HostList,
        pso: &ID3D12PipelineState,
        root_sig: &ID3D12RootSignature,
        stages: &[crate::pipeline::host::Stage],
        name: &str,
        pipe_compute: bool,
        roots_compute: bool,
    ) -> bool {
        let l = &list.list;
        // Heaps first: a root signature with directly indexed heaps must be
        // set after them. When the title left the sampler heap unset, bind
        // our fallback sampler heap so SM 6.5/6.6 sampler indexing works.
        const SAMPLERS_OURS: usize = usize::MAX;
        let wanted = [
            self.heaps[0],
            if self.heaps[1] != 0 {
                self.heaps[1]
            } else if crate::descriptor::fallback_samplers().is_some() {
                SAMPLERS_OURS
            } else {
                0
            },
        ];
        if self.host_heaps != wanted {
            let mut heaps: Vec<Option<ID3D12DescriptorHeap>> = Vec::with_capacity(2);
            if wanted[0] != 0
                && let Some(h) = crate::descriptor::heap(wanted[0] as This).host()
            {
                heaps.push(Some(h.heap.clone()));
            }
            let sampler_heap = if wanted[1] == SAMPLERS_OURS {
                crate::descriptor::fallback_samplers()
            } else if wanted[1] != 0 {
                crate::descriptor::heap(wanted[1] as This).host()
            } else {
                None
            };
            if let Some(h) = sampler_heap {
                heaps.push(Some(h.heap.clone()));
            }
            heaps.iter().flatten().for_each(|h| list.keep(h));
            // SAFETY: an open list and shader-visible heaps.
            unsafe { l.SetDescriptorHeaps(&heaps) };
            self.host_heaps = wanted;
            self.host_roots = [0; 2];
        }
        // The depth target a draw only tests, for the views of it that the
        // draw's shaders read (`readable`).
        let tested = if !roots_compute && self.depth_state == DEPTH_READ {
            self.depth
        } else {
            0
        };
        TESTED_DEPTH.set((tested, false));
        let root = root_sig.as_raw() as usize;
        if self.host_roots[usize::from(pipe_compute)] != root {
            // SAFETY: an open list and a live root signature.
            unsafe {
                if pipe_compute {
                    l.SetComputeRootSignature(root_sig);
                } else {
                    l.SetGraphicsRootSignature(root_sig);
                }
            }
            self.host_roots[usize::from(pipe_compute)] = root;
        }
        // By host object: a title pipeline released and another made at its
        // address is another host pipeline (the list keeps the old one).
        if self.host_pipeline != pso.as_raw() as usize {
            // SAFETY: an open list and a live pipeline.
            unsafe { l.SetPipelineState(pso) };
            self.host_pipeline = pso.as_raw() as usize;
            list.used_pipeline(name);
            // The title may release the pipeline before it submits the list.
            list.keep(pso);
            list.keep(root_sig);
        }
        for stage in stages {
            let t = stage.translated();
            let made = self.tables(list, t, roots_compute);
            STORES.set(true);
            if made.iter().any(|m| m.1 == u32::MAX) {
                once!("a draw whose descriptor table found no free slots is dropped");
                return false;
            }
            #[cfg(feature = "diagnostics")]
            if let Some((frame, _, _)) = self.capture_draw
                && stage.shader.stage == "pixel"
            {
                for u in t.used.iter().filter(|u| u.kind == ResourceType::Cbv && u.root == RootType::Table) {
                    let Some(&(_, bytes)) = made.iter().find(|m| m.0 == u.slot) else { continue };
                    let index = bytes / 32 + u.table_offset_dwords / 8;
                    if let Some(constant) = self.capture_constants.get(&(self.heaps[0], index)) {
                        constant.capture(list, format!("frame-{frame}-draw-ps-cbv{}-{}", u.slot, u.table_offset_dwords));
                    }
                }
            }
            // What the shader stores through root views and raw addresses is
            // copied back into title memory afterwards.
            let quarantined = crate::pipeline::builder_quarantined(self.pipeline as This);
            let raw_writes = (t.writes_raw_memory() || !write_skip()) && !quarantined;
            // Title memory by address: what the shader finds it by.
            let memory = if t.host.root_srvs.contains(&victory_shader::emit::SLOT_MEMORY) {
                let Some(ready) = self.memory_ready(list, roots_compute, raw_writes) else {
                    once!("a shader that reads title memory by address without a view heap to hold its views: the draw is dropped");
                    return false;
                };
                Some(ready)
            } else {
                None
            };
            if let Some((param, dwords)) = stage.user_data {
                let mut values = vec![0u32; dwords as usize];
                for u in &t.host.user_data {
                    if let RootType::Other(kind) = u.root {
                        values[u.index as usize] =
                            self.host_word(roots_compute, kind, u.slot, u.dword, memory.as_ref());
                        continue;
                    }
                    let fresh = made
                        .iter()
                        .find(|m| m.0 == u.slot && u.root == RootType::Table);
                    values[u.index as usize] = match fresh {
                        Some(&(_, offset)) => offset,
                        None => self.user_value(roots_compute, u.slot, u.root, u.dword),
                    };
                }
                // SAFETY: an open list; `values` covers the parameter.
                unsafe {
                    if pipe_compute {
                        l.SetComputeRoot32BitConstants(param, dwords, values.as_ptr().cast(), 0);
                    } else {
                        l.SetGraphicsRoot32BitConstants(param, dwords, values.as_ptr().cast(), 0);
                    }
                }
            }
            for (opt_param, heap_slot, label) in [
                (stage.heap_views, 0usize, "view"),
                (stage.heap_samplers, 1usize, "sampler"),
            ] {
                if let Some(param) = opt_param {
                    let h = self.heaps[heap_slot];
                    let host_heap = if h != 0 {
                        crate::descriptor::heap(h as This).host()
                    } else if heap_slot == 1 {
                        crate::descriptor::fallback_samplers()
                    } else {
                        None
                    };
                    let Some(host_heap) = host_heap else {
                        once!(label, "an SM 6.5 shader reads a heap that is not bound");
                        return false;
                    };
                    let base = host_heap.gpu_handle(0);
                    // SAFETY: an open list; `host_heap` was bound above via `SetDescriptorHeaps`.
                    unsafe {
                        if pipe_compute {
                            l.SetComputeRootDescriptorTable(param, base);
                        } else {
                            l.SetGraphicsRootDescriptorTable(param, base);
                        }
                    }
                }
            }
            for (views, srv) in [(&stage.root_cbvs, false), (&stage.root_srvs, true)] {
                for &(slot, param) in views {
                    if srv && slot == victory_shader::emit::SLOT_MESH_VTX {
                        let Some(scratch) = crate::mesh_emul::scratch() else {
                            return false;
                        };
                        // SAFETY: an open list; `scratch.vtx_buf` lives for the process.
                        unsafe {
                            if pipe_compute {
                                l.SetComputeRootShaderResourceView(param, scratch.vtx_gpu);
                            } else {
                                l.SetGraphicsRootShaderResourceView(param, scratch.vtx_gpu);
                            }
                        }
                        continue;
                    }
                    if srv && slot == victory_shader::emit::SLOT_MEMORY {
                        // Ours: the directory of title memory by address.
                        if let Some(m) = &memory {
                            // SAFETY: an open list; the directory lives as
                            // long as the process and the list holds it.
                            unsafe {
                                if pipe_compute {
                                    l.SetComputeRootShaderResourceView(param, m.directory);
                                } else {
                                    l.SetGraphicsRootShaderResourceView(param, m.directory);
                                }
                            }
                        }
                        continue;
                    }
                    if srv && slot == victory_shader::emit::SLOT_STRIDES {
                        // Ours, not the title's: the shader picks buffers
                        // from the view heap by an index it computes.
                        match self.heap_buffers(list) {
                            // SAFETY: an open list; the table lives as long
                            // as the heap the list holds.
                            Some(gpu) => unsafe {
                                if pipe_compute {
                                    l.SetComputeRootShaderResourceView(param, gpu);
                                } else {
                                    l.SetGraphicsRootShaderResourceView(param, gpu);
                                }
                            },
                            None => once!("a shader picks buffers from a view heap that is not set"),
                        }
                        continue;
                    }
                    if srv && slot == victory_shader::emit::SLOT_VIEWS {
                        // Ours: the title addresses of the heap's buffer
                        // views, for a descriptor read as data.
                        match self.heap_views(list) {
                            // SAFETY: an open list; the table lives as long
                            // as the heap the list holds.
                            Some(gpu) => unsafe {
                                if pipe_compute {
                                    l.SetComputeRootShaderResourceView(param, gpu);
                                } else {
                                    l.SetGraphicsRootShaderResourceView(param, gpu);
                                }
                            },
                            None => once!("a shader reads view addresses of a heap that is not set"),
                        }
                        continue;
                    }
                    let tabled = srv && crate::pipeline::host::bounded_root_srvs();
                    let Some(&Root::View(address)) = self.roots_ref(roots_compute).get(usize::from(slot))
                    else {
                        once!(slot, "a shader reads a root view the title did not set");
                        // A table left unset is undefined: a null view.
                        if tabled && !self.root_srv_table(list, None, param, pipe_compute, false) {
                            return false;
                        }
                        continue;
                    };
                    // The shader adds the bytes a raw view begins early by.
                    let biased = srv
                        && t.host.user_data.iter().any(|u| {
                            u.slot == slot
                                && u.root == RootType::Other(victory_shader::emit::USER_VIEW_BIAS)
                        });
                    if tabled {
                        if !self.root_srv_table(list, Some(address), param, pipe_compute, biased) {
                            return false;
                        }
                        continue;
                    }
                    let Some(mut gpu) = root_view(list, address, srv) else {
                        continue;
                    };
                    if biased {
                        gpu -= u64::from(self.host_word(
                            roots_compute,
                            victory_shader::emit::USER_VIEW_BIAS,
                            slot,
                            0,
                            None,
                        ));
                    }
                    // SAFETY: an open list; the address is in live memory.
                    unsafe {
                        match (pipe_compute, srv) {
                            (false, false) => l.SetGraphicsRootConstantBufferView(param, gpu),
                            (false, true) => l.SetGraphicsRootShaderResourceView(param, gpu),
                            (true, false) => l.SetComputeRootConstantBufferView(param, gpu),
                            (true, true) => l.SetComputeRootShaderResourceView(param, gpu),
                        }
                    }
                }
            }
            for &(slot, param) in &stage.root_uavs {
                if matches!(
                    slot,
                    victory_shader::emit::SLOT_MESH_CTRL
                        | victory_shader::emit::SLOT_MESH_VTX
                        | victory_shader::emit::SLOT_MESH_IDX
                ) {
                    let Some(scratch) = crate::mesh_emul::scratch() else {
                        return false;
                    };
                    let gpu = match slot {
                        victory_shader::emit::SLOT_MESH_CTRL => crate::mesh_emul::ctrl_gpu(list, scratch),
                        victory_shader::emit::SLOT_MESH_VTX => scratch.vtx_gpu,
                        _ => scratch.idx_gpu,
                    };
                    // SAFETY: an open list; `scratch` buffers live for the process.
                    unsafe {
                        if pipe_compute {
                            l.SetComputeRootUnorderedAccessView(param, gpu);
                        } else {
                            l.SetGraphicsRootUnorderedAccessView(param, gpu);
                        }
                    }
                    continue;
                }
                if slot == victory_shader::emit::SLOT_FAULTS {
                    // Ours: where shaders note the pages they found empty.
                    if let Some(m) = &memory {
                        // SAFETY: an open list; the buffer lives as long as
                        // the process and the list holds it.
                        unsafe {
                            if pipe_compute {
                                l.SetComputeRootUnorderedAccessView(param, m.faults);
                            } else {
                                l.SetGraphicsRootUnorderedAccessView(param, m.faults);
                            }
                        }
                    }
                    continue;
                }
                let address = match self.roots_ref(roots_compute).get(usize::from(slot)) {
                    Some(&Root::View(address)) => Some(address),
                    _ => {
                        once!(slot, "a shader writes through a root view the title did not set");
                        None
                    }
                };
                let uav_writes = (t.writes_root_uav(slot) || !write_skip()) && !quarantined;
                if !self.root_uav(list, address, param, pipe_compute, uav_writes) {
                    return false;
                }
            }
        }
        // Depth textures it writes through unordered access: their colour
        // twins hold what they lack from here on.
        list.twins_written();
        true
    }

    /// Binds a root UAV: a raw unordered access view of the title buffer's
    /// host copy from `address` on, as a one-view table (a null view
    /// without an address, without a host copy shaders can write, or at an
    /// address not on 16 bytes), or as a root descriptor with
    /// `VICTORY_ROOT_SRV_DIRECT=1` (the dispatch is dropped then if there
    /// is nothing to bind). With `writes`, what the shader stored is copied
    /// back into title memory when the list has run. False if the draw
    /// must be dropped.
    /// shortcut: a root view has no size: the view, the refresh and the
    /// copy back cover all that is left of the title's buffer
    /// (`VICTORY_ROOT_UAV_MB` sets a limit for all three).
    fn root_uav(
        &mut self,
        list: &HostList,
        address: Option<u64>,
        param: u32,
        compute: bool,
        writes: bool,
    ) -> bool {
        const UNORDERED: i32 = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
        static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let limit = *LIMIT.get_or_init(|| {
            std::env::var("VICTORY_ROOT_UAV_MB")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .map_or(u64::MAX, |mb| mb << 20)
        });
        let find = |a: u64| {
            let s = crate::shadow::find(a, 1)?;
            // SAFETY: a live buffer.
            let flags = unsafe { s.buffer.GetDesc() }.Flags;
            if flags.0 & UNORDERED == 0 {
                once!("a root UAV of a buffer whose host copy shaders cannot write");
                return None;
            }
            Some(s)
        };
        let ready = |a: u64, s: &std::sync::Arc<crate::shadow::Shadow>| {
            let len = s.left(a).min(limit);
            s.refresh(list, a, len);
            if writes {
                s.gpu_writes(list, a, len);
            }
        };
        if !crate::pipeline::host::bounded_root_srvs() {
            let Some((a, s)) = address.and_then(|a| Some((a, find(a)?))) else {
                once!("a root UAV with nothing to bind: the draw is dropped");
                return false;
            };
            ready(a, &s);
            // From the 16 bytes below: the shader adds the rest.
            // SAFETY: a live buffer.
            let base = unsafe { s.buffer.GetGPUVirtualAddress() };
            let gpu = base + ((s.gpu(a) - base) & !15);
            // SAFETY: an open list; the address is in a live buffer.
            unsafe {
                if compute {
                    list.list.SetComputeRootUnorderedAccessView(param, gpu);
                } else {
                    list.list.SetGraphicsRootUnorderedAccessView(param, gpu);
                }
            }
            return true;
        }
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            once!("a root UAV without a bound view heap: the draw is dropped");
            return false;
        };
        let key = (std::ptr::from_ref(heap) as usize, address.unwrap_or(0));
        let (index, shadow) = match self.root_uav_slots.get(&key) {
            Some((index, shadow)) => (*index, address.zip(shadow.clone())),
            None => {
                let shadow = address.and_then(|a| find(a).map(|s| (a, s)));
                let Some(index) = host.dynamic(1) else {
                    return false;
                };
                self.dynamic.push((key.0, index, 1));
                if let Some((a, s)) = &shadow {
                    // SAFETY: a live buffer.
                    let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                    let offset = s.gpu(*a) - base;
                    // Raw views start on 16 bytes: from the 16 bytes
                    // below, and the shader adds the rest to its offsets
                    // (`victory_shader::emit::USER_VIEW_BIAS`). (An address
                    // not on 16 bytes got a null view at first: the
                    // builder's counters are at such addresses.)
                    let bias = offset & 15;
                    host.raw_uav_at(index, &s.buffer, offset - bias, s.left(*a).min(limit) + bias);
                }
                if shadow.is_none() {
                    host.null_raw_uav_at(index);
                }
                self.root_uav_slots
                    .insert(key, (index, shadow.as_ref().map(|(_, s)| s.clone())));
                (index, shadow)
            }
        };
        if let Some((a, s)) = &shadow {
            ready(*a, s);
        }
        let handle = host.gpu_handle(index);
        // SAFETY: an open list; the slot is in the bound view heap.
        unsafe {
            if compute {
                list.list.SetComputeRootDescriptorTable(param, handle);
            } else {
                list.list.SetGraphicsRootDescriptorTable(param, handle);
            }
        }
        true
    }

    /// Binds a root SRV as a one-view table
    /// ([`crate::pipeline::host::bounded_root_srvs`]): a raw view of the
    /// title buffer's host copy from `address` to the copy's end, or a null
    /// view (no address, no host copy, or an address not on 16 bytes). One
    /// dynamic slot per address per list, given back with the list's
    /// others. False if no slot could be had or no view heap is bound.
    fn root_srv_table(
        &mut self,
        list: &HostList,
        address: Option<u64>,
        param: u32,
        compute: bool,
        biased: bool,
    ) -> bool {
        let heap = match self.heaps[0] {
            0 => None,
            h => Some(crate::descriptor::heap(h as This)),
        };
        let Some((heap, host)) = heap.and_then(|h| Some((h, h.host()?))) else {
            once!("a root SRV without a bound view heap: the draw is dropped");
            return false;
        };
        // A view that begins early is another view than one that does not
        // (title addresses stay below bit 63).
        let key = (
            std::ptr::from_ref(heap) as usize,
            address.unwrap_or(0) | u64::from(biased) << 63,
        );
        let (index, shadow) = match self.root_srv_slots.get(&key) {
            Some((index, shadow)) => (*index, address.zip(shadow.clone())),
            None => {
                let shadow = address.and_then(|a| crate::shadow::find(a, 1).map(|s| (a, s)));
                let Some(index) = host.dynamic(1) else {
                    return false;
                };
                self.dynamic.push((key.0, index, 1));
                self.root_srv_slots
                    .insert(key, (index, shadow.as_ref().map(|(_, s)| s.clone())));
                match &shadow {
                    Some((a, s)) => {
                        // SAFETY: a live buffer.
                        let base = unsafe { s.buffer.GetGPUVirtualAddress() };
                        let offset = s.gpu(*a) - base;
                        if biased {
                            // From the 16 bytes below; the shader adds the
                            // rest (`victory_shader::emit::USER_VIEW_BIAS`).
                            let bias = offset & 15;
                            host.raw_at(index, &s.buffer, offset - bias, s.left(*a) + bias);
                        } else if offset.is_multiple_of(16) {
                            host.raw_at(index, &s.buffer, offset, s.left(*a));
                        } else {
                            // Raw views start on 16 bytes; one from the
                            // aligned start would shift every read.
                            once!(
                                address = format_args!("{a:#x}"),
                                "a root SRV not on 16 bytes reads zeros"
                            );
                            host.null_raw_at(index);
                        }
                    }
                    None => host.null_raw_at(index),
                }
                (index, shadow)
            }
        };
        // As for root descriptors (`root_view`): all that is left of the
        // buffer is brought up to date. The first 1 MiB only left what lay
        // past it stale (most mesh vertex streams reach further).
        if let Some((a, s)) = &shadow {
            s.refresh(list, *a, s.left(*a));
        }
        let handle = host.gpu_handle(index);
        // SAFETY: an open list; the slot is in the bound view heap.
        unsafe {
            if compute {
                list.list.SetComputeRootDescriptorTable(param, handle);
            } else {
                list.list.SetGraphicsRootDescriptorTable(param, handle);
            }
        }
        true
    }

    /// For a shader that picks buffers from the view heap by an index it
    /// computes (SM 6.6 dynamic resources): the GPU address of the heap's
    /// table of element strides, with every buffer view of the heap given
    /// its host slot and its memory brought up to date when `list` is
    /// submitted. Tables tell us which views a draw reads; nothing tells
    /// us which of the heap's a computed index names, so all of them are
    /// made ready, once per list.
    /// shortcut: the buffers are read, not written: what such a shader
    /// writes through a picked unordered access view stays in the host
    /// copy. A list refreshes them where it first runs such a shader;
    /// title writes recorded later in the same list are not seen.
    pub(super) fn heap_buffers(&self, list: &HostList) -> Option<u64> {
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        let host = heap.host()?;
        let gpu = host.strides_gpu()?;
        // One key per list, as textures have: no title resource is there.
        const ONCE: usize = usize::MAX - 0x5e;
        if !list.first_use(ONCE) {
            return Some(gpu);
        }
        // The list may outlive the title's heap object, which owns the table.
        if let Some(buffer) = host.strides_buffer() {
            list.keep(buffer);
        }
        // The pass itself once per frame: per list it ran up to 51 times a
        // frame over 81,000 views and 4,100 host copies, 18 s of every
        // frame (2026-11-24, run 11).
        // shortcut: what the title writes into such buffers between lists
        // of one frame is seen a frame late.
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        let frame = crate::frame::current();
        if FRAME.swap(frame, Ordering::Relaxed) == frame {
            return Some(gpu);
        }
        let started = std::time::Instant::now();
        // Per host heap: the host copy and range each slot's buffer view
        // reads, kept from pass to pass. Only the slots written since the
        // last pass are looked at again (83,000 slots a pass otherwise, 0.1 s
        // at best); all of them every 16 passes, because a view of a
        // released resource goes stale without a write, and a slot written
        // before its memory had a host copy is only made then.
        let mut kept = host.buffer_ranges.lock().unwrap_or_else(|e| e.into_inner());
        let crate::descriptor::host::BufferRanges { passes, slots: ranges } = &mut *kept;
        let cache_copy = |index, shadow| crate::shadow::HeapRangeCopy::new(shadow, |buffer| host.shows(index, buffer) == Some(true));
        let changed = host.buffer_changes();
        let slots = if *passes % 16 == 0 {
            ranges.clear();
            host.buffer_slots()
        } else {
            changed
        };
        *passes += 1;
        // Whether the device was there before the pass: a view that removes
        // it is named below.
        static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let mut alive = !GONE.load(Ordering::Relaxed) && crate::descriptor::host::device_removed().is_none();
        for (n, &index) in slots.iter().enumerate() {
            ranges.remove(&index);
            let Some(handle) = heap.handle(index) else {
                continue;
            };
            let Some(view) = host.mirror(index, handle, true) else {
                continue;
            };
            // Every 64 views while the device lives (a cheap query).
            if alive
                && n % 64 == 63
                && let Some(why) = crate::descriptor::host::device_removed()
            {
                alive = false;
                GONE.store(true, Ordering::Relaxed);
                let last: Vec<String> = slots[n - 63..=n]
                    .iter()
                    .filter_map(|&i| crate::descriptor::view(heap.handle(i)?).map(|v| format!("{i}: {v:?}")))
                    .map(|s| s.chars().take(200).collect())
                    .collect();
                tracing::error!(why, slot = index, "the host device went while buffer views of the heap were made; one of: {last:#?}");
                crate::host::log_removal_context();
            }
            // The copy the slot shows (`buffer_copy`), not the one the
            // view's range alone would find.
            let Some((shadow, address, len)) = crate::descriptor::host::buffer_copy(&view) else {
                continue;
            };
            #[cfg(feature = "diagnostics")]
            if host.shows(index, &shadow.buffer) == Some(false) {
                HEAP_VIEWS_ELSEWHERE.fetch_add(1, Ordering::Relaxed);
            }
            ranges.insert(index, (cache_copy(index, shadow), address, address + len));
        }
        // Per host copy, the sub-ranges its picked views cover (merged within a
        // write-watch page so multi-megabyte unrequested holes are not copied).
        let mut spans: std::collections::HashMap<
            usize,
            (std::sync::Arc<crate::shadow::Shadow>, Vec<(usize, usize)>),
        > = std::collections::HashMap::new();
        ranges.retain(|&index, (cached, from, to)| {
            let shadow = if let Some(shadow) = cached.acquire() {
                shadow
            } else {
                // A collected window can share its address with a newer
                // view. Resolve the current descriptor and its exact bounds.
                let view = heap.handle(index).and_then(|handle| host.mirror(index, handle, true));
                let Some((shadow, address, len)) = view.as_ref().and_then(crate::descriptor::host::buffer_copy) else {
                    return false;
                };
                *cached = cache_copy(index, shadow.clone());
                (*from, *to) = (address, address + len);
                shadow
            };
            let key = std::sync::Arc::as_ptr(&shadow) as usize;
            let entry = spans
                .entry(key)
                .or_insert_with(|| (shadow, Vec::new()));
            entry.1.push((*from as usize, *to as usize));
            true
        });
        let views = ranges.len() as u32;
        drop(kept);
        for (_, parts) in spans.values_mut() {
            crate::host::merge_copy_ranges(parts);
        }
        let bytes: u64 = spans
            .values()
            .flat_map(|(_, parts)| parts.iter().map(|&(a, b)| (b - a) as u64))
            .sum();
        // Memory that is not write-watched is copied whole by every refresh.
        // It was once refreshed only every 120 frames (unmapped pages read
        // one by one cost 14 GB a frame in run 11, before they were
        // remembered): streamed geometry then drew from stale buffers, and
        // the garbage ended runs (the card stopped answering 14-90 frames
        // into the opening cutscene; with every frame it ran on). The pass
        // costs some 30 ms a frame this way.
        static WHOLE: std::sync::Mutex<Option<std::collections::HashMap<usize, u64>>> = std::sync::Mutex::new(None);
        let mut whole_table = WHOLE.lock().unwrap_or_else(|e| e.into_inner());
        let whole = whole_table.get_or_insert_with(Default::default);
        let copies = spans.len();
        for (shadow, parts) in spans.into_values() {
            if shadow.unwatched() {
                // By the copy's number: a copy made where one let go was
                // (`shadow::let_go_idle`) has never been refreshed.
                let key = shadow.id() as usize;
                // `VICTORY_UNWATCHED_FRAMES` sets the interval (1: every frame).
                static EVERY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
                let every = *EVERY.get_or_init(|| {
                    std::env::var("VICTORY_UNWATCHED_FRAMES")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(1)
                });
                match whole.get(&key) {
                    Some(&last) if frame < last + every => continue,
                    _ => {
                        whole.insert(key, frame);
                    }
                }
            }
            for (from, to) in parts {
                shadow.refresh(list, from as u64, (to - from) as u64);
            }
        }
        drop(whole_table);
        #[cfg(feature = "diagnostics")]
        crate::copystat::scene::recorded_buffer_ranges(frame, views, copies);
        self.heap_textures(list, heap, host, &[], false);
        HEAP_BUFFER_PASSES.fetch_add(1, Ordering::Relaxed);
        HEAP_BUFFER_MICROS.fetch_add(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        static LOGGED: AtomicU64 = AtomicU64::new(0);
        // The first pass and every growth of the set by half.
        let seen = LOGGED.load(Ordering::Relaxed);
        if u64::from(views) > seen + seen / 2 {
            LOGGED.store(u64::from(views), Ordering::Relaxed);
            tracing::info!(
                slots = slots.len(),
                views,
                copies,
                mb = bytes >> 20,
                ms = started.elapsed().as_millis(),
                "buffer views of the heap made ready for shaders that pick them by index"
            );
        }
        Some(gpu)
    }

    /// [`State::heap_buffers`] for a shader that reads a descriptor's
    /// address as data: the GPU address of the host's table of the buffer
    /// views' title addresses by heap slot. The pass that readies the
    /// buffer views also fills the table.
    fn heap_views(&self, list: &HostList) -> Option<u64> {
        let heap = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())?;
        let host = heap.host()?;
        let gpu = host.views_gpu()?;
        self.heap_buffers(list)?;
        if let Some(buffer) = host.views_buffer() {
            list.keep(buffer);
        }
        Some(gpu)
    }

    /// Runs the pass that uploads textures picked by index
    /// ([`State::heap_textures`]) where nothing has asked for it yet
    /// ([`early_budgets`]): once a frame for a few milliseconds, at the
    /// frame's first draw with a view heap set, and with a larger budget
    /// of its own before every draw whose pixel shader is one of the
    /// title's bake programs. The uploads are recorded into `list` ahead
    /// of the draw being bound, as the world's pass records them.
    fn early_textures(&self, list: &HostList, p: &HostPipeline, compute: bool) {
        if !compute {
            self.surface_textures(list, p);
        }
        let (early_ms, bake_ms) = early_budgets();
        if compute || (early_ms == 0 && bake_ms == 0) {
            return;
        }
        if crate::preload::enabled() && self.heaps[0] == 0 {
            // Keep the frame's first upload opportunity for a draw with a view heap.
            return;
        }
        let family = p
            .stages
            .iter()
            .find_map(|s| BAKE_PIXEL_SHADERS.iter().position(|&h| h == s.shader.hash))
            .or_else(|| bake_tables(p).map(|_| BAKE_GENERIC));
        let bake = bake_ms > 0 && family.is_some();
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        // The milliseconds this frame's bake draws have taken so far: a
        // frame has several, and together they get `bake_ms`.
        static BAKED_MS: AtomicU64 = AtomicU64::new(0);
        let frame = crate::frame::current();
        let first = FRAME.swap(frame, Ordering::Relaxed) != frame;
        if first {
            BAKED_MS.store(0, Ordering::Relaxed);
        }
        let left = bake_ms.saturating_sub(BAKED_MS.load(Ordering::Relaxed));
        let budget = if bake && left > 0 {
            // What a bake may read must be there now: up to 2 GiB.
            (left, 2 << 30)
        } else if first && early_ms > 0 {
            (early_ms, 64 << 20)
        } else {
            return;
        };
        let Some(heap) = self
            .heaps
            .iter()
            .filter(|&&h| h != 0)
            .map(|&h| crate::descriptor::heap(h as This))
            .find(|h| !h.samplers())
        else {
            return;
        };
        let Some(host) = heap.host() else {
            return;
        };
        let bake = bake && left > 0;
        let n = EARLY_TEXTURE_PASSES[usize::from(bake)].fetch_add(1, Ordering::Relaxed) + 1;
        if bake && n.is_power_of_two() {
            let [slots, due, ..] = HEAP_TEXTURES_QUEUE.each_ref().map(|c| c.load(Ordering::Relaxed));
            tracing::info!(
                frame,
                bakes = n,
                queued_at_the_last_pass = slots,
                due_at_the_last_pass = due,
                uploaded_so_far = HEAP_TEXTURES.load(Ordering::Relaxed),
                "a draw of the title's decoration bake: textures picked by index are uploaded first (VICTORY_BAKE_TEXTURES_MS=0: not)"
            );
        }
        let began = std::time::Instant::now();
        static PRIORITY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        static BLEND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let priority_on = *PRIORITY.get_or_init(|| {
            std::env::var_os("VICTORY_BAKE_PRIORITY").is_none_or(|v| v != "0")
        });
        let blend_on = *BLEND.get_or_init(|| {
            std::env::var_os("VICTORY_BLEND_PRIORITY").is_none_or(|v| v != "0")
        });
        let preferred = family
            .filter(|&f| bake && priority_on && (f == 0 || blend_on))
            .map(|f| self.decoration_slots_of(p, heap, host, f))
            .unwrap_or_default();
        if family == Some(BAKE_GENERIC) {
            static GENERIC: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
            let n = GENERIC[0].fetch_add(1, Ordering::Relaxed) + 1;
            let named = GENERIC[1].fetch_add(preferred.len() as u64, Ordering::Relaxed) + preferred.len() as u64;
            if n.is_power_of_two() {
                tracing::info!(draws = n, slots_named = named, frame,
                    "bake draws recognised by what they read (VICTORY_BAKE_ANY=0: only the four known): their textures go first");
            }
        }
        if !preferred.is_empty() {
            self.ensure_bake_slots(list, heap, host, &preferred, frame, false);
        }
        PASS_BUDGET.set(Some(budget));
        self.heap_textures(list, heap, host, &preferred, false);
        PASS_BUDGET.set(None);
        if bake {
            BAKED_MS.fetch_add(began.elapsed().as_millis() as u64, Ordering::Relaxed);
        }
        if first && !bake && HEAP_TEXTURES_QUEUE[1].load(Ordering::Relaxed) > 0
            && let Some(budget) = crate::preload::texture_slice()
            && crate::preload::room()
        {
            PASS_BUDGET.set(Some(budget));
            self.heap_textures(list, heap, host, &[], true);
            PASS_BUDGET.set(None);
        }
    }

    fn all_surface_textures() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_ALL_SURFACE_TEXTURES").is_some_and(|v| v == "1"))
    }

    /// These deferred skin and world programs load their bindless indices from a
    /// byte buffer (table 0 + 0xac0), starting at user s14 (root 4, dword 1).
    /// When `VICTORY_ALL_SURFACE_TEXTURES=1`, any G-buffer draw (`targets >= 3`)
    /// outside the explicit hash tables also scans its 48-byte material header
    /// once per frame so vehicles, clothes, roads and facades promote their textures.
    fn surface_textures(&self, list: &HostList, p: &HostPipeline) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_SURFACE_TEXTURES").is_some_and(|v| v == "1")) {
            return;
        }
        let Some(ps) = p.stages.iter().find(|s| s.shader.stage == "pixel") else { return };
        static WORLD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let world = *WORLD.get_or_init(|| std::env::var_os("VICTORY_WORLD_TEXTURES").is_some_and(|v| v == "1"));
        const ALL_FIELDS: &[usize] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        let gbuffer_draw = self.depth != 0 && self.targets.len() >= 3 && Self::all_surface_textures();
        let (fields, ped, environment) = match material_fields(&ps.shader.hash) {
            Some((fields, ped)) => (fields, ped, false),
            None if world => match world_fields(&ps.shader.hash) {
                Some(fields) => (fields, false, true),
                None if gbuffer_draw => (ALL_FIELDS, false, true),
                None => return,
            },
            None if gbuffer_draw => (ALL_FIELDS, false, true),
            None => return,
        };
        static PED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if ped && !*PED.get_or_init(|| std::env::var_os("VICTORY_PED_TEXTURES").is_some_and(|v| v == "1")) {
            return;
        }
        let roots = self.roots_ref(false);
        let Some(Root::Constants(constants)) = roots.get(4) else { return };
        let Some(&offset) = constants.get(1) else { return };
        let frame_now = crate::frame::current();
        if environment {
            let Some(Root::Table(t0)) = roots.first() else { return };
            let record_key = t0.wrapping_add(u64::from(offset) << 16);
            thread_local! {
                static SEEN: std::cell::RefCell<(u64, Vec<u64>)> =
                    const { std::cell::RefCell::new((u64::MAX, Vec::new())) };
            }
            let already = SEEN.with(|cell| {
                let mut guard = cell.borrow_mut();
                if guard.0 != frame_now {
                    guard.0 = frame_now;
                    guard.1.clear();
                }
                if guard.1.contains(&record_key) {
                    return true;
                }
                if guard.1.len() < 768 {
                    guard.1.push(record_key);
                }
                false
            });
            if already {
                return;
            }
        }
        let entry = |slot: usize, byte_offset: u64| {
            let Root::Table(base) = roots.get(slot)? else { return None };
            crate::descriptor::view(base.checked_add(byte_offset)?)
        };
        let read = |slot, binding, start: u32, bytes: &mut [u8]| {
            let Some(view) = entry(slot, binding) else { return false };
            let range = match &view {
                View::Constant(base, len) => Some((*base, u64::from(*len))),
                _ => crate::descriptor::host::buffer_range(&view),
            };
            let Some((base, len)) = range else { return false };
            let Some(at) = base.checked_add(u64::from(start)) else { return false };
            u64::from(start) + bytes.len() as u64 <= len && crate::host::read_into(at as *const u8, bytes)
        };
        let Some(heap) = self.heaps.iter().copied().filter(|&h| h != 0)
            .map(|h| crate::descriptor::heap(h as This)).find(|h| !h.samplers()) else { return };
        let Some(host) = heap.host() else { return };
        let mut slots = Vec::with_capacity(fields.len() + 2);
        let mut push = |bytes: &[u8]| {
            let slot = u32::from_le_bytes(bytes.try_into().unwrap());
            if slot != 0 && slot < host.count() && !slots.contains(&slot)
                && heap.handle(slot).and_then(crate::descriptor::view).as_ref().is_some_and(crate::descriptor::host::is_texture_view) {
                slots.push(slot);
            }
        };
        let size = (fields[fields.len() - 1] + 1) * 4;
        let mut record = [0u8; 48];
        if read(0, 0xac0, offset, &mut record[..size]) {
            for &field in fields { push(&record[4 * field..4 * field + 4]); }
        }
        if matches!(ps.shader.hash.as_str(), "94d281151ca58b4f" | "818a9a0ec6a53abb") {
            // These variants also index two textures through a per-ped layer buffer.
            // The layer's byte offset comes from a separate CBV, not root constant s14.
            let mut base = [0u8; 4];
            let mut indices = [0u8; 8];
            if read(1, 0xe0, 28, &mut base) && read(0, 0x280, u32::from_le_bytes(base), &mut indices) {
                push(&indices[..4]);
                push(&indices[4..]);
            }
        }
        #[cfg(feature = "diagnostics")]
        {
            static CALLS: AtomicU64 = AtomicU64::new(0);
            let n = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 60 || n.is_power_of_two() {
                let views: Vec<_> = slots.iter().map(|&slot| describe(heap.handle(slot).and_then(crate::descriptor::view).as_ref())).collect();
                tracing::info!(frame = crate::queue::presented() + 1, shader = %ps.shader.hash, ped, environment, offset, ?slots, ?views, "deferred surface material texture record");
            }
        }
        self.ensure_bake_slots(list, heap, host, &slots, crate::frame::current(), environment);
    }

    /// Directly materializes and stages every mapped texture slot referenced by a
    /// character decoration bake/blend draw, even if `TextureQueue` pushed its
    /// `due` frame forward (backoff / grace) or previously evicted it.
    fn ensure_bake_slots(
        &self,
        list: &HostList,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        preferred: &[u32],
        frame: u64,
        environment: bool,
    ) {
        for &index in preferred {
            if index == 0 || index >= host.count() {
                continue;
            }
            // For common world draws the regular queue already services resident slots.
            // Prioritize pending work only, and use the current generation of the descriptor.
            if environment && host.texture_slot_write(index).is_none() {
                continue;
            }
            let Some(handle) = heap.handle(index) else {
                continue;
            };
            let Some(raw_view) = crate::descriptor::view(handle) else {
                continue;
            };
            if !crate::descriptor::host::is_texture_view(&raw_view) {
                continue;
            }
            let mut partly = None;
            if let View::Placed(false, resource, desc) = &raw_view {
                let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                let len = crate::resource::placed_view_bytes(resource, desc[4], address)
                    .or_else(|| crate::resource::placed_stream_bytes(resource))
                    .unwrap_or(1);
                let mapped = crate::texture::material_mapped_bytes(address, len as usize);
                if mapped == 0 {
                    // Defer a submission-time descriptor mirror retry in case the streaming
                    // worker maps the page before ExecuteCommandLists runs.
                    let heap_ptr = std::ptr::from_ref(heap) as usize;
                    list.defer_host(move || {
                        if crate::texture::material_mapped_bytes(address, len as usize) > 0 {
                            crate::descriptor::retry_texture(heap_ptr, index, handle, &raw_view);
                        }
                    });
                    continue;
                }
                if mapped < len {
                    partly = Some((frame + 1, mapped));
                }
            }
            let Some(view) = host.mirror(index, handle, true) else {
                continue;
            };
            let write = host.texture_slot_write(index);
            let placed = crate::descriptor::host::placed_texture(&view);
            let resource = match placed.as_ref().or(Some(&view)) {
                Some(&View::Shader(resource, _)) => resource as This,
                _ => continue,
            };
            if crate::resource::host_resource(resource).is_some_and(crate::texture::title_written) {
                readable(list, ResourceType::Srv, &view);
                let (_, whole) = crate::texture::staged(resource).unwrap_or((0, true));
                let again = partly.or_else(|| (!whole).then_some((frame + 4, 0)));
                if let (Some(again), Some(write)) = (again, write) {
                    host.texture_slot_done(index, write, Some(again));
                }
            }
        }
    }

    /// Extracts all valid texture heap slots referenced by the four atlas bake
    /// and layer-blend pixel shader variants (`BAKE_PIXEL_SHADERS`). Checks each variant's CBV and the base
    /// slots its instructions actually sample, then up to 64 layer records of 304
    /// bytes (collecting valid texture descriptors in the layer's texture fields).
    /// [`State::decoration_texture_slots`], or for a bake recognised by
    /// what it reads ([`BAKE_GENERIC`]) the slots its constants and the
    /// records it walks name ([`State::bake_tables_slots`]).
    fn decoration_slots_of(
        &self,
        p: &HostPipeline,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        family: usize,
    ) -> Vec<u32> {
        if family != BAKE_GENERIC {
            return self.decoration_texture_slots(heap, host, family);
        }
        bake_tables(p).map_or_else(Vec::new, |t| self.bake_tables_slots(heap, host, t))
    }

    /// The texture slots a bake draw of [`BakeTables`] `t` names: the five
    /// indices of its constants (bytes 0x20 to 0x60) and five of each record
    /// it walks (bytes 0 to 0x40 of a 304-byte record), from the first
    /// (constants byte 0x78) to the one past the last (0x7c), which the
    /// program looks at too; at most 256 records. An index counts only if
    /// its slot holds a texture view.
    fn bake_tables_slots(
        &self,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        t: BakeTables,
    ) -> Vec<u32> {
        let mut slots = Vec::new();
        let mut push_valid = |slot: u32| {
            if slot == 0 || slot >= host.count() || slots.contains(&slot) {
                return;
            }
            if heap
                .handle(slot)
                .and_then(crate::descriptor::view)
                .is_some_and(|v| crate::descriptor::host::is_texture_view(&v))
            {
                slots.push(slot);
            }
        };
        let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(t.slot)) else {
            return slots;
        };
        let at = |dwords: u32| table.checked_add(u64::from(dwords) * 4);
        let Some(View::Constant(address, size)) = at(t.constants).and_then(crate::descriptor::view) else {
            return slots;
        };
        let mut constants = [0u8; 128];
        if size < constants.len() as u32 || !crate::host::read_into(address as *const u8, &mut constants) {
            return slots;
        }
        let word = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        for offset in [0x20, 0x30, 0x40, 0x50, 0x60] {
            push_valid(word(&constants, offset));
        }
        let Some((base, len)) = at(t.records)
            .and_then(crate::descriptor::view)
            .as_ref()
            .and_then(crate::descriptor::host::buffer_range)
        else {
            return slots;
        };
        let (first, end) = (word(&constants, 0x78), word(&constants, 0x7c));
        let last = if end > first { end.saturating_add(1) } else { first };
        for record in first..last.min(first.saturating_add(256)) {
            let offset = u64::from(record) * 304;
            let Some(at) = base.checked_add(offset).filter(|_| offset + 0x44 <= len) else {
                break;
            };
            let mut head = [0u8; 0x44];
            if crate::host::read_into(at as *const u8, &mut head) {
                for field in [0, 0x10, 0x20, 0x30, 0x40] {
                    push_valid(word(&head, field));
                }
            }
        }
        slots
    }

    fn decoration_texture_slots(
        &self,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        family: usize,
    ) -> Vec<u32> {
        let mut slots = Vec::new();
        let mut push_valid = |slot: u32| {
            if slot == 0 || slot >= host.count() || slots.contains(&slot) {
                return;
            }
            if heap
                .handle(slot)
                .and_then(crate::descriptor::view)
                .is_some_and(|v| crate::descriptor::host::is_texture_view(&v))
            {
                slots.push(slot);
            }
        };
        let Some(Root::Table(table)) = self.roots_ref(false).get(1) else {
            return slots;
        };
        // Root table loads at byte 0x60 for family 0 (`c0a7fe77b1862e10`), and 0x20
        // for the three blend variants (`0..=3`). Other valid CBVs can coexist here.
        let (cbv_offset, bases): (u64, &[usize]) = match family {
            0 => (0x60, &[0x20]),
            1 => (0x20, &[0x20, 0x40]),
            2 => (0x20, &[0x20, 0x60]),
            3 => (0x20, &[0x20, 0x40, 0x60]),
            _ => return slots,
        };
        let Some(View::Constant(address, size)) = table.checked_add(cbv_offset).and_then(crate::descriptor::view) else {
            return slots;
        };
        let mut constants = [0u8; 128];
        if size < constants.len() as u32 || !crate::host::read_into(address as *const u8, &mut constants) {
            return slots;
        }
        let word = |i: usize| u32::from_le_bytes([constants[i], constants[i + 1], constants[i + 2], constants[i + 3]]);
        for &offset in bases {
            push_valid(word(offset));
        }
        let Some((base, len)) = crate::descriptor::view(*table)
            .as_ref()
            .and_then(crate::descriptor::host::buffer_range)
        else {
            return slots;
        };
        let start_layer = word(0x78);
        let end_layer = word(0x7c);
        if end_layer > start_layer {
            for layer in (start_layer..end_layer).take(64) {
                let offset = u64::from(layer) * 304;
                let Some(at) = base.checked_add(offset).filter(|_| offset + 32 <= len) else {
                    break;
                };
                let mut record_head = [0u8; 32];
                if crate::host::read_into(at as *const u8, &mut record_head) {
                    // Each 304-byte decoration layer record starts with its SRV heap indices
                    // (albedo at +0, plus optional normal/material/mask textures).
                    for field in [0usize, 4, 8, 12, 16, 20, 24] {
                        let slot = u32::from_le_bytes([
                            record_head[field],
                            record_head[field + 1],
                            record_head[field + 2],
                            record_head[field + 3],
                        ]);
                        push_valid(slot);
                    }
                }
            }
        }
        slots
    }

    /// Sample the actual render target immediately after a decoration draw.
    #[cfg(feature = "diagnostics")]
    fn capture_decoration(&self, list: &HostList) {
        if !crate::capture::decoration_enabled() {
            return;
        }
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else { return };
        let Some(family) = p.stages.iter().find_map(|s| BAKE_PIXEL_SHADERS.iter().position(|&hash| hash == s.shader.hash)) else { return };
        let Some(record) = self.target_handles.first().and_then(|&handle| crate::descriptor::rtv_record(handle)) else { return };
        if self.color0 == 0 || record.resource as usize != self.color0 { return; }
        static DRAWS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
        let n = DRAWS[family].fetch_add(1, Ordering::Relaxed) + 1;
        if n > 16 || !n.is_power_of_two() {
            return;
        }
        tracing::info!(draw = n, shader = BAKE_PIXEL_SHADERS[family], state = %p.state,
            stencil_ref = ?self.stencil, "fixed function state of the sampled decoration draw");
        if matches!(family, 0 | 3) && let Some(heap) = self.heaps.iter().copied().filter(|h| *h != 0)
                .map(|h| crate::descriptor::heap(h as This)).find(|h| !h.samplers())
            && let Some(host) = heap.host()
        {
            for (order, slot) in self.decoration_texture_slots(heap, host, family).into_iter().enumerate() {
                let view = heap.handle(slot).and_then(crate::descriptor::view);
                let desc = match view.as_ref() {
                    Some(v) if crate::descriptor::host::is_texture_view(v) => describe(Some(v)),
                    Some(_) => "non-texture".into(),
                    None => "no view".into(),
                };
                let host_resource = heap.host().and_then(|h| h.bound_shape(slot));
                tracing::info!(shader = BAKE_PIXEL_SHADERS[family], draw = n, order, slot, %desc, ?host_resource, "sampled texture of the decoration shader at recording");
            }
        }
        // These are the title-side inputs at submission. Their raw words
        // can be matched to the actual shader's resource index arithmetic.
        if n <= 4 && let Some(stage) = p.stages.iter().find(|s| s.shader.hash == BAKE_PIXEL_SHADERS[family]) {
            let frame = crate::queue::presented() + 1;
            for u in &stage.translated().used {
                if u.root != RootType::Table { continue; }
                let Some(Root::Table(table)) = self.roots_ref(false).get(usize::from(u.slot)) else { continue };
                let Some(view) = crate::descriptor::view(table + 4 * u64::from(u.table_offset_dwords)) else { continue };
                let (address, len) = match &view {
                    View::Constant(address, size) => (*address, u64::from(*size)),
                    _ => match crate::descriptor::host::buffer_range(&view) {
                        Some(range) => range,
                        None => continue,
                    },
                };
                let name = format!("material-{}-{n}-frame-{frame}-s{}-dw{}-title-submit", stage.shader.hash, u.slot, u.table_offset_dwords);
                crate::capture::decoration_input(list, name, address, len);
            }
        }
        let Some(v) = self.viewports.first() else { return };
        let mut area = [v.TopLeftX.max(0.) as u32, v.TopLeftY.max(0.) as u32,
            (v.TopLeftX + v.Width).max(0.) as u32, (v.TopLeftY + v.Height).max(0.) as u32];
        if let Some(scissor) = self.scissors.first() {
            area[0] = area[0].max(scissor.left.max(0) as u32);
            area[1] = area[1].max(scissor.top.max(0) as u32);
            area[2] = area[2].min(scissor.right.max(0) as u32);
            area[3] = area[3].min(scissor.bottom.max(0) as u32);
        }
        for (index, &handle) in self.target_handles.iter().take(5).enumerate() {
            if let Some(target) = crate::descriptor::rtv_record(handle) {
                crate::capture::decoration(list, target, BAKE_PIXEL_SHADERS[family], n, index, area);
            }
        }
    }

    /// The texture side of [`State::heap_buffers`]: textures the title fills
    /// itself (streamed pages, layout-library copies) whose views sit in the
    /// view heap are created (placed textures have no host texture until
    /// something reads them) and uploaded, as a table read would do, for
    /// shaders that pick them by a computed index. Within a budget of bytes
    /// per frame and in all; the rest waits for later lists and frames.
    /// The most recently written slots first (`TextureQueue::due`); slots
    /// draws read through tables are not in the queue.
    /// shortcut: uploaded once, and again only when the title rewrites the
    /// slot. A placed texture not all mapped yet is uploaded with what is
    /// there and looked at again (1, 2, 4, ... frames later, at most about
    /// a second): uploaded again when more of it is mapped. Pages mapped
    /// in place of others, and contents changed with no descriptor write,
    /// are missed (hook the page-mapping events for those).
    /// `VICTORY_HEAP_TEXTURES=0` turns it off.
    fn heap_textures(
        &self,
        list: &HostList,
        heap: &crate::descriptor::Heap,
        host: &crate::descriptor::host::HostHeap,
        preferred: &[u32],
        preload: bool,
    ) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var_os("VICTORY_HEAP_TEXTURES").is_none_or(|v| v != "0")) {
            return;
        }
        /// Bytes of texture memory staged per frame.
        // `VICTORY_TEXTURE_STAGE_MB` raises it: a backlog of tens of thousands of
        // textures (a scene's first minutes) then drains in fewer frames.
        static PER_FRAME_MB: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let per_frame: u64 = *PER_FRAME_MB.get_or_init(|| {
            std::env::var("VICTORY_TEXTURE_STAGE_MB").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(192)
        }) << 20;
        static FRAME: AtomicU64 = AtomicU64::new(u64::MAX);
        static SPENT: AtomicU64 = AtomicU64::new(0);
        let frame = crate::frame::current();
        if FRAME.swap(frame, Ordering::Relaxed) != frame {
            SPENT.store(0, Ordering::Relaxed);
        }
        // No more of them are made while the card has no room
        // (`resource::room`): by what is alive now, not by what was ever
        // staged (4 GB in all, after which later textures stayed empty for
        // the run). The ones nothing names any more are let go, which
        // makes room again: so the slots are still looked at (the pass
        // returned here, and a slot whose texture had been streamed out
        // kept its host copy for as long as the card was full).
        let room = crate::resource::room();
        if !room {
            HEAP_TEXTURES_FULL.fetch_add(1, Ordering::Relaxed);
            once!("textures picked by index: the card has no room for more; they wait");
        }
        let mut refused = 0;
        // Slots whose texture's memory the runtime mapped, unmapped or
        // wrote since the last pass are due again.
        host.texture_slots_remapped(frame);
        let (due, census) = host.texture_slots_due(frame, 4096, preferred);
        HEAP_TEXTURES_WAITING.store(census[0], Ordering::Relaxed);
        for (count, now) in HEAP_TEXTURES_QUEUE.iter().zip(census) {
            count.store(now, Ordering::Relaxed);
        }
        // The frames in about four seconds, between 16 and 256: how long a
        // slot with nothing to upload waits at most for its next look. In
        // frames alone it was 120: four minutes at the opening cutscene's
        // half a frame per second, while the title streams by the clock.
        // (About a second before the runtime told of the memory it maps:
        // the looks are now only for what that does not tell.)
        static PASSED: AtomicU64 = AtomicU64::new(0);
        let now = crate::host::now_ms();
        let took = now.saturating_sub(PASSED.swap(now, Ordering::Relaxed)).max(1);
        let most = (4000 / took).clamp(16, 256);
        // What a table entry of a texture a shader samples says.
        let sampled = UsedResource {
            kind: ResourceType::Srv,
            root: RootType::Table,
            table_offset_dwords: 0,
            lower_bound: 0,
            stride: 0,
            dwords: 8,
            user_data: 0,
            slot: 0,
        };
        // Also within a time per pass: the pass runs on a thread that
        // records the frame, and making and staging 192 MB of textures took
        // 1.6-2.2 s of each of the world's first twenty frames (run 20).
        // The rest waits for the next frames, as it does past the bytes.
        static SPAN_MS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let span = std::time::Duration::from_millis(*SPAN_MS.get_or_init(|| {
            std::env::var("VICTORY_TEXTURE_STAGE_MS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(250)
        }));
        // A backlog (a scene's first minutes: 22,000 slots due, 2-3 minutes of black
        // surfaces at 192 MB a frame) gets three times the bytes and the time until it
        // drains; `VICTORY_TEXTURE_CATCHUP=0` keeps the plain budget.
        static CATCHUP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let catchup = *CATCHUP.get_or_init(|| std::env::var_os("VICTORY_TEXTURE_CATCHUP").is_none_or(|v| v != "0"));
        let (per_frame, span) = if catchup && due.len() >= 1024 { (per_frame * 3, span * 3) } else { (per_frame, span) };
        // A run made early (`State::early_textures`) has a budget of its
        // own: its bytes on top of what the frame has spent so far.
        // (Not `most`: that is the longest wait between looks, used below.)
        let (span, bytes_at_most) = match PASS_BUDGET.get() {
            Some((ms, bytes)) => {
                (std::time::Duration::from_millis(ms), SPENT.load(Ordering::Relaxed).saturating_add(bytes))
            }
            None => (span, per_frame),
        };
        let began = std::time::Instant::now();
        // Bytes of textures uploaded in this pass so far: used to gate
        // giant textures under a budget (one alone is allowed when nothing
        // else has been done yet, to avoid starvation).
        let mut done_bytes: u64 = 0;
        let mut staged_slots = 0;
        for (index, write) in due {
            if SPENT.load(Ordering::Relaxed) >= bytes_at_most || began.elapsed() > span {
                break;
            }
            if preload {
                // Never speculate on writable surfaces, unknown sizes, or a
                // single large upload that would overrun the extra byte budget.
                let Some(View::Placed(false, desc, _)) = heap.handle(index).and_then(crate::descriptor::view) else { continue };
                let remaining = bytes_at_most.saturating_sub(SPENT.load(Ordering::Relaxed));
                if !crate::resource::fits_preload(&desc, remaining) {
                    continue;
                }
                if crate::preload::texture_slice() != PASS_BUDGET.get() { break; }
            }
            // A placed texture whose memory is not mapped (not streamed in
            // yet, or streamed out again: the heap keeps tens of thousands
            // of such views) gets no host texture; looked at again soon (a
            // title writes a texture's view before its pages are mapped,
            // and the pass runs early in a frame). One of which some is
            // mapped (a texture streaming in: its smaller mips lie at the
            // start of its memory and arrive first) is uploaded with what
            // is there, and again when more is. (It was uploaded again
            // every 120 frames, changed or not; and asked by its first
            // page alone, one whose first page is the one missing counted
            // as not there.)
            // A slot uploaded whole is looked at again a few times
            // (`RECHECK_FRAMES`): the title writes a texture's view, and
            // may fill the texture's memory itself only afterwards, with
            // no descriptor write and nothing from the runtime to tell of
            // it. The host copy then kept what the memory held at the
            // first look for the rest of the run. The look reads 48 KiB;
            // only a changed texture is uploaded again.
            // `VICTORY_HEAP_RECHECK=0`: uploaded once, as before.
            if let Some((at, len, print, looks, uploaded)) = host.texture_slot_checked(index) {
                if crate::texture::fingerprint(at, len) == print {
                    HEAP_TEXTURES_RECHECKED[0].fetch_add(1, Ordering::Relaxed);
                    match RECHECK_FRAMES.get(usize::from(looks) + 1) {
                        Some(wait) => {
                            host.texture_slot_recheck(index, write, frame + wait, (at, len), print, looks + 1, uploaded)
                        }
                        None => host.texture_slot_done(index, write, None),
                    }
                    continue;
                }
                let n = HEAP_TEXTURES_RECHECKED[1].fetch_add(1, Ordering::Relaxed);
                if n < 200 || n.is_multiple_of(1000) {
                    tracing::warn!(
                        slot = index,
                        address = format_args!("{at:#x}"),
                        bytes = len,
                        frames_after_upload = frame.saturating_sub(uploaded),
                        looks,
                        changed = n + 1,
                        "a texture picked by index changed after its upload with nothing to tell of it: uploaded again"
                    );
                }
            }
            let mut partly = None;
            let mut placed_bytes = None;
            // Guarded before it is read: a write by the title after this
            // faults and makes the slot due again, one before it is in what
            // the upload reads (`crate::watch::guard_texture`).
            let mut guarded = false;
            if let Some(View::Placed(false, resource, desc)) = heap.handle(index).and_then(crate::descriptor::view) {
                let address = u64::from(desc[10]) | u64::from(desc[11]) << 32;
                let len = crate::resource::placed_stream_bytes(&resource).unwrap_or(1);
                placed_bytes = Some(len);
                let mapped = crate::texture::mapped_bytes(address as *const u8, len as usize);
                if mapped == 0 {
                    HEAP_TEXTURES_AWAY.fetch_add(1, Ordering::Relaxed);
                    // Streamed out: what the slot showed is let go.
                    host.texture_slot_gone(index);
                    host.texture_slot_later(index, write, frame, most);
                    continue;
                }
                if mapped < len {
                    if mapped <= host.texture_slot_mapped(index) {
                        HEAP_TEXTURES_PARTLY[0].fetch_add(1, Ordering::Relaxed);
                        host.texture_slot_later(index, write, frame, most);
                        continue;
                    }
                    if !crate::texture::committed(address as *const u8, 1) {
                        HEAP_TEXTURES_PARTLY[2].fetch_add(1, Ordering::Relaxed);
                    }
                    partly = Some(mapped);
                }
                if partly.is_none() && crate::watch::heap_guard() {
                    guarded = crate::watch::guard_texture(address as usize, len as usize);
                }
            }
            // A texture object the host renders to or writes holds the
            // host's own contents: nothing to bring up to date, and this
            // pass is no use of it (its host copy is made when something
            // uses it, and its slots then: `descriptor::make_waiting`).
            if let Some(View::Shader(object, _)) = heap.handle(index).and_then(crate::descriptor::view)
                && crate::resource::buffer_bytes(object as This).is_none()
                && !crate::resource::title_fills(object as This)
            {
                host.texture_slot_done(index, write, None);
                continue;
            }
            // From here on a host texture is made: not without room. When
            // whole copies have no room left, make lower-mip copies up to
            // `room_for_short` so surfaces do not stay black on 4 GB cards.
            let mut short = false;
            if !room {
                short = crate::resource::room_for_short();
                if !short {
                    HEAP_TEXTURES_REFUSED.fetch_add(1, Ordering::Relaxed);
                    refused += 1;
                    if refused > 256 {
                        break;
                    }
                    continue;
                }
                HEAP_TEXTURES_SHORT.fetch_add(1, Ordering::Relaxed);
            }
            let _short = short.then(crate::resource::ShortOfRoom::begin);
            // Under a budget (early or bake pass): recheck time before the
            // heavy work. For a placed view whose retained mip span we
            // know, a smaller texture can still fit later in this pass.
            const PER_TEXTURE_BUDGET: u64 = 64 << 20;
            if PASS_BUDGET.get().is_some() {
                if began.elapsed() > span {
                    break;
                }
                let estimate = if crate::texture::mip_prefix() { placed_bytes.unwrap_or(PER_TEXTURE_BUDGET) } else { PER_TEXTURE_BUDGET };
                if done_bytes > 0
                    && SPENT.load(Ordering::Relaxed).saturating_add(estimate)
                        > bytes_at_most
                {
                    if placed_bytes.is_some() && crate::texture::mip_prefix() {
                        continue;
                    }
                    break;
                }
            }
            let view = heap.handle(index).and_then(|handle| host.mirror(index, handle, true));
            let placed = view.as_ref().and_then(crate::descriptor::host::placed_texture);
            let resource = match placed.as_ref().or(view.as_ref()) {
                Some(&View::Shader(resource, _)) => resource as This,
                _ => {
                    host.texture_slot_done(index, write, None);
                    continue;
                }
            };
            let title_fills = crate::resource::host_resource(resource).is_some_and(crate::texture::title_written);
            if !title_fills {
                // a render target, a depth or unordered access texture: the host's own
                host.texture_slot_done(index, write, None);
                continue;
            }
            // A texture that has a staging buffer now is one draws read
            // through a table: they upload it, and check it at every
            // submission that samples it.
            let tabled = crate::texture::is_staged(resource);
            if let Some(view) = &view {
                readable(list, sampled.kind, view);
            }
            // A texture view the host refuses removes the device: name it.
            static GONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !GONE.load(Ordering::Relaxed)
                && let Some(why) = crate::descriptor::host::device_removed()
            {
                GONE.store(true, Ordering::Relaxed);
                let text: String = format!("{view:?}").chars().take(300).collect();
                tracing::error!(why, slot = index, "the host device went while textures picked by index were made ready; last: {text}");
                crate::host::log_removal_context();
                return;
            }
            let (bytes, whole) = crate::texture::staged(resource).unwrap_or((0, true));
            if PASS_BUDGET.get().is_some_and(|(_, bytes)| bytes == 2 << 30) && crate::texture::mip_prefix() && bytes > 0 {
                static OBSERVED: AtomicU64 = AtomicU64::new(0);
                let count = OBSERVED.fetch_add(1, Ordering::Relaxed) + 1;
                let priority = preferred.contains(&index);
                if (priority || count <= 8 || count.is_power_of_two()) && let Some(texture) = crate::resource::host_resource(resource) {
                    // SAFETY: a live texture, used by readable() above.
                    let d = unsafe { texture.GetDesc() };
                    tracing::info!(frame, slot = index, count, preferred = priority, whole, bytes, width = d.Width, height = d.Height, format = d.Format.0, dropped = crate::resource::dropped(resource), "native texture prepared on the descriptor heap before a decoration draw");
                }
            }
            // Not all of it there: looked at again next frame, and from
            // then on as a slot with nothing new (a placed texture: until
            // more of it is mapped; a texture object at an address the
            // title mapped: again in 120 frames, as before).
            // The host resource may have chosen a complete, coarser
            // chain at creation. Its staging span is authoritative.
            let partly = partly.filter(|_| !(crate::texture::mip_prefix() && bytes > 0 && whole));
            let again = match partly {
                Some(mapped) => Some((frame + 1, mapped)),
                None => (!whole).then_some((frame + 120, 0)),
            };
            if again.is_some() {
                HEAP_TEXTURES_PARTLY[1].fetch_add(1, Ordering::Relaxed);
            }
            if tabled {
                // Nothing was staged here, so nothing is counted or spent,
                // and the staging buffer stays: taking it away made the
                // next draw that reads the texture through a table stage,
                // detile and upload all of it once more.
                HEAP_TEXTURES_TABLED.fetch_add(1, Ordering::Relaxed);
                host.texture_slot_done(index, write, again);
                continue;
            }
            // Uploaded: the list holds the staging buffer until it has run;
            // a table read, or the next look at a texture not all mapped
            // yet, makes it anew. (Kept for those until now: every partly
            // streamed texture of the heap held a staging buffer of its full
            // size for good.)
            let memory = if again.is_none() && heap_recheck() {
                crate::texture::staged_memory(resource)
            } else {
                None
            };
            crate::texture::unstage(resource);
            SPENT.fetch_add(bytes, Ordering::Relaxed);
            done_bytes = done_bytes.saturating_add(bytes);
            if bytes > 0 {
                staged_slots += 1;
            }
            HEAP_TEXTURE_BYTES.fetch_add(bytes, Ordering::Relaxed);
            HEAP_TEXTURES.fetch_add(1, Ordering::Relaxed);
            if crate::watch::heap_guard() && again.is_none() {
                HEAP_TEXTURES_GUARDED[usize::from(!guarded)].fetch_add(1, Ordering::Relaxed);
            }
            match memory {
                // Whole, uploaded and guarded: the title's next write to it
                // makes it due again, however late.
                _ if guarded && again.is_none() => host.texture_slot_done(index, write, None),
                // Whole and uploaded: looked at again (see above).
                Some((at, len)) => {
                    let print = crate::texture::fingerprint(at, len);
                    host.texture_slot_recheck(index, write, frame + RECHECK_FRAMES[0], (at, len), print, 0, frame);
                }
                None => host.texture_slot_done(index, write, again),
            }
        }
        if preload && staged_slots > 0 {
            tracing::info!(frame, staged_slots, bytes = done_bytes, "material texture uploads recorded ahead");
        }
    }

    /// For the frame listing, after a dropped dispatch's line: its group
    /// counts and the compute root arguments it was recorded with (root
    /// constants as hex dwords, root views with the title buffer they
    /// point into). A program that does not translate has no bindings to
    /// list; these say which memory it would have read and written (the
    /// ray-tracing structure builder passes its buffers this way).
    #[cfg(feature = "diagnostics")]
    fn list_dropped_roots(&self, groups: [u32; 3]) {
        crate::capture::op(0, || {
            use std::fmt::Write;
            let [x, y, z] = groups;
            let mut text = format!("  its roots ({x}x{y}x{z}):");
            for (slot, root) in self.compute.iter().enumerate() {
                match root {
                    Root::None => {}
                    Root::Table(a) => {
                        let _ = write!(text, " {slot}=table {a:#x}");
                    }
                    Root::Constants(v) => {
                        let _ = write!(text, " {slot}=constants {:x?}", &v[..v.len().min(48)]);
                    }
                    Root::View(a) => {
                        let _ = write!(text, " {slot}=view {a:#x}");
                        match crate::shadow::extent(*a) {
                            Some((start, len)) => {
                                let _ = write!(text, " in buffer {start:#x}+{len:#x}");
                            }
                            None => text.push_str(" in no buffer"),
                        }
                    }
                }
            }
            text
        });
    }

    /// Runs a dispatch on the host.
    pub(crate) fn dispatch(&mut self, list: &HostList, x: u32, y: u32, z: u32) {
        // It may write the arguments a window holds clamped.
        self.window = None;
        if crate::pipeline::is_skipped(self.pipeline as This) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return;
        }
        // `VICTORY_OCCLUSION_OFF=1`: the occlusion pyramid is not built, so
        // the title's culling leaves nothing out.
        if crate::pipeline::builds_occlusion(self.pipeline as This) {
            once!("the occlusion pyramid is not built (VICTORY_OCCLUSION_OFF=1): nothing is culled by it");
            return;
        }
        // A program that serves rays which do not run is left out.
        if crate::pipeline::idle_without_rays(self.pipeline as This) {
            once!("the program that activates the screen probes' rays is left out: no rays run");
            return;
        }
        // The ray-tracing structure builder's stages run all or none.
        if crate::pipeline::is_builder(self.pipeline as This) && !crate::pipeline::builder_runs() {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                crate::pipeline::note_why("a stage of the ray-tracing structure builder, which is off".to_owned());
                self.list_dropped_roots([x, y, z]);
            }
            return;
        }
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            once!(
                pipeline = format_args!("{:#x}", self.pipeline),
                "a dispatch without a host pipeline dropped"
            );
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                crate::pipeline::note_drop(self.pipeline as This);
                self.list_dropped_roots([x, y, z]);
            }
            return;
        };
        if !p.compute {
            once!("a dispatch with a graphics pipeline");
            return;
        }
        self.plane_before_draw(list);
        if !self.bind(list, p, true) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            // A stage of the structure builder that cannot be bound is a
            // dropped stage: the others stop too.
            if crate::pipeline::is_builder(self.pipeline as This) {
                crate::pipeline::builder_off("one of its dispatches could not be bound");
            }
            return;
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| self.op_text(format!("dispatch {x}x{y}x{z}"), true));
        // SAFETY: an open list with everything set.
        unsafe { list.list.Dispatch(x, y, z) };
        DISPATCHED.fetch_add(1, Ordering::Relaxed);
        if crate::host::display::opaque_enabled() && p.stages.first().is_some_and(|s| s.shader.hash == "f0c91b4d2578f5bf") {
            // Compute pass `f0c91b4d2578f5bf` binds all three camera G-buffer resources together.
            let entry = |slot: usize, offset: u64| {
                let Root::Table(base) = self.compute.get(slot)? else { return None; };
                crate::descriptor::view(base.checked_add(offset * 4)?)
            };
            if let (Some(View::Unordered(hdr, ..)), Some(View::Shader(color, color_view)), Some(View::Shader(depth, _))) =
                (entry(1, 56), entry(0, 584), entry(0, 432))
            {
                let normal = match entry(0, 1168) {
                    Some(View::Shader(r, _)) => r,
                    _ => 0,
                };
                list.opaque_surfaces(Some(hdr as This), color as This, depth as This, normal as This,
                    color_view.is_some_and(|v| v[0] == 29));
            }
        }
        if self.ambient(list, p) {
            self.host_pipeline = 0;
            self.host_roots = [0; 2];
            self.host_heaps = [0; 2];
        }
    }

    /// After a dispatch of `p`: the least indirect light, if it is the
    /// program that resolves it, or reflection clamping after history / ray-miss ([`crate::ambient`]).
    fn ambient(&self, list: &HostList, p: &HostPipeline) -> bool {
        let Some(stage) = p.stages.first().filter(|s| {
            s.shader.resolves_light
                || s.shader.ends_reflections
                || (crate::ambient::eyes_fix()
                    && (s.shader.ray_miss_reflections || s.shader.water_reflections))
        }) else {
            return false;
        };
        let view = |kind: ResourceType, (slot, offset): (u8, u32)| {
            let u = stage.translated().used.iter().find(|u| {
                u.kind == kind
                    && u.root == RootType::Table
                    && (u.slot, u.table_offset_dwords) == (slot, offset)
            })?;
            let Some(Root::Table(table)) = self.roots_ref(true).get(usize::from(u.slot)) else {
                return None;
            };
            crate::descriptor::view(table + u64::from(u.table_offset_dwords) * 4)
        };
        if stage.shader.water_reflections {
            if let Some(crate::descriptor::View::Shader(r, _) | crate::descriptor::View::Unordered(r, ..)) =
                view(ResourceType::Srv, crate::ambient::RAY_MISS_OUT)
                && r != 0
            {
                crate::ambient::note_water(r);
            }
            return false;
        }
        if stage.shader.ray_miss_reflections {
            return match view(ResourceType::Uav, crate::ambient::RAY_MISS_OUT) {
                Some(crate::descriptor::View::Unordered(r, ..))
                    if r != 0 && !crate::ambient::is_water(r) =>
                {
                    crate::ambient::hold(list, r as This)
                }
                _ => false,
            };
        }
        if !stage.shader.resolves_light {
            return match view(ResourceType::Uav, crate::ambient::REFLECTIONS) {
                Some(crate::descriptor::View::Unordered(r, ..)) if r != 0 => {
                    crate::ambient::hold(list, r as This)
                }
                _ => false,
            };
        }
        let Some(crate::descriptor::View::Unordered(light, ..)) =
            view(ResourceType::Uav, crate::ambient::LIGHT)
        else {
            once!("no ambient light: the program's light is not where it was");
            return false;
        };
        let depth = match view(ResourceType::Srv, crate::ambient::DEPTH) {
            Some(crate::descriptor::View::Shader(depth, _)) => Some(depth as This),
            _ => None,
        };
        crate::ambient::raise(list, light as This, depth)
    }

    /// What a draw or dispatch runs, for the device-removed report
    /// (diagnostics): the pipeline, then per stage the user data it gets
    /// (with the view at that heap index, if one is), the host addresses
    /// of its root views and the views its tables name.
    #[cfg(feature = "diagnostics")]
    fn op_text(&self, kind: String, compute: bool) -> String {
        use std::fmt::Write;
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return kind;
        };
        let mut text = format!("{kind} {}", p.name);
        // What it draws into (a dispatch writes through its views below).
        if !compute {
            let described = |t: usize| {
                crate::resource::host_made(t as This).map(|r| {
                    // SAFETY: a live resource.
                    let d = unsafe { r.GetDesc() };
                    format!("{t:#x} {}x{} f{}", d.Width, d.Height, d.Format.0)
                })
            };
            let targets: Vec<String> = self.targets.iter().filter_map(|&t| described(t)).collect();
            let _ = write!(text, " targets {targets:?} depth {:?} state [{}]", described(self.depth), p.state);
            // The title's scissor and viewport at this draw (the first of
            // each): the title draws what it sees through a
            // portal (a window, from inside a room) under the portal's
            // rectangle, and the listing did not say which draws those are.
            if let Some(r) = self.scissors.first() {
                let _ = write!(text, " scissor [{} {} {} {}]", r.left, r.top, r.right, r.bottom);
            }
            if let Some(v) = self.viewports.first() {
                let _ = write!(
                    text,
                    " viewport [{} {} {} {} depth {}..{}]",
                    v.TopLeftX, v.TopLeftY, v.Width, v.Height, v.MinDepth, v.MaxDepth
                );
            }
        }
        let views = (self.heaps[0] != 0)
            .then(|| crate::descriptor::heap(self.heaps[0] as This).host())
            .flatten();
        for stage in &p.stages {
            let t = stage.translated();
            let _ = write!(text, " | {}:", stage.shader.hash);
            for u in &t.host.user_data {
                let v = match u.root {
                    RootType::Other(kind) => self.host_word(compute, kind, u.slot, u.dword, None),
                    _ => self.user_value(compute, u.slot, u.root, u.dword),
                };
                let _ = write!(text, " u{}={v:#x}", u.index);
                let index = if u.root == RootType::Table { v / 32 } else { v };
                if let Some(slot) = views.and_then(|h| h.describe_slot(index)) {
                    let _ = write!(text, " [heap {index}: {slot}]");
                }
            }
            for &(slot, _) in stage.root_cbvs.iter().chain(&stage.root_srvs).chain(&stage.root_uavs) {
                if let Some(Root::View(address)) = self.roots_ref(compute).get(usize::from(slot)) {
                    let host = crate::shadow::find(*address, 1)
                        .map(|s| (s.gpu(*address), s.left(*address)));
                    let _ = write!(text, " root{slot}={address:#x} host {host:#x?}");
                }
            }
        }
        let _ = write!(text, " tables {:?}", self.reads(compute));
        text
    }

    /// A mesh draw under `VICTORY_MESH_TEST=scissor` rasterises one pixel:
    /// the scissors before it (`on`), the title's after it.
    fn mesh_scissor(&self, list: &HostList, on: bool) {
        if mesh_test() != 2 {
            return;
        }
        if on {
            let one = RECT { left: 0, top: 0, right: 1, bottom: 1 };
            crate::draw::scissors(list, &vec![one; self.scissors.len().max(1)]);
        } else if !self.scissors.is_empty() {
            crate::draw::scissors(list, &self.scissors);
        }
    }

    /// Associate refused mesh draws with the resources in the target dump.
    #[cfg(feature = "diagnostics")]
    fn missed_mesh(&self, list: &HostList) {
        let frame = crate::queue::presented() + 1;
        if crate::capture::target_frame(frame) {
            let reason = crate::pipeline::drop_reason(self.pipeline as This);
            crate::capture::op(std::ptr::from_ref(list) as usize, || {
                format!("MISSED MESH {reason:?} color {:x?} depth {:x}", self.targets, self.depth)
            });
        }
    }

    /// Runs a mesh dispatch of `(x, y, z)` groups on the host.
    pub(crate) fn dispatch_mesh(&mut self, list: &HostList, x: u32, y: u32, z: u32) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("mesh", x, y);
        // Resolve once. A worker may publish an emulated PSO after a pending
        // lookup; a later lookup must not bind that VS for a native DispatchMesh.
        let pipeline = (mesh_test() != 1 && mesh_kept(self.pipeline))
            .then(|| crate::pipeline::host_pipeline(self.pipeline as This)).flatten();
        if let Some(p) = pipeline
            && let Some(emul) = &p.emulated_mesh
        {
            // Indirect emulated draws already call early_textures. Direct
            // DispatchMesh bypasses bind(), including its material uploads.
            static BAKE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *BAKE.get_or_init(|| std::env::var_os("VICTORY_DIRECT_MESH_BAKE").is_some_and(|v| v == "1"))
                && let Some(stage) = p.stages.iter().find(|s| BAKE_PIXEL_SHADERS.contains(&s.shader.hash.as_str()))
            {
                once!(shader = %stage.shader.hash, "preparing indexed textures for a direct emulated material draw");
                self.early_textures(list, p, false);
            }
            let ran = self.run_emulated_mesh(list, p, emul, #[cfg(feature = "diagnostics")] None, |l| {
                // SAFETY: the original group counts are valid for a compute dispatch.
                unsafe { l.Dispatch(x, y, z) }
            });
            if ran {
                DRAWN.fetch_add(1, Ordering::Relaxed);
                #[cfg(feature = "diagnostics")]
                list.note_op(|| self.op_text(format!("mesh-emul {x}x{y}x{z}"), false));
            } else {
                DROPPED.fetch_add(1, Ordering::Relaxed);
                #[cfg(feature = "diagnostics")]
                {
                    self.missed_mesh(list);
                    dropped(self.pipeline);
                }
            }
            return;
        }
        let ran = pipeline.is_some_and(|p| self.prepare_for(list, p, false, true))
            && match list.list.cast::<ID3D12GraphicsCommandList6>() {
                Ok(l6) => {
                    #[cfg(feature = "diagnostics")]
                    list.note_op(|| self.op_text(format!("mesh {x}x{y}x{z}"), false));
                    self.mesh_scissor(list, true);
                    // SAFETY: an open list with everything set.
                    unsafe { l6.DispatchMesh(x, y, z) };
                    self.mesh_scissor(list, false);
                    DRAWN.fetch_add(1, Ordering::Relaxed);
                    true
                }
                Err(_) => false,
            };
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            {
                self.missed_mesh(list);
                dropped(self.pipeline);
            }
        }
    }

    fn roots_ref(&self, compute: bool) -> &Vec<Root> {
        if compute {
            &self.compute
        } else {
            &self.graphics
        }
    }

    fn table_entry(&self, list: &HostList, u: &UsedResource, compute: bool) {
        let Some(Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
            return;
        };
        let handle = table + u64::from(u.table_offset_dwords) * 4;
        let Some(heap) = self.heap_of(handle) else {
            return;
        };
        let (Some(host), Some(index)) = (heap.host(), heap.index(handle)) else {
            return;
        };
        if let Some(view) = host.mirror(index, handle, true) {
            readable(list, u.kind, &view);
            // Up to date by this draw: not the texture pass's to make.
            if crate::descriptor::host::is_texture_view(&view) {
                host.texture_slot_tabled(index, true);
            }
        }
    }

    /// The descriptors a shader reads through tables. Tables holding a
    /// constant buffer are made afresh for the draw in dynamic slots, with
    /// the constant data copied to upload memory when the list is
    /// submitted: the host wants constant buffers 256-byte aligned, the
    /// console only 16. Returns those tables' new byte offsets by root
    /// parameter; the other tables' slots are made from the title's.
    ///
    /// Within a list, the same table holding the same descriptors is made
    /// once: its constant data is copied at submission either way, and the
    /// big tables the world binds would otherwise take hundreds of slots per
    /// draw, wrapping the dynamic slots onto lists not yet submitted.
    pub(crate) fn tables(
        &mut self,
        list: &HostList,
        t: &crate::pipeline::Translated,
        compute: bool,
    ) -> Vec<(u8, u32)> {
        let used = &t.used;
        let indexed = &t.host.root_indexed_views;
        let tables = |u: &&UsedResource| u.root == RootType::Table;
        let mut fresh: Vec<u8> = used
            .iter()
            .filter(tables)
            .filter(|u| u.kind == ResourceType::Cbv)
            .map(|u| u.slot)
            .collect();
        // Tables reaching past a host heap smaller than the title's (the
        // host's limit, 1,000,000 views on NVIDIA) are made afresh too: the
        // title's slots there have no host slot of their own.
        for u in used.iter().filter(tables) {
            if fresh.contains(&u.slot) {
                continue;
            }
            let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(u.slot)) else {
                continue;
            };
            let end = table + u64::from(u.table_offset_dwords) * 4;
            let Some(heap) = self.heap_of(table) else {
                continue;
            };
            let (Some(host), Some(index)) = (heap.host(), heap.index(end)) else {
                continue;
            };
            if index >= host.count() {
                fresh.push(u.slot);
            }
        }
        fresh.sort_unstable();
        fresh.dedup();
        for u in used.iter().filter(tables) {
            if !fresh.contains(&u.slot) {
                STORES.set(t.writes_table_uav(u.slot, u.table_offset_dwords));
                self.table_entry(list, u, compute);
            }
        }
        let mut made = Vec::new();
        for slot in fresh {
            let Some(&Root::Table(table)) = self.roots_ref(compute).get(usize::from(slot)) else {
                continue;
            };
            let entries: Vec<&UsedResource> = used
                .iter()
                .filter(tables)
                .filter(|u| u.slot == slot)
                .collect();
            let Some(heap) = self.heap_of(table) else {
                continue;
            };
            if heap.samplers() || (table - heap.start) % 32 != 0 {
                continue;
            }
            let Some(host) = heap.host() else {
                continue;
            };
            let mut selected: Vec<u32> = indexed
                .iter()
                .filter(|index| index.table_slot == slot)
                .map(|index| {
                    let constant = self.user_value(
                        compute,
                        index.constant_slot,
                        RootType::Constants,
                        index.constant_dword,
                    );
                    // The shader adds i32 byte offsets and shifts by 5.
                    index.byte_offset.wrapping_add(constant << index.shift) / 32
                })
                .collect();
            selected.sort_unstable();
            selected.dedup();
            let n = entries
                .iter()
                .map(|u| u.table_offset_dwords / 8)
                .chain(selected.last().copied())
                .max()
                .unwrap_or(0)
                + 1;
            let last = table.checked_add(u64::from(n - 1) * 32);
            if n > crate::descriptor::host::DYNAMIC
                || last.and_then(|handle| heap.index(handle)).is_none()
            {
                once!(slot, n, "fresh descriptor table exceeds the available span");
                continue;
            }
            // The table and what its entries hold (record words), using fast
            // 128-bit folded mix instead of SipHash `DefaultHasher`.
            let key = {
                let fold = |x: u64, y: u64| {
                    let p = u128::from(x) * u128::from(y);
                    p as u64 ^ (p >> 64) as u64
                };
                let mut h = 0u64;
                for k in 0..n {
                    let at = table + u64::from(k) * 32;
                    // SAFETY: a descriptor slot in title memory.
                    let [a, b, c] = unsafe { (at as *const [u32; 3]).read_unaligned() };
                    let words = u64::from(a) << 32 | u64::from(b);
                    let first = fold(h ^ words ^ 0x2d35_8dcc_aa6c_78a5, 0x8bb8_4b93_962e_acc9 ^ u64::from(c));
                    h = fold(first ^ 0x4b33_a62e_d433_d4a3, 0x4d5a_2da5_1de1_aa47 ^ h.rotate_left(23)) ^ first;
                }
                (table, n, h)
            };
            if let Some(&first) = self.fresh_tables.get(&key) {
                for u in entries.iter().filter(|u| u.kind != ResourceType::Cbv) {
                    let handle = table + u64::from(u.table_offset_dwords) * 4;
                    if let Some(view) = crate::descriptor::view(handle) {
                        STORES.set(t.writes_table_uav(u.slot, u.table_offset_dwords));
                        readable(list, u.kind, &view);
                    }
                }
                for k in selected {
                    if entries.iter().any(|u| u.table_offset_dwords / 8 == k) {
                        continue;
                    }
                    let handle = table + u64::from(k) * 32;
                    if let Some(view) = crate::descriptor::view(handle)
                        && let Some(kind) = view_kind(&view)
                    {
                        STORES.set(t.writes_table_uav(slot, k * 8));
                        readable(list, kind, &view);
                    }
                }
                made.push((slot, first * 32));
                continue;
            }
            let Some(first) = host.dynamic(n) else {
                // No room: the draw must not run with the title's own
                // offsets (slots never made for it); `bind` drops it.
                made.push((slot, u32::MAX));
                continue;
            };
            self.fresh_tables.insert(key, first);
            self.dynamic
                .push((std::ptr::from_ref(heap) as usize, first, n));
            // The title's own slots of this table: what the draw reads of
            // them it brings up to date here, in the dynamic slots.
            let title_first = heap.index(table).filter(|first| first + n <= host.count());
            // The whole range: a shader may index past the entries its
            // used-resource list names (descriptor arrays).
            for k in 0..n {
                let index = first + k;
                let used = entries.iter().find(|u| u.table_offset_dwords / 8 == k);
                match crate::descriptor::view(table + u64::from(k) * 32) {
                    Some(View::Constant(address, size)) => {
                        let gpu = if crate::inplace::constant_budget() == 0 {
                            list.constant_snapshot(address, u64::from(size))
                        } else {
                            list.scratch(u64::from(size)).map(|(gpu, to)| {
                                list.defer_constant(to, address, size, gpu, &host.heap, host.cpu(index));
                                gpu
                            })
                        };
                        let Some(gpu) = gpu else {
                            host.make_null(index);
                            continue;
                        };
                        host.constant_at(index, gpu, size);
                        #[cfg(feature = "diagnostics")]
                        if crate::capture::draw_ps().is_some()
                            && let Some((buffer, offset)) = list.capture_scratch(gpu, u64::from(size))
                        {
                            let constant = crate::capture::DrawConstant { address, buffer, offset, size };
                            self.capture_constants.insert((self.heaps[0], index), constant);
                        }
                    }
                    Some(view) => {
                        host.make_at(index, &view);
                        let kind = used.map(|u| u.kind).or_else(|| {
                            selected.binary_search(&k).ok().and_then(|_| view_kind(&view))
                        });
                        if let Some(kind) = kind {
                            let dword_off = used.map_or(k * 8, |u| u.table_offset_dwords);
                            STORES.set(t.writes_table_uav(slot, dword_off));
                            readable(list, kind, &view);
                        }
                        // The title's slot is a table's: out of the queue
                        // of textures picked by index if the draw read it
                        // (its texture is up to date now), and made in
                        // place as the texture pass would have made it,
                        // for a shader that picks it by index all the same.
                        if let Some(title) = title_first
                            && crate::descriptor::host::is_texture_view(&view)
                        {
                            host.texture_slot_tabled(title + k, kind.is_some());
                            if kind.is_some() {
                                host.mirror(title + k, table + u64::from(k) * 32, true);
                            }
                        }
                    }
                    None => {
                        host.make_null(index);
                        if used.is_some() {
                            once!(slot, "a table entry without a view");
                        }
                    }
                }
            }
            made.push((slot, first * 32));
        }
        made
    }

    /// The first draws, at debug level: what they bind and read
    /// (diagnostics builds).
    #[cfg(feature = "diagnostics")]
    fn trace(&self, kind: &str, count: u32, first: u32) {
        static TRACED: AtomicU64 = AtomicU64::new(0);
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let listed = crate::capture::listed(crate::queue::presented() + 1);
        let logged = listed || TRACED.fetch_add(1, Ordering::Relaxed) < 64;
        let targets: Vec<String> = self
            .targets
            .iter()
            .filter_map(|&t| crate::resource::host_made(t as This))
            .map(|t| {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                format!("{}x{} f{}", d.Width, d.Height, d.Format.0)
            })
            .collect();
        let v = self.vertex[0];
        let line = format!(
            "{kind} {count} from {first} topology {} pipeline {:#x} targets {targets:?} vb {:#x}+{} stride {} reads {:?}",
            self.topology,
            self.pipeline,
            v.address,
            v.size,
            v.stride,
            self.reads(false)
        );
        if logged {
            tracing::debug!("draw {line}");
        }
        let mut frame = FRAME.lock().unwrap_or_else(|e| e.into_inner());
        if frame.len() < 256 {
            frame.push(line);
        }
    }

    /// What a draw's shaders read, one line per used resource (diagnostics
    /// builds).
    #[cfg(feature = "diagnostics")]
    fn reads(&self, compute: bool) -> Vec<String> {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return vec!["no host pipeline".into()];
        };
        let mut out = Vec::new();
        for stage in &p.stages {
            let t = stage.translated();
            for u in &t.used {
                let what = match (u.root, self.roots_ref(compute).get(usize::from(u.slot))) {
                    (RootType::Table, Some(Root::Table(table))) => {
                        let handle = table + u64::from(u.table_offset_dwords) * 4;
                        describe(crate::descriptor::view(handle).as_ref())
                    }
                    (root, _) => format!("{root:?}"),
                };
                out.push(format!(
                    "{} {:?} s{}+{}: {what}",
                    stage.shader.hash, u.kind, u.slot, u.table_offset_dwords
                ));
            }
        }
        out
    }

    pub(crate) fn draw(
        &mut self,
        list: &HostList,
        vertices: u32,
        instances: u32,
        first: u32,
        first_instance: u32,
    ) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("draw", vertices, first);
        // A rectangle geometry stage consumes the original vertices. Only
        // rectangles expanded on the CPU replace the input buffers below.
        let rects = self.topology == RECTANGLES && !self.completes_rects();
        #[cfg(feature = "diagnostics")]
        {
            self.capture_draw = if !rects && vertices != 0 && instances != 0 {
                crate::capture::draw_frame(self.pipeline as This).map(|frame| (frame, first, vertices))
            } else {
                None
            };
        }
        let ready = self.prepare(list, false);
        #[cfg(feature = "diagnostics")]
        let captured = self.capture_draw.take();
        let ran = ready && (!rects || self.rectangles(list, vertices, first));
        if ran {
            // Rectangles were expanded into their own vertex buffers.
            let (count, from) = if rects {
                (vertices / 3 * 6, 0)
            } else {
                (vertices, first)
            };
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("draw {count}x{instances}"), false));
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawInstanced(count, instances, from, first_instance)
            };
            #[cfg(feature = "diagnostics")]
            self.capture_decoration(list);
            #[cfg(feature = "diagnostics")]
            if let (Some((frame, _, _)), [target]) = (captured, self.targets.as_slice()) {
                crate::capture::draw_target(list, frame, *target as This);
            }
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }

    /// Whether the bound pipeline completes rectangles itself, in the
    /// geometry stage rectangle pipelines get (`HostPipeline::rects`).
    fn completes_rects(&self) -> bool {
        crate::pipeline::host_pipeline(self.pipeline as This).is_some_and(|p| p.rects)
    }

    /// Binds vertex buffers holding the rectangles of vertices `first..first
    /// + count` as triangles, made when the list is submitted.
    fn rectangles(&self, list: &HostList, count: u32, first: u32) -> bool {
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            return false;
        };
        let rects = u64::from(count / 3);
        for slot in 0..32 {
            let elements: Vec<(u32, u32)> = p
                .inputs
                .iter()
                .filter(|e| e.slot == slot && !e.per_instance)
                .map(|e| (e.offset, e.format))
                .collect();
            if elements.is_empty() {
                continue;
            }
            let v = self.vertex[slot as usize];
            let stride = u64::from(v.stride);
            let from = v.address + u64::from(first) * stride;
            if v.address == 0
                || stride == 0
                || u64::from(first + count) * stride > u64::from(v.size)
                || crate::shadow::find(from, rects * 3 * stride).is_none()
            {
                once!(slot, "rectangle vertices outside their buffer");
                return false;
            }
            let Some((gpu, to)) = list.scratch(rects * 6 * stride) else {
                return false;
            };
            let (from, to, stride) = (from as usize, to as usize, stride as usize);
            let n = rects as usize;
            list.defer_host(move || {
                // The vertices are read in place, at submission: no change
                // of mapping under the read (see
                // `crate::watch::title_memory_reading`).
                let _mapped = crate::watch::title_memory_reading();
                // SAFETY: the vertices lie in a title buffer (checked when
                // recorded) and the scratch memory is the list's.
                let (src, dst) = unsafe {
                    (
                        std::slice::from_raw_parts(from as *const u8, n * 3 * stride),
                        std::slice::from_raw_parts_mut(to as *mut u8, n * 6 * stride),
                    )
                };
                crate::primitive::expand_rects(src, dst, stride, &elements);
            });
            let view = D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: gpu,
                SizeInBytes: (rects * 6 * stride as u64) as u32,
                StrideInBytes: v.stride,
            };
            // SAFETY: an open list; the view names live scratch memory.
            unsafe { list.list.IASetVertexBuffers(slot, Some(&[view])) };
        }
        true
    }

    pub(crate) fn draw_indexed(
        &mut self,
        list: &HostList,
        indices: u32,
        instances: u32,
        first: u32,
        base: i32,
        first_instance: u32,
    ) {
        self.window = None;
        #[cfg(feature = "diagnostics")]
        self.trace("indexed", indices, first);
        // Indexed rectangles are drawn by the rectangle geometry stage
        // alone (nothing expands them on the CPU).
        let lost = self.topology == RECTANGLES && !self.completes_rects();
        if lost {
            once!("indexed rectangles not drawn");
        }
        let ran = !lost && self.prepare(list, true);
        if ran {
            #[cfg(feature = "diagnostics")]
            list.note_op(|| self.op_text(format!("indexed {indices}x{instances}"), false));
            // SAFETY: an open list with everything set.
            unsafe {
                list.list
                    .DrawIndexedInstanced(indices, instances, first, base, first_instance)
            };
            #[cfg(feature = "diagnostics")]
            self.capture_decoration(list);
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        if !ran {
            DROPPED.fetch_add(1, Ordering::Relaxed);
            #[cfg(feature = "diagnostics")]
            dropped(self.pipeline);
        }
    }
}

impl State {
    /// Indirect execution of a one-argument signature of `kind` (PC
    /// numbering: 0 draw, 1 indexed draw, 2 dispatch, 10 mesh dispatch) with
    /// records `stride` bytes apart at title address `arguments`, and the
    /// record count at `count` if the title gives one: the GPU reads them
    /// from the buffer's host copy, where earlier dispatches may have
    /// written them. False if it cannot run on the host.
    pub(crate) fn execute_indirect(
        &mut self,
        list: &HostList,
        (kind, stride, max): (u32, u32, u32),
        arguments: u64,
        count: Option<u64>,
    ) -> bool {
        // Skip before the argument clamp can mutate the indirect buffer.
        if crate::pipeline::is_skipped(self.pipeline as This) {
            #[cfg(feature = "diagnostics")]
            crate::pipeline::note_drop(self.pipeline as This);
            return false;
        }
        if crate::pipeline::is_builder(self.pipeline as This) && !crate::pipeline::builder_runs() {
            return false;
        }
        const DRAW: u32 = 0;
        const INDEXED: u32 = 1;
        const DISPATCH: u32 = 2;
        const MESH: u32 = 10;
        #[cfg(feature = "diagnostics")]
        let why = |what: &str| crate::pipeline::note_why(format!("indirect kind {kind}: {what}"));
        #[cfg(not(feature = "diagnostics"))]
        let why = |_: &str| {};
        let Some(p) = crate::pipeline::host_pipeline(self.pipeline as This) else {
            #[cfg(feature = "diagnostics")]
            {
                if kind == MESH { self.missed_mesh(list); }
                crate::pipeline::note_drop(self.pipeline as This);
            }
            return false;
        };
        // Indirect rectangles (the title's tiled lighting, 256
        // indirect draws a frame, makes their corners from the vertex
        // number) are completed by the pipeline's geometry stage: the
        // arguments stay the title's, three vertices a rectangle. They
        // cannot be expanded on the CPU, which does not know their count.
        // shortcut: in a pipeline without that stage, a rectangle with no
        // per-vertex inputs is drawn as its first triangle (three vertices,
        // half of it), and one with vertex buffers is not drawn.
        let made_rects = !p.rects
            && kind == DRAW
            && self.topology == RECTANGLES
            && !p.inputs.iter().any(|e| !e.per_instance);
        if made_rects {
            once!("indirect rectangles without vertex inputs drawn as their first triangle");
        }
        let matches_kind = match kind {
            DRAW | INDEXED => {
                (self.topology != RECTANGLES || made_rects || p.rects) && !p.compute && !p.mesh
            }
            MESH => !p.compute && p.mesh,
            DISPATCH => p.compute,
            _ => false,
        };
        if !matches_kind {
            why(&format!(
                "pipeline mismatch (compute {}, mesh {}, topology {})",
                p.compute, p.mesh, self.topology
            ));
            return false;
        }
        let len = u64::from(stride) * u64::from(max.max(1));
        let Some(args) = crate::shadow::find_any(arguments, len) else {
            why("arguments outside title buffers");
            return false;
        };
        let counter = match count {
            Some(at) => match crate::shadow::find_any(at, 4) {
                Some(s) => Some((s, at)),
                None => {
                    why("count outside title buffers");
                    return false;
                }
            },
            None => None,
        };
        let sig_kind = if kind == MESH && p.emulated_mesh.is_some() {
            DISPATCH
        } else {
            kind
        };
        let Some(signature) = matches!(sig_kind, DRAW | INDEXED | DISPATCH | MESH)
            .then(|| host_signature(sig_kind, stride))
            .flatten()
        else {
            why("no host signature");
            return false;
        };
        if kind == MESH && (mesh_test() == 1 || !mesh_kept(self.pipeline)) {
            why("mesh draws are switched off (VICTORY_MESH_TEST=skip)");
            return false;
        }
        // A window of records clamped in one pass (`windows`): for single
        // records without a count buffer, drawn by shaders that store to no
        // buffer. Anything else ends the window: it uses the scratch buffer
        // or may write the arguments.
        const WINDOW_USE: usize = usize::MAX - 0x77;
        let offset = args.offset(arguments);
        let windowed = windows()
            && kind != DISPATCH
            && max == 1
            && count.is_none()
            && !p.stages.iter().any(|stage| stage.translated().stores)
            && p.emulated_mesh
                .as_ref()
                .is_none_or(|e| !e.stage.translated().stores);
        // Another host list (a new one after a cut, or this one after its
        // reset) has another scratch buffer, or this one's with old bytes.
        if !windowed || list.first_use(WINDOW_USE) {
            self.window = None;
        }
        let same = |w: &Window| w.copy == args.id() && w.kind == kind && w.stride == stride;
        let hit = self
            .window
            .as_ref()
            .filter(|w| same(w) && offset >= w.base)
            .filter(|w| (offset - w.base) % u64::from(w.step) == 0 && (offset - w.base) / u64::from(w.step) < u64::from(w.records))
            .map(|w| (w.scratch.clone(), offset - w.base));
        let (bounded, at) = match hit {
            Some(hit) => hit,
            None => {
                // A record a short step after the last window's last one
                // (the same step as that window's, if it had one): the
                // title walks the buffer, so the ones that step apart
                // after it are clamped with it.
                let (step, records) = match &self.window {
                    Some(w) if windowed && same(w) => {
                        let last = w.base + u64::from(w.records - 1) * u64::from(w.step);
                        let step = offset.saturating_sub(last);
                        let walks = step >= u64::from(stride)
                            && step <= 256
                            && step % 4 == 0
                            && (w.records == 1 || step == u64::from(w.step));
                        if walks {
                            let fit = (args.left(arguments) / step).min(WINDOW_MOST) as u32;
                            (step as u32, (if w.records == 1 { 16 } else { w.records * 2 }).min(fit).max(1))
                        } else {
                            (stride, max)
                        }
                    }
                    _ => (stride, max),
                };
                args.refresh(list, arguments, len.max(u64::from(step) * u64::from(records)));
                if let Some((s, at)) = &counter {
                    s.refresh(list, *at, 4);
                }
                // Bounded first: the clamp binds a compute pipeline of its
                // own and copies clamped active records into a scratch
                // buffer at offset 0.
                let count_arg = counter.as_ref().map(|(s, at)| (&s.buffer, s.offset(*at)));
                // More than the record asked for: a window clamped ahead,
                // whose unfilled slots must not spend the list's budget.
                let bounded = if windowed && records > 1 {
                    crate::indirect::bound_ahead(list, (&args.buffer, offset), (kind, step, records))
                } else {
                    crate::indirect::bound(list, (&args.buffer, offset), count_arg, (kind, step, records))
                };
                let Some(bounded) = bounded else {
                    self.window = None;
                    why("not bounded (no clamp, or arguments not 4-byte aligned)");
                    return false;
                };
                self.host_pipeline = 0;
                self.host_roots[1] = 0;
                self.window = windowed.then(|| Window {
                    copy: args.id(),
                    kind,
                    stride,
                    step,
                    base: offset,
                    records,
                    scratch: bounded.clone(),
                });
                (bounded, 0)
            }
        };
        if kind == MESH
            && let Some(emul) = &p.emulated_mesh
        {
            self.early_textures(list, p, false);
            #[cfg(feature = "diagnostics")]
            list.note_op(|| {
                self.op_text(
                    format!("indirect mesh-emul max {max} at {arguments:#x}"),
                    false,
                )
            });
            let ok = self.run_emulated_mesh(list, p, emul, #[cfg(feature = "diagnostics")] Some((&bounded, at)), |l| {
                // SAFETY: open command list; clamped dispatch records in `bounded`.
                unsafe {
                    l.ExecuteIndirect(
                        &signature,
                        max,
                        &bounded,
                        at,
                        counter.as_ref().map(|(s, _)| &s.buffer),
                        counter.as_ref().map_or(0, |(s, at)| s.offset(*at)),
                    );
                }
            });
            crate::indirect::done(list, &bounded);
            if ok {
                DRAWN.fetch_add(1, Ordering::Relaxed);
            } else {
                why("emulated mesh prepare failed");
            }
            return ok;
        }
        let ran = match kind {
            DRAW | INDEXED => self.prepare_for(list, p, kind == INDEXED, false),
            MESH => self.prepare_for(list, p, false, true),
            DISPATCH => {
                self.plane_before_draw(list);
                self.bind(list, p, true)
            }
            _ => false,
        };
        if !ran {
            crate::indirect::done(list, &bounded);
            why("prepare failed");
            return false;
        }
        #[cfg(feature = "diagnostics")]
        list.note_op(|| {
            self.op_text(format!("indirect kind {kind} max {max} at {arguments:#x}"), kind == DISPATCH)
        });
        if kind == MESH {
            self.mesh_scissor(list, true);
        }
        // SAFETY: an open list with everything set; the scratch buffer and
        // host copies are kept alive by the list, and the signature is cached.
        unsafe {
            list.list.ExecuteIndirect(
                &signature,
                max,
                &bounded,
                at,
                counter.as_ref().map(|(s, _)| &s.buffer),
                counter.as_ref().map_or(0, |(s, at)| s.offset(*at)),
            )
        };
        if kind == MESH {
            self.mesh_scissor(list, false);
        }
        crate::indirect::done(list, &bounded);
        if kind == DISPATCH {
            DISPATCHED.fetch_add(1, Ordering::Relaxed);
            if crate::ambient::eyes_fix() && self.ambient(list, p) {
                self.host_pipeline = 0;
                self.host_roots = [0; 2];
                self.host_heaps = [0; 2];
            }
        } else {
            #[cfg(feature = "diagnostics")]
            self.capture_decoration(list);
            DRAWN.fetch_add(1, Ordering::Relaxed);
        }
        true
    }
}

/// The host command signature for one argument of `kind` with records
/// `stride` bytes apart (no root arguments, so no root signature), made
/// once.
fn host_signature(kind: u32, stride: u32) -> Option<ID3D12CommandSignature> {
    static MADE: std::sync::Mutex<Vec<((u32, u32), ID3D12CommandSignature)>> =
        std::sync::Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, s)) = made.iter().find(|(k, _)| *k == (kind, stride)) {
        return Some(s.clone());
    }
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: D3D12_INDIRECT_ARGUMENT_TYPE(kind as i32),
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &argument,
        NodeMask: 0,
    };
    let mut signature: Option<ID3D12CommandSignature> = None;
    // SAFETY: a description of one argument; no root arguments.
    let result = unsafe {
        crate::host::host()?.device.CreateCommandSignature(
            &desc,
            None::<&ID3D12RootSignature>,
            &mut signature,
        )
    };
    if let Err(e) = result {
        once!(error = %e, kind, stride, "host command signature refused");
        return None;
    }
    let signature = signature?;
    made.push(((kind, stride), signature.clone()));
    Some(signature)
}

/// Gets what a shader reads or writes through a view ready: buffer data
/// copied, textures moved to the state they need.
fn view_kind(view: &View) -> Option<ResourceType> {
    match view {
        View::Shader(..) | View::Placed(false, ..) => Some(ResourceType::Srv),
        View::Unordered(..) | View::Placed(true, ..) => Some(ResourceType::Uav),
        _ => None,
    }
}

fn mip_extent(texture: &ID3D12Resource, mip: u32) -> (u32, u32) {
    // SAFETY: the bound view keeps its resource alive.
    let desc = unsafe { texture.GetDesc() };
    (
        desc.Width.checked_shr(mip).unwrap_or(0).clamp(1, u32::MAX as u64) as u32,
        desc.Height.checked_shr(mip).unwrap_or(0).max(1),
    )
}

fn rtv_extent(texture: &ID3D12Resource, desc: Option<&D3D12_RENDER_TARGET_VIEW_DESC>) -> Option<(u32, u32)> {
    // SAFETY: ViewDimension identifies the active union member.
    let mip = match desc {
        Some(d) => unsafe {
            match d.ViewDimension {
                D3D12_RTV_DIMENSION_TEXTURE1D => d.Anonymous.Texture1D.MipSlice,
                D3D12_RTV_DIMENSION_TEXTURE1DARRAY => d.Anonymous.Texture1DArray.MipSlice,
                D3D12_RTV_DIMENSION_TEXTURE2D => d.Anonymous.Texture2D.MipSlice,
                D3D12_RTV_DIMENSION_TEXTURE2DARRAY => d.Anonymous.Texture2DArray.MipSlice,
                D3D12_RTV_DIMENSION_TEXTURE3D => d.Anonymous.Texture3D.MipSlice,
                D3D12_RTV_DIMENSION_TEXTURE2DMS | D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY => 0,
                _ => return None,
            }
        },
        None => {
            // SAFETY: the resource was obtained from the active target.
            if unsafe { texture.GetDesc() }.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
                return None;
            }
            0
        }
    };
    Some(mip_extent(texture, mip))
}

fn dsv_extent(texture: &ID3D12Resource, desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>) -> (u32, u32) {
    // SAFETY: ViewDimension identifies the active union member.
    let mip = desc.map_or(0, |d| unsafe {
        match d.ViewDimension {
            D3D12_DSV_DIMENSION_TEXTURE1D => d.Anonymous.Texture1D.MipSlice,
            D3D12_DSV_DIMENSION_TEXTURE1DARRAY => d.Anonymous.Texture1DArray.MipSlice,
            D3D12_DSV_DIMENSION_TEXTURE2D => d.Anonymous.Texture2D.MipSlice,
            D3D12_DSV_DIMENSION_TEXTURE2DARRAY => d.Anonymous.Texture2DArray.MipSlice,
            _ => 0,
        }
    });
    mip_extent(texture, mip)
}

/// The host state a depth view needs of its texture: the read state if the
/// view writes no plane the format has (the title's read-only flags), else
/// the write state.
/// shortcut: whole textures have one state, so a view that writes one of
/// two planes counts as writing.
fn depth_state(texture: &ID3D12Resource, desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>) -> u32 {
    // D16_UNORM and D32_FLOAT: depth formats without a stencil plane.
    const ONE_PLANE: [i32; 2] = [55, 40];
    let Some(desc) = desc else {
        return DEPTH_WRITE;
    };
    let format = if desc.Format.0 == 0 {
        // SAFETY: a live texture; a view without a format has its own.
        unsafe { texture.GetDesc() }.Format.0
    } else {
        desc.Format.0
    };
    let mut needed = D3D12_DSV_FLAG_READ_ONLY_DEPTH.0;
    if !ONE_PLANE.contains(&format) {
        needed |= D3D12_DSV_FLAG_READ_ONLY_STENCIL.0;
    }
    if desc.Flags.0 & needed == needed {
        DEPTH_READ
    } else {
        DEPTH_WRITE
    }
}

fn readable(list: &HostList, kind: ResourceType, view: &View) {
    const UNORDERED_ACCESS: u32 = 0x8;
    let placed = crate::descriptor::host::placed_texture(view);
    let view = placed.as_ref().unwrap_or(view);
    // Buffer views read title memory: their range is copied at submission;
    // what shaders write through unordered access goes back to it after.
    if let Some((shadow, address, len)) = crate::descriptor::host::buffer_copy(view) {
        shadow.refresh(list, address, len);
        if kind == ResourceType::Uav {
            // A shader that cannot store to buffers leaves the range as
            // the title has it: nothing to find afterwards.
            if STORES.get() || !write_skip() {
                shadow.gpu_writes(list, address, len);
            } else {
                #[cfg(feature = "diagnostics")]
                {
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOut, 1);
                    crate::copystat::add(crate::copystat::C::GpuWritesLeftOutBytes, len);
                }
            }
        }
    }
    match (view, kind) {
        (View::Shader(resource, _), ResourceType::Srv) => {
            // A view the title placed, in another format, in the memory of
            // a texture the host writes: that texture's texels, copied on
            // the host (title memory does not have them).
            let aliased = crate::resource::alias_of(*resource as This)
                .is_some_and(|source| crate::texture::alias(list, *resource as This, source));
            if !aliased
                && let Some(t) = crate::resource::host_resource(*resource as This)
                && crate::texture::title_written(t)
            {
                crate::texture::upload(list, *resource as This, t);
            }
            // A depth texture shaders also write: what they wrote, first.
            list.twin_use(*resource as This, false, false);
            // The depth target the draw only tests is read in both ways at
            // once: both read states, which its preparation asks for too.
            let (tested, _) = TESTED_DEPTH.get();
            let state = if tested != 0 && tested == *resource {
                TESTED_DEPTH.set((tested, true));
                DEPTH_READ | SHADER_RESOURCE
            } else {
                SHADER_RESOURCE
            };
            crate::list::ensure_state(list, *resource as This, state);
            #[cfg(feature = "diagnostics")]
            if let Some(t) = crate::resource::host_resource(*resource as This) {
                // SAFETY: a live resource.
                let d = unsafe { t.GetDesc() };
                if d.Flags.0 & 7 == 0 {
                    tracing::debug!(
                        resource = format_args!("{resource:#x}"),
                        ?d,
                        "a shader reads a texture the title fills"
                    );
                }
            }
        }
        (View::Unordered(resource, _, _), ResourceType::Uav) => {
            #[cfg(feature = "diagnostics")]
            crate::capture::note_target(*resource as This);
            // Unordered access to a depth texture is its colour twin's.
            if !list.twin_use(*resource as This, true, true) {
                crate::list::ensure_state(list, *resource as This, UNORDERED_ACCESS);
            }
        }
        _ => {}
    }
}

/// A view in a few words (diagnostics builds).
#[cfg(feature = "diagnostics")]
fn describe(view: Option<&View>) -> String {
    let texture = |r: This| {
        crate::resource::host_made(r).map(|t| {
            // SAFETY: a live resource.
            let d = unsafe { t.GetDesc() };
            format!("{}x{} f{} flags {:#x} of {r:?}", d.Width, d.Height, d.Format.0, d.Flags.0)
        })
    };
    match view {
        None => "no view".into(),
        Some(v @ View::Shader(r, _)) => texture(*r as This)
            .unwrap_or_else(|| format!("buffer {:?}", crate::descriptor::host::buffer_range(v))),
        Some(v @ View::Unordered(r, ..)) => match texture(*r as This) {
            Some(t) => format!("uav texture {t}"),
            None => format!(
                "uav resource {r:#x} buffer {:?}",
                crate::descriptor::host::buffer_range(v)
            ),
        },
        Some(View::Placed(u, r, d)) => format!(
            "placed uav={u} dim {} {}x{} f{} layout {:#x} at {:#x}",
            r[0],
            u64::from(r[4]) | u64::from(r[5]) << 32,
            r[6],
            r[8],
            r[11],
            u64::from(d[10]) | u64::from(d[11]) << 32
        ),
        // The first four values, as a colour rectangle's constants are.
        Some(View::Constant(address, size))
            if *size >= 16 && crate::texture::committed(*address as *const u8, 16) =>
        {
            // SAFETY: 16 committed bytes of title memory.
            let v = unsafe { (*address as *const [f32; 4]).read_unaligned() };
            format!("Constant({address:#x}, {size}) {v:?}")
        }
        Some(v) => format!("{v:?}").chars().take(60).collect(),
    }
}

/// The console's own primitive topologies.
const TRIANGLE_FAN: u32 = 6;
const RECTANGLES: u32 = 17;
const LINE_LOOP: u32 = 18;
const QUADS: u32 = 19;
const QUAD_STRIP: u32 = 20;

/// Fixed-function state, straight onto the host list.
pub(crate) fn viewports(list: &HostList, viewports: &[D3D12_VIEWPORT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetViewports(viewports) };
}

pub(crate) fn scissors(list: &HostList, rects: &[RECT]) {
    // SAFETY: an open list.
    unsafe { list.list.RSSetScissorRects(rects) };
}

pub(crate) fn blend_factor(list: &HostList, factor: Option<&[f32; 4]>) {
    // SAFETY: an open list.
    unsafe { list.list.OMSetBlendFactor(factor) };
}

pub(crate) fn stencil_ref(list: &HostList, reference: u32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || format!("STENCIL REF {reference:#x}"));
    // SAFETY: an open list.
    unsafe { list.list.OMSetStencilRef(reference) };
}

pub(crate) fn depth_bounds(list: &HostList, min: f32, max: f32) {
    #[cfg(feature = "diagnostics")]
    crate::capture::op(std::ptr::from_ref(list) as usize, || {
        format!("DEPTH BOUNDS {min}..{max}")
    });
    if crate::host::host().is_some_and(|h| h.depth_bounds())
        && let Ok(l1) = list.list.cast::<ID3D12GraphicsCommandList1>()
    {
        // SAFETY: an open list on a device that supports depth bounds.
        unsafe { l1.OMSetDepthBounds(min, max) };
    }
}

struct DepthPadPass {
    root: ID3D12RootSignature,
    vs: Vec<u8>,
    ps: Vec<u8>,
    ps_stencil: Option<Vec<u8>>,
    psos: std::sync::Mutex<std::collections::HashMap<i32, ID3D12PipelineState>>,
}

// SAFETY: D3D12 COM objects are thread-safe.
unsafe impl Send for DepthPadPass {}
// SAFETY: as above.
unsafe impl Sync for DepthPadPass {}

const DEPTH_PAD_HLSL: &str = r#"
#define RS "DescriptorTable(SRV(t0,numDescriptors=2))"
Texture2DArray<float> srcDepth : register(t0);
Texture2DArray<uint2> srcStencil : register(t1);
[RootSignature(RS)]
float4 vs_main(uint vid : SV_VertexID) : SV_Position {
    float2 uv = float2((vid << 1) & 2, vid & 2);
    return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}
[RootSignature(RS)]
float ps_main(float4 pos : SV_Position) : SV_Depth {
    return srcDepth.Load(int4(int2(pos.xy), 0, 0));
}
struct DepthStencil { float z : SV_Depth; uint mask : SV_StencilRef; };
[RootSignature(RS)]
DepthStencil ps_depth_stencil(float4 pos : SV_Position) {
    int4 coord = int4(int2(pos.xy), 0, 0);
    DepthStencil result;
    result.z = srcDepth.Load(coord);
    result.mask = srcStencil.Load(coord).y;
    return result;
}
"#;

impl DepthPadPass {
    fn get(device: &ID3D12Device) -> Option<&'static Self> {
        static PASS: std::sync::OnceLock<Option<DepthPadPass>> = std::sync::OnceLock::new();
        PASS.get_or_init(|| Self::new(device).ok()).as_ref()
    }

    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
        use windows::Win32::Graphics::Direct3D::ID3DBlob;
        let compile = |entry: windows::core::PCSTR, target: windows::core::PCSTR| -> windows::core::Result<Vec<u8>> {
            let mut blob: Option<ID3DBlob> = None;
            // SAFETY: static HLSL source and valid output pointer.
            unsafe {
                D3DCompile(
                    DEPTH_PAD_HLSL.as_ptr().cast(),
                    DEPTH_PAD_HLSL.len(),
                    windows::core::s!("depth_pad"),
                    None,
                    None,
                    entry,
                    target,
                    0,
                    0,
                    &mut blob,
                    None,
                )?;
                let b = blob.ok_or_else(windows::core::Error::empty)?;
                Ok(std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec())
            }
        };
        let vs = compile(windows::core::s!("vs_main"), windows::core::s!("vs_5_1"))?;
        let ps = compile(windows::core::s!("ps_main"), windows::core::s!("ps_5_1"))?;
        // SAFETY: embedded root signature and standard descriptor heap creation.
        unsafe {
            let root: ID3D12RootSignature = device.CreateRootSignature(0, &vs)?;
            let mut caps = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
            let supported = device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS, (&raw mut caps).cast(), size_of_val(&caps) as u32,
            ).is_ok() && caps.PSSpecifiedStencilRefSupported.as_bool();
            let ps_stencil = if supported {
                Some(compile(windows::core::s!("ps_depth_stencil"), windows::core::s!("ps_5_1"))?)
            } else {
                None
            };
            Ok(Self {
                root, vs, ps, ps_stencil,
                psos: std::sync::Mutex::new(std::collections::HashMap::new()),
            })
        }
    }

    fn pso(&self, device: &ID3D12Device, dsv_format: i32) -> Option<ID3D12PipelineState> {
        let mut map = self.psos.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pso) = map.get(&dsv_format) {
            return Some(pso.clone());
        }
        let stencil = matches!(dsv_format, 20 | 45).then_some(self.ps_stencil.as_deref()).flatten();
        let pixel = stencil.unwrap_or(&self.ps);
        let face = D3D12_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D12_STENCIL_OP_KEEP, StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
            StencilPassOp: D3D12_STENCIL_OP_REPLACE, StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        };
        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            // SAFETY: borrowed root signature lives in static `DepthPadPass`.
            pRootSignature: unsafe { std::mem::transmute_copy(&self.root) },
            VS: D3D12_SHADER_BYTECODE { pShaderBytecode: self.vs.as_ptr().cast(), BytecodeLength: self.vs.len() },
            PS: D3D12_SHADER_BYTECODE { pShaderBytecode: pixel.as_ptr().cast(), BytecodeLength: pixel.len() },
            BlendState: D3D12_BLEND_DESC::default(),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS,
                StencilEnable: stencil.is_some().into(), StencilReadMask: 0xff, StencilWriteMask: 0xff,
                FrontFace: face, BackFace: face,
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 0,
            DSVFormat: DXGI_FORMAT(dsv_format),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        // SAFETY: valid graphics PSO descriptor.
        let pso: ID3D12PipelineState = unsafe { device.CreateGraphicsPipelineState(&desc) }.ok()?;
        map.insert(dsv_format, pso.clone());
        Some(pso)
    }
}

struct PaddedDsvEntry {
    // The immutable SRVs and original allocation must survive every recorded use.
    source: ID3D12Resource,
    views: ID3D12DescriptorHeap,
    texture: ID3D12Resource,
    state: std::sync::atomic::AtomicI32,
}

fn depth_pad_formats(tex_format: i32, view_desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>) -> Option<(i32, i32)> {
    let fmt = match view_desc.map(|d| d.Format.0).unwrap_or(0) {
        0 => tex_format,
        f => f,
    };
    match (tex_format, fmt) {
        (19 | 20, _) | (_, 20) => Some((20, 21)), // D32_FLOAT_S8X24_UINT, R32_FLOAT_X8X24_TYPELESS
        (39 | 40, _) | (_, 40) => Some((40, 41)), // D32_FLOAT, R32_FLOAT
        (44 | 45, _) | (_, 45) => Some((45, 46)), // D24_UNORM_S8_UINT, R24_UNORM_X8_TYPELESS
        (53 | 55, _) | (_, 55) => Some((55, 56)), // D16_UNORM, R16_UNORM
        _ => None,
    }
}

/// Pads a smaller depth-stencil view (e.g. 1280x720 or 960x540 internal scene depth)
/// up to the bound render target's dimensions (e.g. 1920x1080) so PC D3D12 avoids
/// both `OMSETRENDERTARGETS_INVALIDVIEW` (`id=728`) and `DRAW_DEPTHSTENCILVIEW_NOT_SET` (`id=615`).
pub(super) fn padded_small_dsv(
    host: &crate::host::Host,
    list: &HostList,
    src_resource: This,
    src_tex: &ID3D12Resource,
    dsv_desc: Option<&D3D12_DEPTH_STENCIL_VIEW_DESC>,
    (dsv_w, dsv_h): (u32, u32),
    (rtv_w, rtv_h): (u32, u32),
) -> Option<D3D12_CPU_DESCRIPTOR_HANDLE> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("VICTORY_PAD_SMALL_DSV").is_none_or(|v| v != "0")) {
        return None;
    }
    // SAFETY: live resource.
    let src_desc = unsafe { src_tex.GetDesc() };
    if src_desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || src_desc.SampleDesc.Count != 1 {
        return None;
    }
    let (dsv_fmt, srv_fmt) = depth_pad_formats(src_desc.Format.0, dsv_desc)?;
    let pass = DepthPadPass::get(&host.device)?;
    let pso = pass.pso(&host.device, dsv_fmt)?;
    let (pad_w, pad_h) = (rtv_w.max(dsv_w), rtv_h.max(dsv_h));

    static CACHE: std::sync::Mutex<Option<std::collections::HashMap<(usize, u32, u32, i32, u32, u32), std::sync::Arc<PaddedDsvEntry>>>> =
        std::sync::Mutex::new(None);
    // SAFETY: the active DSV dimension selects the matching union member.
    let (mip, slice) = unsafe {
        match dsv_desc {
            Some(d) if d.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2D => (d.Anonymous.Texture2D.MipSlice, 0),
            Some(d) if d.ViewDimension == D3D12_DSV_DIMENSION_TEXTURE2DARRAY => {
                let v = d.Anonymous.Texture2DArray;
                if v.ArraySize != 1 { return None; }
                (v.MipSlice, v.FirstArraySlice)
            }
            _ => (0, 0),
        }
    };
    let key = (src_tex.as_raw() as usize, pad_w, pad_h, dsv_fmt, mip, slice);
    let entry = {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let map = cache.get_or_insert_with(Default::default);
        if let Some(existing) = map.get(&key) {
            existing.clone()
        } else {
            if map.len() >= 16 {
                map.clear();
            }
            let clear = D3D12_CLEAR_VALUE {
                Format: DXGI_FORMAT(dsv_fmt),
                Anonymous: D3D12_CLEAR_VALUE_0 {
                    DepthStencil: D3D12_DEPTH_STENCIL_VALUE { Depth: 0.0, Stencil: 0 },
                },
            };
            let mut padded: Option<ID3D12Resource> = None;
            // SAFETY: valid default-heap depth-stencil texture creation.
            unsafe {
                host.device
                    .CreateCommittedResource(
                        &D3D12_HEAP_PROPERTIES {
                            Type: D3D12_HEAP_TYPE_DEFAULT,
                            CreationNodeMask: 1,
                            VisibleNodeMask: 1,
                            ..Default::default()
                        },
                        D3D12_HEAP_FLAG_NONE,
                        &D3D12_RESOURCE_DESC {
                            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                            Width: u64::from(pad_w),
                            Height: pad_h,
                            DepthOrArraySize: 1,
                            MipLevels: 1,
                            Format: DXGI_FORMAT(dsv_fmt),
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                            ..Default::default()
                        },
                        D3D12_RESOURCE_STATE_DEPTH_WRITE,
                        Some(&clear),
                        &mut padded,
                    )
                    .ok()?;
            }
            // SAFETY: the entries describe the selected single source mip and slice.
            let views: ID3D12DescriptorHeap = unsafe {
                let views: ID3D12DescriptorHeap = host.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 2,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0,
                }).ok()?;
                if !src_desc.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE) {
                    let cpu = views.GetCPUDescriptorHandleForHeapStart();
                    let step = host.device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV) as usize;
                    let stencil_format = match dsv_fmt { 20 => Some(22), 45 => Some(47), _ => None };
                    for (plane, format) in [(0, Some(srv_fmt)), (1, stencil_format)] {
                        let Some(format) = format else { continue };
                        let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                            Format: DXGI_FORMAT(format),
                            ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                                Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                                    PlaneSlice: plane,
                                    MostDetailedMip: mip,
                                    MipLevels: 1,
                                    FirstArraySlice: slice,
                                    ArraySize: 1,
                                    ..Default::default()
                                },
                            },
                        };
                        host.device.CreateShaderResourceView(src_tex, Some(&srv), D3D12_CPU_DESCRIPTOR_HANDLE { ptr: cpu.ptr + plane as usize * step });
                    }
                }
                views
            };
            let made = std::sync::Arc::new(PaddedDsvEntry {
                source: src_tex.clone(), views, texture: padded?,
                state: std::sync::atomic::AtomicI32::new(D3D12_RESOURCE_STATE_DEPTH_WRITE.0),
            });
            tracing::info!(
                rtv_w,
                rtv_h,
                dsv_w,
                dsv_h,
                dsv_fmt, stencil_copy = pass.ps_stencil.is_some() && matches!(dsv_fmt, 20 | 45),
                "allocated padded host depth-stencil target for dynamic-resolution RTV/DSV pair"
            );
            map.insert(key, made.clone());
            made
        }
    };

    list.keep(&entry.texture);
    list.keep(&entry.views);
    list.keep(&entry.source);
    let can_read_src = !src_desc.Flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE);
    // Padding samples the original now. Publishing the depth twin at the
    // next title draw would leave this snapshot one material write behind.
    if can_read_src && list.twin_use(src_resource, false, false) {
        list.twin_planes_now();
    }
    let write_dsv_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(dsv_fmt),
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    let write_dsv = host.dsv(&entry.texture, Some(&write_dsv_desc));
    let prev_pad_state = D3D12_RESOURCE_STATES(entry.state.load(Ordering::Relaxed));
    let l = &list.list;
    // SAFETY: open command list, live resources and descriptors.
    unsafe {
        if prev_pad_state != D3D12_RESOURCE_STATE_DEPTH_WRITE {
            l.ResourceBarrier(&[crate::host::transition(
                &entry.texture,
                prev_pad_state,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
            )]);
        }
        let mut clear_flags = D3D12_CLEAR_FLAG_DEPTH;
        if matches!(dsv_fmt, 20 | 45) {
            clear_flags |= D3D12_CLEAR_FLAG_STENCIL;
        }
        l.ClearDepthStencilView(write_dsv, clear_flags, 0.0, 0, None);
        if can_read_src {
            crate::list::ensure_state(list, src_resource, SHADER_RESOURCE);
            l.SetDescriptorHeaps(&[Some(entry.views.clone())]);
            l.SetGraphicsRootSignature(&pass.root);
            l.SetPipelineState(&pso);
            l.SetGraphicsRootDescriptorTable(
                0,
                entry.views.GetGPUDescriptorHandleForHeapStart(),
            );
            l.OMSetRenderTargets(0, None, false, Some(&write_dsv));
            l.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: dsv_w as f32,
                Height: dsv_h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]);
            l.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: dsv_w as i32,
                bottom: dsv_h as i32,
            }]);
            l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(4));
            l.DrawInstanced(3, 1, 0, 0);
        }
    }

    let wanted = depth_state(src_tex, dsv_desc);
    let final_state = if wanted == DEPTH_READ {
        // SAFETY: open command list and live padded depth resource.
        unsafe {
            l.ResourceBarrier(&[crate::host::transition(
                &entry.texture,
                D3D12_RESOURCE_STATE_DEPTH_WRITE,
                D3D12_RESOURCE_STATE_DEPTH_READ,
            )]);
        }
        D3D12_RESOURCE_STATE_DEPTH_READ
    } else {
        D3D12_RESOURCE_STATE_DEPTH_WRITE
    };
    entry.state.store(final_state.0, Ordering::Relaxed);

    let bound_desc = D3D12_DEPTH_STENCIL_VIEW_DESC {
        Format: DXGI_FORMAT(dsv_fmt),
        ViewDimension: D3D12_DSV_DIMENSION_TEXTURE2D,
        Flags: dsv_desc.map_or(D3D12_DSV_FLAG_NONE, |d| d.Flags),
        ..Default::default()
    };
    Some(host.dsv(&entry.texture, Some(&bound_desc)))
}

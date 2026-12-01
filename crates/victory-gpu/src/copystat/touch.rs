//! Diagnostics (`VICTORY_READBACK_TOUCH=1`): which code first reads or
//! writes title memory that a GPU fetch landed in.
//!
//! After a `RelayFetch` / `CardFetch` merge changes title memory, its 4 KiB
//! pages get `PAGE_GUARD` on top of their protection. The first access by
//! any thread raises a guard exception, which the system clears before our
//! vectored handler sees it; the handler notes the copy and a few frames of
//! the faulting stack and lets the access run. Copies whose landed pages are
//! never touched by the title's code are the candidates for staying in VRAM.
//!
//! The runtime's own copies of title memory (`plaincopy`) touch these pages
//! too (to send them to the card again, or to merge the next fetch). Those
//! touches are noted apart, with their callers, and the page is guarded
//! again once the copy is done, so they do not hide a later read by the
//! title.
//!
//! A page whose guard is cleared by something else (the write guard in
//! `watch.rs`, a remap, the title's own `VirtualProtect`) counts as lost, not
//! untouched. Kernel reads (`ReadProcessMemory`, file writes from the page)
//! fail on a guarded page instead of faulting: the runtime's kernel writes
//! disarm first (`watch::opening`), and the title's are not expected on GPU
//! output buffers. Opt in for measurement runs only.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualProtect, VirtualQuery,
};

const KPAGE: usize = 4096;
/// Frames kept per touch: the faulting instruction and its callers.
const FRAMES: usize = 6;
type Stack = [usize; FRAMES];

/// Per copy: pages armed, first touched by the title, first touched by the
/// runtime, lost.
const ARMED: usize = 0;
const BY_TITLE: usize = 1;
const BY_RUNTIME: usize = 2;
const LOST: usize = 3;

#[derive(Default)]
struct Trace {
    /// Kernel page number → copy id, for pages guarded and not yet touched.
    armed: BTreeMap<usize, u64>,
    /// (copy id, whether the runtime's copy touched, stack) → touches since
    /// the last line.
    touches: HashMap<(u64, bool, Stack), u64>,
    /// Copy id → counts by `ARMED`, `BY_TITLE`, `BY_RUNTIME`, `LOST`.
    pages: HashMap<u64, [u64; 4]>,
    /// Pages the runtime's copies touched, to guard again after the copy.
    rearm: Vec<(usize, u64)>,
    /// The title's first touches by the instruction that made them and
    /// whether it wrote (since the last line).
    title_access: HashMap<(usize, bool), u64>,
}

static TRACE: LazyLock<Option<Mutex<Trace>>> = LazyLock::new(|| {
    std::env::var_os("VICTORY_READBACK_TOUCH")
        .is_some_and(|v| v == "1")
        .then(Mutex::default)
});

fn trace() -> Option<MutexGuard<'static, Trace>> {
    TRACE.as_ref().map(|t| t.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn on() -> bool {
    TRACE.is_some()
}

fn query(at: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    // SAFETY: plain data filled in by the query.
    let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let n = unsafe { VirtualQuery(at as *const _, &mut info, size_of_val(&info)) };
    (n != 0).then_some(info)
}

/// Walks `[first, last)` kernel pages region by region, calling `f(from,
/// to, protect)` for committed runs of one protection.
fn regions(first: usize, last: usize, mut f: impl FnMut(usize, usize, u32)) {
    let mut page = first;
    while page < last {
        let Some(info) = query(page * KPAGE) else { return };
        let end = ((info.BaseAddress as usize).saturating_add(info.RegionSize) / KPAGE).clamp(page + 1, last);
        if info.State == MEM_COMMIT {
            f(page, end, info.Protect);
        }
        page = end;
    }
}

fn set(from: usize, to: usize, protect: u32) -> bool {
    let mut old = 0;
    // SAFETY: title memory whose base protection is kept; only the guard
    // modifier changes.
    unsafe { VirtualProtect((from * KPAGE) as *const _, (to - from) * KPAGE, protect, &mut old) != 0 }
}

fn guardable(protect: u32) -> bool {
    protect != 0 && protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
}

/// Guards `[first, last)` for copy `id`; the pages guarded.
fn guard(t: &mut Trace, id: u64, first: usize, last: usize) -> u64 {
    let mut armed = 0;
    regions(first, last, |from, to, protect| {
        if guardable(protect) && set(from, to, protect | PAGE_GUARD) {
            for page in from..to {
                t.armed.insert(page, id);
            }
            armed += (to - from) as u64;
        }
    });
    armed
}

/// Guards again the pages the runtime's copies touched. The caller holds the
/// write guard's lock.
fn rearm_locked(t: &mut Trace) {
    let pending = std::mem::take(&mut t.rearm);
    for (page, id) in pending {
        if !t.armed.contains_key(&page) {
            guard(t, id, page, page + 1);
        }
    }
}

/// Guards the pages of `[at, at + len)` for copy `id`. The caller holds the
/// write guard's lock (`watch::serialized`), so no protection it relies on
/// changes underneath.
pub(crate) fn arm(id: u64, at: usize, len: usize) {
    let Some(mut t) = trace() else { return };
    install();
    rearm_locked(&mut t);
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    let armed = guard(&mut t, id, first, last);
    t.pages.entry(id).or_default()[ARMED] += armed;
    let class = crate::spaces::class_of(at, len);
    ARMED_BY_CLASS[class].fetch_add(armed, std::sync::atomic::Ordering::Relaxed);
}

/// After a runtime copy of title memory: guards again what it touched, if
/// the write guard's lock can be had now (else the next [`arm`] does).
pub(crate) fn rearm() {
    if !on() {
        return;
    }
    crate::watch::try_serialized(|| {
        if let Some(mut t) = trace()
            && !t.rearm.is_empty()
        {
            rearm_locked(&mut t);
        }
    });
}

/// Before the runtime's kernel write into `[at, at + len)`: takes the guard
/// off its armed pages, which a kernel write would fail on.
pub(crate) fn disarm(at: usize, len: usize) {
    let Some(mut t) = trace() else { return };
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    t.rearm.retain(|&(page, _)| page < first || page >= last);
    let pages: Vec<usize> = t.armed.range(first..last).map(|(&p, _)| p).collect();
    if pages.is_empty() {
        return;
    }
    for &page in &pages {
        t.armed.remove(&page);
    }
    regions(pages[0], pages[pages.len() - 1] + 1, |from, to, protect| {
        if protect & PAGE_GUARD != 0 {
            set(from, to, protect & !PAGE_GUARD);
        }
    });
}

/// `[at, at + len)` shows new memory: its guards went with the old mapping.
pub(crate) fn forget(at: usize, len: usize) {
    let Some(mut t) = trace() else { return };
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    t.rearm.retain(|&(page, _)| page < first || page >= last);
    let pages: Vec<usize> = t.armed.range(first..last).map(|(&p, _)| p).collect();
    for page in pages {
        t.armed.remove(&page);
    }
}

#[repr(C, align(16))]
struct Aligned16(windows_sys::Win32::System::Diagnostics::Debug::CONTEXT);

/// The faulting instruction and its first callers, from the fault's context.
fn stack(context: &windows_sys::Win32::System::Diagnostics::Debug::CONTEXT) -> Stack {
    use windows_sys::Win32::System::Diagnostics::Debug::{
        RtlLookupFunctionEntry, RtlVirtualUnwind, UNW_FLAG_NHANDLER,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadStackLimits;
    let (mut low, mut high) = (0usize, 0usize);
    // SAFETY: out pointers of the right size.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    // `RtlVirtualUnwind` stores the context 16-byte aligned (see crash.rs).
    let mut aligned = Aligned16(*context);
    let c = &mut aligned.0;
    let mut frames = [0usize; FRAMES];
    frames[0] = c.Rip as usize;
    for frame in frames.iter_mut().skip(1) {
        let rsp = c.Rsp as usize;
        if rsp < low || rsp + 8 > high {
            break;
        }
        let mut image = 0;
        // SAFETY: looks up the function table entry covering `Rip`, if any.
        let entry = unsafe { RtlLookupFunctionEntry(c.Rip, &mut image, std::ptr::null_mut()) };
        if entry.is_null() {
            // A leaf (the copy routines are): the return address is on top.
            // SAFETY: `rsp` is inside this thread's stack.
            c.Rip = unsafe { (rsp as *const u64).read() };
            c.Rsp += 8;
        } else {
            let (mut data, mut establisher) = (std::ptr::null_mut(), 0);
            // SAFETY: `entry` belongs to `image`; the context is our copy.
            unsafe {
                RtlVirtualUnwind(
                    UNW_FLAG_NHANDLER,
                    image,
                    c.Rip,
                    entry,
                    c,
                    &mut data,
                    &mut establisher,
                    std::ptr::null_mut(),
                )
            };
        }
        if c.Rip == 0 {
            break;
        }
        *frame = c.Rip as usize;
    }
    frames
}

/// A guard exception at `at`: if the page is one we armed, notes the touch
/// and returns true (the system already took the guard off, so the access
/// passes when run again). Also asked by `plaincopy`'s handler, which may
/// stand before ours.
/// `write`: the access was a write (the exception's first parameter is 1);
/// a read or an execution otherwise.
pub(crate) fn claim(at: usize, write: bool, context: &windows_sys::Win32::System::Diagnostics::Debug::CONTEXT) -> bool {
    let page = at / KPAGE;
    let Some(mut t) = trace() else { return false };
    let Some(id) = t.armed.remove(&page) else {
        return false;
    };
    let runtime = crate::plaincopy::guarded_sites().contains(&(context.Rip as usize));
    if runtime {
        t.rearm.push((page, id));
        let reader = match READER.with(|r| r.get()) {
            Some((r, _)) if r == id => SAME,
            Some((_, true)) => OTHER_CARD,
            Some((_, false)) => OTHER_PC,
            None => UNTAGGED,
        };
        RUNTIME_BY_READER[reader].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let class = crate::spaces::class_now(page * KPAGE);
    TOUCHED_BY_CLASS[class][usize::from(runtime)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if !runtime {
        TITLE_BY_ACCESS[class][usize::from(write)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        *t.title_access.entry((context.Rip as usize, write)).or_default() += 1;
    }
    *t.touches.entry((id, runtime, stack(context))).or_default() += 1;
    t.pages.entry(id).or_default()[if runtime { BY_RUNTIME } else { BY_TITLE }] += 1;
    true
}

fn install() {
    use windows_sys::Win32::Foundation::EXCEPTION_GUARD_PAGE;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_guard(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let (r, context) = unsafe { (&*(*info).ExceptionRecord, &*(*info).ContextRecord) };
        if r.ExceptionCode != EXCEPTION_GUARD_PAGE || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // Not ours: the title's own guard pages go to its handlers.
        if claim(r.ExceptionInformation[1], r.ExceptionInformation[0] == 1, context) {
            EXCEPTION_CONTINUE_EXECUTION
        } else {
            EXCEPTION_CONTINUE_SEARCH
        }
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler only touches the trace's state.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_guard));
    });
}

/// `module+offset` for a code address: a listed module by file name, else
/// the allocation it lies in (the offset is then the RVA of a mapped image).
fn code_at(rip: usize) -> String {
    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW,
    };
    let mut module: HMODULE = std::ptr::null_mut();
    // SAFETY: an address lookup that takes no reference.
    let listed = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            rip as *const u16,
            &mut module,
        ) != 0
    };
    if listed {
        let mut name = [0u16; 260];
        // SAFETY: a sized buffer.
        let n = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) } as usize;
        let path = String::from_utf16_lossy(&name[..n]);
        let file = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        return format!("{file}+{:#x}", rip - module as usize);
    }
    match query(rip) {
        Some(info) if !info.AllocationBase.is_null() => {
            format!("unlisted+{:#x}", rip - info.AllocationBase as usize)
        }
        _ => format!("{rip:#x}"),
    }
}

/// Since the last line, by the class of the reservation (`crate::spaces`):
/// pages armed, and pages first touched by the title's code and by the
/// runtime's copies.
static ARMED_BY_CLASS: [std::sync::atomic::AtomicU64; crate::spaces::CLASSES] =
    [const { std::sync::atomic::AtomicU64::new(0) }; crate::spaces::CLASSES];
static TOUCHED_BY_CLASS: [[std::sync::atomic::AtomicU64; 2]; crate::spaces::CLASSES] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; crate::spaces::CLASSES];
/// The title's first touches by class, read (0) and write (1): only a read
/// needs what the card wrote to be in title memory.
static TITLE_BY_ACCESS: [[std::sync::atomic::AtomicU64; 2]; crate::spaces::CLASSES] =
    [const { [const { std::sync::atomic::AtomicU64::new(0) }; 2] }; crate::spaces::CLASSES];

/// Who the runtime's touching copy is for: the copy whose landing armed the
/// page (`SAME`), another copy in the card's memory (`OTHER_CARD`), another
/// copy in PC memory (`OTHER_PC`), or a read not tagged with [`reading_as`]
/// (`UNTAGGED`: textures, constants, the landing's own read).
const SAME: usize = 0;
const OTHER_CARD: usize = 1;
const OTHER_PC: usize = 2;
const UNTAGGED: usize = 3;
static RUNTIME_BY_READER: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

thread_local! {
    /// The copy the runtime reads title memory for on this thread: (id, in
    /// the card's memory), or none.
    static READER: std::cell::Cell<Option<(u64, bool)>> = const { std::cell::Cell::new(None) };
}

/// Runs `f`, a runtime read of title memory for copy `id`, tagged so that a
/// touch it makes tells whether the copy that landed the page reads it again
/// or another copy of the same memory does.
pub(crate) fn reading_as<R>(id: u64, card: bool, f: impl FnOnce() -> R) -> R {
    if !on() {
        return f();
    }
    let old = READER.with(|r| r.replace(Some((id, card))));
    let out = f();
    READER.with(|r| r.set(old));
    out
}

pub(super) fn log(frames: f64) {
    if on() {
        use std::sync::atomic::Ordering::Relaxed;
        let parts: Vec<String> = (0..crate::spaces::CLASSES)
            .map(|c| {
                format!(
                    "{} armed {:.1} title {:.2} (read {:.2} write {:.2}) runtime {:.1}",
                    crate::spaces::NAMES[c],
                    ARMED_BY_CLASS[c].swap(0, Relaxed) as f64 / frames,
                    TOUCHED_BY_CLASS[c][0].swap(0, Relaxed) as f64 / frames,
                    TITLE_BY_ACCESS[c][0].swap(0, Relaxed) as f64 / frames,
                    TITLE_BY_ACCESS[c][1].swap(0, Relaxed) as f64 / frames,
                    TOUCHED_BY_CLASS[c][1].swap(0, Relaxed) as f64 / frames,
                )
            })
            .collect();
        tracing::info!("readback touch by space (pages/frame): {}", parts.join("; "));
        let r: Vec<f64> = RUNTIME_BY_READER.iter().map(|c| c.swap(0, Relaxed) as f64 / frames).collect();
        tracing::info!(
            "readback runtime touches by reader (pages/frame): same copy {:.1}, other card copy {:.1}, other PC copy {:.1}, untagged {:.1}",
            r[SAME],
            r[OTHER_CARD],
            r[OTHER_PC],
            r[UNTAGGED]
        );
    }
    let (touches, pages, access) = {
        let Some(mut t) = trace() else { return };
        // Pages whose guard something else took off: not untouched, lost.
        let armed: Vec<(usize, u64)> = t.armed.iter().map(|(&p, &id)| (p, id)).collect();
        let mut lost = Vec::new();
        let mut i = 0;
        while i < armed.len() {
            let page = armed[i].0;
            let (end, guarded) = match query(page * KPAGE) {
                Some(info) => (
                    (info.BaseAddress as usize).saturating_add(info.RegionSize) / KPAGE,
                    info.State == MEM_COMMIT && info.Protect & PAGE_GUARD != 0,
                ),
                None => (page + 1, false),
            };
            while i < armed.len() && armed[i].0 < end.max(page + 1) {
                if !guarded {
                    lost.push(armed[i]);
                }
                i += 1;
            }
        }
        for (page, id) in lost {
            t.armed.remove(&page);
            t.pages.entry(id).or_default()[LOST] += 1;
        }
        tracing::info!(
            "readback touch pending_pages={} rearm_pending={}",
            t.armed.len(),
            t.rearm.len()
        );
        let touches: Vec<_> = std::mem::take(&mut t.touches).into_iter().collect();
        let pages: Vec<_> = std::mem::take(&mut t.pages).into_iter().collect();
        let access: Vec<_> = std::mem::take(&mut t.title_access).into_iter().collect();
        (touches, pages, access)
    };
    let (touches, pages, access) = (touches, pages, access);
    {
        // Resolved after the lock is let go (module lookups take the loader's).
        let mut rows = access;
        rows.sort_unstable_by_key(|&((rip, write), n)| (std::cmp::Reverse(n), rip, write));
        for ((rip, write), n) in rows.into_iter().take(16) {
            tracing::info!(
                "readback title access code={} {} touches/frame={:.2}",
                code_at(rip),
                if write { "write" } else { "read" },
                n as f64 / frames
            );
        }
    }
    let mut pages = pages;
    pages.sort_unstable_by_key(|&(id, counts)| (std::cmp::Reverse(counts[ARMED]), id));
    for &(id, counts) in pages.iter().take(16) {
        tracing::info!(
            "readback touch id={id} armed_pages/frame={:.1} title_touched_pages/frame={:.1} runtime_touched_pages/frame={:.1} lost_pages/frame={:.1}",
            counts[ARMED] as f64 / frames,
            counts[BY_TITLE] as f64 / frames,
            counts[BY_RUNTIME] as f64 / frames,
            counts[LOST] as f64 / frames,
        );
    }
    // Grouped by stack across copies; resolved after the trace's lock is
    // let go (module lookups take the loader's).
    let mut by_stack: HashMap<(bool, Stack), (u64, HashSet<u64>)> = HashMap::new();
    for ((id, runtime, stack), n) in touches {
        let entry = by_stack.entry((runtime, stack)).or_default();
        entry.0 += n;
        entry.1.insert(id);
    }
    let mut rows: Vec<_> = by_stack.into_iter().collect();
    rows.sort_unstable_by_key(|&((runtime, stack), (n, _))| (runtime, std::cmp::Reverse(n), stack));
    for runtime in [false, true] {
        for ((_, stack), (n, ids)) in rows.iter().filter(|r| r.0.0 == runtime).take(12) {
            let via: Vec<String> = stack[1..].iter().filter(|&&f| f != 0).map(|&f| code_at(f)).collect();
            let mut ids: Vec<u64> = ids.iter().copied().collect();
            ids.sort_unstable();
            ids.truncate(6);
            tracing::info!(
                "readback toucher by={} code={} via={} ids={ids:?} touches/frame={:.2}",
                if runtime { "runtime" } else { "title" },
                code_at(stack[0]),
                via.join(","),
                *n as f64 / frames
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
    };

    #[test]
    fn regions_split_by_protection() {
        // SAFETY: a fresh allocation, freed at the end.
        let p = unsafe {
            VirtualAlloc(std::ptr::null(), 4 * KPAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
        } as usize;
        assert_ne!(p, 0);
        let first = p / KPAGE;
        assert!(set(first + 1, first + 2, PAGE_READWRITE | PAGE_GUARD));
        let mut seen = Vec::new();
        regions(first, first + 4, |from, to, protect| seen.push((from - first, to - first, protect)));
        assert_eq!(
            seen,
            [
                (0, 1, PAGE_READWRITE),
                (1, 2, PAGE_READWRITE | PAGE_GUARD),
                (2, 4, PAGE_READWRITE)
            ]
        );
        // SAFETY: the allocation above.
        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
    }

    #[test]
    fn title_reads_are_seen_after_the_runtime_copy_rearms() {
        // SAFETY: set before any test reads the trace's switch; no other
        // test reads this variable.
        unsafe { std::env::set_var("VICTORY_READBACK_TOUCH", "1") };
        if !on() {
            return; // The switch was read before this test set it.
        }
        // SAFETY: a fresh allocation, freed at the end.
        let p = unsafe {
            VirtualAlloc(std::ptr::null(), 2 * KPAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
        } as usize;
        assert_ne!(p, 0);
        const ID: u64 = u64::MAX - 7;
        let count = || trace().expect("on").pages[&ID];
        crate::watch::serialized(|| arm(ID, p + 16, 8));
        // The runtime's copy: noted apart, and the page is guarded again.
        let mut into = [1u8; 64];
        assert!(crate::plaincopy::copy(into.as_mut_ptr(), p as *const u8, into.len()));
        assert_eq!(into, [0; 64]);
        rearm();
        assert_eq!(count(), [1, 0, 1, 0]);
        assert_eq!(trace().expect("on").armed.get(&(p / KPAGE)), Some(&ID));
        // SAFETY: committed pages of ours; the guard lets the read through.
        let read = |at: usize| unsafe { std::ptr::read_volatile(at as *const u8) };
        // A plain read stands for the title's.
        assert_eq!(read(p + 16) + read(p + 20), 0);
        // The second page was never armed.
        assert_eq!(read(p + KPAGE), 0);
        let [armed, by_title, ..] = count();
        assert_eq!((armed, by_title), (1, 1));
        assert!(!trace().expect("on").armed.contains_key(&(p / KPAGE)));
        // Disarming takes the guard off without a touch.
        crate::watch::serialized(|| arm(ID, p, 1));
        crate::watch::opening(p, KPAGE);
        assert_eq!(read(p), 0);
        assert_eq!(count()[..2], [2, 1]);
        // SAFETY: the allocation above.
        unsafe { VirtualFree(p as *mut _, 0, MEM_RELEASE) };
    }
}

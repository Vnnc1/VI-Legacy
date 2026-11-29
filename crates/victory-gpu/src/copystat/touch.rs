//! Diagnostics (`VICTORY_READBACK_TOUCH=1`): which code first reads or
//! writes title memory that a GPU fetch landed in.
//!
//! After a `RelayFetch` / `CardFetch` merge changes title memory, its 4 KiB
//! pages get `PAGE_GUARD` on top of their protection. The first access by
//! any thread raises a guard exception, which the system clears before our
//! vectored handler sees it; the handler notes the copy and the faulting
//! instruction and lets the access run. Copies whose landed pages are never
//! touched by the title's code are the candidates for staying in VRAM.
//!
//! A page whose guard is cleared by something else (the write guard in
//! `watch.rs`, a remap, the title's own `VirtualProtect`) counts as lost, not
//! untouched. Kernel reads (`ReadProcessMemory`, file writes from the page)
//! fail on a guarded page instead of faulting: the runtime's kernel writes
//! disarm first (`watch::opening`), and the title's are not expected on GPU
//! output buffers. Opt in for measurement runs only.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, MutexGuard};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualProtect, VirtualQuery,
};

const KPAGE: usize = 4096;

#[derive(Default)]
struct Trace {
    /// Kernel page number → copy id, for pages guarded and not yet touched.
    armed: BTreeMap<usize, u64>,
    /// (copy id, faulting instruction) → touches since the last line.
    touches: HashMap<(u64, usize), u64>,
    /// Copy id → [pages armed, touched, lost] since the last line.
    pages: HashMap<u64, [u64; 3]>,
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

/// Guards the pages of `[at, at + len)` for copy `id`. The caller holds the
/// write guard's lock (`watch::serialized`), so no protection it relies on
/// changes underneath.
pub(crate) fn arm(id: u64, at: usize, len: usize) {
    let Some(mut t) = trace() else { return };
    install();
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
    let mut armed = 0;
    regions(first, last, |from, to, protect| {
        if protect & (PAGE_GUARD | PAGE_NOACCESS) != 0 || protect == 0 {
            return;
        }
        if set(from, to, protect | PAGE_GUARD) {
            for page in from..to {
                t.armed.insert(page, id);
            }
            armed += (to - from) as u64;
        }
    });
    t.pages.entry(id).or_default()[0] += armed;
}

/// Before the runtime's kernel write into `[at, at + len)`: takes the guard
/// off its armed pages, which a kernel write would fail on.
pub(crate) fn disarm(at: usize, len: usize) {
    let Some(mut t) = trace() else { return };
    let (first, last) = (at / KPAGE, at.saturating_add(len).div_ceil(KPAGE));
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
    let pages: Vec<usize> = t.armed.range(first..last).map(|(&p, _)| p).collect();
    for page in pages {
        t.armed.remove(&page);
    }
}

fn install() {
    use windows_sys::Win32::Foundation::EXCEPTION_GUARD_PAGE;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_guard(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system passes the exception being dispatched.
        let r = unsafe { &*(*info).ExceptionRecord };
        if r.ExceptionCode != EXCEPTION_GUARD_PAGE || r.NumberParameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let (at, rip) = (r.ExceptionInformation[1], r.ExceptionAddress as usize);
        let Some(mut t) = trace() else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        // Not ours: the title's own guard pages go to its handlers.
        let Some(id) = t.armed.remove(&(at / KPAGE)) else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        *t.touches.entry((id, rip)).or_default() += 1;
        t.pages.entry(id).or_default()[1] += 1;
        // The system took the guard off: the access runs again and passes.
        EXCEPTION_CONTINUE_EXECUTION
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: the handler only touches the trace's state.
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_guard));
    });
}

/// The module holding `rip` and its offset in it: a listed module by file
/// name, else the allocation it lies in (the title's mapped image: the
/// offset is then its RVA).
fn code_at(rip: usize) -> (String, usize) {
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
        let file = path.rsplit(['\\', '/']).next().unwrap_or(&path).to_owned();
        return (file, rip - module as usize);
    }
    match query(rip) {
        Some(info) if !info.AllocationBase.is_null() => {
            ("unlisted".to_owned(), rip - info.AllocationBase as usize)
        }
        _ => ("unknown".to_owned(), rip),
    }
}

pub(super) fn log(frames: f64) {
    let (touches, pages) = {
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
            t.pages.entry(id).or_default()[2] += 1;
        }
        let pending = t.armed.len();
        let touches: Vec<_> = std::mem::take(&mut t.touches).into_iter().collect();
        let pages: Vec<_> = std::mem::take(&mut t.pages).into_iter().collect();
        tracing::info!("readback touch pending_pages={pending}");
        (touches, pages)
    };
    let mut pages = pages;
    pages.sort_unstable_by_key(|&(id, [armed, ..])| (std::cmp::Reverse(armed), id));
    for &(id, [armed, touched, lost]) in pages.iter().take(12) {
        tracing::info!(
            "readback touch id={id} armed_pages/frame={:.1} touched_pages/frame={:.1} lost_pages/frame={:.1}",
            armed as f64 / frames,
            touched as f64 / frames,
            lost as f64 / frames,
        );
    }
    // Resolved after the trace's lock is let go: module lookups take the
    // loader's.
    let mut by_code: BTreeMap<(String, usize, u64), u64> = BTreeMap::new();
    for ((id, rip), n) in touches {
        let (module, offset) = code_at(rip);
        *by_code.entry((module, offset, id)).or_default() += n;
    }
    let mut rows: Vec<_> = by_code.into_iter().collect();
    rows.sort_unstable_by_key(|&(ref key, n)| (std::cmp::Reverse(n), key.clone()));
    for ((module, offset, id), n) in rows.into_iter().take(16) {
        tracing::info!(
            "readback toucher id={id} code={module}+{offset:#x} touches/frame={:.2}",
            n as f64 / frames
        );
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
}

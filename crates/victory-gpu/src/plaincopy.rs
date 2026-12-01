//! In-place guarded copies of title memory (`VICTORY_COPY_PLAIN=1`, on by
//! default unless `=0`), avoiding `ReadProcessMemory` / `NtWriteVirtualMemory`
//! kernel transitions when pages are mapped and writable.
//!
//! Adapted from Hyphen `0b0074e`, `cool_fox`, and `rodrion-vi`.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl victory_copy_guarded",
    ".globl victory_copy_guarded_at",
    ".globl victory_copy_guarded_fault",
    "victory_copy_guarded:",
    "    mov r9, rsi",
    "    mov r10, rdi",
    "    mov rdi, rcx",
    "    mov rsi, rdx",
    "    mov rcx, r8",
    "victory_copy_guarded_at:",
    "    rep movsb",
    "    mov rsi, r9",
    "    mov rdi, r10",
    "    mov eax, 1",
    "    ret",
    "victory_copy_guarded_fault:",
    "    mov rsi, r9",
    "    mov rdi, r10",
    "    xor eax, eax",
    "    ret",

    ".globl victory_write_guarded",
    ".globl victory_write_guarded_at",
    ".globl victory_write_guarded_fault",
    "victory_write_guarded:",
    "    mov r9, rsi",
    "    mov r10, rdi",
    "    mov rdi, rcx",
    "    mov rsi, rdx",
    "    mov rcx, r8",
    "victory_write_guarded_at:",
    "    rep movsb",
    "    mov rsi, r9",
    "    mov rdi, r10",
    "    mov eax, 1",
    "    ret",
    "victory_write_guarded_fault:",
    "    mov rsi, r9",
    "    mov rdi, r10",
    "    xor eax, eax",
    "    ret",
);

#[cfg(target_arch = "x86_64")]
unsafe extern "C" {
    fn victory_copy_guarded(to: *mut u8, from: *const u8, len: usize) -> u32;
    static victory_copy_guarded_at: u8;
    static victory_copy_guarded_fault: u8;

    fn victory_write_guarded(to: *mut u8, from: *const u8, len: usize) -> u32;
    static victory_write_guarded_at: u8;
    static victory_write_guarded_fault: u8;
}

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = cfg!(target_arch = "x86_64")
            && std::env::var_os("VICTORY_COPY_PLAIN").is_none_or(|v| v != "0");
        if on {
            install();
            tracing::info!(
                "copies of title memory made in place with VEH fallback (VICTORY_COPY_PLAIN=1)"
            );
        }
        on
    })
}

pub(crate) fn write_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var_os("VICTORY_WRITE_PLAIN").is_none_or(|v| v != "0"))
}

static COUNT: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static WCOUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

const LEAST: usize = 16;

static RECENT: [std::sync::atomic::AtomicUsize; 1024] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 1024];
static EMPTIED: AtomicU64 = AtomicU64::new(0);

static WRECENT: [std::sync::atomic::AtomicUsize; 1024] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 1024];
static WEMPTIED: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn blocks(from: usize, len: usize) -> (usize, usize) {
    ((from >> 16) | 1 << 63, ((from + len.max(1) - 1) >> 16) | 1 << 63)
}

fn faulted_lately_in(
    table: &[std::sync::atomic::AtomicUsize; 1024],
    emptied_at: &AtomicU64,
    from: usize,
    len: usize,
) -> bool {
    let now = now_ms();
    let emptied = emptied_at.load(Relaxed);
    if now.saturating_sub(emptied) >= 2_000
        && emptied_at.compare_exchange(emptied, now, Relaxed, Relaxed).is_ok()
    {
        for place in table {
            place.store(0, Relaxed);
        }
        return false;
    }
    let (first, last) = blocks(from, len);
    table[first & 1023].load(Relaxed) == first || table[last & 1023].load(Relaxed) == last
}

fn note_fault_in(table: &[std::sync::atomic::AtomicUsize; 1024], from: usize, len: usize) {
    let (first, last) = blocks(from, len);
    table[first & 1023].store(first, Relaxed);
    table[last & 1023].store(last, Relaxed);
}

#[cfg(target_arch = "x86_64")]
fn install() {
    use windows_sys::Win32::Foundation::{
        EXCEPTION_ACCESS_VIOLATION, EXCEPTION_GUARD_PAGE, EXCEPTION_IN_PAGE_ERROR,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
        EXCEPTION_POINTERS,
    };
    unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
        let (r, context) = unsafe { (&*(*info).ExceptionRecord, &mut *(*info).ContextRecord) };
        let rip = context.Rip;
        const READ: usize = 0;
        const WRITE: usize = 1;
        if rip == (&raw const victory_copy_guarded_at) as u64 {
            let read = r.NumberParameters >= 1 && r.ExceptionInformation[0] == READ;
            let gone = (r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
                || r.ExceptionCode == EXCEPTION_IN_PAGE_ERROR)
                && read;
            if r.ExceptionCode == EXCEPTION_GUARD_PAGE
                && r.NumberParameters >= 2
                && traced(r.ExceptionInformation[1], context)
            {
                // The readback trace's guard: the copy runs on.
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            if gone || r.ExceptionCode == EXCEPTION_GUARD_PAGE {
                context.Rip = (&raw const victory_copy_guarded_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
        } else if rip == (&raw const victory_write_guarded_at) as u64 {
            let write = r.NumberParameters >= 1 && r.ExceptionInformation[0] == WRITE;
            let gone = (r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION
                || r.ExceptionCode == EXCEPTION_IN_PAGE_ERROR)
                && write;
            if r.ExceptionCode == EXCEPTION_GUARD_PAGE
                && r.NumberParameters >= 2
                && traced(r.ExceptionInformation[1], context)
            {
                // The readback trace's guard: the copy runs on.
                return EXCEPTION_CONTINUE_EXECUTION;
            }
            if gone || r.ExceptionCode == EXCEPTION_GUARD_PAGE {
                context.Rip = (&raw const victory_write_guarded_fault) as u64;
                return EXCEPTION_CONTINUE_EXECUTION;
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        AddVectoredExceptionHandler(1, Some(on_fault));
    });
}

#[cfg(not(target_arch = "x86_64"))]
fn install() {}

/// Whether a guard exception at `at` is the readback trace's
/// (`VICTORY_READBACK_TOUCH=1`, diagnostics builds): then it is noted there
/// and the copy runs on.
#[cfg(target_arch = "x86_64")]
fn traced(at: usize, context: &windows_sys::Win32::System::Diagnostics::Debug::CONTEXT) -> bool {
    // Readback on demand's guard (`crate::lazy`): noted there, the copy runs on.
    if crate::lazy::claim(at) {
        return true;
    }
    #[cfg(feature = "diagnostics")]
    // The runtime's own copies: read or write does not matter for the title's counts.
    return crate::copystat::touch::claim(at, false, context);
    #[cfg(not(feature = "diagnostics"))]
    {
        let _ = (at, context);
        false
    }
}

/// The instructions of the in-place copies that touch title memory (read,
/// write), for telling the runtime's touches from the title's.
#[cfg(all(target_arch = "x86_64", feature = "diagnostics"))]
pub(crate) fn guarded_sites() -> [usize; 2] {
    [(&raw const victory_copy_guarded_at) as usize, (&raw const victory_write_guarded_at) as usize]
}

#[cfg(all(not(target_arch = "x86_64"), feature = "diagnostics"))]
pub(crate) fn guarded_sites() -> [usize; 2] {
    [usize::MAX; 2]
}

#[cfg(target_arch = "x86_64")]
fn guarded(to: *mut u8, from: *const u8, len: usize) -> bool {
    install();
    unsafe { victory_copy_guarded(to, from, len) != 0 }
}

#[cfg(not(target_arch = "x86_64"))]
fn guarded(_: *mut u8, _: *const u8, _: usize) -> bool {
    false
}

#[cfg(target_arch = "x86_64")]
fn guarded_write(to: *mut u8, from: *const u8, len: usize) -> bool {
    install();
    unsafe { victory_write_guarded(to, from, len) != 0 }
}

#[cfg(not(target_arch = "x86_64"))]
fn guarded_write(_: *mut u8, _: *const u8, _: usize) -> bool {
    false
}

pub(crate) fn copy(to: *mut u8, from: *const u8, len: usize) -> bool {
    if !on() {
        return false;
    }
    if len < LEAST {
        COUNT[4].fetch_add(1, Relaxed);
        return false;
    }
    if faulted_lately_in(&RECENT, &EMPTIED, from as usize, len) {
        COUNT[3].fetch_add(1, Relaxed);
        return false;
    }
    let whole = guarded(to, from, len);
    #[cfg(feature = "diagnostics")]
    crate::copystat::touch::rearm();
    crate::lazy::rearm();
    if whole {
        COUNT[0].fetch_add(1, Relaxed);
        COUNT[1].fetch_add(len as u64, Relaxed);
    } else {
        COUNT[2].fetch_add(1, Relaxed);
        note_fault_in(&RECENT, from as usize, len);
    }
    whole
}

pub(crate) fn write(to: *mut u8, from: *const u8, len: usize) -> bool {
    if !write_on() || len == 0 {
        return false;
    }
    if faulted_lately_in(&WRECENT, &WEMPTIED, to as usize, len) {
        WCOUNT[3].fetch_add(1, Relaxed);
        return false;
    }
    let whole = guarded_write(to, from, len);
    #[cfg(feature = "diagnostics")]
    crate::copystat::touch::rearm();
    crate::lazy::rearm();
    if whole {
        WCOUNT[0].fetch_add(1, Relaxed);
        WCOUNT[1].fetch_add(len as u64, Relaxed);
    } else {
        WCOUNT[2].fetch_add(1, Relaxed);
        note_fault_in(&WRECENT, to as usize, len);
    }
    whole
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
        VirtualAlloc, VirtualFree,
    };

    const PAGE: usize = 4096;

    #[test]
    fn guarded_read_and_write_handle_faults() {
        let base = unsafe { VirtualAlloc(std::ptr::null(), 3 * PAGE, MEM_RESERVE, PAGE_NOACCESS) }
            as *mut u8;
        assert!(!base.is_null());
        assert!(!unsafe { VirtualAlloc(base.cast(), PAGE, MEM_COMMIT, PAGE_READWRITE) }.is_null());
        assert!(
            !unsafe {
                VirtualAlloc(
                    base.wrapping_add(2 * PAGE).cast(),
                    PAGE,
                    MEM_COMMIT,
                    PAGE_READONLY,
                )
            }
            .is_null()
        );
        let src = vec![0x5Au8; PAGE];
        assert!(guarded_write(base, src.as_ptr(), PAGE));
        let mut dst = vec![0u8; PAGE];
        assert!(guarded(dst.as_mut_ptr(), base, PAGE));
        assert_eq!(dst, src);
        assert!(!guarded(dst.as_mut_ptr(), base.wrapping_add(PAGE), PAGE));
        assert!(!guarded_write(base.wrapping_add(PAGE), src.as_ptr(), PAGE));
        assert!(guarded(dst.as_mut_ptr(), base.wrapping_add(2 * PAGE), PAGE));
        assert!(!guarded_write(base.wrapping_add(2 * PAGE), src.as_ptr(), PAGE));
        unsafe { VirtualFree(base.cast(), 0, MEM_RELEASE) };
    }
}

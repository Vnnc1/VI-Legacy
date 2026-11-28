//! Turns the title's own 30-second hang watchdog off at load
//! (`KLBF_TITLE_WATCHDOG=1` keeps it).
//!
//! Adapted from `klbf-lab` (`v26.11.4`, GPL-3.0): while pipelines or shaders
//! build on slower CPUs/GPUs for more than 30 s during startup or cutscenes,
//! the title's watchdog thread (`+0x2215a60`) deliberately crashes the process
//! by writing to address `0x0` (`+0x2215c35` / `+0x23cf683`). Turning its loop
//! stop check (`+0x2215ab8`) into an unconditional jump lets the watchdog exit
//! cleanly on its own cleanup path (`+0x2215dce`).

use std::ffi::c_void;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Patched {
    Done,
    Differs,
    Failed(&'static str),
}

/// `+0x2215ab8`: `mov al, [rip+...] ; test al, 1 ; jne +0x2215dce`.
const AT: usize = 0x2215ab8;
const EXPECTED: &[u8; 14] = &[
    0x8a, 0x05, 0x82, 0x08, 0xfa, 0x04, 0xa8, 0x01, 0x0f, 0x85, 0x08, 0x03, 0x00, 0x00,
];

pub fn stop_now_code() -> [u8; 14] {
    let mut code = [0u8; 14];
    code[..8].copy_from_slice(&EXPECTED[..8]);
    let rel = i32::from_le_bytes([EXPECTED[10], EXPECTED[11], EXPECTED[12], EXPECTED[13]]) + 1;
    code[8] = 0xe9;
    code[9..13].copy_from_slice(&rel.to_le_bytes());
    code[13] = 0x90;
    code
}

pub fn asked_off() -> bool {
    std::env::var("KLBF_TITLE_WATCHDOG").map_or(true, |v| v.trim() != "1")
}

/// Patches the mapped main image before any title thread runs.
///
/// # Safety
/// `[base, base + size)` must be the mapped title image with no title threads running yet.
pub unsafe fn apply_asked(base: usize, size: usize) -> Patched {
    if !asked_off() {
        tracing::info!("watchdog: the title's own left on (KLBF_TITLE_WATCHDOG=1)");
        return Patched::Differs;
    }
    if AT.saturating_add(EXPECTED.len()) > size {
        return Patched::Differs;
    }
    let ptr = (base + AT) as *mut u8;
    // SAFETY: range verified inside `[base, base + size)`.
    let current = unsafe { std::slice::from_raw_parts(ptr, EXPECTED.len()) };
    let replacement = stop_now_code();
    if current == replacement {
        return Patched::Done;
    }
    if current != EXPECTED {
        tracing::warn!("watchdog: not patched, bytes at +0x2215ab8 differ");
        return Patched::Differs;
    }
    let mut old = 0u32;
    // SAFETY: changing protection on 14 bytes inside mapped image, then restoring.
    unsafe {
        if VirtualProtect(ptr as *const c_void, EXPECTED.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return Patched::Failed("VirtualProtect failed");
        }
        std::ptr::copy_nonoverlapping(replacement.as_ptr(), ptr, replacement.len());
        let mut ignored = 0u32;
        VirtualProtect(ptr as *const c_void, EXPECTED.len(), old, &mut ignored);
    }
    tracing::info!("watchdog: the title's own turned off (KLBF_TITLE_WATCHDOG=1 keeps it)");
    Patched::Done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jump_goes_where_the_branch_went() {
        let target = |end: usize, rel: &[u8]| {
            (end as i64 + i64::from(i32::from_le_bytes(rel.try_into().unwrap()))) as usize
        };
        let code = stop_now_code();
        assert_eq!(code[..8], EXPECTED[..8]);
        assert_eq!(code[8], 0xe9);
        assert_eq!(code[13], 0x90);
        assert_eq!(target(AT + 14, &EXPECTED[10..14]), 0x2215dce);
        assert_eq!(target(AT + 13, &code[9..13]), 0x2215dce);
    }
}

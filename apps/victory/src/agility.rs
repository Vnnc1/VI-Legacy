//! The D3D12 Agility SDK: which D3D12 runtime the host uses
//! (`--features agility`).
//!
//! Windows 10's in-box runtime stops at shader model 6.5. D3D12 looks for
//! these two exports on the process's executable; when they name a runtime
//! newer than the system's, it loads `D3D12Core.dll` from `D3D12SDKPath`
//! (relative to the executable) instead. On an RX 580 under Windows 10 that
//! runtime gives shader model 6.6, heap-indexed root signatures and 64-bit
//! atomics on typed resources (still no barycentrics, ROVs, mesh shaders or
//! rays). The `D3D12` folder must be beside the executable: without it the
//! device is refused (0x887E0003). The runtime is Microsoft's redistributable
//! (NuGet `Microsoft.Direct3D.D3D12`); it is never kept in this repository.
//!
//! After bymsec/victory-rx580 (`apps/victory/src/agility.rs`,
//! GPL-3.0-or-later). `build.rs` exports both symbols.
#![allow(non_upper_case_globals)]

/// The runtime's SDK version: the minor number of the
/// `Microsoft.Direct3D.D3D12` package beside the executable (1.620.x).
#[unsafe(no_mangle)]
pub static D3D12SDKVersion: u32 = 620;

/// A C string pointer D3D12 reads once at device creation.
#[repr(transparent)]
pub struct SdkPath(*const std::ffi::c_char);

// SAFETY: points at a static, immutable C string.
unsafe impl Sync for SdkPath {}

/// Where `D3D12Core.dll` is, relative to the executable.
#[unsafe(no_mangle)]
pub static D3D12SDKPath: SdkPath = SdkPath(c".\\D3D12\\".as_ptr());

/// Says at start-up whether the runtime is there.
pub fn check() {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("D3D12")));
    match dir {
        Some(d) if d.join("D3D12Core.dll").is_file() => {}
        Some(d) => eprintln!(
            "victory: built with the Agility SDK, but {} has no D3D12Core.dll: D3D12 will refuse the device",
            d.display()
        ),
        None => {}
    }
}

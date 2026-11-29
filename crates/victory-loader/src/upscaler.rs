//! The title's upscaler choice (`VICTORY_UPSCALER`).
//!
//! The title picks its upscaler in one small function: kind 7, AMD
//! FidelityFX Super Resolution (eleven passes, the Series S default), or
//! kind 6, its own temporal anti-aliasing and upscaler (one resolve pass).
//! On hosts without the FidelityFX pipelines the kind 7 path leaves the
//! title's own final image black, which is why the scene is presented from
//! its HDR target before anti-aliasing (`VICTORY_SPATIAL_SCENE_PS`): hair,
//! foliage and other dithered surfaces then show their raw dots.
//!
//! `VICTORY_UPSCALER=6` (or `native`, `taa`) makes the picker return 6,
//! `=7` (`fsr`) returns 7, `<hex rva>,<kind>` patches another address
//! unverified; unset, `0` or `off` changes nothing. The known picker is
//! recognised by the FNV-1a hash of its body, so no title code is kept
//! here; if the executable differs, nothing is patched and the log says so.
//! The patch is `mov eax, kind; ret` at the function's start.
//!
//! After rodrion-vi v2.7.0 (Renderer 6 switch), verified by hash instead of
//! a copy of the function.

use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

/// The picker's address in the Series executable this was measured on.
const PICKER_RVA: usize = 0x007E_93F0;
/// Its body's length and the FNV-1a 64-bit hashes it may have: as in the
/// executable file, and as this loader leaves it mapped (it rewrites some
/// of the image while mapping it, so the bytes in memory differ).
const PICKER_LEN: usize = 62;
const PICKER_HASHES: [u64; 2] = [0xfb38_d44e_df55_48fa, 0xe5b7_dd8e_9c37_9bd7];

/// What `VICTORY_UPSCALER` asks for: where, which kind, and whether the
/// body must be the known picker's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub rva: usize,
    pub kind: u32,
    pub verify: bool,
}

/// Parses `VICTORY_UPSCALER`.
pub fn parse_spec(raw: &str) -> Option<Request> {
    let s = raw.trim();
    let known = |kind| Some(Request { rva: PICKER_RVA, kind, verify: true });
    match s.to_ascii_lowercase().as_str() {
        "" | "0" | "off" => return None,
        "6" | "native" | "taa" => return known(6),
        "7" | "fsr" | "ffx" => return known(7),
        _ => {}
    }
    let (rva, kind) = s.split_once(',')?;
    let rva = usize::from_str_radix(rva.trim().trim_start_matches("0x"), 16).ok()?;
    let kind = kind.trim().parse().ok()?;
    Some(Request { rva, kind, verify: rva == PICKER_RVA })
}

/// FNV-1a, 64 bits.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// `mov eax, kind; ret`.
fn stub(kind: u32) -> [u8; 6] {
    let mut s = [0xB8, 0, 0, 0, 0, 0xC3];
    s[1..5].copy_from_slice(&kind.to_le_bytes());
    s
}

/// Applies `VICTORY_UPSCALER` to the main image; true if it patched.
///
/// # Safety
/// `base` is the mapped main image of `image_size` bytes, and no title
/// thread runs yet.
pub unsafe fn apply(base: usize, image_size: usize) -> bool {
    let Ok(raw) = std::env::var("VICTORY_UPSCALER") else {
        return false;
    };
    let Some(req) = parse_spec(&raw) else {
        if !matches!(raw.trim().to_ascii_lowercase().as_str(), "" | "0" | "off") {
            tracing::warn!(spec = %raw, "VICTORY_UPSCALER: expected 6, 7, native, fsr or <hex rva>,<kind>");
        }
        return false;
    };
    let span = if req.verify { PICKER_LEN } else { 6 };
    if req.rva.checked_add(span).is_none_or(|end| end > image_size) {
        tracing::warn!(rva = format_args!("{:#x}", req.rva), "VICTORY_UPSCALER: address outside the image");
        return false;
    }
    let at = (base + req.rva) as *mut u8;
    let code = stub(req.kind);
    if req.verify {
        // SAFETY: inside the mapped image (checked above), readable.
        let body = unsafe { std::slice::from_raw_parts(at.cast_const(), PICKER_LEN) };
        if body.starts_with(&code) {
            tracing::info!(
                rva = format_args!("{:#x}", req.rva),
                kind = req.kind,
                "upscaler picker already patched in prepared image"
            );
            return true;
        }
        let hash = fnv1a(body);
        if !PICKER_HASHES.contains(&hash) {
            tracing::warn!(rva = format_args!("{:#x}", req.rva), hash = format_args!("{hash:016x}"),
                "VICTORY_UPSCALER: not the known upscaler picker (another executable); nothing patched");
            return false;
        }
    }
    let mut old = 0u32;
    // SAFETY: mapped image memory; no title thread runs yet.
    unsafe {
        if VirtualProtect(at.cast(), code.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            tracing::warn!("VICTORY_UPSCALER: the picker could not be made writable");
            return false;
        }
        at.copy_from_nonoverlapping(code.as_ptr(), code.len());
        let mut was = 0u32;
        VirtualProtect(at.cast(), code.len(), old, &mut was);
        FlushInstructionCache(GetCurrentProcess(), at.cast_const().cast(), code.len());
    }
    let what = match req.kind {
        6 => "the title's own temporal anti-aliasing and upscaler",
        7 => "AMD FidelityFX Super Resolution",
        _ => "another kind",
    };
    tracing::info!(rva = format_args!("{:#x}", req.rva), kind = req.kind, verified = req.verify,
        "upscaler picker patched (VICTORY_UPSCALER): {what}");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs() {
        assert_eq!(parse_spec("6"), Some(Request { rva: PICKER_RVA, kind: 6, verify: true }));
        assert_eq!(parse_spec("taa"), Some(Request { rva: PICKER_RVA, kind: 6, verify: true }));
        assert_eq!(parse_spec("fsr"), Some(Request { rva: PICKER_RVA, kind: 7, verify: true }));
        assert_eq!(parse_spec("off"), None);
        assert_eq!(parse_spec("0x1000,6"), Some(Request { rva: 0x1000, kind: 6, verify: false }));
        assert_eq!(parse_spec("7E93F0,6"), Some(Request { rva: PICKER_RVA, kind: 6, verify: true }));
        assert_eq!(parse_spec("nonsense"), None);
    }

    #[test]
    fn stub_returns_kind() {
        assert_eq!(stub(6), [0xB8, 6, 0, 0, 0, 0xC3]);
    }

    #[test]
    fn fnv_known() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}

//! Everything specific to the title: its container formats, build
//! identities, low-spec presets, and the hooks/patches we place in its code
//! (located by per-build offsets or byte-pattern signatures). What may and may
//! not be stored here is defined in docs/asset-policy.md.

pub mod preset;
pub mod sgd5;

pub use preset::QualityPreset;

/// BLAKE3 hash of the primary Series X|S title image supported by our hooks.
pub const SERIES_BUILD_BLAKE3: &str =
    "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

/// Verified RVAs in [`SERIES_BUILD_BLAKE3`] patched or hooked by the runtime.
#[derive(Debug, Clone, Copy)]
pub struct BuildOffsets {
    /// Function choosing the upscaler (`6` = native 1-pass TAA, `7` = 11-pass FSR).
    pub upscaler_picker_rva: u32,
    /// Instruction setting `[rcx + 0x90] = <f32>` internal render scale on Series S.
    pub series_s_render_scale_rva: u32,
    /// Loop condition in the 30-second hang watchdog thread.
    pub watchdog_loop_rva: u32,
    /// `monitorx` / `mwaitx` sites in the polled worker wait loop.
    pub wait_monitor_rva: u32,
    pub wait_mwait_rva: u32,
}

/// A specific build of the title executable we know how to run and patch.
#[derive(Debug, Clone, Copy)]
pub struct KnownBuild {
    /// Our own label.
    pub label: &'static str,
    /// BLAKE3 of the original executable, hex.
    pub blake3: &'static str,
    /// Verified hook/patch sites for this executable.
    pub offsets: BuildOffsets,
}

/// Primary known Series build and its verified hook offsets.
pub const SERIES_BUILD: KnownBuild = KnownBuild {
    label: "Series X|S primary build",
    blake3: SERIES_BUILD_BLAKE3,
    offsets: BuildOffsets {
        upscaler_picker_rva: 0x007E_93F0,
        series_s_render_scale_rva: 0x028F_1E78,
        watchdog_loop_rva: 0x0221_5AB8,
        wait_monitor_rva: 0x04FB_0BD7,
        wait_mwait_rva: 0x04FB_0C00,
    },
};

/// Builds we support.
pub const KNOWN_BUILDS: &[KnownBuild] = &[SERIES_BUILD];

/// Looks up a build by the BLAKE3 hash of its executable.
pub fn identify(blake3_hex: &str) -> Option<&'static KnownBuild> {
    KNOWN_BUILDS
        .iter()
        .find(|b| b.blake3.eq_ignore_ascii_case(blake3_hex))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_primary_series_build() {
        let found = identify(SERIES_BUILD_BLAKE3).expect("known build");
        assert_eq!(found.offsets.upscaler_picker_rva, 0x007E_93F0);
        assert_eq!(found.offsets.series_s_render_scale_rva, 0x028F_1E78);
    }
}

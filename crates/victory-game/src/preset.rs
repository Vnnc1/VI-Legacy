//! Native PC Recomp / Low-Spec runtime presets (`--preset` / `VICTORY_PRESET`).
//!
//! Instead of requiring dozens of manual environment variables in external
//! `.cmd` scripts, a [`QualityPreset`] configures internal engine render scale,
//! native 1-pass TAA upscaling, SM 6.5 shader emulation, zero-copy memory heaps,
//! per-descriptor UAV write pruning, and 8 GB VRAM / 16 GB RAM residency caps
//! as a single coherent profile. Any variable already set explicitly by the user
//! in the process environment takes precedence.

/// Built-in low-spec PC presets targeting older GPUs (RX 580, GTX 1060/1660)
/// and budget 16 GB RAM builds (Xeon X99 kits, Ryzen 5 3600 / 5500).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityPreset {
    /// Maximum FPS profile (`640x360` internal -> `1280x720` native 1-pass TAA,
    /// `512px` color / `256px` aux mip caps, aggressive indirect windowing).
    Potato,
    /// Recommended playable low-spec profile (`854x480` internal -> `1280x720`
    /// native 1-pass TAA, `1024px` color / `512px` aux mip caps).
    Low,
    /// Higher clarity profile (`960x540` internal -> `1280x720` native 1-pass TAA,
    /// `1024px` color / `512px` aux mip caps).
    Balanced,
}

impl QualityPreset {
    /// Parses a preset name (`potato`, `low`, `balanced`, and common aliases).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "potato" | "ultralow" | "ultra-low" | "360p" => Some(Self::Potato),
            "low" | "low-spec" | "lowspec" | "480p" => Some(Self::Low),
            "balanced" | "medium" | "540p" => Some(Self::Balanced),
            _ => None,
        }
    }

    /// Canonical CLI name of the preset.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Potato => "potato",
            Self::Low => "low",
            Self::Balanced => "balanced",
        }
    }

    /// Target internal vertical scene resolution (upscaled to `1280x720` by the
    /// title's native 1-pass temporal upscaler).
    pub const fn scene_height(self) -> u32 {
        match self {
            Self::Potato => 360,
            Self::Low => 480,
            Self::Balanced => 540,
        }
    }

    /// Environment defaults `(key, value)` for this preset.
    pub fn defaults(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Potato => POTATO_DEFAULTS,
            Self::Low => LOW_DEFAULTS,
            Self::Balanced => BALANCED_DEFAULTS,
        }
    }

    /// Applies all preset defaults that are not already set in the current
    /// process environment. Returns how many variables were populated.
    ///
    /// # Safety
    /// Must be called on the main thread at process startup before worker
    /// threads are spawned (`std::env::set_var` requirement in Rust 2024).
    pub unsafe fn apply_env_defaults(self) -> usize {
        let mut applied = 0;
        for &(key, val) in self.defaults() {
            if std::env::var_os(key).is_none() {
                // SAFETY: caller guarantees single-threaded startup before workers run.
                unsafe { std::env::set_var(key, val) };
                applied += 1;
            }
        }
        applied
    }
}

const POTATO_DEFAULTS: &[(&str, &str)] = &[
    // Display & native 1-pass TAA upscaler (replaces broken 11-pass FSR)
    ("VICTORY_DISPLAY_MODE", "1280x720"),
    ("VICTORY_COMPOSE_HEIGHT", "720"),
    ("VICTORY_SCENE_HEIGHT", "360"),
    ("VICTORY_UPSCALER", "6"),
    ("VICTORY_SPATIAL_SCENE_PS", "off"),
    ("VICTORY_SPATIAL_SCENE_AUTO", "0"),
    ("VICTORY_SHARPEN", "0.70"),
    // SM 6.5 shader emulation & Xeon / legacy CPU compatibility
    ("VICTORY_MESH_EMUL", "1"),
    ("VICTORY_MESH_PROGRAM_CACHE", "1"),
    ("VICTORY_SM65_IMAGE_ATOMIC64", "1"),
    ("VICTORY_PORTABLE_WAIT", "1"),
    ("VICTORY_PAD_SMALL_DSV", "1"),
    ("KLBF_RAW_VIEW_FIX", "1"),
    ("KLBF_SAMPLER_ORDER", "1"),
    ("KLBF_EYES_FIX", "1"),
    // Aggressive low-VRAM / 16 GB RAM texture & residency caps
    ("VICTORY_TEXTURE_DROP_MIPS", "1"),
    ("VICTORY_BC_MAX_SIDE", "512"),
    ("VICTORY_BC_MAX_SIDE_AUX", "256"),
    ("VICTORY_MIP_PREFIX", "1"),
    ("VICTORY_RESIDENT_MIP", "1"),
    ("VICTORY_SURFACE_TEXTURES", "1"),
    ("VICTORY_PED_TEXTURES", "1"),
    ("VICTORY_WORLD_TEXTURES", "1"),
    ("VICTORY_ALL_SURFACE_TEXTURES", "1"),
    ("VICTORY_BAKE_PRIORITY", "1"),
    ("VICTORY_BLEND_PRIORITY", "1"),
    ("VICTORY_TEXTURE_STAGE_MB", "128"),
    ("VICTORY_TEXTURE_STAGE_MS", "64"),
    ("VICTORY_TEXTURE_CATCHUP", "1"),
    ("VICTORY_BAKE_TEXTURES_MS", "900"),
    ("VICTORY_EARLY_TEXTURES_MS", "16"),
    ("VICTORY_RELEASE_SLOT_REFS", "1"),
    ("KLBF_EMERGENCY_RECLAIM", "1"),
    ("VICTORY_OOM_ABORT", "1"),
    // Recomp copy/readback reduction & command submission throughput
    ("VICTORY_EXACT_UAV_WRITES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_PIPELINE_WORKERS", "4"),
    ("KLBF_PIPELINE_NOBLOCK", "1"),
    ("VICTORY_LIBRARY_STORE_LATER", "1"),
    ("VICTORY_PORT_CONSTANTS", "1"),
    ("VICTORY_PLACEMENT_HEAPS", "1"),
    ("VICTORY_COPY_PLAIN", "1"),
    ("VICTORY_WRITE_PLAIN", "1"),
    ("VICTORY_WIDE_REFRESH", "1"),
    ("VICTORY_REFRESH_COALESCE", "1"),
    ("VICTORY_SHARE_CBV", "1"),
    ("VICTORY_PARTIAL_REFRESH", "1"),
    ("VICTORY_CARD_HASH_GROUP", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_CLAMP_WAITS", "1"),
];

const LOW_DEFAULTS: &[(&str, &str)] = &[
    ("VICTORY_DISPLAY_MODE", "1280x720"),
    ("VICTORY_COMPOSE_HEIGHT", "720"),
    ("VICTORY_SCENE_HEIGHT", "480"),
    ("VICTORY_UPSCALER", "6"),
    ("VICTORY_SPATIAL_SCENE_PS", "off"),
    ("VICTORY_SPATIAL_SCENE_AUTO", "0"),
    ("VICTORY_SHARPEN", "0.65"),
    ("VICTORY_MESH_EMUL", "1"),
    ("VICTORY_MESH_PROGRAM_CACHE", "1"),
    ("VICTORY_SM65_IMAGE_ATOMIC64", "1"),
    ("VICTORY_PORTABLE_WAIT", "1"),
    ("VICTORY_PAD_SMALL_DSV", "1"),
    ("KLBF_RAW_VIEW_FIX", "1"),
    ("KLBF_SAMPLER_ORDER", "1"),
    ("KLBF_EYES_FIX", "1"),
    ("VICTORY_TEXTURE_DROP_MIPS", "1"),
    ("VICTORY_BC_MAX_SIDE", "1024"),
    ("VICTORY_BC_MAX_SIDE_AUX", "512"),
    ("VICTORY_MIP_PREFIX", "1"),
    ("VICTORY_RESIDENT_MIP", "1"),
    ("VICTORY_SURFACE_TEXTURES", "1"),
    ("VICTORY_PED_TEXTURES", "1"),
    ("VICTORY_WORLD_TEXTURES", "1"),
    ("VICTORY_ALL_SURFACE_TEXTURES", "1"),
    ("VICTORY_BAKE_PRIORITY", "1"),
    ("VICTORY_BLEND_PRIORITY", "1"),
    ("VICTORY_TEXTURE_STAGE_MB", "160"),
    ("VICTORY_TEXTURE_STAGE_MS", "90"),
    ("VICTORY_TEXTURE_CATCHUP", "1"),
    ("VICTORY_BAKE_TEXTURES_MS", "1200"),
    ("VICTORY_EARLY_TEXTURES_MS", "20"),
    ("VICTORY_RELEASE_SLOT_REFS", "1"),
    ("KLBF_EMERGENCY_RECLAIM", "1"),
    ("VICTORY_OOM_ABORT", "1"),
    ("VICTORY_EXACT_UAV_WRITES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_PIPELINE_WORKERS", "4"),
    ("KLBF_PIPELINE_NOBLOCK", "1"),
    ("VICTORY_LIBRARY_STORE_LATER", "1"),
    ("VICTORY_PORT_CONSTANTS", "1"),
    ("VICTORY_PLACEMENT_HEAPS", "1"),
    ("VICTORY_COPY_PLAIN", "1"),
    ("VICTORY_WRITE_PLAIN", "1"),
    ("VICTORY_WIDE_REFRESH", "1"),
    ("VICTORY_REFRESH_COALESCE", "1"),
    ("VICTORY_SHARE_CBV", "1"),
    ("VICTORY_PARTIAL_REFRESH", "1"),
    ("VICTORY_CARD_HASH_GROUP", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_CLAMP_WAITS", "1"),
];

const BALANCED_DEFAULTS: &[(&str, &str)] = &[
    ("VICTORY_DISPLAY_MODE", "1280x720"),
    ("VICTORY_COMPOSE_HEIGHT", "720"),
    ("VICTORY_SCENE_HEIGHT", "540"),
    ("VICTORY_UPSCALER", "6"),
    ("VICTORY_SPATIAL_SCENE_PS", "off"),
    ("VICTORY_SPATIAL_SCENE_AUTO", "0"),
    ("VICTORY_SHARPEN", "0.60"),
    ("VICTORY_MESH_EMUL", "1"),
    ("VICTORY_MESH_PROGRAM_CACHE", "1"),
    ("VICTORY_SM65_IMAGE_ATOMIC64", "1"),
    ("VICTORY_PORTABLE_WAIT", "1"),
    ("VICTORY_PAD_SMALL_DSV", "1"),
    ("KLBF_RAW_VIEW_FIX", "1"),
    ("KLBF_SAMPLER_ORDER", "1"),
    ("KLBF_EYES_FIX", "1"),
    ("VICTORY_TEXTURE_DROP_MIPS", "1"),
    ("VICTORY_BC_MAX_SIDE", "1024"),
    ("VICTORY_BC_MAX_SIDE_AUX", "512"),
    ("VICTORY_MIP_PREFIX", "1"),
    ("VICTORY_RESIDENT_MIP", "1"),
    ("VICTORY_SURFACE_TEXTURES", "1"),
    ("VICTORY_PED_TEXTURES", "1"),
    ("VICTORY_WORLD_TEXTURES", "1"),
    ("VICTORY_ALL_SURFACE_TEXTURES", "1"),
    ("VICTORY_BAKE_PRIORITY", "1"),
    ("VICTORY_BLEND_PRIORITY", "1"),
    ("VICTORY_TEXTURE_STAGE_MB", "160"),
    ("VICTORY_TEXTURE_STAGE_MS", "90"),
    ("VICTORY_TEXTURE_CATCHUP", "1"),
    ("VICTORY_BAKE_TEXTURES_MS", "1200"),
    ("VICTORY_EARLY_TEXTURES_MS", "20"),
    ("VICTORY_RELEASE_SLOT_REFS", "1"),
    ("KLBF_EMERGENCY_RECLAIM", "1"),
    ("VICTORY_OOM_ABORT", "1"),
    ("VICTORY_EXACT_UAV_WRITES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_PIPELINE_WORKERS", "4"),
    ("KLBF_PIPELINE_NOBLOCK", "1"),
    ("VICTORY_LIBRARY_STORE_LATER", "1"),
    ("VICTORY_PORT_CONSTANTS", "1"),
    ("VICTORY_PLACEMENT_HEAPS", "1"),
    ("VICTORY_COPY_PLAIN", "1"),
    ("VICTORY_WRITE_PLAIN", "1"),
    ("VICTORY_WIDE_REFRESH", "1"),
    ("VICTORY_REFRESH_COALESCE", "1"),
    ("VICTORY_SHARE_CBV", "1"),
    ("VICTORY_PARTIAL_REFRESH", "1"),
    ("VICTORY_CARD_HASH_GROUP", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_CARD_BUFFERS_MIN_KB", "64"),
    ("VICTORY_CLAMP_WAITS", "1"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aliases_and_heights() {
        assert_eq!(QualityPreset::parse("potato"), Some(QualityPreset::Potato));
        assert_eq!(QualityPreset::parse("360p"), Some(QualityPreset::Potato));
        assert_eq!(QualityPreset::parse("low"), Some(QualityPreset::Low));
        assert_eq!(QualityPreset::parse("480p"), Some(QualityPreset::Low));
        assert_eq!(QualityPreset::parse("balanced"), Some(QualityPreset::Balanced));
        assert_eq!(QualityPreset::parse("540p"), Some(QualityPreset::Balanced));
        assert_eq!(QualityPreset::parse("unknown"), None);
    }

    #[test]
    fn preset_scene_heights_match_defaults() {
        for preset in [QualityPreset::Potato, QualityPreset::Low, QualityPreset::Balanced] {
            let expected = preset.scene_height().to_string();
            let actual = preset
                .defaults()
                .iter()
                .find(|&&(k, _)| k == "VICTORY_SCENE_HEIGHT")
                .map(|&(_, v)| v);
            assert_eq!(actual, Some(expected.as_str()));
        }
    }
}

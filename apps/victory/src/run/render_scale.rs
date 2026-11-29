//! Internal scene resolution scaling on the 1080p Series S profile (`VICTORY_SCENE_HEIGHT`).
//! Patches the title's upscaler picker to kind 6 (native 1-pass TAA) and sets `[rcx + 0x90]`
//! to `height / 1080.0` for low-spec internal heights (`360`..=`1080`).
use anyhow::{Context, Result, ensure};
use victory_game::SERIES_BUILD;
use victory_loader::PreparedImage;

fn parse_height(raw: &str) -> Result<(u32, f32)> {
    let height: u32 = raw
        .trim()
        .parse()
        .context("VICTORY_SCENE_HEIGHT must be an integer height in pixels")?;
    ensure!(
        matches!(height, 360 | 405 | 432 | 480 | 540 | 648 | 720 | 900 | 1080),
        "VICTORY_SCENE_HEIGHT expects 360, 405, 432, 480, 540, 648, 720, 900, or 1080 on a 1080p Series S profile"
    );
    Ok((height, height as f32 / 1080.0_f32))
}

pub(super) fn configure(image: &mut PreparedImage, console: crate::Console) -> Result<Option<u32>> {
    let Some(spec) = std::env::var_os("VICTORY_SCENE_HEIGHT") else {
        return Ok(None);
    };
    let Some(raw) = spec.to_str() else {
        anyhow::bail!("VICTORY_SCENE_HEIGHT is not valid UTF-8");
    };
    if matches!(raw.trim().to_ascii_lowercase().as_str(), "" | "0" | "off") {
        return Ok(None);
    }
    ensure!(
        matches!(console, crate::Console::SeriesS),
        "VICTORY_SCENE_HEIGHT requires --console series-s"
    );
    let (height, scale) = parse_height(raw)?;
    ensure!(
        image.original_hash.to_hex().as_str() == SERIES_BUILD.blake3,
        "unrecognized build for VICTORY_SCENE_HEIGHT"
    );
    let offset = |rva| {
        image
            .info
            .rva_to_file_offset(rva)
            .map(|n| n as usize)
            .context("render setting outside image")
    };
    let picker = offset(SERIES_BUILD.offsets.upscaler_picker_rva)?;
    let setting = offset(SERIES_BUILD.offsets.series_s_render_scale_rva)?;
    ensure!(
        image.bytes.get(picker..picker + 6) == Some(&[0x48, 0x83, 0xec, 0x28, 0x80, 0x3d])
            && image.bytes.get(setting..setting + 10)
                == Some(&[0xc7, 0x81, 0x90, 0, 0, 0, 0xab, 0xaa, 0x2a, 0x3f]),
        "native upscaler and scale signatures must both match"
    );
    // Select the title's spatial/temporal upscaler (kind 6) and apply the scale factor.
    image.bytes[picker..picker + 6].copy_from_slice(&[0xb8, 6, 0, 0, 0, 0xc3]);
    image.bytes[setting + 6..setting + 10].copy_from_slice(&scale.to_le_bytes());
    println!("scene scale    {scale:.4} (target {height}p with 1080p primary)");
    Ok(Some(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_exact_series_s_scales() {
        assert_eq!(parse_height("360").unwrap(), (360, 1.0_f32 / 3.0));
        assert_eq!(parse_height("480").unwrap(), (480, 480.0_f32 / 1080.0));
        assert_eq!(parse_height("540").unwrap(), (540, 0.5_f32));
        assert_eq!(parse_height("720").unwrap(), (720, 2.0_f32 / 3.0));
        assert!(parse_height("500").is_err());
    }
}

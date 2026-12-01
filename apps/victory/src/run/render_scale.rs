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

pub(super) fn file_offset(image: &PreparedImage, rva: u32) -> Result<usize> {
    image
        .info
        .rva_to_file_offset(rva)
        .map(|n| n as usize)
        .context("render setting outside image")
}

/// Read a quarter-scale constant at the native LOD setter. The existing
/// scalar store and every register except its original destination are preserved.
pub(super) fn world_lod(image: &mut PreparedImage) -> Result<()> {
    let offsets = SERIES_BUILD.offsets;
    let load = file_offset(image, offsets.world_lod_load_rva)?;
    let constant = file_offset(image, offsets.quarter_scalar_rva)?;
    let displacement =
        i64::from(offsets.quarter_scalar_rva) - (i64::from(offsets.world_lod_load_rva) + 8);
    select_quarter_lod(
        &mut image.bytes,
        load,
        constant,
        i32::try_from(displacement)?,
    )?;
    println!("world LOD      0.25 (native world detail scale)");
    Ok(())
}

fn select_quarter_lod(bytes: &mut [u8], load: usize, constant: usize, disp: i32) -> Result<()> {
    ensure!(
        bytes.get(constant..).and_then(|r| r.get(..4)) == Some(&0.25_f32.to_le_bytes()),
        "unexpected world LOD scalar"
    );
    let site = bytes
        .get_mut(load..)
        .and_then(|r| r.get_mut(..8))
        .context("world LOD load outside image")?;
    ensure!(
        site == [0xc5, 0xfa, 0x10, 0x86, 0xd4, 0, 0, 0],
        "unexpected world LOD load"
    );
    site[3] = 0x05; // Same vmovss destination, address the read-only scalar relative to RIP.
    site[4..8].copy_from_slice(&disp.to_le_bytes());
    Ok(())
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
    let picker = file_offset(image, SERIES_BUILD.offsets.upscaler_picker_rva)?;
    let setting = file_offset(image, SERIES_BUILD.offsets.series_s_render_scale_rva)?;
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
    fn world_lod_read_keeps_the_native_store_and_validates_the_scalar() {
        let mut fixture = [0xcc; 32];
        fixture[..4].copy_from_slice(&0.25_f32.to_le_bytes());
        fixture[12..20].copy_from_slice(&[0xc5, 0xfa, 0x10, 0x86, 0xd4, 0, 0, 0]);
        let original = fixture;
        for (load, constant) in [(12, 4), (13, 0), (usize::MAX, 0)] {
            assert!(select_quarter_lod(&mut fixture, load, constant, -20).is_err());
            assert_eq!(fixture, original);
        }
        select_quarter_lod(&mut fixture, 12, 0, -20).unwrap();
        assert_eq!(fixture[15], 5);
        assert_eq!(
            20 + i32::from_le_bytes(fixture[16..20].try_into().unwrap()),
            0
        );
        assert_eq!(&fixture[20..], &original[20..]);
    }

    #[test]
    fn computes_exact_series_s_scales() {
        assert_eq!(parse_height("360").unwrap(), (360, 1.0_f32 / 3.0));
        assert_eq!(parse_height("480").unwrap(), (480, 480.0_f32 / 1080.0));
        assert_eq!(parse_height("540").unwrap(), (540, 0.5_f32));
        assert_eq!(parse_height("720").unwrap(), (720, 2.0_f32 / 3.0));
        assert!(parse_height("500").is_err());
    }
}

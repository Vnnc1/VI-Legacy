//! Independent quality experiments on a private copy of the known Series S image.
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use victory_game::SERIES_BUILD;
use victory_loader::PreparedImage;

fn requested(key: &str, options: &[&str]) -> Result<bool> {
    let Some(option) = std::env::var_os(key) else {
        return Ok(false);
    };
    match option.to_str().map(str::trim) {
        Some("" | "native" | "off" | "0") => Ok(false),
        Some(value) if options.contains(&value) => Ok(true),
        _ => anyhow::bail!("{key} expects native or {}", options.join(" / ")),
    }
}

pub(super) fn configure(
    image: &mut PreparedImage,
    console: crate::Console,
    mut cache: PathBuf,
) -> Result<PathBuf> {
    let vol = requested("VICTORY_VOLUMETRICS", &["low"])?;
    let lod = requested("VICTORY_LOD_SCALE", &["0.25", "low"])?;
    let shadows = requested("VICTORY_SHADOW_RES", &["1024"])?;
    if !vol && !lod && !shadows {
        return Ok(cache);
    }
    ensure!(
        matches!(console, crate::Console::SeriesS)
            && image.original_hash.to_hex().as_str() == SERIES_BUILD.blake3,
        "native graphics overrides require the supported Series S title profile"
    );
    let offsets = SERIES_BUILD.offsets;
    if vol {
        let [raymarch, lighting] = offsets
            .volumetric_quality_rvas
            .map(|rva| super::render_scale::file_offset(image, rva));
        select_low(&mut image.bytes, [raymarch?, lighting?])?;
        cache.push("volumetrics-low-v1");
        println!("volumetrics    low (native raymarch and lighting)");
    }
    if lod {
        super::render_scale::world_lod(image)?;
        cache.push("world-lod-quarter-v1");
    }
    if shadows {
        let load = super::render_scale::file_offset(image, offsets.shadow_table_ref_rva)?;
        let table = super::render_scale::file_offset(image, offsets.shadow_table_rva)?;
        let disp =
            i64::from(offsets.shadow_table_rva) - (i64::from(offsets.shadow_table_ref_rva) + 7);
        cap_shadows(&mut image.bytes, load, table, i32::try_from(disp)?)?;
        cache.push("shadow-cap-1024-v1");
        println!("shadow maps    native resolution tiers capped at 1024 pixels");
    }
    Ok(cache)
}

fn cap_shadows(bytes: &mut [u8], load: usize, table: usize, disp: i32) -> Result<()> {
    let reference = bytes
        .get(load..)
        .and_then(|r| r.get(..7))
        .context("missing shadow tier reference")?;
    ensure!(
        reference[..3] == [0x4c, 0x8d, 0x15] && reference[3..] == disp.to_le_bytes(),
        "unexpected shadow tier reference"
    );
    let tiers = bytes
        .get_mut(table..)
        .and_then(|r| r.get_mut(..16))
        .context("missing shadow map tiers")?;
    let resolution = |field: &[u8]| u32::from_le_bytes(field.try_into().expect("one 32-bit tier"));
    ensure!(
        tiers
            .chunks_exact(4)
            .map(resolution)
            .all(|n| (64..=8192).contains(&n) && n % 64 == 0),
        "unexpected native shadow resolution"
    );
    for field in tiers.chunks_exact_mut(4) {
        field.copy_from_slice(&resolution(field).min(1024).to_le_bytes());
    }
    Ok(())
}

fn select_low(bytes: &mut [u8], offsets: [usize; 2]) -> Result<()> {
    // Each six-byte load passes an enum to the engine. Keep both setter calls intact.
    for (offset, field) in offsets.into_iter().zip([0x94, 0x90]) {
        ensure!(
            bytes.get(offset..).and_then(|rest| rest.get(..6))
                == Some(&[0x8b, 0x8e, field, 1, 0, 0]),
            "unexpected native volumetric quality read"
        );
    }
    for offset in offsets {
        bytes[offset..offset + 6].copy_from_slice(&[0xb9, 0, 0, 0, 0, 0x90]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_cap_checks_the_entire_table_and_preserves_smaller_tiers() {
        let mut bytes = [0xa5; 40];
        bytes[..7].copy_from_slice(&[0x4c, 0x8d, 0x15, 9, 0, 0, 0]);
        for (field, value) in bytes[16..32]
            .chunks_exact_mut(4)
            .zip([256u32, 2048, 3072, 7])
        {
            field.copy_from_slice(&value.to_le_bytes());
        }
        let original = bytes;
        assert!(cap_shadows(&mut bytes, 0, 16, 9).is_err());
        assert_eq!(bytes, original);
        bytes[28..32].copy_from_slice(&512_u32.to_le_bytes());
        assert!(cap_shadows(&mut bytes, 0, 16, 8).is_err());
        cap_shadows(&mut bytes, 0, 16, 9).unwrap();
        assert_eq!(&bytes[16..20], &256_u32.to_le_bytes());
        assert_eq!(&bytes[20..24], &1024_u32.to_le_bytes());
        assert_eq!(&bytes[24..28], &1024_u32.to_le_bytes());
        assert_eq!(&bytes[28..32], &512_u32.to_le_bytes());
        assert_eq!(&bytes[32..], &original[32..]);
    }

    #[test]
    fn both_settings_are_checked_before_either_one_changes() {
        let original = [
            0x8b, 0x8e, 0x94, 1, 0, 0, 0xcc, 0x8b, 0x8e, 0x90, 1, 0, 0, 0xcc,
        ];
        let mut bytes = original;
        for bad_offset in [0, 8, usize::MAX] {
            assert!(select_low(&mut bytes, [0, bad_offset]).is_err());
            assert_eq!(bytes, original);
        }
        select_low(&mut bytes, [0, 7]).unwrap();
        assert_eq!(&bytes[..6], &[0xb9, 0, 0, 0, 0, 0x90]);
        assert_eq!(&bytes[7..13], &bytes[..6]);
        assert_eq!((bytes[6], bytes[13]), (0xcc, 0xcc));
    }
}

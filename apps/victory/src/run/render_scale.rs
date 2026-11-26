//! Opt-in comparison of two internal resolutions on the 1080p Series S profile.
//! The title's native upscaler and its scale setting were identified by the 7900 XTX fork.
use anyhow::{Context, Result, ensure};
use victory_loader::PreparedImage;

const BUILD: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";

pub(super) fn configure(image: &mut PreparedImage, console: crate::Console) -> Result<Option<u32>> {
    let Some(spec) = std::env::var_os("VICTORY_SCENE_HEIGHT") else {
        return Ok(None);
    };
    ensure!(
        matches!(console, crate::Console::SeriesS),
        "VICTORY_SCENE_HEIGHT requires --console series-s"
    );
    let (height, scale) = match spec.to_str() {
        Some("540") => (540, 0.5_f32),
        Some("720") => (720, 2.0_f32 / 3.0),
        _ => anyhow::bail!("VICTORY_SCENE_HEIGHT expects 540 or 720 on a 1080p Series S profile"),
    };
    ensure!(
        image.original_hash.to_hex().as_str() == BUILD,
        "unrecognized build for VICTORY_SCENE_HEIGHT"
    );
    let offset = |rva| {
        image
            .info
            .rva_to_file_offset(rva)
            .map(|n| n as usize)
            .context("render setting outside image")
    };
    let picker = offset(0x7e93f0)?;
    let setting = offset(0x28f1e78)?;
    ensure!(
        image.bytes.get(picker..picker + 6) == Some(&[0x48, 0x83, 0xec, 0x28, 0x80, 0x3d])
            && image.bytes.get(setting..setting + 10)
                == Some(&[0xc7, 0x81, 0x90, 0, 0, 0, 0xab, 0xaa, 0x2a, 0x3f]),
        "native upscaler and scale signatures must both match"
    );
    // Select the title's spatial upscaler (kind 6) in both arms. Only its scale differs.
    image.bytes[picker..picker + 6].copy_from_slice(&[0xb8, 6, 0, 0, 0, 0xc3]);
    image.bytes[setting + 6..setting + 10].copy_from_slice(&scale.to_le_bytes());
    println!("scene scale    {scale:.4} (target {height}p with 1080p primary)");
    Ok(Some(height))
}

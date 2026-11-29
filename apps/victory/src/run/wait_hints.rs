//! Translate the AMD hints in the title's polled wait loop before workers start.
use anyhow::{Context, Result, ensure};
use victory_loader::PreparedImage;

pub(super) fn configure(image: &mut PreparedImage) -> Result<bool> {
    if std::env::var_os("VICTORY_PORTABLE_WAIT").is_none_or(|v| v != "1") {
        return Ok(false);
    }
    ensure!(
        image.original_hash.to_hex().as_str() == victory_game::SERIES_BUILD.blake3,
        "portable wait hints require a recognized title image"
    );
    let offset = |rva| {
        image
            .info
            .rva_to_file_offset(rva)
            .map(|o| o as usize)
            .context("wait hint outside title image")
    };
    let (monitor, wait) = (
        offset(victory_game::SERIES_BUILD.offsets.wait_monitor_rva)?,
        offset(victory_game::SERIES_BUILD.offsets.wait_mwait_rva)?,
    );
    translate(&mut image.bytes, monitor, wait)?;
    Ok(true)
}

fn translate(bytes: &mut [u8], monitor: usize, wait: usize) -> Result<()> {
    // Both branches reload the watched word immediately after the hint.
    // The ordinary polling and timeout paths continue to run on the Xeon.
    for (offset, op) in [(monitor, 0xfa), (wait, 0xfb)] {
        ensure!(
            bytes
                .get(offset..)
                .is_some_and(|b| b.starts_with(&[0x0f, 0x01, op, 0x48, 0x8b, 0x17])),
            "could not verify AMD polling sequence"
        );
    }
    bytes[monitor..monitor + 3].copy_from_slice(&[0x0f, 0x1f, 0x00]); // nop (3 bytes)
    bytes[wait..wait + 3].copy_from_slice(&[0xf3, 0x90, 0x90]); // pause; nop
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_both_hints_before_preserving_the_poll_loads() {
        let mut code = [15, 1, 250, 72, 139, 23, 15, 1, 251, 72, 139, 23];
        let original = code;
        assert!(translate(&mut code, 0, 7).is_err());
        assert_eq!(code, original);
        translate(&mut code, 0, 6).unwrap();
        assert_eq!(&code[..3], &[15, 31, 0]);
        assert_eq!(&code[6..9], &[243, 144, 144]);
        assert_eq!(&code[3..6], &original[3..6]);
        assert_eq!(&code[9..], &original[9..]);
    }
}

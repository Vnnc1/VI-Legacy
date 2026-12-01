use anyhow::{Result, ensure};
use victory_game::QualityPreset;

use crate::Console;

pub(crate) fn parse(raw: &str) -> std::result::Result<QualityPreset, String> {
    QualityPreset::parse(raw).ok_or_else(|| {
        format!("unknown preset `{raw}` (expected `potato`, `low`, or `balanced`)")
    })
}

pub(crate) fn apply(preset: QualityPreset, console: Console) -> Result<()> {
    ensure!(
        matches!(console, Console::SeriesS),
        "--preset {} requires --console series-s",
        preset.name()
    );
    #[cfg(windows)]
    {
        // SAFETY: Windows run dispatch, before the title and its workers start.
        let count = unsafe { preset.apply_env_defaults() };
        println!("preset         {} ({count} defaults applied)", preset.name());
    }
    Ok(())
}

pub(crate) fn compact_textures() {
    let cap = std::env::var("VICTORY_BC_MAX_SIDE").ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|n| (128..=512).contains(n))
        .unwrap_or(512);
    // SAFETY: same single-threaded run dispatch as the preset defaults.
    unsafe {
        std::env::set_var("VICTORY_BC_MAX_SIDE", cap.to_string());
        if std::env::var_os("VICTORY_MIP_PREFIX").is_none() {
            std::env::set_var("VICTORY_MIP_PREFIX", "1");
        }
    }
    println!("textures       compact (eligible BC mip chains, target {cap} px)");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cli, Command};
    use clap::Parser;

    #[test]
    fn preset_selects_series_s_and_plain_run_keeps_series_x() {
        let parse_cli = |args: &[&str]| Cli::try_parse_from(args).unwrap().command;
        assert!(matches!(
            parse_cli(&["victory", "run", "sample.exe", "--preset", "low", "--compact-textures", "--preload-assets"]),
            Command::Run { preset: Some(QualityPreset::Low), compact_textures: true, preload_assets: true, .. }
        ));
        assert!(matches!(
            parse_cli(&["victory", "run", "sample.exe"]),
            Command::Run {
                console: Console::SeriesX,
                preset: None,
                ..
            }
        ));
        for (arg, expected) in [
            ("potato", QualityPreset::Potato),
            ("low", QualityPreset::Low),
            ("balanced", QualityPreset::Balanced),
        ] {
            assert!(matches!(
                parse_cli(&["victory", "run", "sample.exe", "--preset", arg]),
                Command::Run {
                    console: Console::SeriesS,
                    preset: Some(p),
                    ..
                } if p == expected
            ));
        }
        let Command::Run {
            console,
            preset: Some(preset),
            ..
        } = parse_cli(&[
            "victory",
            "run",
            "sample.exe",
            "--console",
            "series-x",
            "--preset",
            "low",
        ])
        else {
            panic!("expected preset on run");
        };
        assert!(apply(preset, console).is_err());
    }
}

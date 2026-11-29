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
    // SAFETY: called on the main thread during CLI startup before worker threads run.
    let count = unsafe { preset.apply_env_defaults() };
    println!(
        "preset         {} ({}p internal -> 720p native TAA, {} defaults applied)",
        preset.name(),
        preset.scene_height(),
        count
    );
    Ok(())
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

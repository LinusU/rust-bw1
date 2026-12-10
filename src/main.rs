mod campaign;
mod data_audit;
mod game;
mod game_font;
mod land_animals;
mod land_environment;
mod land_physics;
mod land_props;
mod land_spells;
mod land_view;
mod land_villages;
mod legacy;
mod legacy_inventory;
mod lhvm;
mod spell_effects;
mod terrain;

use std::{
    env,
    ffi::OsString,
    path::Path,
    process::{ExitCode, Termination},
};

use bevy::prelude::*;
use land_view::{CampaignLand, CaptureOptions};

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [] => run(false),
        [flag] if flag == "--smoke-test" => run(true),
        [flag] if flag == "--help" || flag == "-h" => {
            print_usage();
            ExitCode::SUCCESS
        }
        [flag, path] if flag == "--inspect-install" => match legacy::inspect(Path::new(path)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{}: {error}", Path::new(path).display());
                ExitCode::FAILURE
            }
        },
        [flag, path, options @ ..]
            if flag == "--audit-install" && (options.is_empty() || options == ["--json"]) =>
        {
            match data_audit::run(Path::new(path), !options.is_empty()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{}: {error}", Path::new(path).display());
                    ExitCode::FAILURE
                }
            }
        }
        [flag, path, rest @ ..] if flag == "--campaign-headless" && rest.len() <= 2 => {
            let Some((seconds, land)) = campaign_options(rest, 600.0) else {
                print_usage();
                return ExitCode::FAILURE;
            };
            match campaign::runner::run_headless(Path::new(path), seconds, land) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Campaign: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        [flag, path, seconds, output, rest @ ..]
            if flag == "--capture-campaign" && rest.len() <= 1 =>
        {
            let options: Vec<OsString> = std::iter::once(seconds.clone())
                .chain(rest.iter().cloned())
                .collect();
            let Some((seconds, land)) = campaign_options(&options, 0.0) else {
                print_usage();
                return ExitCode::FAILURE;
            };
            let request = campaign::view::CaptureRequest {
                seconds,
                output: output.into(),
            };
            play_campaign(Path::new(path), land, Some(request))
        }
        [flag, path, rest @ ..] if flag == "--play-campaign" && rest.len() <= 1 => {
            match rest.first().map(|land| land_number(land)) {
                Some(None) => {
                    print_usage();
                    ExitCode::FAILURE
                }
                land => play_campaign(Path::new(path), land.flatten().unwrap_or(1), None),
            }
        }
        [flag, path, rest @ ..] if flag == "--load-campaign" && rest.len() <= 1 => {
            let save = match rest.first() {
                Some(save) => Some(save.into()),
                None => campaign::save::quicksave_path(),
            };
            let Some(save) = save else {
                eprintln!("Campaign: name the saved game; HOME is not set");
                return ExitCode::FAILURE;
            };
            start_campaign(Path::new(path), campaign::view::Start::Saved(save), None)
        }
        [flag, path] if flag == "--view-land1" => {
            view_land(Path::new(path), CampaignLand::FIRST, None)
        }
        [flag, path, land] if flag == "--view-land" => {
            with_land(land, |land| view_land(Path::new(path), land, None))
        }
        [flag, path, sidecar, output, settings @ ..]
            if flag == "--capture-land1" && settings.len() <= 3 =>
        {
            capture_land(
                Path::new(path),
                CampaignLand::FIRST,
                sidecar,
                output,
                settings,
            )
        }
        [flag, path, land, sidecar, output, settings @ ..]
            if flag == "--capture-land" && settings.len() <= 3 =>
        {
            with_land(land, |land| {
                capture_land(Path::new(path), land, sidecar, output, settings)
            })
        }
        _ => {
            print_usage();
            ExitCode::FAILURE
        }
    }
}

/// Parses `[seconds] [land]` for the campaign commands.
fn campaign_options(options: &[OsString], seconds: f64) -> Option<(f64, u32)> {
    let seconds = match options.first() {
        Some(value) => value.to_str()?.parse().ok()?,
        None => seconds,
    };
    let land = match options.get(1) {
        Some(value) => land_number(value)?,
        None => 1,
    };
    Some((seconds, land))
}

/// Accepts `2` or `Land2` for the second land.
fn land_number(value: &OsString) -> Option<u32> {
    let text = value.to_str()?.to_ascii_lowercase();
    let number: u32 = text.trim_start_matches("land").parse().ok()?;
    (1..=5).contains(&number).then_some(number)
}

fn play_campaign(
    path: &Path,
    land: u32,
    capture: Option<campaign::view::CaptureRequest>,
) -> ExitCode {
    start_campaign(path, campaign::view::Start::Land(land), capture)
}

fn start_campaign(
    path: &Path,
    start: campaign::view::Start,
    capture: Option<campaign::view::CaptureRequest>,
) -> ExitCode {
    match campaign::view::run(path, start, capture) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Campaign: {error}");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    eprintln!("Usage: rust-bw1 [--smoke-test | --inspect-install <installation>]");
    eprintln!("       rust-bw1 --audit-install <installation> [--json]");
    eprintln!("       rust-bw1 --play-campaign <installation> [land]");
    eprintln!("       rust-bw1 --load-campaign <installation> [save]");
    eprintln!("       rust-bw1 --campaign-headless <installation> [seconds] [land]");
    eprintln!("       rust-bw1 --capture-campaign <installation> <seconds> <output.png> [land]");
    eprintln!("       rust-bw1 --view-land <installation> <Land1|Land2|Land3|Land4|Land5|LandT>");
    eprintln!(
        "       rust-bw1 --capture-land <installation> <land> <drydock-sidecar.json> <output.png> [hour] [scene-seconds] [idle|walk]"
    );
}

fn with_land(name: &OsString, action: impl FnOnce(CampaignLand) -> ExitCode) -> ExitCode {
    if let Some(land) = CampaignLand::parse(name) {
        action(land)
    } else {
        eprintln!("Choose a campaign land from Land1 through Land5, or LandT.");
        ExitCode::FAILURE
    }
}

fn capture_land(
    installation: &Path,
    land: CampaignLand,
    sidecar: &OsString,
    output: &OsString,
    settings: &[OsString],
) -> ExitCode {
    match CaptureOptions::parse(Path::new(sidecar), Path::new(output), settings) {
        Ok(capture) => view_land(installation, land, Some(capture)),
        Err(error) => {
            eprintln!("Land viewer: {error}");
            ExitCode::FAILURE
        }
    }
}

fn view_land(
    installation: &Path,
    land: CampaignLand,
    capture: Option<CaptureOptions<'_>>,
) -> ExitCode {
    match land_view::run(installation, land, capture) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Land viewer: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(smoke_test: bool) -> ExitCode {
    let mut app = App::new();
    app.add_plugins(DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "Black and White".into(),
            resolution: (1280, 800).into(),
            ..default()
        }),
        ..default()
    }))
    .add_plugins(game::GamePlugin);
    if smoke_test {
        app.add_systems(Update, exit_after_frames);
    }
    app.run().report()
}

fn exit_after_frames(mut frames: Local<u32>, mut exit: MessageWriter<AppExit>) {
    *frames += 1;
    if *frames == 120 {
        exit.write(AppExit::Success);
    }
}

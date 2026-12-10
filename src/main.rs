mod campaign;
mod data_audit;
mod game;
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
        [flag, path, rest @ ..] if flag == "--campaign-headless" && rest.len() <= 1 => {
            let seconds = rest
                .first()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse().ok())
                .unwrap_or(600.0);
            match campaign::runner::run_headless(Path::new(path), seconds) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Campaign: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        [flag, path, seconds, output] if flag == "--capture-campaign" => {
            let Some(seconds) = seconds.to_str().and_then(|s| s.parse().ok()) else {
                print_usage();
                return ExitCode::FAILURE;
            };
            let request = campaign::view::CaptureRequest {
                seconds,
                output: output.into(),
            };
            match campaign::view::run(Path::new(path), Some(request)) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("Campaign: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        [flag, path] if flag == "--play-campaign" => {
            match campaign::view::run(Path::new(path), None) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("Campaign: {error}");
                    ExitCode::FAILURE
                }
            }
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

fn print_usage() {
    eprintln!("Usage: rust-bw1 [--smoke-test | --inspect-install <installation>]");
    eprintln!("       rust-bw1 --audit-install <installation> [--json]");
    eprintln!("       rust-bw1 --play-campaign <installation>");
    eprintln!("       rust-bw1 --campaign-headless <installation> [seconds]");
    eprintln!("       rust-bw1 --capture-campaign <installation> <seconds> <output.png>");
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

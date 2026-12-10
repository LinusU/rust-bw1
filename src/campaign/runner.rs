//! Drives the challenge scripts: loads lands, ticks the VM at the game's
//! script rate and applies land changes requested by `LOAD_MAP`.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{host::CampaignHost, map, text::TextTable, world::World};
use crate::{
    legacy::Landscape,
    lhvm::{Chl, Vm},
};

/// Scripts run ten times per game second, as in the original.
pub const TICK: f64 = 0.1;

pub struct Campaign {
    pub install: PathBuf,
    pub vm: Vm,
    pub host: CampaignHost,
    pub(super) accumulator: f64,
    pub land_changes: Vec<String>,
}

/// Resolves a land script path from `LOAD_MAP` or a land name, such as
/// `scripts/land2.txt` or `Land2`, against the installation.
pub fn land_script(install: &Path, request: &str) -> Option<PathBuf> {
    let file = request.rsplit(['\\', '/']).next().unwrap_or(request).trim();
    let file = if file.to_ascii_lowercase().ends_with(".txt") {
        file.to_owned()
    } else {
        format!("{file}.txt")
    };
    let scripts = install.join("Scripts");
    std::fs::read_dir(&scripts)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(&file))
        })
}

/// The landscape a land script loads with `LOAD_LANDSCAPE`.
fn landscape_path(install: &Path, commands: &[map::Command]) -> Option<PathBuf> {
    let request = commands
        .iter()
        .find(|command| command.name == "LOAD_LANDSCAPE")?
        .args
        .first()?;
    let file = request.rsplit(['\\', '/']).next()?;
    let directory = install.join("Data/Landscape");
    std::fs::read_dir(&directory)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case(file))
        })
}

pub struct LoadedLand {
    pub name: String,
    pub script: PathBuf,
    pub landscape: Arc<Landscape>,
    pub commands: Vec<map::Command>,
}

pub fn read_land(install: &Path, request: &str) -> io::Result<LoadedLand> {
    let script = land_script(install, request).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("no land script for {request}"),
        )
    })?;
    let source = std::fs::read(&script)?;
    let commands = map::parse_commands(&String::from_utf8_lossy(&source));
    let landscape_path = landscape_path(install, &commands).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} loads no landscape", script.display()),
        )
    })?;
    let landscape = Arc::new(Landscape::read(&landscape_path)?);
    let name = script
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("Land")
        .to_owned();
    Ok(LoadedLand {
        name,
        script,
        landscape,
        commands,
    })
}

/// Loads the land `request` names into `world`, replacing the land it
/// holds, and returns the land's name.
pub fn enter_land(install: &Path, world: &mut World, request: &str) -> io::Result<String> {
    let land = read_land(install, request)?;
    let spawns = map::spawns(&land.commands, &land.landscape);
    world.land_number = land
        .commands
        .iter()
        .find(|c| c.name == "SET_LAND_NUMBER")
        .and_then(|c| c.args.first())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(world.land_number);
    if let Some(start) = land
        .commands
        .iter()
        .find(|c| c.name == "START_CAMERA_POS")
        .and_then(|c| c.args.first())
        .and_then(|p| map::parse_point(p))
    {
        let ground = land.landscape.height_at(start.x, start.y).unwrap_or(0.0);
        world.camera.focus = bevy::math::Vec3::new(start.x, ground, start.y);
        world.camera.position = world.camera.focus + bevy::math::Vec3::new(-60.0, 120.0, -60.0);
    }
    world.load_land(&land.name, land.landscape, spawns);
    world.say(format!("entered {}", land.name));
    Ok(land.name)
}

impl Campaign {
    pub fn new(install: &Path) -> io::Result<Self> {
        Self::starting_at(install, 1)
    }

    /// Starts the campaign at land `land`, from 1 to 5.
    pub fn starting_at(install: &Path, land: u32) -> io::Result<Self> {
        let chl = Arc::new(Chl::read(&install.join("Scripts/Quests/challenge.chl"))?);
        let text = TextTable::read(install)?;
        let mut campaign = Self {
            install: install.to_owned(),
            vm: Vm::new(chl),
            host: CampaignHost::new(World::new(), text).with_install(install),
            accumulator: 0.0,
            land_changes: Vec::new(),
        };
        campaign.enter_land(&format!("Land{land}"))?;
        campaign.vm.start_auto_scripts();
        let started = if land == 1 {
            campaign.vm.start("LandControlAll")
        } else {
            campaign
                .vm
                .start_at_call("LandControlAll", &format!("LandControl{land}"))
        };
        if started.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("the campaign has no land {land}"),
            ));
        }
        Ok(campaign)
    }

    pub fn world(&self) -> &World {
        &self.host.world
    }

    pub fn enter_land(&mut self, request: &str) -> io::Result<()> {
        let name = enter_land(&self.install, &mut self.host.world, request)?;
        self.land_changes.push(name);
        Ok(())
    }

    /// Advances the campaign by `seconds` of game time.
    pub fn update(&mut self, seconds: f64) -> io::Result<()> {
        self.accumulator += seconds;
        while self.accumulator >= TICK {
            self.accumulator -= TICK;
            self.step()?;
        }
        Ok(())
    }

    /// Runs one script tick.
    pub fn step(&mut self) -> io::Result<()> {
        self.host.world.update(TICK as f32);
        self.host.polls.clear();
        self.vm.tick(&mut self.host, TICK);
        let vm = &self.vm;
        self.host.release_dead(|task| vm.is_alive(task));
        self.host.world.input.clicked = None;
        self.host.world.input.skip_line = false;
        self.land_changes.append(&mut self.host.entered);
        if let Some(request) = self.host.world.pending_land.take() {
            self.enter_land(&request)?;
        }
        Ok(())
    }

    /// Runs one tick and lets the stand-in player act on it.
    pub fn autoplay_step(&mut self, player: &mut super::autoplay::Autoplayer) -> io::Result<()> {
        self.step()?;
        // The player acts on what the main storyline is waiting for.
        let storyline = self.vm.descendants("LandControlAll");
        let chain = self.vm.wait_chain("LandControlAll");
        let actions = player.decide(&self.host, &storyline, &chain);
        // The stand-in player holds keys for one tick at a time.
        self.host.world.input.keys.clear();
        player.act(&mut self.host, &actions);
        Ok(())
    }

    /// Whether the campaign's top-level script has finished.
    pub fn finished(&self) -> bool {
        !self.vm.is_running("LandControlAll")
    }
}

/// `--campaign-headless`: runs the scripts without a window and reports
/// where they are.
pub fn run_headless(install: &Path, seconds: f64, land: u32) -> io::Result<()> {
    let mut campaign = Campaign::starting_at(&install.canonicalize()?, land)?;
    campaign.host.world.verbose = true;
    campaign.host.record_polls = true;
    // CAMPAIGN_TRACE=all traces every task the storyline started, not
    // only the chain it waits on.
    let trace = std::env::var("CAMPAIGN_TRACE").ok();
    let mut player = super::autoplay::Autoplayer::new();
    let mut next_report = 0.0;
    while campaign.vm.time() < seconds && !campaign.finished() {
        campaign.autoplay_step(&mut player)?;
        for action in player.actions.drain(..) {
            eprintln!("[{:7.1}] player: {action}", campaign.vm.time());
        }
        if campaign.vm.time() >= next_report {
            next_report += 60.0;
            report(&campaign);
            match trace.as_deref() {
                Some("all") => trace_chain(&campaign, &campaign.vm.descendants("LandControlAll")),
                Some(_) => trace_chain(&campaign, &campaign.vm.wait_chain("LandControlAll")),
                None => {}
            }
        }
    }
    report(&campaign);
    Ok(())
}

/// Prints the calls each task of the storyline made during the last tick.
fn trace_chain(campaign: &Campaign, chain: &[crate::lhvm::vm::TaskId]) {
    for task in chain {
        let calls: Vec<String> = campaign
            .host
            .polls
            .get(task)
            .into_iter()
            .flatten()
            .map(|(index, args)| format!("{}{args:?}", crate::lhvm::NATIVES[*index].name))
            .collect();
        eprintln!("   waiting {:?}: {calls:?}", campaign.vm.script_of(*task));
    }
    if let Ok(ids) = std::env::var("CAMPAIGN_OBJECTS") {
        for id in ids
            .split(',')
            .filter_map(|id| id.trim().parse::<u32>().ok())
        {
            match campaign.host.world.get(id) {
                Some(o) => eprintln!(
                    "   object {id}: {:?}/{} at {} alive {} name {:?} motion {:?} velocity {} pickupable {} properties {:?}",
                    o.kind,
                    o.subtype,
                    o.position,
                    o.alive,
                    o.name,
                    o.motion.as_ref().map(|m| m.target),
                    o.velocity,
                    o.pickupable,
                    o.properties
                ),
                None => eprintln!("   object {id}: gone"),
            }
        }
    }
    let camera = &campaign.host.world.camera;
    eprintln!(
        "   camera {} focus {} owner {:?} hand {} holding {:?}",
        camera.position,
        camera.focus,
        camera.owner,
        campaign.host.world.hand.position,
        campaign.host.world.hand.held
    );
}

pub fn report(campaign: &Campaign) {
    eprintln!(
        "== t={:.0}s land={} tasks={} faults={}",
        campaign.vm.time(),
        campaign.host.world.land_name,
        campaign.vm.task_count(),
        campaign.vm.faults.len()
    );
    let mut lines = campaign.vm.task_lines();
    lines.sort();
    lines.dedup();
    for (script, line) in lines.iter().take(40) {
        eprintln!("   {script}:{line}");
    }
    if !campaign.host.unimplemented.is_empty() {
        eprintln!("   unimplemented: {:?}", campaign.host.unimplemented);
    }
    for fault in campaign.vm.faults.iter().take(5) {
        eprintln!("   fault: {fault:?}");
    }
}

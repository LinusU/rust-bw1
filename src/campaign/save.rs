//! Saved games: where the scripts are and the world they act on.
//!
//! A save holds only what play changed. The scripts, the text and the
//! landscape are read again from the installation when it is loaded, so a
//! save works only with the installation's own `challenge.chl`.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::math::Vec3;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    host::CampaignHost,
    runner::{Campaign, read_land},
    text::TextTable,
    world::{VisualEffect, World},
};
use crate::lhvm::{Chl, Vm, vm::VmState};

/// Changes whenever saves from earlier versions can no longer be read.
const FORMAT: u32 = 1;

#[derive(Serialize)]
struct Saving<'a> {
    format: u32,
    vm: VmState,
    world: &'a World,
    rng: u64,
    accumulator: f64,
}

#[derive(Deserialize)]
struct Saved {
    format: u32,
    vm: VmState,
    world: World,
    rng: u64,
    accumulator: f64,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

impl Campaign {
    /// Writes the game to `path`, replacing any save there only once the new
    /// one is complete.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(directory) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(directory)?;
        }
        let partial = path.with_extension("partial");
        let saving = Saving {
            format: FORMAT,
            vm: self.vm.snapshot(),
            world: &self.host.world,
            rng: self.host.rng,
            accumulator: self.accumulator,
        };
        let mut writer =
            GzEncoder::new(BufWriter::new(File::create(&partial)?), Compression::fast());
        serde_json::to_writer(&mut writer, &saving).map_err(io::Error::other)?;
        writer.finish()?.flush()?;
        std::fs::rename(&partial, path)
    }

    /// Carries on the game saved at `path`, reading the scripts, the text
    /// and the land from `install`.
    pub fn load(install: &Path, path: &Path) -> io::Result<Self> {
        let reader = GzDecoder::new(BufReader::new(File::open(path)?));
        let saved: Saved = serde_json::from_reader(reader).map_err(invalid_json)?;
        if saved.format != FORMAT {
            return Err(invalid(format!(
                "the save is in format {}, this build reads format {FORMAT}",
                saved.format
            )));
        }
        let chl = Arc::new(Chl::read(&install.join("Scripts/Quests/challenge.chl"))?);
        let vm = Vm::restore(chl, saved.vm).map_err(invalid)?;
        let text = TextTable::read(install)?;
        let mut world = saved.world;
        world.landscape = Some(read_land(install, &world.land_name)?.landscape);
        let mut host = CampaignHost::new(world, text).with_install(install);
        host.rng = saved.rng;
        Ok(Self {
            install: install.to_owned(),
            vm,
            host,
            accumulator: saved.accumulator,
            land_changes: Vec::new(),
        })
    }
}

fn invalid_json(error: serde_json::Error) -> io::Error {
    if error.is_io() {
        error.into()
    } else {
        invalid(format!("not a saved game: {error}"))
    }
}

/// Where Cmd+S saves and Cmd+O loads: the player's application data folder.
pub fn quicksave_path() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let directory = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(home()?.join(".local/share")))?
    };
    Some(directory.join("rust-bw1").join("quicksave.sav"))
}

/// Writes a map as a list of pairs, for keys JSON has no form for.
pub mod pairs {
    use super::*;

    pub fn serialize<S, K, V>(map: &BTreeMap<K, V>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
        K: Serialize,
        V: Serialize,
    {
        serializer.collect_seq(map)
    }

    pub fn deserialize<'de, D, K, V>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
    where
        D: Deserializer<'de>,
        K: Deserialize<'de> + Ord,
        V: Deserialize<'de>,
    {
        Ok(Vec::<(K, V)>::deserialize(deserializer)?
            .into_iter()
            .collect())
    }
}

/// A [`VisualEffect`] as saved, with its file by name.
#[derive(Deserialize)]
pub struct SavedEffect {
    serial: u64,
    file: String,
    position: Vec3,
    follow: Option<u32>,
    handle: Option<u32>,
    started: f64,
    until: f64,
    #[serde(default)]
    from: Option<Vec3>,
    #[serde(default = "full_strength")]
    magnitude: f32,
}

fn full_strength() -> f32 {
    1.0
}

impl<'de> Deserialize<'de> for VisualEffect {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        SavedEffect::deserialize(deserializer)?
            .try_into()
            .map_err(serde::de::Error::custom)
    }
}

impl TryFrom<SavedEffect> for VisualEffect {
    type Error = String;

    fn try_from(saved: SavedEffect) -> Result<Self, String> {
        let file = super::effects::file_named(&saved.file)
            .ok_or_else(|| format!("no effect is called {}", saved.file))?;
        Ok(Self {
            serial: saved.serial,
            file,
            position: saved.position,
            follow: saved.follow,
            handle: saved.handle,
            started: saved.started,
            until: saved.until,
            from: saved.from,
            magnitude: saved.magnitude,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaign::world::{ObjectType, Spawn};

    #[test]
    fn a_world_reads_back_as_it_was_written() {
        let mut world = World::new();
        let rock = world.spawn(Spawn {
            kind: ObjectType::Rock,
            position: Vec3::new(10.0, 2.0, 30.0),
            ..Spawn::default()
        });
        world
            .objects
            .get_mut(&rock)
            .unwrap()
            .properties
            .insert(28, 0.5);
        world.actions.insert((rock, 11), 3);
        world.start_effect("SF_Smoke", Vec3::ONE, Some(rock), None, 2.0);
        let gone = world.spawn(Spawn::default());
        world.delete(gone);

        let json = serde_json::to_string(&world).unwrap();
        let read: World = serde_json::from_str(&json).unwrap();

        assert_eq!(serde_json::to_string(&read).unwrap(), json);
        assert_eq!(read.objects[&rock].position, Vec3::new(10.0, 2.0, 30.0));
        assert_eq!(read.actions[&(rock, 11)], 3);
        assert_eq!(read.effects[0].file, "SF_Smoke");
        // New objects do not reuse ids of the saved ones.
        let mut read = read;
        assert!(read.spawn(Spawn::default()) > rock + 1);
    }

    #[test]
    fn an_unknown_effect_is_refused() {
        let mut world = World::new();
        world.start_effect("SF_Smoke", Vec3::ZERO, None, None, 0.0);
        let json = serde_json::to_string(&world)
            .unwrap()
            .replace("SF_Smoke", "SF_Nothing");
        assert!(serde_json::from_str::<World>(&json).is_err());
    }

    #[test]
    #[ignore = "needs RUST_BW1_INSTALL pointing at a retail installation"]
    fn a_loaded_game_carries_on_as_the_saved_one() {
        let install =
            PathBuf::from(std::env::var_os("RUST_BW1_INSTALL").expect("RUST_BW1_INSTALL"));
        let install = install.canonicalize().unwrap();
        let mut player = crate::campaign::autoplay::Autoplayer::new();
        let mut played = Campaign::starting_at(&install, 1).unwrap();
        while played.vm.time() < 300.0 {
            played.autoplay_step(&mut player).unwrap();
        }
        let path = std::env::temp_dir().join(format!("rust-bw1-save-{}.sav", std::process::id()));
        played.save(&path).unwrap();
        let mut loaded = Campaign::load(&install, &path).unwrap();
        std::fs::remove_file(&path).unwrap();

        let state = |campaign: &Campaign| {
            serde_json::json!({
                "vm": serde_json::to_value(campaign.vm.snapshot()).unwrap(),
                "world": serde_json::to_value(&campaign.host.world).unwrap(),
            })
        };
        assert_eq!(
            differences(&state(&loaded), &state(&played)),
            Vec::<String>::new()
        );
        for _ in 0..1200 {
            played.step().unwrap();
            loaded.step().unwrap();
        }
        assert_eq!(loaded.world().land_name, played.world().land_name);
        assert_eq!(
            differences(&state(&loaded), &state(&played)),
            Vec::<String>::new()
        );
    }

    /// Where two JSON values differ, as paths.
    fn differences(a: &serde_json::Value, b: &serde_json::Value) -> Vec<String> {
        use serde_json::Value::{Array, Object};
        let mut found = Vec::new();
        match (a, b) {
            (Object(a), Object(b)) => {
                for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
                    let none = serde_json::Value::Null;
                    for path in
                        differences(a.get(key).unwrap_or(&none), b.get(key).unwrap_or(&none))
                    {
                        found.push(format!("{key}/{path}"));
                    }
                }
            }
            (Array(a), Array(b)) if a.len() == b.len() => {
                for (index, (a, b)) in a.iter().zip(b).enumerate() {
                    for path in differences(a, b) {
                        found.push(format!("{index}/{path}"));
                    }
                }
            }
            _ if a != b => found.push(format!("{a} != {b}")),
            _ => {}
        }
        found
    }
}

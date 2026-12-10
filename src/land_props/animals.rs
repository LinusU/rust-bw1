use std::{collections::BTreeMap, fs, io, path::Path};

use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*, transform::TransformSystems};

use super::{
    InfoTable, Pack, Placement, PropKind, ground_position, invalid, record_name,
    villagers::{Clip, RenderPart, Rig, VillagerPlayback, spawn_skin},
    word,
};
use crate::{
    land_animals::{Animal, AnimalKind},
    legacy::Landscape,
};

const ANIMAL_TABLE: InfoTable = InfoTable {
    start: 27_140,
    stride: 700,
    count: 31,
    mesh: 484,
};
const ANIMAL_TYPE: usize = 476;
const TEEN_AGE: usize = 288;
const AGE_SCALES: usize = 620;
const AGE_SCALE_COUNT: usize = 20;

type ClipReference = (usize, &'static [u8]);
const CLIPS: [(usize, ClipReference, Option<ClipReference>); 7] = [
    (3, (3, b"M_crow_flap"), None),
    (5, (8, b"M_dove_flap"), None),
    (12, (27, b"M_swallow_flap"), None),
    (7, (13, b"M_pigeon_flap"), None),
    (9, (18, b"M_seagull_flap"), None),
    (
        32,
        (142, b"M_A_sheep_stand"),
        Some((145, b"M_A_sheep_walk")),
    ),
    (41, (184, b"M_A_wolf_stand"), Some((188, b"M_A_wolf_walk"))),
];

pub(super) fn placement(
    values: &[&str],
    info: &[u8],
    land: &Landscape,
) -> io::Result<Option<Placement>> {
    let species = values[1].parse::<usize>().map_err(io::Error::other)?;
    let (kind, name) = match species {
        2 => (AnimalKind::Wolf, "Wolf"),
        4 => (AnimalKind::Sheep, "Sheep"),
        11 => (AnimalKind::Bird, "Crow"),
        12 => (AnimalKind::Bird, "Dove"),
        13 => (AnimalKind::Bird, "Swallow"),
        14 => (AnimalKind::Bird, "Pigeon"),
        15 => (AnimalKind::Bird, "Seagull"),
        _ => return Ok(None),
    };
    let record = ANIMAL_TABLE.record(info, species)?;
    if word(record, ANIMAL_TYPE)? != species || record_name(record)? != name {
        return Err(invalid("unsupported Scripts/info.dat animal table layout"));
    }

    let position = values[0]
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .ok_or_else(|| invalid("expected a quoted animal position"))?;
    // The third parameter is the flock ID. The fourth links livestock to a town.
    let town = match values[3].parse::<i32>().map_err(io::Error::other)? {
        -1 => None,
        id if id >= 0 => Some(id as usize),
        _ => return Err(invalid("invalid animal town ID")),
    };
    let age = values[4].parse::<usize>().map_err(io::Error::other)?;
    let scale = if age > 0 && age < word(record, TEEN_AGE)? && age < AGE_SCALE_COUNT {
        f32::from_bits(word(record, AGE_SCALES + age * 4)? as u32)
    } else {
        // The original randomizes adult size and treats age zero as a random age.
        1.0
    };
    if !scale.is_finite() || scale <= 0.0 {
        return Err(invalid("invalid animal age scale"));
    }

    Ok(Some(Placement {
        mesh: word(record, ANIMAL_TABLE.mesh)?,
        kind: PropKind::Animal(kind, town),
        transform: Transform::from_translation(ground_position(land, position)?)
            .with_scale(Vec3::splat(scale)),
    }))
}

struct AnimalClips {
    idle: Clip,
    walk: Option<Clip>,
}

#[derive(Default, Resource)]
pub(super) struct AnimalAnimations(BTreeMap<usize, AnimalClips>);

impl AnimalAnimations {
    pub(super) fn read(install: &Path) -> io::Result<Self> {
        let bytes = fs::read(install.join("Data/AllAnims.anm"))?;
        let pack = Pack::read(&bytes)?;
        let mut clips = BTreeMap::new();
        for (mesh, primary, walk) in CLIPS {
            let idle = match Clip::read(&pack, primary.0, primary.1) {
                Ok(clip) => clip,
                Err(error) => {
                    eprintln!("Using animal mesh {mesh} in bind pose ({error})");
                    continue;
                }
            };
            let walk = walk.and_then(|(index, name)| match Clip::read(&pack, index, name) {
                Ok(clip) if clip.joint_count() == idle.joint_count() => Some(clip),
                _ => None,
            });
            clips.insert(mesh, AnimalClips { idle, walk });
        }
        Ok(Self(clips))
    }

    pub(super) fn has_model(&self, mesh: usize) -> bool {
        self.0.contains_key(&mesh)
    }

    pub(super) fn matches_rig(&self, mesh: usize, rig: &Rig) -> bool {
        self.0
            .get(&mesh)
            .is_some_and(|clips| clips.idle.joint_count() == rig.len())
    }
}

#[derive(Component)]
struct AnimalRig {
    mesh: usize,
    joints: Vec<Entity>,
    scale: f32,
    walking: bool,
    seconds: f32,
}

pub struct AnimalAnimationPlugin;

impl Plugin for AnimalAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            animate_animals.before(TransformSystems::Propagate),
        );
    }
}

pub(super) fn spawn(
    commands: &mut Commands,
    transform: Transform,
    mesh: usize,
    model: (&Rig, &[RenderPart]),
    animations: &AnimalAnimations,
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Entity {
    let root = commands.spawn((transform, Visibility::default())).id();
    let idle = &animations.0[&mesh].idle;
    let scale = model.0.clip_scale(idle);
    let joints = spawn_skin(commands, root, model, idle, scale, bindposes);
    commands.entity(root).insert(AnimalRig {
        mesh,
        joints,
        scale,
        walking: false,
        seconds: (root.to_bits() % 100) as f32 * 0.01,
    });
    root
}

fn animate_animals(
    time: Res<Time>,
    animations: Option<Res<AnimalAnimations>>,
    playback: Option<Res<VillagerPlayback>>,
    mut roots: Query<(&Animal, &mut AnimalRig)>,
    mut joints: Query<&mut Transform>,
) {
    let Some(animations) = animations else { return };
    let fixed = playback.as_deref().and_then(VillagerPlayback::fixed_time);
    for (animal, mut rig) in &mut roots {
        let clips = &animations.0[&rig.mesh];
        let walking = animal.moving && clips.walk.is_some();
        let clip = if walking {
            clips.walk.as_ref().unwrap_or(&clips.idle)
        } else {
            &clips.idle
        };
        if rig.walking != walking {
            rig.walking = walking;
            rig.seconds = 0.0;
        } else {
            rig.seconds = (rig.seconds + time.delta_secs()).rem_euclid(clip.seconds);
        }
        let (a, b, weight) = clip.sample(fixed.unwrap_or(rig.seconds));
        for ((joint, a), b) in rig.joints.iter().zip(a).zip(b) {
            if let Ok(mut transform) = joints.get_mut(*joint) {
                *transform = a.interpolate(*b, weight, rig.scale);
            }
        }
    }
}

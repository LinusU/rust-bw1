//! Creature animations from `Data/CTR`.
//!
//! Each creature body has a `.CBN` file holding one clip for every name in
//! `Data/ctrspec*.txt`. A clip lists the joints it turns and the joints it
//! moves, then gives each frame three angles for every turned joint and a
//! place for every moved one. The angles turn the joint from its rest pose in
//! the model; the places replace the model's.

use std::{collections::HashMap, fs, io, path::Path, sync::Arc};

use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*, transform::TransformSystems};

use super::{
    invalid, section,
    villagers::{Clip, JointPose, RenderPart, Rig, spawn_skin},
    word,
};

/// Each creature type's clip file, in script subtype order.
const FILES: [&str; 17] = [
    "Bape",
    "Bcow",
    "btiger",
    "bleopard",
    "bwolf",
    "Blion",
    "Bhorse",
    "btort",
    "bzebra",
    "bbear",
    "BPolarBear",
    "bsheep",
    "bchimp",
    "Bgreek",
    "bmandrill",
    "brhino",
    "bgorilla",
];
/// The file's offsets are measured from the end of its pack header.
const BASE: usize = 44;
/// Where the table of clip offsets starts, after the counts and the names of
/// the seven body shapes.
const TABLE: usize = BASE + 12 + 7 * 32;

/// The rest height of the tiger's skeleton, which the others are brought to.
const TALL: f32 = 79.4;
const STAND: &str = "Cstand";
const WALK: &str = "Wwalk";
const RUN: &str = "Wrun";
/// What a creature with nothing to do does now and then.
const FIDGETS: [&str; 5] = [
    "Cscratch",
    "Chappy",
    "Cfeeling_nice",
    "Clook_at_me",
    "Cfriendly_wave",
];
const STRIKES: [&str; 3] = ["Cattack_high", "Cattack_belly", "Cattack_knee"];
/// Every clip the engine plays.
const PLAYED: [&str; 22] = [
    "Nstart_sit",
    "Csit",
    "Csleep",
    "Cfrightened",
    "Ccast",
    STAND,
    WALK,
    RUN,
    "Cstance",
    "Cblock",
    "Cstep_right",
    "Chi",
    "Cbelly",
    "Chead_slap_r",
    "Cattack_high",
    "Cattack_belly",
    "Cattack_knee",
    "Cscratch",
    "Chappy",
    "Cfeeling_nice",
    "Clook_at_me",
    "Cfriendly_wave",
];
/// A creature faster than this, in its own lengths of model units a second,
/// runs rather than walks.
const RUNS_FROM: f32 = 1.4;
/// How long a change from one clip to the next is blended over.
const BLEND: f32 = 0.25;
/// How long a creature stands before it fidgets.
const PATIENCE: f32 = 7.0;

/// What a creature is doing, as far as its body shows it.
#[derive(Component, Clone, Copy, PartialEq, Default, Debug)]
pub enum CreatureActivity {
    #[default]
    Stand,
    /// Walking or running at this many world units a second.
    Move(f32),
    /// Squaring up to an opponent between moves.
    Stance,
    Strike,
    Block,
    Dodge,
    Hit,
    Stroked,
    Slapped,
    /// Cowering where it stands.
    Frightened,
    Cast,
    Sit,
    Sleep,
}

struct CreatureClip {
    clip: Clip,
    /// How far the creature travels over one turn of the clip.
    stride: f32,
}

pub(super) struct CreatureClips {
    clips: HashMap<&'static str, CreatureClip>,
    /// What brings this species' model to the common height.
    size: f32,
}

impl CreatureClips {
    /// Reads the clips of the creature of `subtype` for its model's skeleton.
    pub(super) fn read(install: &Path, subtype: usize, rig: &Rig) -> io::Result<Self> {
        let file = FILES
            .get(subtype)
            .ok_or_else(|| invalid("unknown creature type"))?;
        let bytes = fs::read(install.join(format!("Data/CTR/{file}.CBN")))?;
        if bytes.get(..16) != Some(b"LiOnHeAdCreature") {
            return Err(invalid("invalid creature clip file"));
        }
        // The header names the version of the list the table follows.
        let version = word(&bytes, BASE + 4)?;
        let list = fs::read(install.join(format!("Data/ctrspec{version}.txt")))?;
        let list = String::from_utf8_lossy(&list);
        let names = list
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .skip(1)
            .filter(|line| !line.starts_with('='));
        let mut clips = HashMap::new();
        for (index, name) in names.enumerate() {
            let Some(&name) = PLAYED.iter().find(|&&played| played == name) else {
                continue;
            };
            let offset = word(&bytes, TABLE + index * 4)?;
            if offset == 0 || clips.contains_key(name) {
                continue;
            }
            clips.insert(name, read_clip(&bytes, BASE + offset, rig)?);
        }
        if !clips.contains_key(STAND) {
            return Err(invalid("creature has no standing clip"));
        }
        Ok(Self {
            clips,
            size: TALL / rig.rest_height().max(1.0),
        })
    }

    fn get(&self, name: &str) -> (&'static str, &CreatureClip) {
        self.clips
            .get_key_value(name)
            .or_else(|| self.clips.get_key_value(STAND))
            .map(|(name, clip)| (*name, clip))
            .expect("checked on reading")
    }
}

fn read_clip(bytes: &[u8], start: usize, rig: &Rig) -> io::Result<CreatureClip> {
    let float = |at: usize| word(bytes, at).map(|bits| f32::from_bits(bits as u32));
    let milliseconds = word(bytes, start)?;
    let stride = float(start + 12)?.abs();
    let (frames, joints) = (word(bytes, start + 28)?, word(bytes, start + 32)?);
    let (turned, moved) = (word(bytes, start + 36)?, word(bytes, start + 40)?);
    if joints != rig.len() || turned > joints || moved > joints {
        return Err(invalid("creature clip does not fit the model's skeleton"));
    }
    if !(1..=4096).contains(&frames) || milliseconds == 0 {
        return Err(invalid("empty creature clip"));
    }
    let indices = |at: usize, count: usize| -> io::Result<Vec<usize>> {
        (0..count)
            .map(|i| {
                let joint = word(bytes, at + i * 4)?;
                (joint < joints)
                    .then_some(joint)
                    .ok_or_else(|| invalid("creature clip names a missing joint"))
            })
            .collect()
    };
    let turned_joints = indices(start + 44, turned)?;
    let moved_joints = indices(start + 44 + turned * 4, moved)?;
    let data = start + 44 + (turned + moved) * 4;
    let stride_bytes = (turned + moved) * 12;
    section(bytes, data, frames, stride_bytes)?;
    let vector = |at: usize| -> io::Result<Vec3> {
        Ok(Vec3::new(float(at)?, float(at + 4)?, float(at + 8)?))
    };
    let in_model = rig.turned_in_model();
    let frames = (0..frames)
        .map(|frame| {
            let at = data + frame * stride_bytes;
            let mut pose = rig.binds().to_vec();
            for (i, &joint) in turned_joints.iter().enumerate() {
                let angles = vector(at + i * 12)?;
                // The angles turn the joint about the model's axes, not its
                // own.
                pose[joint].0 = in_model(
                    joint,
                    Mat3::from_rotation_y(-angles.y)
                        * Mat3::from_rotation_x(-angles.x)
                        * Mat3::from_rotation_z(-angles.z),
                );
            }
            for (i, &joint) in moved_joints.iter().enumerate() {
                pose[joint].1 = vector(at + (turned + i) * 12)?;
            }
            Ok(pose
                .into_iter()
                .map(|(rotation, place)| JointPose::new(rotation, place))
                .collect())
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(CreatureClip {
        clip: Clip::new(milliseconds as f32 / 1000.0, frames),
        stride,
    })
}

#[derive(Component)]
struct CreatureRig {
    clips: Arc<CreatureClips>,
    joints: Vec<Entity>,
    playing: &'static str,
    seconds: f32,
    /// Time left of the blend into the playing clip.
    blend: f32,
    /// A clip that plays once before the activity shows again.
    once: Option<&'static str>,
    activity: CreatureActivity,
    standing: f32,
    /// Varies the fidgets and strikes.
    turn: usize,
}

pub(super) fn spawn(
    commands: &mut Commands,
    transform: Transform,
    clips: Arc<CreatureClips>,
    model: (&Rig, &[RenderPart]),
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Entity {
    let root = commands.spawn((transform, Visibility::default())).id();
    // Young creatures of every species stand about as tall as each other,
    // though their models do not.
    let body = commands
        .spawn((
            Transform::from_scale(Vec3::splat(clips.size)),
            Visibility::default(),
            ChildOf(root),
        ))
        .id();
    let joints = spawn_skin(
        commands,
        body,
        model,
        &clips.get(STAND).1.clip,
        1.0,
        bindposes,
    );
    commands.entity(root).insert((
        CreatureActivity::Stand,
        CreatureRig {
            clips,
            joints,
            playing: STAND,
            seconds: 0.0,
            blend: 0.0,
            once: None,
            activity: CreatureActivity::Stand,
            standing: 0.0,
            turn: (root.to_bits() % 100) as usize,
        },
    ));
    root
}

pub struct CreatureAnimationPlugin;

impl Plugin for CreatureAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            animate_creatures.before(TransformSystems::Propagate),
        );
    }
}

fn animate_creatures(
    time: Res<Time>,
    mut creatures: Query<(&CreatureActivity, &mut CreatureRig, &Transform)>,
    mut joints: Query<&mut Transform, Without<CreatureRig>>,
) {
    let delta = time.delta_secs();
    for (&activity, mut rig, transform) in &mut creatures {
        let clips = rig.clips.clone();
        // Moves that answer something happening play through once.
        if rig.activity != activity {
            rig.activity = activity;
            rig.standing = 0.0;
            rig.turn += 1;
            rig.once = match activity {
                CreatureActivity::Strike => Some(STRIKES[rig.turn % STRIKES.len()]),
                CreatureActivity::Block => Some("Cblock"),
                CreatureActivity::Dodge => Some("Cstep_right"),
                CreatureActivity::Hit => Some("Chi"),
                CreatureActivity::Stroked => Some("Cbelly"),
                CreatureActivity::Slapped => Some("Chead_slap_r"),
                CreatureActivity::Frightened => Some("Cfrightened"),
                CreatureActivity::Cast => Some("Ccast"),
                CreatureActivity::Sit => Some("Nstart_sit"),
                CreatureActivity::Stand
                | CreatureActivity::Move(_)
                | CreatureActivity::Stance
                | CreatureActivity::Sleep => None,
            };
        }
        if activity == CreatureActivity::Stand {
            rig.standing += delta;
            if rig.once.is_none() && rig.standing > PATIENCE {
                rig.standing = 0.0;
                rig.turn += 1;
                rig.once = Some(FIDGETS[rig.turn % FIDGETS.len()]);
            }
        }
        let mut rate = 1.0;
        let wanted = rig.once.unwrap_or(match activity {
            CreatureActivity::Move(speed) => {
                let scale = (transform.scale.x * clips.size).max(0.01);
                let walk = clips.get(WALK).1;
                // Keep the feet from sliding over the ground.
                let pace = speed / scale;
                let gait = if pace > RUNS_FROM * walk.stride / walk.clip.seconds {
                    RUN
                } else {
                    WALK
                };
                let gait_clip = clips.get(gait).1;
                if gait_clip.stride > 1.0 {
                    rate = (pace * gait_clip.clip.seconds / gait_clip.stride).clamp(0.5, 2.0);
                }
                gait
            }
            CreatureActivity::Sit => "Csit",
            CreatureActivity::Sleep => "Csleep",
            CreatureActivity::Stand | CreatureActivity::Frightened | CreatureActivity::Cast => {
                STAND
            }
            _ => "Cstance",
        });
        let (name, clip) = clips.get(wanted);
        if rig.playing != name {
            rig.playing = name;
            rig.seconds = 0.0;
            rig.blend = BLEND;
        } else {
            rig.seconds += delta * rate;
        }
        // Stop short of the end, where sampling turns back to the start.
        if rig.once.is_some() && rig.seconds + delta * rate >= clip.clip.seconds * 0.95 {
            rig.once = None;
        }
        let (a, b, weight) = clip.clip.sample(rig.seconds);
        let blend = if rig.blend > 0.0 {
            let step = (delta / rig.blend).clamp(0.0, 1.0);
            rig.blend -= delta;
            step
        } else {
            1.0
        };
        for ((joint, a), b) in rig.joints.iter().zip(a).zip(b) {
            if let Ok(mut transform) = joints.get_mut(*joint) {
                let pose = a.interpolate(*b, weight, 1.0);
                *transform = Transform {
                    translation: transform.translation.lerp(pose.translation, blend),
                    rotation: transform.rotation.slerp(pose.rotation, blend),
                    scale: pose.scale,
                };
            }
        }
    }
}

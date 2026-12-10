//! Models whose clips each move only some joints, so that several play at
//! once: the advisor spirits and the player's hand.
//!
//! An advisor's file, `Data/HelpSprite/mark*.hd`, names its animations in
//! slots of 128 bytes. After the model and its skin comes a count, then one
//! clip for each name in turn, each with its size before it. The hand's
//! clips are in `Data/CTR/hh.HBN`, under the names in `Data/hndspec*.txt`.
//! Both lay their clips out as the creatures' are.

use std::{fs, io, path::Path, sync::Arc};

use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*, transform::TransformSystems};

use super::{
    invalid, section,
    villagers::{Clip, JointPose, RenderPart, Rig, spawn_skin},
    word,
};

/// The slots of names, and where the first of them starts.
const SLOTS: usize = 80;
const SLOT: usize = 128;
const FIRST_SLOT: usize = 0x38;
/// How long each shape of the mouth is held while speaking.
const SYLLABLE: f32 = 0.13;
/// How often a spirit blinks, and for how long.
const BLINK_EVERY: f32 = 3.7;
const BLINK_SECONDS: f32 = 0.27;
/// How often a spirit makes a gesture.
const GESTURE_EVERY: f32 = 6.0;
const GESTURES: [&str; 6] = ["Nod", "Shake", "CockHead", "Shrug", "ShakeFinger", "Laugh"];
const MOUTHS: [&str; 3] = ["Speak_AAA", "Speak_OOO", "Speak_EEE"];

/// A joint and where a frame puts it, in the model's axes.
type Change = (usize, Mat3, Vec3);

struct Layer {
    /// Without the spirit's own name, as in `Speak_AAA`.
    name: String,
    seconds: f32,
    frames: Vec<Vec<Change>>,
}

impl Layer {
    /// Changes `pose` as the frame `seconds` into the clip does.
    fn apply(&self, seconds: f32, pose: &mut [(Mat3, Vec3)]) {
        let along = (seconds / self.seconds).rem_euclid(1.0);
        let frame = ((along * self.frames.len() as f32) as usize).min(self.frames.len() - 1);
        for &(joint, turn, place) in &self.frames[frame] {
            pose[joint] = (turn, place);
        }
    }
}

/// The hand's clip file, and where its table of clip offsets starts.
const HAND_CLIPS: &str = "Data/CTR/hh.HBN";
const HAND_BASE: usize = 44;
const HAND_TABLE: usize = HAND_BASE + 12 + 7 * 32;

/// What the hand is doing, as far as its shape shows it.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Grasp {
    #[default]
    Open,
    /// Over something it can pick up or click.
    Ready,
    Holding,
    /// Taking hold of the land to move over it.
    Gripping,
    Stroking,
}

impl Grasp {
    fn clip(self) -> &'static str {
        match self {
            Self::Open => "Cwiggle",
            Self::Ready => "Ccan_pickup",
            Self::Holding => "Chold_above",
            Self::Gripping => "Cgrip",
            Self::Stroking => "Cstroke",
        }
    }
}

/// What the model is up to, which chooses the clips it plays.
#[derive(Clone, Copy)]
pub enum Doing {
    /// An advisor, saying a line or not.
    Spirit {
        speaking: bool,
    },
    Hand(Grasp),
}

pub(super) struct LayeredClips {
    binds: Vec<(Mat3, Vec3)>,
    layers: Vec<Layer>,
}

impl LayeredClips {
    /// The hand's clips for its model's skeleton.
    pub(super) fn read_hand(install: &Path, rig: &Rig) -> io::Result<Self> {
        let bytes = fs::read(install.join(HAND_CLIPS))?;
        if bytes.get(..12) != Some(b"LiOnHeAdHand") {
            return Err(invalid("invalid hand clip file"));
        }
        let version = word(&bytes, HAND_BASE + 4)?;
        let list = fs::read(install.join(format!("Data/hndspec{version}.txt")))?;
        let list = String::from_utf8_lossy(&list);
        let names = list
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .skip(1)
            .filter(|line| !line.starts_with('='));
        let mut layers = Vec::new();
        for (index, name) in names.enumerate() {
            let offset = word(&bytes, HAND_TABLE + index * 4)?;
            if offset == 0 {
                continue;
            }
            // The table ends with an entry that holds no clip.
            if let Ok(layer) = read_layer(&bytes, HAND_BASE + offset, name.to_owned(), rig) {
                layers.push(layer);
            }
        }
        if !layers.iter().any(|l| l.name == Grasp::Open.clip()) {
            return Err(invalid("hand without its idle clip"));
        }
        Ok(Self {
            binds: rig.binds().to_vec(),
            layers,
        })
    }

    pub(super) fn read(bytes: &[u8], rig: &Rig) -> io::Result<Self> {
        let names: Vec<String> = (0..SLOTS)
            .filter_map(|slot| {
                let path = bytes.get(FIRST_SLOT + slot * SLOT..)?.get(..SLOT)?;
                let path = String::from_utf8_lossy(path.split(|&b| b == 0).next()?);
                let file = path.rsplit('\\').next()?.strip_suffix(".anm")?;
                Some(file.split_once('_')?.1.to_owned())
            })
            .collect();
        // The clips follow a count of the slots, the first of them for all
        // the model's joints.
        let mut at = (0..bytes.len().saturating_sub(48))
            .find(|&at| {
                word(bytes, at).ok() == Some(SLOTS)
                    && word(bytes, at + 8 + 32).ok() == Some(rig.len())
                    && word(bytes, at + 8 + 36).ok() == Some(rig.len())
            })
            .ok_or_else(|| invalid("advisor without animations"))?
            + 4;
        let mut layers = Vec::new();
        for name in names {
            let size = word(bytes, at)?;
            let Ok(layer) = read_layer(bytes, at + 4, name, rig) else {
                // The last few names have no clip.
                break;
            };
            layers.push(layer);
            at += size;
        }
        if layers.is_empty() {
            return Err(invalid("advisor without animations"));
        }
        Ok(Self {
            binds: rig.binds().to_vec(),
            layers,
        })
    }

    fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|layer| layer.name == name)
    }

    /// Every joint's pose `seconds` in.
    fn pose(&self, seconds: f32, doing: Doing) -> Vec<JointPose> {
        let speaking = match doing {
            Doing::Spirit { speaking } => speaking,
            Doing::Hand(grasp) => return self.hand_pose(seconds, grasp),
        };
        let mut pose = self.binds.clone();
        let mut play = |name: &str, at: f32| {
            if let Some(layer) = self.layer(name) {
                layer.apply(at, &mut pose);
            }
        };
        play("Stand", 0.0);
        play("Hover", seconds);
        play("Normal", seconds);
        let turn = (seconds / GESTURE_EVERY) as usize;
        let into = seconds % GESTURE_EVERY;
        let gesture = GESTURES[turn % GESTURES.len()];
        if self.layer(gesture).is_some_and(|g| into < g.seconds) {
            play(gesture, into);
        }
        if speaking {
            // Uneven, so that it does not look like chewing.
            let syllable = (seconds / SYLLABLE) as u32;
            let shape = (syllable.wrapping_mul(2_654_435_761) >> 13) as usize % 4;
            if let Some(mouth) = MOUTHS.get(shape) {
                play(mouth, seconds % SYLLABLE);
            }
        }
        let blink = seconds % BLINK_EVERY;
        if blink < BLINK_SECONDS {
            for lid in ["Blink_Left", "Blink_Right"] {
                play(lid, blink * 0.99);
            }
        }
        joints(pose)
    }

    fn hand_pose(&self, seconds: f32, grasp: Grasp) -> Vec<JointPose> {
        let mut pose = self.binds.clone();
        // The idle clip moves every joint; the others change some.
        for name in [Grasp::Open.clip(), grasp.clip()] {
            if let Some(layer) = self.layer(name) {
                // A grip is taken once and held; the rest go round.
                let at = if grasp == Grasp::Gripping {
                    layer.seconds * 0.99
                } else {
                    seconds
                };
                layer.apply(at, &mut pose);
            }
        }
        joints(pose)
    }
}

fn joints(pose: Vec<(Mat3, Vec3)>) -> Vec<JointPose> {
    pose.into_iter()
        .map(|(rotation, place)| JointPose::new(rotation, place))
        .collect()
}

fn read_layer(bytes: &[u8], start: usize, name: String, rig: &Rig) -> io::Result<Layer> {
    let milliseconds = word(bytes, start)?;
    let (frames, joints) = (word(bytes, start + 28)?, word(bytes, start + 32)?);
    let (turned, moved) = (word(bytes, start + 36)?, word(bytes, start + 40)?);
    if joints != rig.len() || turned > joints || moved > joints {
        return Err(invalid("advisor clip does not fit the model's skeleton"));
    }
    if !(1..=4096).contains(&frames) || milliseconds == 0 {
        return Err(invalid("empty advisor clip"));
    }
    let indices = |at: usize, count: usize| -> io::Result<Vec<usize>> {
        (0..count)
            .map(|i| {
                let joint = word(bytes, at + i * 4)?;
                (joint < joints)
                    .then_some(joint)
                    .ok_or_else(|| invalid("advisor clip names a missing joint"))
            })
            .collect()
    };
    let turned_joints = indices(start + 44, turned)?;
    let moved_joints = indices(start + 44 + turned * 4, moved)?;
    let data = start + 44 + (turned + moved) * 4;
    let stride = (turned + moved) * 12;
    section(bytes, data, frames, stride)?;
    let float = |at: usize| word(bytes, at).map(|bits| f32::from_bits(bits as u32));
    let vector = |at: usize| -> io::Result<Vec3> {
        Ok(Vec3::new(float(at)?, float(at + 4)?, float(at + 8)?))
    };
    let frames = (0..frames)
        .map(|frame| {
            let at = data + frame * stride;
            let mut changes: Vec<Change> = Vec::new();
            let mut change = |joint: usize| {
                changes
                    .iter()
                    .position(|c| c.0 == joint)
                    .unwrap_or_else(|| {
                        let (turn, place) = rig.binds()[joint];
                        changes.push((joint, turn, place));
                        changes.len() - 1
                    })
            };
            let turns: Vec<usize> = turned_joints.iter().map(|&j| change(j)).collect();
            let moves: Vec<usize> = moved_joints.iter().map(|&j| change(j)).collect();
            for (i, &slot) in turns.iter().enumerate() {
                let angles = vector(at + i * 12)?;
                // The creatures' order of turns.
                changes[slot].1 *= Mat3::from_rotation_y(-angles.z)
                    * Mat3::from_rotation_z(-angles.x)
                    * Mat3::from_rotation_x(angles.y);
            }
            for (i, &slot) in moves.iter().enumerate() {
                changes[slot].2 = vector(at + (turned + i) * 12)?;
            }
            Ok(changes)
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Layer {
        name,
        seconds: milliseconds as f32 / 1000.0,
        frames,
    })
}

#[derive(Component)]
pub struct LayeredRig {
    clips: Arc<LayeredClips>,
    joints: Vec<Entity>,
    seconds: f32,
    pub doing: Doing,
}

pub(super) fn spawn(
    commands: &mut Commands,
    transform: Transform,
    clips: Arc<LayeredClips>,
    doing: Doing,
    model: (&Rig, &[RenderPart]),
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Entity {
    let root = commands.spawn((transform, Visibility::default())).id();
    let rest = Clip::new(1.0, vec![clips.pose(1.0, doing)]);
    let joints = spawn_skin(commands, root, model, &rest, 1.0, bindposes);
    commands.entity(root).insert(LayeredRig {
        clips,
        joints,
        seconds: 1.0,
        doing,
    });
    root
}

pub struct LayeredAnimationPlugin;

impl Plugin for LayeredAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            animate_layered.before(TransformSystems::Propagate),
        );
    }
}

fn animate_layered(
    time: Res<Time>,
    mut rigs: Query<&mut LayeredRig>,
    mut joints: Query<&mut Transform, Without<LayeredRig>>,
) {
    for mut rig in &mut rigs {
        rig.seconds += time.delta_secs();
        let pose = rig.clips.pose(rig.seconds, rig.doing);
        for (joint, pose) in rig.joints.iter().zip(pose) {
            if let Ok(mut transform) = joints.get_mut(*joint) {
                *transform = pose.interpolate(pose, 0.0, 1.0);
            }
        }
    }
}

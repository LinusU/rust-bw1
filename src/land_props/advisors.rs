//! The advisor spirits' animations, kept with their model in
//! `Data/HelpSprite/mark*.hd`.
//!
//! The file names its animations in slots of 128 bytes. After the model and
//! its skin comes a count, then one clip for each name in turn, each with its
//! size before it and laid out as the creatures' clips are. A clip changes
//! only the joints it lists, so a spirit can hover, speak and blink at once.

use std::{io, sync::Arc};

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

pub(super) struct AdvisorClips {
    binds: Vec<(Mat3, Vec3)>,
    layers: Vec<Layer>,
}

impl AdvisorClips {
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

    /// Every joint's pose `seconds` into hovering, `speaking` or not.
    fn pose(&self, seconds: f32, speaking: bool) -> Vec<JointPose> {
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
        pose.into_iter()
            .map(|(rotation, place)| JointPose::new(rotation, place))
            .collect()
    }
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
pub struct AdvisorRig {
    clips: Arc<AdvisorClips>,
    joints: Vec<Entity>,
    seconds: f32,
    /// Set while the spirit is saying a line.
    pub speaking: bool,
}

pub(super) fn spawn(
    commands: &mut Commands,
    transform: Transform,
    clips: Arc<AdvisorClips>,
    model: (&Rig, &[RenderPart]),
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Entity {
    let root = commands.spawn((transform, Visibility::default())).id();
    let rest = Clip::new(1.0, vec![clips.pose(1.0, false)]);
    let joints = spawn_skin(commands, root, model, &rest, 1.0, bindposes);
    commands.entity(root).insert(AdvisorRig {
        clips,
        joints,
        seconds: 1.0,
        speaking: false,
    });
    root
}

pub struct AdvisorAnimationPlugin;

impl Plugin for AdvisorAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            animate_advisors.before(TransformSystems::Propagate),
        );
    }
}

fn animate_advisors(
    time: Res<Time>,
    mut advisors: Query<&mut AdvisorRig>,
    mut joints: Query<&mut Transform, Without<AdvisorRig>>,
) {
    for mut rig in &mut advisors {
        rig.seconds += time.delta_secs();
        let pose = rig.clips.pose(rig.seconds, rig.speaking);
        for (joint, pose) in rig.joints.iter().zip(pose) {
            if let Ok(mut transform) = joints.get_mut(*joint) {
                *transform = pose.interpolate(pose, 0.0, 1.0);
            }
        }
    }
}

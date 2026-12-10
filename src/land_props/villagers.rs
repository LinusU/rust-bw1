use std::{fs, io, path::Path};

use bevy::{
    camera::visibility::NoFrustumCulling,
    mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    prelude::*,
};

use super::{
    InfoTable, Pack, Placement, PropKind, TRIBES, ground_position, invalid, record_name, section,
    word,
};
use crate::{
    land_villages::{ResidentOrigin, Trade, VillageSimulation, VillagerMotion},
    legacy::Landscape,
};

const VILLAGER_TABLE: InfoTable = InfoTable {
    start: 141208,
    stride: 916,
    count: 63,
    mesh: 504,
};
const CHILD_MESH: usize = 492;
const TEEN_AGE: usize = 288;
const AGE_SCALES: usize = 720;
const ROLES: [&str; 7] = [
    "HOUSEWIFE",
    "FORESTER",
    "FISHERMAN",
    "FARMER",
    "SHEPHERD",
    "LEADER",
    "TRADER",
];

#[derive(Clone, Copy)]
pub(super) enum WalkClip {
    Man,
    Woman,
}

pub(super) fn placement(values: &[&str], info: &[u8], land: &Landscape) -> io::Result<Placement> {
    let role = values[2].trim_matches('"');
    let (tribe, job) = role
        .split_once('_')
        .ok_or_else(|| invalid("expected a tribe-qualified villager role"))?;
    let tribe_id = TRIBES
        .iter()
        .position(|entry| entry.eq_ignore_ascii_case(tribe))
        .ok_or_else(|| invalid(format!("unknown villager tribe {tribe}")))?;
    let role_id = ROLES
        .iter()
        .position(|entry| entry.eq_ignore_ascii_case(job))
        .ok_or_else(|| invalid(format!("unknown villager role {job}")))?;
    let record = VILLAGER_TABLE.record(info, tribe_id * ROLES.len() + role_id)?;
    if word(record, 476)? != tribe_id || word(record, 484)? != role_id {
        return Err(invalid(format!("villager info does not match {role}")));
    }
    let age = values[3].parse::<usize>().map_err(io::Error::other)?;
    let (mesh, scale) = if age < word(record, TEEN_AGE)? && age < 20 {
        (
            word(record, CHILD_MESH)?,
            float(record, AGE_SCALES + age * 4)?,
        )
    } else {
        (word(record, VILLAGER_TABLE.mesh)?, 0.9)
    };
    let walk = match word(record, 480)? {
        0 => WalkClip::Man,
        1 => WalkClip::Woman,
        _ => return Err(invalid("unknown villager animation set")),
    };
    let position = ground_position(land, values[1].trim_matches('"'))?;
    let home = ground_position(land, values[0].trim_matches('"'))
        .unwrap_or(position)
        .xz();
    let trade = match ROLES[role_id] {
        "FORESTER" => Trade::Forester,
        "FISHERMAN" => Trade::Fisher,
        "FARMER" => Trade::Farmer,
        "SHEPHERD" => Trade::Shepherd,
        _ => Trade::General,
    };
    Ok(Placement {
        mesh,
        kind: PropKind::Villager(
            walk,
            ResidentOrigin {
                home,
                trade,
                adult: age >= 14,
            },
        ),
        transform: Transform::from_translation(position)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::PI))
            .with_scale(Vec3::splat(scale)),
    })
}

pub(super) fn validate_info(info: &[u8]) -> io::Result<()> {
    if record_name(VILLAGER_TABLE.record(info, 0)?)? != "Celtic Housewife Female" {
        return Err(invalid(
            "unsupported Scripts/info.dat villager table layout",
        ));
    }
    Ok(())
}

fn float(bytes: &[u8], offset: usize) -> io::Result<f32> {
    let value = f32::from_bits(word(bytes, offset)? as u32);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(invalid("non-finite asset value"))
    }
}

pub(super) struct Rig {
    parents: Vec<Option<usize>>,
    bind_hip_height: f32,
    bind_lengths: Vec<f32>,
    /// Each joint's rotation and place relative to its parent in the model.
    binds: Vec<(Mat3, Vec3)>,
}

impl Rig {
    pub fn from_submesh(mesh: &[u8], submesh: &[u8]) -> io::Result<Self> {
        let bones = section(mesh, word(submesh, 16)?, word(submesh, 12)?, 60)?;
        if bones.is_empty() {
            return Err(invalid("empty L3D skeleton"));
        }
        let mut parents = Vec::new();
        let mut bind_lengths = Vec::new();
        let mut binds = Vec::new();
        for (index, bone) in bones.chunks_exact(60).enumerate() {
            let parent = word(bone, 0)?;
            match parent {
                parent if parent == u32::MAX as usize => parents.push(None),
                parent if parent < index => parents.push(Some(parent)),
                _ => return Err(invalid("L3D joint parent must precede its child")),
            }
            let vector = |at| -> io::Result<Vec3> {
                Ok(Vec3::new(
                    float(bone, at)?,
                    float(bone, at + 4)?,
                    float(bone, at + 8)?,
                ))
            };
            let translation = vector(48)?;
            bind_lengths.push(translation.length());
            binds.push((
                Mat3::from_cols(vector(12)?, vector(24)?, vector(36)?),
                translation,
            ));
        }
        Ok(Self {
            parents,
            bind_hip_height: float(bones, 52)?,
            bind_lengths,
            binds,
        })
    }

    pub fn bind_matrices(&self, mesh: &[u8], submesh: &[u8]) -> io::Result<Vec<Mat4>> {
        let bones = section(mesh, word(submesh, 16)?, self.parents.len(), 60)?;
        let mut matrices = Vec::with_capacity(self.parents.len());
        for (bone, parent) in bones.chunks_exact(60).zip(&self.parents) {
            let pose = JointPose::read(&bone[12..])?;
            let local = pose.interpolate(pose, 0.0, 1.0).to_matrix();
            let global = parent.map_or(local, |index| matrices[index] * local);
            matrices.push(global);
        }
        Ok(matrices)
    }

    pub(super) fn binds(&self) -> &[(Mat3, Vec3)] {
        &self.binds
    }

    /// Each joint's rotation and place in the model at rest.
    fn bind_places(&self) -> Vec<(Mat3, Vec3)> {
        let mut placed: Vec<(Mat3, Vec3)> = Vec::new();
        for (&parent, &(turn, at)) in self.parents.iter().zip(&self.binds) {
            placed.push(match parent {
                Some(parent) => {
                    let (turned, from) = placed[parent];
                    (turned * turn, from + turned * at)
                }
                None => (turn, at),
            });
        }
        placed
    }

    /// How tall the skeleton stands at rest, in model units.
    pub(super) fn rest_height(&self) -> f32 {
        let places = self.bind_places();
        let heights = places.iter().map(|(_, at)| at.y);
        heights.clone().fold(f32::MIN, f32::max) - heights.fold(f32::MAX, f32::min)
    }

    /// A joint's rotation relative to its parent when it is turned by `turn`
    /// about the model's own axes from its rest, for each joint.
    pub(super) fn turned_in_model(&self) -> impl Fn(usize, Mat3) -> Mat3 + '_ {
        let places = self.bind_places();
        move |joint, turn| {
            let parent = self.parents[joint].map_or(Mat3::IDENTITY, |parent| places[parent].0);
            parent.transpose() * turn * places[joint].0
        }
    }

    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub(super) fn clip_scale(&self, clip: &Clip) -> f32 {
        // The root can be in flight or crouched in the first frame. Compare
        // joint spacing below it to align animation and model units.
        let mut ratios: Vec<_> = self
            .bind_lengths
            .iter()
            .zip(&clip.frames[0])
            .skip(1)
            .filter_map(|(&bind, joint)| {
                let animated = joint.translation.length();
                (bind > 0.01 && animated > 0.01).then_some(bind / animated)
            })
            .collect();
        ratios.sort_unstable_by(f32::total_cmp);
        ratios.get(ratios.len() / 2).copied().unwrap_or(1.0)
    }
}

#[derive(Resource)]
pub(super) struct VillagerAnimations {
    idle: Clip,
    man: Clip,
    woman: Clip,
    fish: Option<Clip>,
    harvest: Option<Clip>,
    shepherd: Option<Clip>,
    chop: Option<Clip>,
    carry: Option<Clip>,
    extinguish: Option<Clip>,
}

impl VillagerAnimations {
    pub fn read(install: &Path) -> io::Result<Self> {
        let bytes = fs::read(install.join("Data/AllAnims.anm"))?;
        let pack = Pack::read(&bytes)?;
        let idle = Clip::read(&pack, 385, b"M_P_Stand")?;
        let man = Clip::read(&pack, 427, b"M_P_Walk_Man")?;
        let woman = Clip::read(&pack, 431, b"M_P_Walk_Woman")?;
        if [man.joint_count(), woman.joint_count()]
            .iter()
            .any(|&count| count != idle.joint_count())
        {
            return Err(invalid("incompatible villager animation joint counts"));
        }
        let joint_count = idle.joint_count();
        let optional = |index, name: &str| match Clip::read(&pack, index, name.as_bytes()) {
            Ok(clip) if clip.joint_count() == joint_count => Some(clip),
            Ok(_) => {
                eprintln!("Skipping incompatible villager clip {name}");
                None
            }
            Err(error) => {
                eprintln!("Skipping villager clip {name} ({error})");
                None
            }
        };
        let fish = optional(262, "M_P_Fisherman");
        let harvest = optional(257, "M_P_Farmer_Harvesting");
        let shepherd = optional(258, "M_P_Farmer_Shoo_Sheep");
        let chop = optional(217, "M_P_Chopping_Tree");
        let carry = optional(212, "M_P_Carrying_Bag");
        let extinguish = optional(349, "M_P_Put_Out_Fire");
        let work_clips = [&fish, &harvest, &shepherd, &chop, &carry, &extinguish]
            .into_iter()
            .filter(|clip| clip.is_some())
            .count();
        eprintln!(
            "Loaded original villager clips: stand, walk man, walk woman and {work_clips} work clips ({joint_count} joints)"
        );
        Ok(Self {
            idle,
            man,
            woman,
            fish,
            harvest,
            shepherd,
            chop,
            carry,
            extinguish,
        })
    }

    pub fn matches_rig(&self, rig: &Rig) -> bool {
        rig.len() == self.idle.joint_count()
    }

    fn walk_clip(&self, walk: WalkClip) -> &Clip {
        match walk {
            WalkClip::Man => &self.man,
            WalkClip::Woman => &self.woman,
        }
    }

    fn clip_for_motion(&self, motion: VillagerMotion, walk: WalkClip) -> &Clip {
        match motion {
            VillagerMotion::Idle => &self.idle,
            VillagerMotion::Walk => self.walk_clip(walk),
            VillagerMotion::Fish => self.fish.as_ref().unwrap_or(&self.idle),
            VillagerMotion::Harvest => self.harvest.as_ref().unwrap_or(&self.idle),
            VillagerMotion::Shepherd => self.shepherd.as_ref().unwrap_or(&self.idle),
            VillagerMotion::GatherWood => self.chop.as_ref().unwrap_or(&self.idle),
            VillagerMotion::Carry => self.carry.as_ref().unwrap_or_else(|| self.walk_clip(walk)),
            VillagerMotion::FightFire => self.extinguish.as_ref().unwrap_or(&self.idle),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct JointPose {
    rotation: Quat,
    translation: Vec3,
    mirror: f32,
}

impl JointPose {
    fn read(bone: &[u8]) -> io::Result<Self> {
        let vector = |offset| -> io::Result<Vec3> {
            Ok(Vec3::new(
                float(bone, offset)?,
                float(bone, offset + 4)?,
                float(bone, offset + 8)?,
            ))
        };
        let x = vector(0)?;
        let y = vector(12)?;
        let z = vector(24)?;
        let translation = vector(36)?;
        Ok(Self::new(Mat3::from_cols(x, y, z), translation))
    }

    /// A joint's pose from its rotation and place in the model's own axes.
    pub(super) fn new(model: Mat3, translation: Vec3) -> Self {
        let (x, y, z) = (model.x_axis, model.y_axis, model.z_axis);
        // Reflect both the input and output axes to match the viewer's Z convention.
        let rotation = Mat3::from_cols(
            Vec3::new(x.x, x.y, -x.z),
            Vec3::new(y.x, y.y, -y.z),
            Vec3::new(-z.x, -z.y, z.z),
        );
        // The retail clips contain reflected joints, including the hips.
        // Extract the reflection before conversion to a proper rotation.
        let mirror = rotation.determinant().signum();
        let proper_rotation =
            Mat3::from_cols(rotation.x_axis * mirror, rotation.y_axis, rotation.z_axis);
        Self {
            rotation: Quat::from_mat3(&proper_rotation).normalize(),
            mirror,
            translation: Vec3::new(translation.x, translation.y, -translation.z),
        }
    }

    pub(super) fn interpolate(self, other: Self, t: f32, rig_scale: f32) -> Transform {
        Transform::from_translation(self.translation.lerp(other.translation, t) * rig_scale)
            .with_rotation(self.rotation.slerp(other.rotation, t))
            .with_scale(Vec3::new(self.mirror, 1.0, 1.0))
    }
}

pub(super) struct Clip {
    pub(super) seconds: f32,
    frames: Vec<Vec<JointPose>>,
}

impl Clip {
    pub(super) fn new(seconds: f32, frames: Vec<Vec<JointPose>>) -> Self {
        Self { seconds, frames }
    }

    pub(super) fn read(pack: &Pack<'_>, index: usize, name: &[u8]) -> io::Result<Self> {
        let body = pack.get(b"Body")?;
        if body.get(..4) != Some(b"MKJC") || index >= word(body, 4)? {
            return Err(invalid("missing clip in ANM directory"));
        }
        let header_offset = word(body, 8 + index * 8)?;
        let header = section(body, header_offset, 1, 84)?;
        if header[..32].split(|&byte| byte == 0).next() != Some(name) {
            return Err(invalid(format!("wrong ANM clip at index {index}")));
        }
        let mut animation = header.to_vec();
        let data_name = format!("Julien{index}");
        animation.extend_from_slice(pack.get(data_name.as_bytes())?);
        // In the retail pack, offset 32 stores playback milliseconds. The
        // later size and per-frame fields point to data in the assembled block.
        let seconds = word(&animation, 32)? as f32 * 0.001;
        let offsets = section(&animation, word(&animation, 76)?, word(&animation, 56)?, 4)?;
        let mut frames = Vec::new();
        for offset in offsets.chunks_exact(4) {
            let frame = word(&animation, word(&animation, word(offset, 0)?)?)?;
            let bones = section(&animation, frame + 8, word(&animation, frame)?, 48)?;
            let poses = bones
                .chunks_exact(48)
                .map(JointPose::read)
                .collect::<io::Result<Vec<_>>>()?;
            if poses.is_empty()
                || frames
                    .first()
                    .is_some_and(|first: &Vec<JointPose>| first.len() != poses.len())
            {
                return Err(invalid("invalid ANM frame joint count"));
            }
            frames.push(poses);
        }
        if frames.is_empty() || seconds <= 0.0 {
            return Err(invalid("empty ANM clip"));
        }
        Ok(Self { seconds, frames })
    }

    pub(super) fn joint_count(&self) -> usize {
        self.frames[0].len()
    }

    pub(super) fn sample(&self, seconds: f32) -> (&[JointPose], &[JointPose], f32) {
        let n = self.frames.len();
        let frame = seconds.rem_euclid(self.seconds) * n as f32 / self.seconds;
        let from = (frame as usize).min(n - 1);
        (
            &self.frames[from],
            &self.frames[(from + 1) % n],
            frame.fract(),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AnimationMode {
    Idle,
    Walk,
}

#[derive(Resource)]
pub struct VillagerPlayback {
    mode: AnimationMode,
    time: f32,
    fixed: bool,
}

impl VillagerPlayback {
    pub fn interactive() -> Self {
        Self {
            mode: AnimationMode::Idle,
            time: 0.0,
            fixed: false,
        }
    }

    pub fn capture(mode: AnimationMode, time: f32) -> Self {
        Self {
            mode,
            time,
            fixed: true,
        }
    }

    pub(super) fn fixed_time(&self) -> Option<f32> {
        self.fixed.then_some(self.time)
    }
}

#[derive(Component)]
struct VillagerRig {
    joints: Vec<Entity>,
    scale: f32,
    walk: WalkClip,
    motion: VillagerMotion,
    seconds: f32,
}

pub struct VillagerAnimationPlugin;

impl Plugin for VillagerAnimationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, animate_villagers.after(VillageSimulation));
    }
}

fn animate_villagers(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    animations: Res<VillagerAnimations>,
    mut playback: ResMut<VillagerPlayback>,
    mut rigs: Query<(&mut VillagerRig, Option<&VillagerMotion>)>,
    mut joints: Query<&mut Transform>,
) {
    if !playback.fixed {
        if keys.just_pressed(KeyCode::KeyV) {
            playback.mode = match playback.mode {
                AnimationMode::Idle => AnimationMode::Walk,
                AnimationMode::Walk => AnimationMode::Idle,
            };
            playback.time = 0.0;
        } else {
            playback.time += time.delta_secs();
        }
    }
    if playback.fixed && !playback.is_changed() {
        return;
    }
    for (mut rig, motion) in &mut rigs {
        let (clip, seconds) = if playback.fixed || playback.mode == AnimationMode::Walk {
            let clip = match playback.mode {
                AnimationMode::Idle => &animations.idle,
                AnimationMode::Walk => animations.walk_clip(rig.walk),
            };
            (clip, playback.time)
        } else {
            let motion = motion.copied().unwrap_or(VillagerMotion::Idle);
            let clip = animations.clip_for_motion(motion, rig.walk);
            if rig.motion != motion {
                rig.motion = motion;
                rig.seconds = 0.0;
            } else {
                rig.seconds = (rig.seconds + time.delta_secs()).rem_euclid(clip.seconds);
            }
            (clip, rig.seconds)
        };
        let (a, b, weight) = clip.sample(seconds);
        for ((joint, a), b) in rig.joints.iter().zip(a).zip(b) {
            if let Ok(mut transform) = joints.get_mut(*joint) {
                *transform = a.interpolate(*b, weight, rig.scale);
            }
        }
    }
}

pub(super) type RenderPart = (Handle<Mesh>, Handle<StandardMaterial>);

pub(super) fn spawn(
    commands: &mut Commands,
    transform: Transform,
    walk: WalkClip,
    model: (&Rig, &[RenderPart]),
    clips: &VillagerAnimations,
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Entity {
    let (rig, _) = model;
    let root = commands
        .spawn((Name::new("Villager"), transform, Visibility::default()))
        .id();
    let scale = rig.bind_hip_height / clips.idle.frames[0][0].translation.y;
    let joints = spawn_skin(commands, root, model, &clips.idle, scale, bindposes);
    commands.entity(root).insert(VillagerRig {
        joints,
        scale,
        walk,
        motion: VillagerMotion::Idle,
        seconds: (root.to_bits() % 100) as f32 * 0.01,
    });
    root
}

pub(super) fn spawn_skin(
    commands: &mut Commands,
    root: Entity,
    model: (&Rig, &[RenderPart]),
    clip: &Clip,
    scale: f32,
    bindposes: Handle<SkinnedMeshInverseBindposes>,
) -> Vec<Entity> {
    let (rig, parts) = model;
    let mut joints = Vec::new();
    for (&parent, &pose) in rig.parents.iter().zip(&clip.frames[0]) {
        let parent = parent.map_or(root, |index| joints[index]);
        joints.push(
            commands
                .spawn((pose.interpolate(pose, 0.0, scale), ChildOf(parent)))
                .id(),
        );
    }
    for (mesh, material) in parts {
        // L3D vertices start in their assigned joint's local space.
        commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            SkinnedMesh {
                inverse_bindposes: bindposes.clone(),
                joints: joints.clone(),
            },
            NoFrustumCulling,
            ChildOf(root),
        ));
    }
    joints
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn keeps_joint_reflections_when_converting_to_bevy_transforms() {
        let matrix: [f32; 12] = [0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 1.0, 0.0, 0.0, 0.0, 0.6, 0.0];
        let bytes: Vec<_> = matrix.into_iter().flat_map(f32::to_le_bytes).collect();
        let joint = JointPose::read(&bytes).unwrap();
        let transform = joint.interpolate(joint, 0.0, 1.0);
        let point = transform.transform_point(Vec3::X);
        assert!(point.distance(Vec3::new(0.0, 1.6, 0.0)) < 0.0001);
        assert_eq!(transform.scale.x, -1.0);
    }

    #[test]
    fn reads_retail_clip_duration_and_loops_between_joint_poses() {
        let write_word = |bytes: &mut [u8], offset: usize, value: u32| {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };
        let mut body = [0; 100];
        body[..4].copy_from_slice(b"MKJC");
        write_word(&mut body, 4, 1);
        write_word(&mut body, 8, 16);
        body[16..20].copy_from_slice(b"test");
        write_word(&mut body, 16 + 32, 1000);
        write_word(&mut body, 16 + 56, 2);
        write_word(&mut body, 16 + 64, 220);
        write_word(&mut body, 16 + 76, 84);

        let mut frames = [0; 136];
        for (frame, (offset, x)) in [(92, 0.0_f32), (156, 2.0)].into_iter().enumerate() {
            write_word(&mut frames, frame * 4, offset as u32);
            write_word(&mut frames, offset - 84, (offset + 4) as u32);
            write_word(&mut frames, offset + 4 - 84, (offset + 8) as u32);
            write_word(&mut frames, offset + 8 - 84, 1);
            let matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, 0.0, 3.0];
            for (index, value) in matrix.into_iter().enumerate() {
                write_word(&mut frames, offset + 16 - 84 + index * 4, value.to_bits());
            }
        }

        let pack = Pack(BTreeMap::from([
            (b"Body".as_slice(), body.as_slice()),
            (b"Julien0", &frames),
        ]));
        let clip = Clip::read(&pack, 0, b"test").unwrap();
        assert_eq!(clip.seconds, 1.0);
        let sample = |time| {
            let (a, b, weight) = clip.sample(time);
            a[0].interpolate(b[0], weight, 1.0).translation
        };
        assert_eq!(sample(0.25), Vec3::new(1.0, 0.0, -3.0));
        assert_eq!(sample(0.50), Vec3::new(2.0, 0.0, -3.0));
        assert_eq!(sample(0.75), Vec3::new(1.0, 0.0, -3.0));
        assert_eq!(sample(1.0), sample(0.0));
    }
}

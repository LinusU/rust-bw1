//! The two advisor spirits, which hang before the camera while they are out
//! or have a line to say: the evil one to the left, the good one to the
//! right.

use bevy::{light::NotShadowCaster, prelude::*};

use super::Game;
use crate::land_props::{Doing, LayeredRig, Look, ModelAssets, ModelLibrary};

/// Which entry of the world's spirits each advisor is.
const GOOD: usize = 1;
const EVIL: usize = 2;
/// How far in front of the camera they hang.
const DISTANCE: f32 = 2.0;
/// An advisor's height against the picture's.
const HEIGHT: f32 = 0.29;
/// The lowest and highest point of each advisor's mesh, good then evil.
const MESH_SPANS: [(f32, f32); 2] = [(-24.0, 49.0), (-8.0, 84.0)];

/// What lines call a spirit's narrator.
fn spirit_name(spirit: usize) -> &'static str {
    if spirit == GOOD {
        "GOOD_SPIRIT"
    } else {
        "EVIL_SPIRIT"
    }
}

#[derive(Component)]
pub(super) struct Advisor {
    spirit: usize,
}

/// Brings the advisors out and puts them where the camera sees them.
pub(super) fn show_advisors(
    mut commands: Commands,
    game: Res<Game>,
    mut library: Option<ResMut<ModelLibrary>>,
    camera: Single<(&Transform, &Projection), (With<Camera3d>, Without<Advisor>)>,
    mut advisors: Query<(
        Entity,
        &Advisor,
        &mut LayeredRig,
        &mut Transform,
        &mut Visibility,
    )>,
    children: Query<&Children>,
    time: Res<Time>,
    mut assets: (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<StandardMaterial>>,
        ResMut<Assets<Image>>,
        ResMut<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    ),
) {
    let world = &game.campaign.host.world;
    // Whoever is speaking comes out, even if no script called them.
    let speaker = world
        .dialogue
        .line
        .as_ref()
        .filter(|line| !line.read || !game.campaign.host.line_finished())
        .and_then(|line| game.campaign.host.text.get(line.text))
        .map(|entry| entry.narrator.as_str());
    let wanted = |spirit: usize| {
        let name = spirit_name(spirit);
        world.inside_temple.is_none()
            && world.movie.is_none()
            && (world.spirits[spirit].visible || speaker == Some(name))
    };
    let (view, projection) = *camera;
    let Projection::Perspective(lens) = projection else {
        return;
    };
    let half_height = DISTANCE * (lens.fov * 0.5).tan();
    let half_width = half_height * lens.aspect_ratio;
    let mut there = [false; 3];
    for (entity, advisor, mut rig, mut transform, mut visibility) in &mut advisors {
        there[advisor.spirit] = true;
        if !wanted(advisor.spirit) {
            *visibility = Visibility::Hidden;
            continue;
        }
        *visibility = Visibility::Visible;
        rig.doing = Doing::Spirit {
            speaking: speaker == Some(spirit_name(advisor.spirit)),
        };
        let side = if advisor.spirit == GOOD { 1.0 } else { -1.0 };
        let (low, high) = MESH_SPANS[usize::from(advisor.spirit == EVIL)];
        let scale = 2.0 * half_height * HEIGHT / (high - low);
        let bob = (time.elapsed_secs() * 1.7 + side).sin() * 0.02;
        let offset = Vec3::new(
            side * half_width * 0.72,
            half_height * (bob - 0.22),
            -DISTANCE,
        ) - Vec3::Y * ((low + high) * 0.5 * scale);
        // Facing the viewer, turned a little towards the middle.
        let turn = Quat::from_rotation_y(-side * 0.35);
        *transform = Transform {
            translation: view.transform_point(offset),
            rotation: view.rotation * turn,
            scale: Vec3::splat(scale),
        };
        for part in children.iter_descendants(entity) {
            commands.entity(part).insert_if_new(NotShadowCaster);
        }
    }
    let (meshes, materials, images, inverse_binds) = &mut assets;
    for spirit in [GOOD, EVIL] {
        if there[spirit] || !wanted(spirit) {
            continue;
        }
        let Some(library) = &mut library else {
            return;
        };
        let mut assets = ModelAssets {
            meshes: meshes.as_mut(),
            materials: materials.as_mut(),
            images: images.as_mut(),
            inverse_binds: inverse_binds.as_mut(),
        };
        if let Some(entity) = library.spawn(
            Look::Advisor(spirit == GOOD),
            Transform::IDENTITY,
            &mut commands,
            &mut assets,
        ) {
            commands
                .entity(entity)
                .insert((Advisor { spirit }, Visibility::Hidden));
        }
    }
}

//! The model of the land that floats over the pool in the temple.

use bevy::{camera::primitives::Aabb, light::NotShadowCaster, prelude::*};

use super::{Game, LandEntity};
use crate::land_environment::LandSurface;

/// Where the model's middle floats over the pool, in the hall's frame.
const PLACE: Vec3 = Vec3::new(0.0, 3.5, -2.0);
/// How wide the model is.
const WIDTH: f32 = 21.0;
/// How much steeper than the land its hills stand.
const RELIEF: f32 = 1.4;

/// Builds the model while the player is in the temple, from the land's own
/// blocks without their sea.
pub(super) fn show_temple_map(
    mut commands: Commands,
    game: Res<Game>,
    mut model: Local<Option<Entity>>,
    blocks: Query<(&Mesh3d, &MeshMaterial3d<LandSurface>, &Aabb), With<LandEntity>>,
    mut surfaces: ResMut<Assets<LandSurface>>,
) {
    if game.campaign.world().inside_temple.is_none() {
        if let Some(model) = model.take() {
            commands.entity(model).despawn();
        }
        return;
    }
    if model.is_some() {
        return;
    }
    // The blocks that rise out of the sea.
    let dry: Vec<_> = blocks
        .iter()
        .filter(|(_, _, bounds)| bounds.max().y > 1.0)
        .collect();
    let Some((low, high)) = dry
        .iter()
        .map(|(_, _, bounds)| (Vec3::from(bounds.min()), Vec3::from(bounds.max())))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    else {
        return;
    };
    let size = high - low;
    let shrink = WIDTH / size.x.max(size.z);
    let scale = Vec3::new(shrink, shrink * RELIEF, shrink);
    let middle = (low + high) * 0.5 * Vec3::new(1.0, 0.0, 1.0);
    let parent = commands
        .spawn((
            Transform::from_translation(super::TEMPLE_HALL + PLACE - middle * scale)
                .with_scale(scale),
            Visibility::default(),
        ))
        .id();
    for (mesh, material, _) in dry {
        let Some(mut surface) = surfaces.get(&material.0).cloned() else {
            continue;
        };
        surface.extension.leave_out_water();
        // The hall is dim, and the original shows its model brightly.
        surface.base.base_color = Color::linear_rgb(1.4, 1.5, 1.2);
        commands.spawn((
            mesh.clone(),
            MeshMaterial3d(surfaces.add(surface)),
            NotShadowCaster,
            ChildOf(parent),
        ));
    }
    *model = Some(parent);
}

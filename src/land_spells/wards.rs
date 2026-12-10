use std::f32::consts::FRAC_PI_2;

use avian3d::prelude::{
    CoefficientCombine, Collider, CollisionLayers, Friction, Restitution, RigidBody,
};
use bevy::{light::NotShadowCaster, mesh::Indices, prelude::*};

use crate::land_physics::ProjectileLayer;

use super::{SpellCast, SpellKind};

pub(super) const RADIUS: f32 = 16.0;
const CENTER_HEIGHT: f32 = 6.0;

pub(super) struct WardsPlugin;

impl Plugin for WardsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, prepare_wards)
            .add_systems(Update, (raise_wards, expire_wards));
    }
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ward {
    Physical,
    Magical,
}

#[derive(Component)]
struct WardLifetime(Timer);

#[derive(Resource)]
struct WardGeometry {
    shell: Collider,
    art: Option<WardArt>,
}

struct WardArt {
    shell: Handle<Mesh>,
    ring: Handle<Mesh>,
    amber: WardTint,
    violet: WardTint,
}

struct WardTint {
    surface: Handle<StandardMaterial>,
    line: Handle<StandardMaterial>,
}

fn prepare_wards(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let shell = Sphere::new(RADIUS)
        .mesh()
        .ico(9)
        .expect("valid ward sphere");
    let positions = shell
        .attribute(Mesh::ATTRIBUTE_POSITION)
        .and_then(|values| values.as_float3())
        .expect("ward sphere positions");
    let Some(Indices::U32(indices)) = shell.indices() else {
        unreachable!("ward sphere has 32-bit indices");
    };
    // A solid sphere would detect projectiles spawned inside it immediately.
    // Both sides of the triangle shell can register an actual boundary hit.
    let collider = Collider::trimesh(
        positions.iter().copied().map(Vec3::from_array).collect(),
        indices.as_chunks::<3>().0.to_vec(),
    );
    let art = meshes
        .zip(materials)
        .map(|(mut meshes, mut materials)| WardArt {
            shell: meshes.add(shell),
            ring: meshes.add(Torus::new(0.986, 1.0)),
            amber: WardTint {
                surface: translucent(&mut materials, Color::srgba(1.0, 0.64, 0.19, 0.15)),
                line: translucent(&mut materials, Color::srgba(1.0, 0.77, 0.28, 0.84)),
            },
            violet: WardTint {
                surface: translucent(&mut materials, Color::srgba(0.58, 0.29, 1.0, 0.21)),
                line: translucent(&mut materials, Color::srgba(0.73, 0.49, 1.0, 0.90)),
            },
        });
    commands.insert_resource(WardGeometry {
        shell: collider,
        art,
    });
}

fn translucent(materials: &mut Assets<StandardMaterial>, color: Color) -> Handle<StandardMaterial> {
    materials.add(StandardMaterial {
        base_color: color,
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        ..default()
    })
}

fn raise_wards(
    mut commands: Commands,
    mut casts: MessageReader<SpellCast>,
    geometry: Res<WardGeometry>,
) {
    for cast in casts.read() {
        let (ward, layers, bounce) = match cast.kind {
            SpellKind::ProtectiveShell => (
                Ward::Physical,
                CollisionLayers::new(ProjectileLayer::ProtectiveShell, ProjectileLayer::Rock),
                0.72,
            ),
            SpellKind::SpellWard => (
                Ward::Magical,
                CollisionLayers::new(ProjectileLayer::SpellWard, ProjectileLayer::Fireball),
                0.0,
            ),
            _ => continue,
        };
        let mut entity = commands.spawn((
            ward,
            WardLifetime(Timer::from_seconds(15.0, TimerMode::Once)),
            RigidBody::Static,
            geometry.shell.clone(),
            layers,
            Restitution::new(bounce).with_combine_rule(CoefficientCombine::Max),
            Friction::new(0.0).with_combine_rule(CoefficientCombine::Min),
            Transform::from_translation(cast.target + Vec3::Y * CENTER_HEIGHT),
            Visibility::default(),
        ));
        if let Some(art) = &geometry.art {
            let (tint, rings) = match ward {
                Ward::Physical => (
                    &art.amber,
                    [Quat::IDENTITY, Quat::from_rotation_x(FRAC_PI_2)],
                ),
                Ward::Magical => (
                    &art.violet,
                    [Quat::from_rotation_z(0.7), Quat::from_rotation_z(-0.7)],
                ),
            };
            entity.with_children(|shell| {
                shell.spawn((
                    Mesh3d(art.shell.clone()),
                    MeshMaterial3d(tint.surface.clone()),
                    NotShadowCaster,
                ));
                for rotation in rings {
                    shell.spawn((
                        Mesh3d(art.ring.clone()),
                        MeshMaterial3d(tint.line.clone()),
                        Transform::from_rotation(rotation).with_scale(Vec3::splat(RADIUS)),
                        NotShadowCaster,
                    ));
                }
            });
        }
    }
}

fn expire_wards(
    mut commands: Commands,
    time: Res<Time>,
    mut wards: Query<(Entity, &mut WardLifetime)>,
) {
    for (entity, mut lifetime) in &mut wards {
        if lifetime.0.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

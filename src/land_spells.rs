mod controls;
mod effects;
mod lightning;
mod lightning_fx;
mod rain;
mod wards;

pub(crate) use lightning::{Burning, damage_target};

#[cfg(test)]
mod tests;

use avian3d::prelude::*;
use bevy::{ecs::system::SystemParam, prelude::*};

use crate::land_physics::{
    KnockableTree, ProjectileLayer, RockImpacts, RockModel, ThrowRock, ThrownRock, spawn_rock,
    topple_tree,
};
use wards::Ward;

const STARFALL_HEIGHT: f32 = 36.0;
const STARFALL_SPEED: f32 = 39.0;

pub(crate) struct LandSpellsPlugin;

impl Plugin for LandSpellsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            SpellGameplayPlugin,
            controls::SpellControlsPlugin,
            effects::SpellEffectsPlugin,
            lightning_fx::LightningEffectsPlugin,
        ))
        .add_systems(Startup, prepare_fireball_art);
    }
}

struct SpellGameplayPlugin;

impl Plugin for SpellGameplayPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((wards::WardsPlugin, lightning::LightningPlugin))
            .add_message::<SpellCast>()
            .add_message::<SpellEffect>()
            .add_systems(
                FixedPostUpdate,
                detect_impacts
                    .in_set(PhysicsSystems::Last)
                    .after(RockImpacts),
            )
            .add_systems(
                Update,
                (
                    cast_spells,
                    rain::water_trees,
                    rain::animate_growth,
                    expire_fireballs,
                )
                    .chain(),
            );
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SpellKind {
    Gale,
    Starfall,
    Rain,
    Fireball,
    ProtectiveShell,
    SpellWard,
    Lightning,
}

#[derive(Clone, Copy, Message)]
struct SpellCast {
    kind: SpellKind,
    origin: Vec3,
    target: Vec3,
    direction: Vec3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectKind {
    Gale,
    Starfall,
    Impact,
    Rain,
    RestoredTree,
    FireballLaunch,
    FireballImpact,
    ShellImpact,
    SpellWardImpact,
}

#[derive(Clone, Copy, Message)]
struct SpellEffect {
    kind: EffectKind,
    position: Vec3,
    direction: Vec3,
}

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum SpellProjectile {
    Starfall,
    Fireball,
}

#[derive(Component)]
struct FireballLifetime(Timer);

#[derive(SystemParam)]
struct SpellBodies<'w, 's> {
    trees: Query<'w, 's, (Entity, &'static Position, &'static RigidBody), With<KnockableTree>>,
    rocks:
        Query<'w, 's, (Entity, &'static Position, &'static mut LinearVelocity), With<ThrownRock>>,
}

impl SpellBodies<'_, '_> {
    fn gust(
        &mut self,
        commands: &mut Commands,
        target: Vec3,
        aim: Vec3,
        radius: f32,
        power: f32,
        projectile: Option<Entity>,
    ) {
        let heading = aim.with_y(0.0).normalize_or_zero();
        let push = |position: Vec3| {
            let offset = position - target;
            let flat = offset.with_y(0.0);
            let distance = flat.length();
            if distance > radius || offset.y.abs() > radius {
                return None;
            }
            let radial = flat.normalize_or_zero();
            let direction = (radial + heading * 2.0).try_normalize().unwrap_or(Vec3::X);
            Some((direction, power * (1.0 - 0.65 * distance / radius)))
        };
        for (tree, position, body) in &self.trees {
            if *body == RigidBody::Static
                && let Some((direction, speed)) = push(position.0)
            {
                topple_tree(&mut commands.entity(tree), direction, speed);
            }
        }
        for (rock, position, mut velocity) in &mut self.rocks {
            if Some(rock) != projectile
                && let Some((direction, speed)) = push(position.0)
            {
                velocity.0 += direction * speed + Vec3::Y * (speed * 0.28);
                commands.entity(rock).remove::<Sleeping>();
            }
        }
    }
}

fn cast_spells(
    mut commands: Commands,
    mut casts: MessageReader<SpellCast>,
    rock: Option<Res<RockModel>>,
    fireball_art: Option<Res<FireballArt>>,
    mut bodies: SpellBodies,
    mut effects: MessageWriter<SpellEffect>,
) {
    for &cast in casts.read() {
        let (kind, position, direction) = match cast.kind {
            SpellKind::Gale => {
                let aim = cast
                    .direction
                    .with_y(0.0)
                    .try_normalize()
                    .unwrap_or(Vec3::X);
                bodies.gust(&mut commands, cast.target, aim, 32.0, 15.0, None);
                (EffectKind::Gale, cast.target, aim)
            }
            SpellKind::Starfall => {
                let Some(rock) = &rock else { continue };
                let position = cast.target + Vec3::Y * STARFALL_HEIGHT;
                spawn_rock(
                    &mut commands,
                    rock,
                    ThrowRock {
                        position,
                        velocity: Vec3::NEG_Y * STARFALL_SPEED,
                        angular_velocity: Vec3::new(1.7, 0.8, 2.1),
                    },
                )
                .insert(SpellProjectile::Starfall);
                (EffectKind::Starfall, position, Vec3::NEG_Y)
            }
            SpellKind::Fireball => {
                let delta = cast.target - cast.origin;
                let Some(direction) = delta.try_normalize() else {
                    continue;
                };
                let distance = delta.length();
                let speed = (distance * 1.1).clamp(85.0, 420.0);
                let position = cast.origin + direction * (distance * 0.3).min(2.7);
                let mut projectile = commands.spawn((
                    SpellProjectile::Fireball,
                    RigidBody::Dynamic,
                    Collider::sphere(1.15),
                    CollisionLayers::new(
                        ProjectileLayer::Fireball,
                        [
                            ProjectileLayer::World,
                            ProjectileLayer::Rock,
                            ProjectileLayer::Fireball,
                            ProjectileLayer::SpellWard,
                        ],
                    ),
                    GravityScale(0.0),
                    SweptCcd::default(),
                    CollisionEventsEnabled,
                    LinearVelocity(direction * speed),
                    FireballLifetime(Timer::from_seconds(distance / speed + 1.5, TimerMode::Once)),
                    Transform::from_translation(position).looking_to(direction, Vec3::Y),
                    Visibility::default(),
                ));
                if let Some(art) = &fireball_art {
                    art.attach(&mut projectile);
                }
                (EffectKind::FireballLaunch, position, direction)
            }
            SpellKind::Rain
            | SpellKind::ProtectiveShell
            | SpellKind::SpellWard
            | SpellKind::Lightning => continue,
        };
        effects.write(SpellEffect {
            kind,
            position,
            direction,
        });
    }
}

fn detect_impacts(
    mut commands: Commands,
    mut events: MessageReader<CollisionStart>,
    projectiles: Query<
        (&Position, Option<&SpellProjectile>),
        Or<(With<SpellProjectile>, With<ThrownRock>)>,
    >,
    wards: Query<(&Ward, &Position)>,
    mut bodies: SpellBodies,
    mut effects: MessageWriter<SpellEffect>,
    mut impacted: Local<Vec<(Entity, Option<(Ward, Vec3)>)>>,
) {
    impacted.clear();
    for event in events.read() {
        let (Some(first), Some(second)) = (event.body1, event.body2) else {
            continue;
        };
        for (entity, other) in [(first, second), (second, first)] {
            let Ok((_, spell)) = projectiles.get(entity) else {
                continue;
            };
            let ward = wards
                .get(other)
                .ok()
                .map(|(ward, position)| (*ward, position.0));
            if ward.is_none() && spell.is_none() {
                continue;
            }
            // If several contacts begin together, let the barrier catch the projectile.
            if let Some((_, hit)) = impacted
                .iter_mut()
                .find(|(projectile, _)| *projectile == entity)
            {
                if ward.is_some() {
                    *hit = ward;
                }
            } else {
                impacted.push((entity, ward));
            }
        }
    }
    for &(entity, ward) in impacted.iter() {
        let (position, spell) = projectiles
            .get(entity)
            .expect("impact projectile is still present");
        match spell {
            Some(SpellProjectile::Starfall) => {
                commands.entity(entity).remove::<SpellProjectile>();
            }
            Some(SpellProjectile::Fireball) => {
                commands.entity(entity).despawn();
            }
            None => {}
        }
        if let Some((ward, center)) = ward {
            let normal = (position.0 - center).try_normalize().unwrap_or(Vec3::Y);
            effects.write(SpellEffect {
                kind: match ward {
                    Ward::Physical => EffectKind::ShellImpact,
                    Ward::Magical => EffectKind::SpellWardImpact,
                },
                position: center + normal * wards::RADIUS,
                direction: normal,
            });
            continue;
        }
        let (kind, radius, power) = match spell {
            Some(SpellProjectile::Starfall) => (EffectKind::Impact, 18.0, 18.0),
            Some(SpellProjectile::Fireball) => (EffectKind::FireballImpact, 13.0, 16.0),
            None => continue,
        };
        bodies.gust(
            &mut commands,
            position.0,
            Vec3::ZERO,
            radius,
            power,
            Some(entity),
        );
        effects.write(SpellEffect {
            kind,
            position: position.0,
            direction: Vec3::Y,
        });
    }
}

fn expire_fireballs(
    mut commands: Commands,
    time: Res<Time>,
    mut fireballs: Query<(Entity, &mut FireballLifetime)>,
) {
    for (entity, mut lifetime) in &mut fireballs {
        if lifetime.0.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

#[derive(Resource)]
struct FireballArt {
    sphere: Handle<Mesh>,
    core: Handle<StandardMaterial>,
    flame: Handle<StandardMaterial>,
}

impl FireballArt {
    fn attach(&self, projectile: &mut bevy::ecs::system::EntityCommands) {
        projectile.with_children(|fireball| {
            fireball.spawn((
                Mesh3d(self.sphere.clone()),
                MeshMaterial3d(self.core.clone()),
            ));
            for (offset, scale) in [(0.8, 1.45), (2.35, 1.05), (3.85, 0.64), (5.0, 0.30)] {
                fireball.spawn((
                    Mesh3d(self.sphere.clone()),
                    MeshMaterial3d(self.flame.clone()),
                    Transform::from_xyz(0.0, 0.0, offset).with_scale(Vec3::new(
                        scale,
                        scale,
                        scale * 1.52,
                    )),
                ));
            }
            fireball.spawn(PointLight {
                color: Color::srgb(1.0, 0.33, 0.08),
                intensity: 30_000.0,
                range: 24.0,
                ..default()
            });
        });
    }
}

fn prepare_fireball_art(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.insert_resource(FireballArt {
        sphere: meshes.add(Sphere::new(1.15).mesh().uv(16, 8)),
        core: materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.84, 0.37),
            unlit: true,
            ..default()
        }),
        flame: materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 0.24, 0.026, 0.64),
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            ..default()
        }),
    });
}

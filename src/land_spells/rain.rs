use avian3d::prelude::*;
use bevy::prelude::*;

use crate::land_physics::{DeadTree, TerrainGround, TreeHome, tree_body};

use super::{EffectKind, SpellCast, SpellEffect, SpellKind, damage_target, lightning::Damageable};

pub(super) const RAIN_RADIUS: f32 = 30.0;
const MAX_TREE_SCALE: f32 = 1.65;
const SAPLING_SCALE: f32 = 0.28;
const MIN_TREE_SPACING: f32 = 5.0;
const SAPLINGS_PER_CAST: usize = 3;

#[derive(Component)]
pub(super) struct Growing {
    from: f32,
    to: f32,
    timer: Timer,
}

impl Growing {
    fn new(from: f32, to: f32) -> Self {
        Self {
            from,
            to,
            timer: Timer::from_seconds(1.25, TimerMode::Once),
        }
    }
}

pub(super) fn water_trees(
    mut commands: Commands,
    mut casts: MessageReader<SpellCast>,
    mut trees: Query<(
        Entity,
        &Position,
        &Transform,
        &RigidBody,
        &mut TreeHome,
        Has<DeadTree>,
    )>,
    children: Query<&Children>,
    models: Query<(&Mesh3d, &MeshMaterial3d<StandardMaterial>, &Transform)>,
    vitality: Query<&Damageable>,
    ground: Query<(), With<TerrainGround>>,
    spatial: SpatialQuery,
    mut effects: MessageWriter<SpellEffect>,
) {
    let mut planted = Vec::new();
    for cast in casts.read().filter(|cast| cast.kind == SpellKind::Rain) {
        effects.write(SpellEffect {
            kind: EffectKind::Rain,
            position: cast.target,
            direction: Vec3::Y,
        });
        let mut occupied = Vec::new();
        let mut parents = Vec::new();
        for (tree, position, transform, body, mut home, dead) in &mut trees {
            let root = home.transform.translation;
            occupied.push(root);
            if dead || !(in_rain(root, cast.target) || in_rain(position.0, cast.target)) {
                continue;
            }
            let mut tree_commands = commands.entity(tree);
            let from = transform.scale.x;
            let to = (home.transform.scale.x + 0.17).min(MAX_TREE_SCALE);
            home.transform.scale = Vec3::splat(to);
            if *body == RigidBody::Dynamic {
                let upright = home.transform.with_scale(Vec3::splat(from));
                tree_commands
                    .insert((
                        RigidBody::Static,
                        upright,
                        Position(root),
                        Rotation(upright.rotation),
                        LinearVelocity::ZERO,
                        AngularVelocity::ZERO,
                    ))
                    .remove::<Sleeping>();
            }
            if to > from {
                tree_commands.insert(Growing::new(from, to));
            }
            if to > from || *body == RigidBody::Dynamic {
                effects.write(SpellEffect {
                    kind: EffectKind::RestoredTree,
                    position: root,
                    direction: Vec3::Y,
                });
            }
            if to > 0.72 && in_rain(root, cast.target) {
                parents.push((tree, *home));
            }
        }

        occupied.extend(planted.iter().copied());
        parents.sort_by(|(_, a), (_, b)| {
            a.transform
                .translation
                .distance_squared(cast.target)
                .total_cmp(&b.transform.translation.distance_squared(cast.target))
        });
        let mut spawned = 0;
        for (tree, home) in parents.into_iter().take(12) {
            let Ok(parts) = children.get(tree) else {
                continue;
            };
            let visuals: Vec<_> = models
                .iter_many(parts.iter())
                .filter_map(Result::ok)
                .map(|(mesh, material, transform)| (mesh.clone(), material.clone(), *transform))
                .collect();
            if visuals.is_empty() {
                continue;
            }
            let root = home.transform.translation;
            let phase = (tree.index().index() as f32 * 0.33) % std::f32::consts::TAU;
            let point = (0..8).find_map(|sample| {
                let angle = phase + 2.4 * sample as f32;
                let step = 7.0 + 1.4 * sample as f32;
                let above = root + Vec3::new(angle.cos() * step, 55.0, angle.sin() * step);
                let hit = spatial.cast_ray_predicate(
                    above,
                    Dir3::NEG_Y,
                    110.0,
                    false,
                    &SpatialQueryFilter::default(),
                    &|entity| ground.contains(entity),
                )?;
                let point = above - Vec3::Y * hit.distance;
                let space = occupied.iter().all(|other| {
                    other.xz().distance_squared(point.xz()) >= MIN_TREE_SPACING.powi(2)
                });
                (hit.normal.y > 0.62 && point.y > 0.6 && in_rain(point, cast.target) && space)
                    .then_some((point, angle))
            });
            let Some((point, angle)) = point else {
                continue;
            };
            let home_pose = Transform::from_translation(point)
                .with_rotation(Quat::from_rotation_y(angle))
                .with_scale(Vec3::splat(SAPLING_SCALE));
            let mut sapling = commands.spawn(tree_body(home.height, home.radius, home_pose));
            sapling.insert(Growing::new(0.10, SAPLING_SCALE));
            if let Ok(source) = vitality.get(tree) {
                let (min, max) = source.bounds();
                damage_target(&mut sapling, min, max, true, 88.0);
            }
            sapling.with_children(|seedling| {
                for (mesh, material, transform) in visuals {
                    seedling.spawn((mesh, material, transform));
                }
            });
            effects.write(SpellEffect {
                kind: EffectKind::RestoredTree,
                position: point,
                direction: Vec3::Y,
            });
            occupied.push(point);
            planted.push(point);
            spawned += 1;
            if spawned == SAPLINGS_PER_CAST {
                break;
            }
        }
    }
}

fn in_rain(position: Vec3, center: Vec3) -> bool {
    position.xz().distance_squared(center.xz()) <= RAIN_RADIUS.powi(2)
        && (position.y - center.y).abs() <= RAIN_RADIUS
}

pub(super) fn animate_growth(
    mut commands: Commands,
    time: Res<Time>,
    mut trees: Query<(Entity, &mut Transform, &mut Growing)>,
) {
    for (tree, mut transform, mut growth) in &mut trees {
        growth.timer.tick(time.delta());
        let elapsed = growth.timer.fraction();
        let eased = elapsed * elapsed * (3.0 - 2.0 * elapsed);
        transform.scale = Vec3::splat(growth.from.lerp(growth.to, eased));
        if growth.timer.is_finished() {
            commands.entity(tree).remove::<Growing>();
        }
    }
}

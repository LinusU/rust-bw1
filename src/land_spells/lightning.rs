use avian3d::prelude::*;
use bevy::{ecs::system::EntityCommands, prelude::*};

use super::{EffectKind, SpellCast, SpellEffect, SpellKind, rain::RAIN_RADIUS, wards::Ward};
use crate::land_physics::{DeadTree, KnockableTree, ProjectileLayer, TerrainGround, topple_tree};
use crate::land_villages::VillageBuilding;

const STRIKE_DAMAGE: f32 = 46.0;
const BURN_SECONDS: f32 = 4.0;
const BURN_DAMAGE_PER_SECOND: f32 = 12.0;

pub(super) struct LightningPlugin;

impl Plugin for LightningPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<LightningArc>()
            .add_message::<FirePulse>()
            .add_systems(
                Update,
                (
                    strike,
                    douse_fires,
                    burn,
                    collapse,
                    finish_destruction,
                    show_damage,
                )
                    .chain(),
            );
    }
}

#[derive(Clone, Copy, Message)]
pub(super) struct LightningArc {
    pub(super) from: Vec3,
    pub(super) to: Vec3,
}

#[derive(Clone, Copy, Message)]
pub(super) struct FirePulse {
    pub(super) at: Vec3,
    pub(super) size: f32,
}

#[derive(Component)]
pub(super) struct LightningAim(Entity);

#[derive(Component)]
pub(super) struct Damageable {
    pub(super) health: f32,
    max_health: f32,
    timber: bool,
    local_center: Vec3,
    half_size: Vec3,
    charred: bool,
}

impl Damageable {
    pub(super) fn bounds(&self) -> (Vec3, Vec3) {
        (
            self.local_center - self.half_size,
            self.local_center + self.half_size,
        )
    }

    fn height(&self) -> f32 {
        self.half_size.y * 2.0
    }
}

#[derive(Component)]
pub(crate) struct Burning {
    left: f32,
    damage_per_second: f32,
    embers: Timer,
}

impl Burning {
    pub(crate) fn new(structure: bool) -> Self {
        Self {
            left: if structure { 21.0 } else { BURN_SECONDS },
            damage_per_second: if structure {
                3.2
            } else {
                BURN_DAMAGE_PER_SECOND
            },
            embers: Timer::from_seconds(0.28, TimerMode::Repeating),
        }
    }
}

#[derive(Component)]
struct Destroyed;

#[derive(Component)]
struct Collapse {
    start: Transform,
    drop: f32,
    timer: Timer,
}

#[derive(Component)]
struct OriginalMaterial {
    handle: Handle<StandardMaterial>,
    stage: u8,
}

pub(crate) fn damage_target(
    entity: &mut EntityCommands,
    min: Vec3,
    max: Vec3,
    timber: bool,
    health: f32,
) {
    let size = (max - min).max(Vec3::splat(0.1));
    let center = (min + max) * 0.5;
    let owner = entity.id();
    entity.insert(Damageable {
        health,
        max_health: health,
        timber,
        local_center: center,
        half_size: size * 0.5,
        charred: false,
    });
    entity.with_children(|target| {
        // Aiming volumes have no contact response or mass, even on a falling tree.
        target.spawn((
            LightningAim(owner),
            Transform::from_translation(center),
            Collider::cuboid(size.x, size.y, size.z),
            ColliderDensity(0.0),
            CollisionLayers::new(ProjectileLayer::LightningAim, LayerMask::NONE),
        ));
    });
}

fn strike(
    mut commands: Commands,
    mut casts: MessageReader<SpellCast>,
    spatial: SpatialQuery,
    ground: Query<(), With<TerrainGround>>,
    aim: Query<&LightningAim>,
    wards: Query<&Ward>,
    mut targets: Query<(
        &mut Damageable,
        Option<&Burning>,
        &GlobalTransform,
        Has<KnockableTree>,
        Has<VillageBuilding>,
    )>,
    mut arcs: MessageWriter<LightningArc>,
    mut embers: MessageWriter<FirePulse>,
    mut effects: MessageWriter<SpellEffect>,
) {
    for cast in casts
        .read()
        .filter(|cast| cast.kind == SpellKind::Lightning)
    {
        let Ok(direction) = Dir3::new(cast.direction) else {
            continue;
        };
        let Some(hit) = spatial.cast_ray_predicate(
            cast.origin,
            direction,
            2500.0,
            false,
            &SpatialQueryFilter::default(),
            &|entity| {
                ground.contains(entity)
                    || aim.contains(entity)
                    || matches!(wards.get(entity), Ok(Ward::Magical))
            },
        ) else {
            continue;
        };
        let point = cast.origin + direction * hit.distance;
        let sideways = direction.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        // A lateral offset keeps the bolt visible from the aiming camera.
        let from = cast.origin
            + direction * (hit.distance * 0.18).min(12.0)
            + sideways * (hit.distance * 0.13).min(35.0)
            + Vec3::Y * (hit.distance * 0.06).min(16.0);
        if matches!(wards.get(hit.entity), Ok(Ward::Magical)) {
            effects.write(SpellEffect {
                kind: EffectKind::SpellWardImpact,
                position: point,
                direction: hit.normal,
            });
        }
        let Ok(&LightningAim(owner)) = aim.get(hit.entity) else {
            arcs.write(LightningArc { from, to: point });
            continue;
        };
        let Ok((mut target, burning, transform, tree, structure)) = targets.get_mut(owner) else {
            arcs.write(LightningArc { from, to: point });
            continue;
        };
        let point = if tree {
            // Tighten the visual strike to the trunk after the canopy volume
            // identifies the tree, keeping the height that the player aimed at.
            let local = transform.affine().inverse().transform_point3(point);
            let height = local.y.clamp(
                target.local_center.y - target.half_size.y * 0.76,
                target.local_center.y + target.half_size.y * 0.82,
            );
            transform.transform_point(target.local_center.with_y(height))
        } else {
            point
        };
        arcs.write(LightningArc { from, to: point });
        if target.health <= 0.0 {
            continue;
        }
        target.health = (target.health - STRIKE_DAMAGE).max(0.0);
        if target.timber {
            target.charred = true;
            if burning.is_none() {
                embers.write(FirePulse {
                    at: point,
                    size: flame_size(target.height()),
                });
            }
            commands.entity(owner).insert(Burning::new(structure));
        }
    }
}

fn douse_fires(
    mut commands: Commands,
    mut casts: MessageReader<SpellCast>,
    fires: Query<(Entity, &GlobalTransform), With<Burning>>,
) {
    for cast in casts.read().filter(|cast| cast.kind == SpellKind::Rain) {
        for (entity, transform) in &fires {
            let offset = transform.translation() - cast.target;
            if offset.xz().length_squared() <= RAIN_RADIUS * RAIN_RADIUS
                && offset.y.abs() <= RAIN_RADIUS
            {
                commands.entity(entity).remove::<Burning>();
            }
        }
    }
}

fn burn(
    mut commands: Commands,
    time: Res<Time>,
    mut fires: Query<(Entity, &mut Burning, &mut Damageable, &GlobalTransform)>,
    mut embers: MessageWriter<FirePulse>,
) {
    for (entity, mut burning, mut target, transform) in &mut fires {
        let seconds = time.delta_secs().min(burning.left);
        burning.left -= seconds;
        if target.health > 0.0 {
            target.health = (target.health - burning.damage_per_second * seconds).max(0.0);
        }
        if burning.embers.tick(time.delta()).just_finished() {
            let at =
                transform.transform_point(target.local_center - Vec3::Y * (target.height() * 0.22));
            embers.write(FirePulse {
                at,
                size: flame_size(target.height()),
            });
        }
        if burning.left <= 0.0 {
            commands.entity(entity).remove::<Burning>();
        }
    }
}

fn flame_size(height: f32) -> f32 {
    (height * 0.27).clamp(0.9, 4.5)
}

fn finish_destruction(
    mut commands: Commands,
    targets: Query<
        (
            Entity,
            &Damageable,
            &Transform,
            &Children,
            Has<KnockableTree>,
            Option<&RigidBody>,
        ),
        (Changed<Damageable>, Without<Destroyed>),
    >,
    aim: Query<(), With<LightningAim>>,
) {
    for (entity, target, transform, children, tree, body) in &targets {
        if target.health > 0.0 {
            continue;
        }
        for child in children.iter().filter(|&child| aim.contains(child)) {
            commands.entity(child).despawn();
        }
        let mut actor = commands.entity(entity);
        actor.insert(Destroyed);
        if tree {
            actor.insert(DeadTree);
            if body == Some(&RigidBody::Static) {
                let direction = (*transform.right())
                    .with_y(0.0)
                    .try_normalize()
                    .unwrap_or(Vec3::X);
                topple_tree(&mut actor, direction, 6.0);
            }
        } else {
            actor.insert(Collapse {
                start: *transform,
                drop: target.height() * transform.scale.y,
                timer: Timer::from_seconds(0.85, TimerMode::Once),
            });
        }
    }
}

fn collapse(
    mut commands: Commands,
    time: Res<Time>,
    mut buildings: Query<(Entity, &mut Transform, &mut Collapse)>,
) {
    for (entity, mut transform, mut collapse) in &mut buildings {
        let amount = collapse.timer.tick(time.delta()).fraction().powi(2);
        transform.translation = collapse.start.translation - Vec3::Y * (collapse.drop * amount);
        transform.rotation = collapse.start.rotation * Quat::from_rotation_z(amount * 0.26);
        if collapse.timer.is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

fn show_damage(
    mut commands: Commands,
    targets: Query<(&Damageable, &Children), Changed<Damageable>>,
    mut props: Query<(
        &mut MeshMaterial3d<StandardMaterial>,
        Option<&mut OriginalMaterial>,
    )>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(mut materials) = materials else {
        return;
    };
    for (target, children) in &targets {
        let fraction = target.health / target.max_health;
        if fraction >= 1.0 {
            continue;
        }
        let stage = if target.charred {
            if fraction > 0.5 { 2 } else { 3 }
        } else {
            1
        };
        let shade = match stage {
            1 => 0.80,
            2 => 0.55,
            _ => 0.28,
        };
        for child in children.iter() {
            let Ok((mut material, original)) = props.get_mut(child) else {
                continue;
            };
            let source = if let Some(mut original) = original {
                if original.stage == stage {
                    continue;
                }
                original.stage = stage;
                original.handle.clone()
            } else {
                let source = material.0.clone();
                commands.entity(child).insert(OriginalMaterial {
                    handle: source.clone(),
                    stage,
                });
                source
            };
            if let Some(mut shaded) = materials.get(&source).cloned() {
                let c = shaded.base_color.to_linear();
                shaded.base_color =
                    Color::linear_rgba(c.red * shade, c.green * shade, c.blue * shade, c.alpha);
                material.0 = materials.add(shaded);
            }
        }
    }
}

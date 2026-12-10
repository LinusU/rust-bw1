mod ground;
mod throwing;

#[cfg(test)]
mod tests;

pub(crate) use ground::TerrainColliderBuilder;
pub(crate) use throwing::ThrowControlsPlugin;

use avian3d::prelude::*;
use bevy::{ecs::system::EntityCommands, prelude::*};

pub(crate) struct LandPhysicsPlugin;

#[derive(Clone, Debug, Hash, PartialEq, Eq, SystemSet)]
pub(crate) struct RockImpacts;

#[derive(Clone, Copy, Default, PhysicsLayer)]
pub(crate) enum ProjectileLayer {
    #[default]
    World,
    Rock,
    Fireball,
    ProtectiveShell,
    SpellWard,
    LightningAim,
}

impl Plugin for LandPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(PhysicsPlugins::default())
            .add_message::<ThrowRock>()
            .add_systems(Update, (launch_rocks, remove_old_rocks))
            .add_systems(
                FixedPostUpdate,
                knock_over_trees
                    .in_set(PhysicsSystems::Last)
                    .in_set(RockImpacts),
            );
    }
}

#[derive(Component)]
pub(crate) struct KnockableTree;

#[derive(Component)]
pub(crate) struct TerrainGround;

#[derive(Component)]
pub(crate) struct DeadTree;

#[derive(Component, Clone, Copy)]
pub(crate) struct TreeHome {
    pub(crate) transform: Transform,
    pub(crate) height: f32,
    pub(crate) radius: f32,
}

#[derive(Component)]
pub(crate) struct ThrownRock;

#[derive(Component)]
struct RockLifetime(Timer);

#[derive(Clone, Copy, Message)]
pub(crate) struct ThrowRock {
    pub(crate) position: Vec3,
    pub(crate) velocity: Vec3,
    pub(crate) angular_velocity: Vec3,
}

#[derive(Resource)]
pub(crate) struct RockModel {
    pub parts: Vec<(Handle<Mesh>, Handle<StandardMaterial>)>,
    pub collider: Collider,
    pub visual: Transform,
}

pub(crate) fn tree_body(height: f32, radius: f32, home: Transform) -> impl Bundle {
    let trunk = Collider::compound(vec![(
        Vec3::Y * (height * 0.5),
        Quat::IDENTITY,
        Collider::cylinder(radius, height),
    )]);
    (
        KnockableTree,
        RigidBody::Static,
        trunk,
        ColliderDensity(150.0),
        Friction::new(0.75),
        AngularDamping(0.18),
        TreeHome {
            transform: home,
            height,
            radius,
        },
        home,
        Visibility::default(),
    )
}

fn rock_body(collider: Collider, shot: ThrowRock) -> impl Bundle {
    (
        ThrownRock,
        RigidBody::Dynamic,
        collider,
        CollisionLayers::new(
            ProjectileLayer::Rock,
            [
                ProjectileLayer::World,
                ProjectileLayer::Rock,
                ProjectileLayer::Fireball,
                ProjectileLayer::ProtectiveShell,
            ],
        ),
        ColliderDensity(2200.0),
        CollisionEventsEnabled,
        SweptCcd::default(),
        Friction::new(0.64),
        Restitution::new(0.17),
        AngularDamping(0.12),
        LinearVelocity(shot.velocity),
        AngularVelocity(shot.angular_velocity),
        Transform::from_translation(shot.position),
    )
}

fn launch_rocks(
    mut commands: Commands,
    mut throws: MessageReader<ThrowRock>,
    model: Option<Res<RockModel>>,
) {
    let Some(model) = model else {
        return;
    };
    for &shot in throws.read() {
        spawn_rock(&mut commands, &model, shot);
    }
}

pub(crate) fn spawn_rock<'a>(
    commands: &'a mut Commands,
    model: &RockModel,
    shot: ThrowRock,
) -> EntityCommands<'a> {
    let mut rock = commands.spawn((
        rock_body(model.collider.clone(), shot),
        Visibility::default(),
        RockLifetime(Timer::from_seconds(60.0, TimerMode::Once)),
    ));
    rock.with_children(|parts| {
        for (mesh, material) in &model.parts {
            parts.spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                model.visual,
            ));
        }
    });
    rock
}

pub(crate) fn topple_tree(tree: &mut EntityCommands, direction: Vec3, speed: f32) {
    tree.insert((
        RigidBody::Dynamic,
        LinearVelocity(direction * (speed * 0.25).min(7.0) + Vec3::Y * 0.4),
        AngularVelocity(Vec3::Y.cross(direction) * (speed * 0.3).clamp(0.8, 3.6)),
    ));
}

fn knock_over_trees(
    mut commands: Commands,
    mut events: MessageReader<CollisionStart>,
    contacts: Res<ContactGraph>,
    trees: Query<&RigidBody, With<KnockableTree>>,
    mut rocks: Query<(&mut LinearVelocity, &ComputedMass), With<ThrownRock>>,
    mut knocked: Local<Vec<Entity>>,
) {
    knocked.clear();
    for event in events.read() {
        let (Some(first), Some(second)) = (event.body1, event.body2) else {
            continue;
        };
        let (rock, tree) = if rocks.contains(first) {
            (first, second)
        } else {
            (second, first)
        };
        if !matches!(trees.get(tree), Ok(RigidBody::Static)) || knocked.contains(&tree) {
            continue;
        }
        let Ok((mut velocity, mass)) = rocks.get_mut(rock) else {
            continue;
        };
        let Some((_, contact)) = contacts.get(event.collider1, event.collider2) else {
            continue;
        };
        // Contact normals point from the first collider toward the second.
        let mut impulse = contact.total_normal_impulse();
        if contact.body1 == Some(tree) {
            impulse = -impulse;
        }
        let push = Vec3::new(impulse.x, 0.0, impulse.z) / mass.value();
        let speed = push.length();
        if !speed.is_finite() || speed < 1.0 {
            continue;
        }
        let direction = push / speed;
        // The solver just hit an anchored trunk. Give some of that lost momentum
        // back to the rock as the roots give way, so it can keep rolling downhill.
        velocity.0 += push * 0.70;
        topple_tree(&mut commands.entity(tree), direction, speed);
        knocked.push(tree);
    }
}

fn remove_old_rocks(
    mut commands: Commands,
    time: Res<Time>,
    mut rocks: Query<(Entity, &Transform, &mut RockLifetime)>,
) {
    for (entity, transform, mut lifetime) in &mut rocks {
        if lifetime.0.tick(time.delta()).is_finished() || transform.translation.y < -50.0 {
            commands.entity(entity).despawn();
        }
    }
}

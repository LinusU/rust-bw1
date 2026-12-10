use avian3d::prelude::*;
use bevy::{
    ecs::message::{MessageCursor, Messages},
    prelude::*,
    time::TimeUpdateStrategy,
};

use crate::land_physics::{
    LandPhysicsPlugin, RockModel, TerrainGround, ThrowRock, ThrownRock, TreeHome, tree_body,
};

use super::{
    EffectKind, SpellCast, SpellEffect, SpellGameplayPlugin, SpellKind, SpellProjectile,
    lightning::{Burning, Damageable, LightningArc, damage_target},
};

fn scene(ground_height: f32) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        LandPhysicsPlugin,
        SpellGameplayPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
    .insert_resource(RockModel {
        parts: Vec::new(),
        collider: Collider::sphere(0.55),
        visual: Transform::IDENTITY,
    });
    app.finish();
    app.cleanup();
    app.world_mut().spawn((
        TerrainGround,
        RigidBody::Static,
        Collider::cuboid(512.0, 1.0, 512.0),
        Transform::from_xyz(0.0, ground_height - 0.5, 0.0),
    ));
    app
}

fn cast(app: &mut App, kind: SpellKind) {
    app.world_mut().write_message(SpellCast {
        kind,
        target: Vec3::ZERO,
        direction: Vec3::X,
        origin: Vec3::Y * 10.0,
    });
}

#[test]
fn gale_pushes_nearby_bodies_and_rain_restores_the_original_tree_transform() {
    let mut app = scene(0.0);
    let home = Transform::from_xyz(5.0, 0.0, 5.0)
        .with_rotation(Quat::from_rotation_y(0.45))
        .with_scale(Vec3::splat(1.2));
    let tree = app.world_mut().spawn(tree_body(4.0, 0.4, home)).id();
    let far_tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(90.0, 0.0, 5.0)))
        .id();
    for x in [5.0, 90.0] {
        app.world_mut().write_message(ThrowRock {
            position: Vec3::new(x, 2.0, -5.0),
            velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
        });
    }
    app.update();
    let world = app.world_mut();
    let mut rocks = world
        .query_filtered::<(Entity, &Transform), With<ThrownRock>>()
        .iter(world)
        .map(|(entity, transform)| (entity, transform.translation.x))
        .collect::<Vec<_>>();
    rocks.sort_by(|first, second| first.1.total_cmp(&second.1));
    let [(near_rock, _), (far_rock, _)] = rocks.as_slice() else {
        panic!("expected the two thrown rocks, found {}", rocks.len());
    };

    cast(&mut app, SpellKind::Gale);
    for _ in 0..24 {
        app.update();
    }
    let world = app.world();
    assert_eq!(world.get::<RigidBody>(tree), Some(&RigidBody::Dynamic));
    assert_eq!(world.get::<RigidBody>(far_tree), Some(&RigidBody::Static));
    assert!((world.get::<Position>(tree).unwrap().0 - home.translation).length() > 0.1);
    assert!(
        world
            .get::<LinearVelocity>(*near_rock)
            .unwrap()
            .0
            .xz()
            .length()
            > 1.0
    );
    assert!(
        world
            .get::<LinearVelocity>(*far_rock)
            .unwrap()
            .0
            .xz()
            .length()
            < 0.1
    );

    app.world_mut()
        .entity_mut(far_tree)
        .insert(RigidBody::Dynamic);
    cast(&mut app, SpellKind::Rain);
    for _ in 0..5 {
        app.update();
    }
    let world = app.world();
    let restored = world.get::<Transform>(tree).unwrap();
    assert_eq!(world.get::<RigidBody>(tree), Some(&RigidBody::Static));
    assert_eq!(world.get::<RigidBody>(far_tree), Some(&RigidBody::Dynamic));
    assert!(restored.translation.abs_diff_eq(home.translation, 1e-4));
    assert!(restored.rotation.dot(home.rotation).abs() > 0.99999);
    assert!(
        world
            .get::<Position>(tree)
            .unwrap()
            .0
            .abs_diff_eq(home.translation, 1e-4)
    );
    assert_eq!(world.get::<LinearVelocity>(tree).unwrap().0, Vec3::ZERO);
    assert_eq!(world.get::<AngularVelocity>(tree).unwrap().0, Vec3::ZERO);
}

#[test]
fn rain_grows_a_living_tree_and_plants_a_sapling_on_dry_terrain() {
    let mut app = scene(2.0);
    let source_pose = Transform::from_xyz(5.0, 2.0, 5.0);
    let visual_pose = Transform::from_xyz(0.0, 0.0, 0.2);
    let source = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, source_pose))
        .with_children(|parts| {
            parts.spawn((
                Mesh3d::default(),
                MeshMaterial3d::<StandardMaterial>::default(),
                visual_pose,
            ));
        })
        .id();
    app.update();
    cast(&mut app, SpellKind::Rain);
    for _ in 0..110 {
        app.update();
    }

    let world = app.world_mut();
    let source_transform = world.get::<Transform>(source).unwrap();
    assert!(source_transform.scale.abs_diff_eq(Vec3::splat(1.17), 1e-4));
    assert!(
        world
            .get::<Collider>(source)
            .unwrap()
            .scale()
            .abs_diff_eq(source_transform.scale, 1e-4)
    );

    let saplings = world
        .query::<(Entity, &TreeHome, &Transform, &Collider, &Children)>()
        .iter(world)
        .filter(|(entity, _, _, _, _)| *entity != source)
        .collect::<Vec<_>>();
    let [(_, sapling_home, sapling_pose, sapling_collider, sapling_parts)] = saplings.as_slice()
    else {
        panic!("expected one sapling, found {}", saplings.len());
    };
    assert!((sapling_pose.translation.y - 2.0).abs() < 1e-4);
    assert!(sapling_pose.translation.distance(source_pose.translation) >= 5.0);
    assert!(sapling_pose.scale.abs_diff_eq(Vec3::splat(0.28), 1e-4));
    assert!(
        sapling_collider
            .scale()
            .abs_diff_eq(sapling_home.transform.scale, 1e-4)
    );
    assert_eq!(sapling_parts.len(), 1);
    let child = sapling_parts[0];
    assert!(world.get::<Mesh3d>(child).is_some());
    assert_eq!(world.get::<Transform>(child), Some(&visual_pose));
}

#[test]
fn starfall_waits_for_a_collision_and_applies_one_local_impact() {
    let mut app = scene(0.0);
    let near_tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(7.0, 0.0, 5.0)))
        .id();
    let far_tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(90.0, 0.0, 5.0)))
        .id();
    let mut effects = MessageCursor::<SpellEffect>::default();
    let mut impacts = Vec::new();

    cast(&mut app, SpellKind::Starfall);
    for tick in 0..160 {
        app.update();
        let world = app.world();
        impacts.extend(
            effects
                .read(world.resource::<Messages<SpellEffect>>())
                .filter(|effect| effect.kind == EffectKind::Impact)
                .map(|effect| effect.position),
        );
        if tick == 10 {
            assert!(impacts.is_empty(), "the rock should still be descending");
            assert_eq!(world.get::<RigidBody>(near_tree), Some(&RigidBody::Static));
        }
    }

    assert_eq!(impacts.len(), 1, "Starfall should trigger one impact");
    assert!(impacts[0].length() < 3.0, "impact should be at the target");
    assert_eq!(
        app.world().get::<RigidBody>(near_tree),
        Some(&RigidBody::Dynamic)
    );
    assert_eq!(
        app.world().get::<RigidBody>(far_tree),
        Some(&RigidBody::Static)
    );
}

#[test]
fn fireball_flies_from_the_cast_origin_before_impact() {
    let mut app = scene(0.0);
    let tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(8.0, 0.0, 5.0)))
        .id();
    let target = Vec3::ZERO;
    let origin = Vec3::new(-32.0, 24.0, 0.0);
    app.world_mut().write_message(SpellCast {
        kind: SpellKind::Fireball,
        target,
        direction: (target - origin).normalize(),
        origin,
    });
    let mut effects = MessageCursor::<SpellEffect>::default();
    let mut launch = None;
    let mut impacts = Vec::new();
    for tick in 0..160 {
        app.update();
        for effect in effects.read(app.world().resource::<Messages<SpellEffect>>()) {
            match effect.kind {
                EffectKind::FireballLaunch => launch = Some(effect.position),
                EffectKind::FireballImpact => impacts.push(effect.position),
                _ => {}
            }
        }
        if tick == 4 {
            assert!(launch.unwrap().distance(origin) < 8.0);
            assert!(impacts.is_empty(), "the fireball should still be in flight");
            assert_eq!(app.world().get::<RigidBody>(tree), Some(&RigidBody::Static));
        }
    }
    assert_eq!(impacts.len(), 1, "the fireball should impact exactly once");
    assert!(impacts[0].distance(target) < 3.0);
    assert_eq!(
        app.world().get::<RigidBody>(tree),
        Some(&RigidBody::Dynamic)
    );
}

fn throw_test_rock(app: &mut App, origin: Vec3, speed: f32) -> Entity {
    app.world_mut().write_message(ThrowRock {
        position: origin,
        velocity: Vec3::X * speed,
        angular_velocity: Vec3::ZERO,
    });
    app.update();
    let world = app.world_mut();
    world
        .query_filtered::<(Entity, &Transform), With<ThrownRock>>()
        .iter(world)
        .find_map(|(entity, transform)| (transform.translation == origin).then_some(entity))
        .expect("the viewer throw should spawn at the requested origin")
}

fn cast_ward_test_fireball(app: &mut App) {
    let origin = Vec3::new(-45.0, 30.0, 0.0);
    let target = Vec3::ZERO;
    app.world_mut().write_message(SpellCast {
        kind: SpellKind::Fireball,
        target,
        direction: (target - origin).normalize(),
        origin,
    });
}

#[test]
fn protective_shell_stops_boulders_and_starfall_but_passes_fireballs() {
    let mut app = scene(0.0);
    let protected_tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(6.0, 0.0, 5.0)))
        .id();
    cast(&mut app, SpellKind::ProtectiveShell);
    app.update();
    app.update();

    let rock = throw_test_rock(&mut app, Vec3::new(-34.0, 7.0, -3.0), 55.0);
    cast(&mut app, SpellKind::Starfall);
    app.update();
    let world = app.world_mut();
    let meteor = world
        .query_filtered::<Entity, With<SpellProjectile>>()
        .single(world)
        .expect("Starfall should spawn a projectile");
    let mut effects = MessageCursor::<SpellEffect>::default();
    let mut shell_hits = Vec::new();
    let mut meteor_impacts = 0;
    let mut furthest_x = f32::NEG_INFINITY;
    let mut reversed = false;
    let mut nearest_meteor = f32::INFINITY;
    for _ in 0..105 {
        app.update();
        let world = app.world();
        if let Some(position) = world.get::<Position>(rock) {
            furthest_x = furthest_x.max(position.0.x);
        }
        reversed |= world.get::<LinearVelocity>(rock).unwrap().0.x < -1.0;
        let meteor_position = world
            .get::<Position>(meteor)
            .expect("meteor should rebound intact");
        nearest_meteor = nearest_meteor.min(meteor_position.0.distance(Vec3::Y * 6.0));
        for effect in effects.read(world.resource::<Messages<SpellEffect>>()) {
            match effect.kind {
                EffectKind::ShellImpact => shell_hits.push(effect.position),
                EffectKind::Impact => meteor_impacts += 1,
                _ => {}
            }
        }
    }
    assert!(shell_hits.iter().any(|hit| hit.x < -12.0));
    assert!(shell_hits.iter().any(|hit| hit.y > 19.0));
    assert!(
        furthest_x < -12.0,
        "the boulder entered the protected interior"
    );
    assert!(reversed, "the boulder should rebound from the shell");
    assert!(
        nearest_meteor > 14.0,
        "the meteor entered the protected interior"
    );
    assert_eq!(
        meteor_impacts, 0,
        "an intercepted meteor should not burst inside"
    );
    assert_eq!(
        app.world().get::<RigidBody>(protected_tree),
        Some(&RigidBody::Static)
    );

    cast_ward_test_fireball(&mut app);
    let mut fireball_impacts = Vec::new();
    for _ in 0..90 {
        app.update();
        fireball_impacts.extend(
            effects
                .read(app.world().resource::<Messages<SpellEffect>>())
                .filter(|effect| effect.kind == EffectKind::FireballImpact)
                .map(|effect| effect.position),
        );
    }
    assert_eq!(fireball_impacts.len(), 1);
    assert!(fireball_impacts[0].length() < 3.0);
    assert_eq!(
        app.world().get::<RigidBody>(protected_tree),
        Some(&RigidBody::Dynamic)
    );
}

#[test]
fn spell_ward_absorbs_fireballs_but_allows_a_boulder_through() {
    let mut app = scene(0.0);
    let protected_tree = app
        .world_mut()
        .spawn(tree_body(4.0, 0.4, Transform::from_xyz(6.0, 0.0, 5.0)))
        .id();
    cast(&mut app, SpellKind::SpellWard);
    app.update();
    app.update();

    let rock = throw_test_rock(&mut app, Vec3::new(-34.0, 7.0, -3.0), 55.0);
    cast_ward_test_fireball(&mut app);
    let mut effects = MessageCursor::<SpellEffect>::default();
    let mut ward_hits = Vec::new();
    let mut fireball_impacts = 0;
    for _ in 0..90 {
        app.update();
        for effect in effects.read(app.world().resource::<Messages<SpellEffect>>()) {
            match effect.kind {
                EffectKind::SpellWardImpact => ward_hits.push(effect.position),
                EffectKind::FireballImpact => fireball_impacts += 1,
                _ => {}
            }
        }
    }
    assert_eq!(ward_hits.len(), 1);
    assert!(
        ward_hits[0].x < -12.0,
        "the ward should intercept at its surface"
    );
    assert_eq!(fireball_impacts, 0);
    assert_eq!(
        app.world().get::<RigidBody>(protected_tree),
        Some(&RigidBody::Static)
    );
    assert!(app.world().get::<Position>(rock).unwrap().0.x > 4.0);

    let tick_length = app
        .world()
        .resource::<Time<Fixed>>()
        .timestep()
        .as_secs_f32();
    for _ in 0..(16.0 / tick_length).ceil() as usize {
        app.update();
    }
    cast_ward_test_fireball(&mut app);
    for _ in 0..90 {
        app.update();
        fireball_impacts += effects
            .read(app.world().resource::<Messages<SpellEffect>>())
            .filter(|effect| effect.kind == EffectKind::FireballImpact)
            .count();
    }
    assert_eq!(
        fireball_impacts, 1,
        "the expired ward should leave no collider"
    );
}

#[test]
fn protective_shell_has_a_hollow_interior() {
    let mut app = scene(0.0);
    cast(&mut app, SpellKind::ProtectiveShell);
    app.update();
    app.update();
    let rock = throw_test_rock(&mut app, Vec3::Y * 6.0, 40.0);

    for _ in 0..12 {
        app.update();
    }
    let position = app.world().get::<Position>(rock).unwrap().0;
    assert!(
        position.x > 5.0 && position.x < 10.0,
        "a rock should move freely across the shell interior"
    );
    let mut furthest_x = position.x;
    for _ in 0..50 {
        app.update();
        let position = app.world().get::<Position>(rock).unwrap().0;
        furthest_x = furthest_x.max(position.x);
    }
    assert!(
        furthest_x > 12.0 && furthest_x < 16.0,
        "the inner face should block exit at the shell boundary"
    );
}

fn damageable_actor(app: &mut App, position: Vec3, timber: bool) -> Entity {
    let world = app.world_mut();
    let actor = {
        let mut commands = world.commands();
        let mut actor = commands.spawn(Transform::from_translation(position));
        damage_target(
            &mut actor,
            Vec3::new(-1.5, 0.0, -1.5),
            Vec3::new(1.5, 10.0, 1.5),
            timber,
            100.0,
        );
        actor.id()
    };
    world.flush();
    actor
}

fn cast_test_lightning(app: &mut App, origin: Vec3, target: Vec3) {
    app.world_mut().write_message(SpellCast {
        kind: SpellKind::Lightning,
        origin,
        target,
        direction: (target - origin).normalize(),
    });
    app.update();
}

#[test]
fn lightning_hits_the_nearest_actor_and_only_timber_takes_burn_damage() {
    let mut app = scene(0.0);
    let timber = damageable_actor(&mut app, Vec3::new(-8.0, 0.0, -5.0), true);
    let obscured = damageable_actor(&mut app, Vec3::new(8.0, 0.0, -5.0), true);
    let stone = damageable_actor(&mut app, Vec3::new(-8.0, 0.0, 5.0), false);
    app.update();
    app.update();

    let origin = Vec3::new(-36.0, 14.0, -5.0);
    let target = Vec3::new(36.0, 0.0, -5.0);
    cast_test_lightning(&mut app, origin, target);
    let world = app.world();
    let mut arcs = MessageCursor::<LightningArc>::default();
    let arc = arcs
        .read(world.resource::<Messages<LightningArc>>())
        .next()
        .unwrap();
    let front_face = origin.lerp(target, (-9.5 - origin.x) / (target.x - origin.x));
    assert!(
        arc.to.abs_diff_eq(front_face, 0.1),
        "bolt ended at {:?}",
        arc.to
    );
    let timber_after_hit = world.get::<Damageable>(timber).unwrap().health;
    assert!((timber_after_hit - 54.0).abs() < 1.0);
    assert!(world.get::<Burning>(timber).is_some());
    assert_eq!(world.get::<Damageable>(obscured).unwrap().health, 100.0);

    cast_test_lightning(
        &mut app,
        Vec3::new(-36.0, 14.0, 5.0),
        Vec3::new(36.0, 0.0, 5.0),
    );
    let world = app.world();
    let stone_after_hit = world.get::<Damageable>(stone).unwrap().health;
    assert_eq!(stone_after_hit, 54.0);
    assert!(world.get::<Burning>(stone).is_none());

    for _ in 0..70 {
        app.update();
    }
    let world = app.world();
    let timber_after_burning = world.get::<Damageable>(timber).unwrap().health;
    assert!(timber_after_burning < timber_after_hit - 1.0);
    assert_eq!(
        world.get::<Damageable>(stone).unwrap().health,
        stone_after_hit
    );
    assert_eq!(world.get::<Damageable>(obscured).unwrap().health, 100.0);

    cast(&mut app, SpellKind::Rain);
    for _ in 0..10 {
        app.update();
    }
    let world = app.world();
    assert!(world.get::<Burning>(timber).is_none());
    assert_eq!(
        world.get::<Damageable>(timber).unwrap().health,
        timber_after_burning
    );
}

#[test]
fn spell_ward_stops_lightning_before_it_reaches_the_protected_actor() {
    let mut app = scene(0.0);
    let actor = damageable_actor(&mut app, Vec3::ZERO, true);
    cast(&mut app, SpellKind::SpellWard);
    app.update();
    app.update();

    let mut effects = MessageCursor::<SpellEffect>::default();
    cast_test_lightning(
        &mut app,
        Vec3::new(-36.0, 12.0, 0.0),
        Vec3::new(12.0, 0.0, 0.0),
    );
    let world = app.world();
    let hits = effects
        .read(world.resource::<Messages<SpellEffect>>())
        .filter(|effect| effect.kind == EffectKind::SpellWardImpact)
        .collect::<Vec<_>>();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].position.x < -12.0);
    let mut arcs = MessageCursor::<LightningArc>::default();
    let arc = arcs
        .read(world.resource::<Messages<LightningArc>>())
        .next()
        .unwrap();
    assert!(arc.to.abs_diff_eq(hits[0].position, 0.1));
    assert_eq!(world.get::<Damageable>(actor).unwrap().health, 100.0);
    assert!(world.get::<Burning>(actor).is_none());
}

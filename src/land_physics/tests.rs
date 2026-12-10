use avian3d::prelude::*;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    time::TimeUpdateStrategy,
};

use super::{
    LandPhysicsPlugin, RockModel, TerrainColliderBuilder, ThrowRock, ThrownRock, tree_body,
};

#[test]
fn thrown_rock_rolls_down_terrain_and_knocks_over_only_the_tree_it_hits() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, LandPhysicsPlugin))
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
    app.finish();
    app.cleanup();

    let terrain_height = |x: f32| 2.0 - 0.2 * x;
    let mut terrain_collider = TerrainColliderBuilder::default();
    for (left, right) in [(-16.0, -4.0), (-4.0, 72.0)] {
        let block = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD,
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [left, terrain_height(left), -16.0],
                [left, terrain_height(left), 16.0],
                [right, terrain_height(right), -16.0],
                [right, terrain_height(right), 16.0],
            ],
        )
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 1, 3, 2]));
        terrain_collider.add_block(&block);
    }
    let terrain = app
        .world_mut()
        .spawn((
            RigidBody::Static,
            terrain_collider.build().unwrap(),
            Transform::IDENTITY,
        ))
        .id();

    let mut tree = |z| {
        app.world_mut()
            .spawn(tree_body(
                3.5,
                0.35,
                Transform::from_xyz(0.0, terrain_height(0.0), z),
            ))
            .id()
    };
    let hit_tree = tree(0.0);
    let other_tree = tree(5.0);

    let rock_start = Vec3::new(-8.0, terrain_height(-8.0) + 1.0, 0.0);
    app.insert_resource(RockModel {
        parts: Vec::new(),
        collider: Collider::sphere(0.55),
        visual: Transform::IDENTITY,
    });
    app.world_mut().write_message(ThrowRock {
        position: rock_start,
        velocity: Vec3::X * 14.0,
        angular_velocity: Vec3::ZERO,
    });
    app.update();
    let world = app.world_mut();
    let rock = world
        .query_filtered::<Entity, With<ThrownRock>>()
        .single(world)
        .unwrap();

    let mut rolled = false;
    let mut tipped = false;
    for _ in 0..180 {
        app.update();
        let world = app.world();
        let position = world.get::<Position>(rock).unwrap().0;
        let terrain_gap = position.y - terrain_height(position.x);
        assert!(
            terrain_gap > 0.15,
            "rock tunnelled through terrain at {position:?}"
        );
        rolled |= world.get::<AngularVelocity>(rock).unwrap().0.length() > 0.5;
        let inclination = world.get::<Rotation>(hit_tree).unwrap().0 * Vec3::Y;
        tipped |= inclination.dot(Vec3::Y) < 0.5;
    }

    let world = app.world();
    let rock_position = world.get::<Position>(rock).unwrap().0;
    assert!(rolled, "terrain contact should make the rock rotate");
    assert!(rock_position.x > 0.0 && rock_position.y < rock_start.y - 0.75);
    assert_eq!(world.get::<RigidBody>(hit_tree), Some(&RigidBody::Dynamic));
    assert!(tipped, "the hit tree should visibly topple");
    assert_eq!(world.get::<RigidBody>(other_tree), Some(&RigidBody::Static));
    assert_eq!(world.get::<Position>(terrain).unwrap().0, Vec3::ZERO);
}

use std::{env, path::PathBuf, sync::Arc};

use avian3d::prelude::{AngularVelocity, Position, RigidBody, Rotation};
use bevy::{prelude::*, time::TimeUpdateStrategy};

use crate::land_physics::{KnockableTree, ThrowRock, ThrownRock};

use super::{
    CampaignLand, LandPhysicsPlugin, LandProps, LandSurface, Landscape, SceneClock,
    SkinnedMeshInverseBindposes, TerrainSource, overview, setup_land, world_position,
};

#[test]
#[ignore = "requires RUST_BW1_LAND2_INSTALL pointing to a retail installation"]
fn real_land2_rock_topples_trees() {
    let install = PathBuf::from(env::var_os("RUST_BW1_LAND2_INSTALL").unwrap());
    let land = CampaignLand::parse("Land2".as_ref()).unwrap();
    let landscape = Landscape::read(&land.landscape_path(&install)).unwrap();
    let props = LandProps::read(&install, &land.script_path(&install), &landscape, true).unwrap();
    let overview = overview(land, &landscape);

    // This direction follows a downhill row of actual Land 2 trees.
    let launch = world_position([2659.34, 47.0, 2535.18]);
    let velocity = world_position([-13.5, -6.5, -16.1]);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, LandPhysicsPlugin))
        .insert_resource(TimeUpdateStrategy::FixedTimesteps(1))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<LandSurface>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .insert_resource(SceneClock::interactive())
        .insert_resource(TerrainSource {
            landscape: Arc::new(landscape),
            props: Some(props),
            overview,
        })
        .add_systems(Startup, setup_land);
    app.finish();
    app.cleanup();
    app.update();

    app.world_mut().write_message(ThrowRock {
        position: launch,
        velocity,
        angular_velocity: Vec3::ZERO,
    });
    app.update();
    let world = app.world_mut();
    let rock = world
        .query_filtered::<Entity, With<ThrownRock>>()
        .single(world)
        .unwrap();

    let mut lowest = launch.y;
    let mut furthest = 0.0_f32;
    let mut tumbled = false;
    for _ in 0..180 {
        app.update();
        let world = app.world();
        let position = world.get::<Position>(rock).unwrap().0;
        lowest = lowest.min(position.y);
        furthest = furthest.max(position.xz().distance(launch.xz()));
        tumbled |= world.get::<AngularVelocity>(rock).unwrap().0.length() > 0.5;
    }

    let world = app.world_mut();
    let fallen = world
        .query_filtered::<(&RigidBody, &Rotation), With<KnockableTree>>()
        .iter(world)
        .filter(|&(body, rotation)| {
            *body == RigidBody::Dynamic && (rotation.0 * Vec3::Y).dot(Vec3::Y) < 0.5
        })
        .count();
    eprintln!(
        "Land 2 rock travelled {furthest:.2} m, descended {:.2} m and knocked down {fallen} trees",
        launch.y - lowest,
    );
    assert!(fallen >= 2, "the rock should knock down two original trees");
    assert!(furthest > 8.0 && lowest < launch.y - 1.0 && tumbled);
}

use std::{collections::BTreeMap, env, path::PathBuf, sync::Arc};

use avian3d::prelude::Position;
use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*, time::TimeUpdateStrategy};

use super::{
    Activity, Job, Navigation, Resident, Supply, Towns, VillageBuilding, VillageSimulationPlugin,
    VillagerMotion,
};
use crate::{
    land_animals::{Animal, AnimalKind, LandAnimalsPlugin},
    land_physics::KnockableTree,
    land_props::LandProps,
    land_spells::Burning,
    legacy::Landscape,
};

#[test]
#[ignore = "requires RUST_BW1_LAND2_INSTALL pointing to a retail installation"]
fn land2_residents_supply_villages_and_put_out_a_fire() {
    let install =
        PathBuf::from(env::var_os("RUST_BW1_LAND2_INSTALL").expect("set RUST_BW1_LAND2_INSTALL"));
    let landscape = Arc::new(Landscape::read(&install.join("Data/Landscape/Land2.lnd")).unwrap());
    let props = LandProps::read(
        &install,
        &install.join("Scripts/Land2.txt"),
        &landscape,
        true,
    )
    .unwrap();
    let mut props = Some(props);

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        VillageSimulationPlugin,
        LandAnimalsPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::FixedTimesteps(4))
    .init_resource::<Assets<Mesh>>()
    .init_resource::<Assets<Image>>()
    .init_resource::<Assets<StandardMaterial>>()
    .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
    .add_systems(
        Startup,
        move |mut commands: Commands,
              mut meshes: ResMut<Assets<Mesh>>,
              mut materials: ResMut<Assets<StandardMaterial>>,
              mut images: ResMut<Assets<Image>>,
              mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>| {
            let obstacles = props.take().unwrap().spawn(
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut bindposes,
            );
            commands.insert_resource(Navigation::build(landscape.clone(), &obstacles));
        },
    )
    .add_systems(PostStartup, initialize_tree_positions);
    app.finish();
    app.cleanup();
    app.update();

    let world = app.world_mut();
    let mut residents = world.query::<(Entity, &Resident, &Transform, &VillagerMotion)>();
    let starts: BTreeMap<_, _> = residents
        .iter(world)
        .map(|(entity, _, transform, _)| (entity, transform.translation.xz()))
        .collect();
    assert!(starts.len() > 200, "load the scripted Land 2 population");
    let mut animals = world.query::<(Entity, &Animal, &Transform)>();
    let animal_starts: BTreeMap<_, _> = animals
        .iter(world)
        .map(|(entity, _, transform)| (entity, transform.translation.xz()))
        .collect();

    // This timber house sits in the original coastal Norse settlement.
    let house_position = Vec2::new(2698.53, -1935.83);
    let house = world
        .query_filtered::<(Entity, &Transform), With<VillageBuilding>>()
        .iter(world)
        .find(|(_, transform)| transform.translation.xz().distance(house_position) < 0.1)
        .map(|(entity, _)| entity)
        .expect("load the authored Norse house");
    world.entity_mut(house).insert(Burning::new(true));

    let mut deliveries = [0; 4];
    let mut recent_work = BTreeMap::new();
    let mut carrying = BTreeMap::new();
    let mut previous_stock = stock(world);
    let mut stock_grew = [false; 2];
    let mut walked = false;
    let mut fought_fire = false;
    let mut animals_moved = [false; 3];
    for _ in 0..1920 {
        app.update();
        let world = app.world();
        for (entity, resident, transform, motion) in residents.iter(world) {
            walked |= *motion == VillagerMotion::Walk
                && starts[&entity].distance(transform.translation.xz()) > 2.0;
            fought_fire |= *motion == VillagerMotion::FightFire;
            if let Activity::Work(job, ..) = resident.activity
                && matches!(job, Job::Fish | Job::Harvest | Job::Wood | Job::Shepherd)
            {
                recent_work.insert(entity, job);
            }
            if let Some(cargo) = resident.cargo {
                if let Some(job) = recent_work.remove(&entity) {
                    let expected = if job == Job::Wood {
                        Supply::Wood
                    } else {
                        Supply::Food
                    };
                    assert_eq!(cargo, expected, "wrong supply for {job:?}");
                    carrying.entry(entity).or_insert(job);
                }
            } else if let Some(job) = carrying.remove(&entity) {
                let index = match job {
                    Job::Fish => 0,
                    Job::Harvest => 1,
                    Job::Wood => 2,
                    Job::Shepherd => 3,
                    _ => unreachable!("only supply jobs were tracked"),
                };
                deliveries[index] += 1;
            }
        }
        if !animals_moved.into_iter().all(|moved| moved) {
            for (entity, animal, transform) in animals.iter(world) {
                let index = match animal.kind {
                    AnimalKind::Sheep => 0,
                    AnimalKind::Wolf => 1,
                    AnimalKind::Bird => 2,
                };
                animals_moved[index] |= animal_starts
                    .get(&entity)
                    .is_some_and(|start| start.distance(transform.translation.xz()) > 2.0);
            }
        }
        let current_stock = stock(world);
        for index in 0..2 {
            stock_grew[index] |= current_stock[index] > previous_stock[index];
        }
        previous_stock = current_stock;
        if walked
            && fought_fire
            && world.get::<Burning>(house).is_none()
            && deliveries.iter().all(|&count| count > 0)
            && animals_moved.into_iter().all(|moved| moved)
            && stock_grew.into_iter().all(|grew| grew)
        {
            break;
        }
    }

    eprintln!(
        "Land 2 residents completed {} fish, {} harvest, {} wood and {} shepherd deliveries",
        deliveries[0], deliveries[1], deliveries[2], deliveries[3]
    );
    assert!(walked, "an original resident should visibly travel");
    assert!(
        deliveries.iter().all(|&count| count > 0),
        "fish, harvest, wood and shepherd workers should deliver supplies, got {deliveries:?}"
    );
    assert_eq!(
        stock_grew,
        [true, true],
        "towns should receive food and wood"
    );
    assert!(fought_fire, "a resident should attend the burning house");
    assert_eq!(
        animals_moved, [true; 3],
        "original sheep, wolves and birds should each travel"
    );
    assert!(
        app.world().get::<Burning>(house).is_none(),
        "a resident should extinguish the house"
    );
}

// The village can run headlessly without Avian's solver. Copy the original
// standing tree coordinates into the component that the wood search reads.
fn initialize_tree_positions(
    mut commands: Commands,
    trees: Query<(Entity, &Transform), With<KnockableTree>>,
) {
    for (tree, transform) in &trees {
        commands
            .entity(tree)
            .insert(Position(transform.translation));
    }
}

fn stock(world: &World) -> [f32; 2] {
    world
        .resource::<Towns>()
        .0
        .iter()
        .fold([0.0, 0.0], |[food, wood], town| {
            [food + town.food, wood + town.wood]
        })
}

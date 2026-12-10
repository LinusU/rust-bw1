mod map;
mod navigation;

#[cfg(test)]
mod retail_smoke;

pub(crate) use map::VillageMap;
pub(crate) use navigation::{Navigation, Obstacle};

use std::{
    collections::{BTreeMap, VecDeque},
    f32::consts::TAU,
};

use avian3d::prelude::{Position, RigidBody};
use bevy::prelude::*;

use crate::{
    land_animals::{Animal, AnimalKind},
    land_physics::{DeadTree, KnockableTree},
    land_spells::Burning,
};

#[derive(Clone, Debug, Hash, PartialEq, Eq, SystemSet)]
pub(crate) struct VillageSimulation;

pub(crate) struct VillageSimulationPlugin;

impl Plugin for VillageSimulationPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<BucketSplash>()
            .add_systems(Startup, prepare_bucket_splash)
            .add_systems(
                Update,
                (show_bucket_splashes, animate_splashes)
                    .chain()
                    .after(VillageSimulation),
            )
            .add_systems(
                Update,
                (initialize_towns, simulate)
                    .chain()
                    .in_set(VillageSimulation),
            );
    }
}

#[derive(Component)]
pub(crate) struct VillageBuilding {
    pub(crate) radius: f32,
}

#[derive(Clone, Copy)]
pub(crate) enum Trade {
    Farmer,
    Fisher,
    Forester,
    Shepherd,
    General,
}

#[derive(Clone, Copy)]
pub(crate) struct ResidentOrigin {
    pub(crate) home: Vec2,
    pub(crate) trade: Trade,
    pub(crate) adult: bool,
}

#[derive(Clone, Copy, Component, Debug, Default, PartialEq, Eq)]
pub(crate) enum VillagerMotion {
    #[default]
    Idle,
    Walk,
    Fish,
    Harvest,
    GatherWood,
    Shepherd,
    Carry,
    FightFire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Supply {
    Food,
    Wood,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    Fish,
    Harvest,
    Wood,
    Shepherd,
    Fire(Entity),
}

impl Job {
    fn motion(self) -> VillagerMotion {
        match self {
            Self::Fish => VillagerMotion::Fish,
            Self::Harvest => VillagerMotion::Harvest,
            Self::Wood => VillagerMotion::GatherWood,
            Self::Shepherd => VillagerMotion::Shepherd,
            Self::Fire(_) => VillagerMotion::FightFire,
        }
    }

    fn seconds(self) -> f32 {
        match self {
            Self::Fish => 5.2,
            Self::Harvest => 3.8,
            Self::Wood => 4.5,
            Self::Shepherd => 4.3,
            Self::Fire(_) => 1.65,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Destination {
    Job(Job, Vec2),
    Depot,
    Stroll,
}

#[derive(Clone, Copy, Debug)]
enum Activity {
    Rest(f32),
    Travel(Destination),
    Work(Job, Vec2, f32),
}

impl Activity {
    fn job(self) -> Option<Job> {
        match self {
            Self::Travel(Destination::Job(job, _)) | Self::Work(job, ..) => Some(job),
            _ => None,
        }
    }
}

#[derive(Component)]
pub(crate) struct Resident {
    origin: ResidentOrigin,
    town: Option<usize>,
    activity: Activity,
    path: VecDeque<Vec2>,
    cargo: Option<Supply>,
    trips: u32,
    fire_retry: f32,
}

impl Resident {
    pub(crate) fn new(origin: ResidentOrigin, seed: u32) -> Self {
        Self {
            origin,
            town: None,
            activity: Activity::Rest(0.2 + (seed % 23) as f32 * 0.13),
            path: VecDeque::new(),
            cargo: None,
            trips: seed,
            fire_retry: 0.0,
        }
    }

    fn head_to(
        &mut self,
        nav: &Navigation,
        start: Vec2,
        end: Vec2,
        destination: Destination,
    ) -> bool {
        let Some(path) = nav.path(start, end) else {
            return false;
        };
        self.path = path.into();
        self.activity = Activity::Travel(destination);
        true
    }
}

#[derive(Resource)]
struct Towns(Vec<Town>);

struct Town {
    script_id: usize,
    depot: Vec2,
    fields: Vec<(Vec2, Vec2)>,
    fishing: Vec<(Vec2, Vec2)>,
    population: usize,
    food: f32,
    wood: f32,
}

impl Town {
    fn food_target(&self) -> f32 {
        10.0 + self.population as f32 * 3.0
    }
    fn wood_target(&self) -> f32 {
        6.0 + self.population as f32 * 2.4
    }

    fn consume(&mut self, seconds: f32) {
        let people = self.population as f32;
        self.food = (self.food - (people * 0.045 * seconds)).max(0.0);
        self.wood = (self.wood - (people * 0.019 * seconds)).max(0.0);
    }

    fn deliver(&mut self, cargo: Supply) {
        match cargo {
            Supply::Food => self.food += 5.0,
            Supply::Wood => self.wood += 6.0,
        }
    }
}

fn initialize_towns(
    mut commands: Commands,
    map: Option<Res<VillageMap>>,
    nav: Option<Res<Navigation>>,
    towns: Option<Res<Towns>>,
    mut residents: Query<&mut Resident>,
) {
    let (Some(map), Some(nav), None) = (map, nav, towns) else {
        return;
    };
    let mut population = vec![0; map.towns.len()];
    for mut resident in &mut residents {
        resident.town = map
            .towns
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.center
                    .distance_squared(resident.origin.home)
                    .total_cmp(&b.center.distance_squared(resident.origin.home))
            })
            .map(|(index, _)| index);
        if let Some(town) = resident.town {
            population[town] += 1;
        }
    }

    let towns: Vec<_> = map
        .towns
        .iter()
        .zip(population)
        .map(|(site, population)| {
            let depot = nav
                .nearest_walkable(site.depot, 30.0)
                .unwrap_or(site.center);
            let fields = site
                .fields
                .iter()
                .filter_map(|&field| {
                    nav.nearest_walkable(field, 16.0)
                        .map(|position| (position, field))
                })
                .collect();
            let fishing = site
                .fishing
                .iter()
                .filter_map(|&water| {
                    nav.shore_near(water, 140.0)
                        .map(|position| (position, water))
                })
                .collect();
            Town {
                script_id: site.id,
                depot,
                fields,
                fishing,
                population,
                // Convert the original stock amounts into the units used by the work loop.
                food: site.initial_food as f32 / 250.0,
                wood: site.initial_wood as f32 / 250.0,
            }
        })
        .collect();
    commands.insert_resource(Towns(towns));
}

#[derive(Clone, Copy)]
struct FireSite {
    entity: Entity,
    center: Vec2,
    radius: f32,
}

fn simulate(
    mut commands: Commands,
    time: Res<Time>,
    nav: Option<Res<Navigation>>,
    towns: Option<ResMut<Towns>>,
    mut residents: Query<(&mut Resident, &mut Transform, &mut VillagerMotion)>,
    trees: Query<(&Position, &RigidBody), (With<KnockableTree>, Without<DeadTree>)>,
    animals: Query<(&Animal, &Transform), Without<Resident>>,
    fires: Query<(Entity, &GlobalTransform, &VillageBuilding), With<Burning>>,
    mut splashes: MessageWriter<BucketSplash>,
) {
    let (Some(nav), Some(mut towns)) = (nav, towns) else {
        return;
    };
    let delta = time.delta_secs().min(0.1);
    let fire_sites: Vec<_> = fires
        .iter()
        .map(|(entity, transform, building)| FireSite {
            entity,
            center: transform.translation().xz(),
            radius: building.radius,
        })
        .collect();
    let mut fire_workers = BTreeMap::<Entity, usize>::new();
    let mut jobs = vec![[0_usize; 4]; towns.0.len()];
    for (resident, _, _) in &residents {
        match (resident.activity.job(), resident.town) {
            (Some(Job::Fire(fire)), _) => *fire_workers.entry(fire).or_default() += 1,
            (Some(job), Some(town)) => jobs[town][supply_job_index(job)] += 1,
            _ => {}
        }
    }
    for town in &mut towns.0 {
        town.consume(delta);
    }

    let mut extinguished = Vec::new();
    for (mut resident, mut transform, mut motion) in &mut residents {
        let start = transform.translation.xz();
        resident.fire_retry = (resident.fire_retry - delta).max(0.0);
        let active_job = resident.activity.job();
        if let Some(Job::Fire(fire)) = active_job {
            if !fires.contains(fire) || extinguished.contains(&fire) {
                resident.activity = Activity::Rest(0.25);
            }
        } else if resident.origin.adult && resident.fire_retry == 0.0 {
            let closest = fire_sites
                .iter()
                .filter(|fire| {
                    fire.center.distance_squared(start) < 105.0_f32.powi(2)
                        && fire_workers.get(&fire.entity).copied().unwrap_or(0) < 3
                        && !extinguished.contains(&fire.entity)
                })
                .min_by(|a, b| {
                    a.center
                        .distance_squared(start)
                        .total_cmp(&b.center.distance_squared(start))
                });
            if let Some(fire) = closest {
                resident.fire_retry = 0.6;
                let away = (start - fire.center).try_normalize().unwrap_or(Vec2::X);
                let work_point = fire.center + away * (fire.radius + 3.0);
                if let Some(goal) = nav.nearest_walkable(work_point, 20.0)
                    && resident.head_to(
                        &nav,
                        start,
                        goal,
                        Destination::Job(Job::Fire(fire.entity), fire.center),
                    )
                {
                    *fire_workers.entry(fire.entity).or_default() += 1;
                    if let (Some(job), Some(town)) = (active_job, resident.town) {
                        jobs[town][supply_job_index(job)] =
                            jobs[town][supply_job_index(job)].saturating_sub(1);
                    }
                }
            }
        }

        *motion = match resident.activity {
            Activity::Rest(left) => {
                if left > delta {
                    resident.activity = Activity::Rest(left - delta);
                } else {
                    choose_activity(
                        &mut resident,
                        start,
                        &nav,
                        &towns,
                        &trees,
                        &animals,
                        &mut jobs,
                    );
                }
                VillagerMotion::Idle
            }
            Activity::Travel(destination) => {
                let urgent = matches!(destination, Destination::Job(Job::Fire(_), _));
                let speed = if urgent {
                    9.0
                } else if resident.origin.adult {
                    4.2
                } else {
                    2.8
                };
                follow_path(
                    &nav,
                    &mut resident.path,
                    &mut transform,
                    speed * delta,
                    delta,
                );
                if resident.path.is_empty() {
                    resident.activity = match destination {
                        Destination::Job(job, target) => Activity::Work(job, target, job.seconds()),
                        Destination::Depot => {
                            if let (Some(town), Some(supply)) =
                                (resident.town, resident.cargo.take())
                            {
                                towns.0[town].deliver(supply);
                            }
                            Activity::Rest(1.0)
                        }
                        Destination::Stroll => {
                            Activity::Rest(2.4 + (resident.trips % 9) as f32 * 0.45)
                        }
                    };
                }
                if resident.cargo.is_some() && !urgent {
                    VillagerMotion::Carry
                } else {
                    VillagerMotion::Walk
                }
            }
            Activity::Work(job, target, left) => {
                face(&mut transform, target - start, delta);
                if matches!(job, Job::Fire(_))
                    && (left / 0.46).floor() > ((left - delta) / 0.46).floor()
                {
                    let direction = (target - start).normalize_or_zero();
                    let stream = start + direction * start.distance(target).min(9.0);
                    let ground = nav.height(stream).unwrap_or(transform.translation.y);
                    splashes.write(BucketSplash {
                        from: transform.translation + Vec3::Y * 1.1,
                        to: Vec3::new(stream.x, ground + 1.5, stream.y),
                    });
                }
                if left > delta {
                    resident.activity = Activity::Work(job, target, left - delta);
                } else {
                    match job {
                        Job::Fire(fire) => {
                            commands.entity(fire).remove::<Burning>();
                            extinguished.push(fire);
                        }
                        Job::Fish | Job::Harvest => resident.cargo = Some(Supply::Food),
                        Job::Shepherd => {
                            if animals.iter().any(|(animal, sheep)| {
                                animal.kind == AnimalKind::Sheep
                                    && sheep.translation.xz().distance_squared(start)
                                        < 14.0_f32.powi(2)
                            }) {
                                resident.cargo = Some(Supply::Food);
                            }
                        }
                        Job::Wood => resident.cargo = Some(Supply::Wood),
                    }
                    resident.activity = Activity::Rest(0.15);
                }
                job.motion()
            }
        };
    }
}

#[derive(Clone, Copy, Message)]
struct BucketSplash {
    from: Vec3,
    to: Vec3,
}

#[derive(Component)]
struct WaterDroplet {
    from: Vec3,
    to: Vec3,
    elapsed: f32,
}

#[derive(Resource)]
struct SplashArt {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

fn prepare_bucket_splash(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    if let Some((mut meshes, mut materials)) = meshes.zip(materials) {
        commands.insert_resource(SplashArt {
            mesh: meshes.add(Sphere::new(0.14).mesh().uv(8, 6)),
            material: materials.add(StandardMaterial {
                base_color: Color::srgb(0.36, 0.73, 1.0),
                unlit: true,
                ..default()
            }),
        });
    }
}

fn show_bucket_splashes(
    mut commands: Commands,
    art: Option<Res<SplashArt>>,
    mut splashes: MessageReader<BucketSplash>,
) {
    for &splash in splashes.read() {
        let Some(art) = &art else { continue };
        let across = (splash.to - splash.from).cross(Vec3::Y).normalize_or_zero();
        for index in 0..5 {
            let fan = index as f32 - 2.0;
            commands.spawn((
                Mesh3d(art.mesh.clone()),
                MeshMaterial3d(art.material.clone()),
                Transform::from_translation(splash.from),
                WaterDroplet {
                    from: splash.from,
                    to: splash.to + across * fan * 0.35,
                    elapsed: -0.024 * fan.abs(),
                },
            ));
        }
    }
}

fn animate_splashes(
    mut commands: Commands,
    time: Res<Time>,
    mut droplets: Query<(Entity, &mut WaterDroplet, &mut Transform)>,
) {
    for (entity, mut drop, mut transform) in &mut droplets {
        drop.elapsed += time.delta_secs();
        let flight = (drop.elapsed / 0.48).max(0.0);
        if flight >= 1.0 {
            commands.entity(entity).despawn();
        } else {
            transform.translation =
                drop.from.lerp(drop.to, flight) + Vec3::Y * (1.3 * 4.0 * flight * (1.0 - flight));
        }
    }
}

fn supply_job_index(job: Job) -> usize {
    match job {
        Job::Fish => 0,
        Job::Harvest => 1,
        Job::Wood => 2,
        Job::Shepherd => 3,
        Job::Fire(_) => unreachable!("firefighters use separate assignments"),
    }
}

fn choose_activity(
    resident: &mut Resident,
    start: Vec2,
    nav: &Navigation,
    towns: &Towns,
    trees: &Query<(&Position, &RigidBody), (With<KnockableTree>, Without<DeadTree>)>,
    animals: &Query<(&Animal, &Transform), Without<Resident>>,
    jobs: &mut [[usize; 4]],
) {
    resident.trips = resident.trips.wrapping_add(1);
    if let Some(index) = resident.town {
        let town = &towns.0[index];
        if resident.cargo.is_some() {
            if !resident.head_to(nav, start, town.depot, Destination::Depot) {
                resident.activity = Activity::Rest(2.0);
            }
            return;
        }
        if resident.origin.adult {
            let food_first = town.food / town.food_target() < town.wood / town.wood_target();
            let preferences = match resident.origin.trade {
                Trade::Farmer => [Job::Harvest, Job::Fish, Job::Shepherd, Job::Wood],
                Trade::Fisher => [Job::Fish, Job::Harvest, Job::Shepherd, Job::Wood],
                Trade::Forester => [Job::Wood, Job::Harvest, Job::Fish, Job::Shepherd],
                Trade::Shepherd => [Job::Shepherd, Job::Harvest, Job::Fish, Job::Wood],
                Trade::General if food_first => [Job::Harvest, Job::Shepherd, Job::Fish, Job::Wood],
                Trade::General => [Job::Wood, Job::Harvest, Job::Shepherd, Job::Fish],
            };
            let workers = (town.population / 5).clamp(1, 5);
            for job in preferences {
                let slot = &mut jobs[index][supply_job_index(job)];
                let stocked = match job {
                    Job::Wood => town.wood >= town.wood_target(),
                    _ => town.food >= town.food_target(),
                };
                if stocked || *slot >= workers {
                    continue;
                }
                let local;
                let sites = match job {
                    Job::Fish => &town.fishing,
                    Job::Harvest => &town.fields,
                    Job::Wood => {
                        local = trees
                            .iter()
                            .filter_map(|(position, body)| {
                                let point = position.0.xz();
                                (*body == RigidBody::Static
                                    && point.distance_squared(town.depot) < 160.0_f32.powi(2))
                                .then_some((approach(start, point, 2.8), point))
                            })
                            .collect();
                        &local
                    }
                    Job::Shepherd => {
                        local = animals
                            .iter()
                            .filter_map(|(animal, sheep)| {
                                let point = sheep.translation.xz();
                                (animal.kind == AnimalKind::Sheep
                                    && animal.town.is_none_or(|id| id == town.script_id)
                                    && point.distance_squared(town.depot) < 200.0_f32.powi(2))
                                .then_some((approach(start, point, 2.2), point))
                            })
                            .collect();
                        &local
                    }
                    Job::Fire(_) => unreachable!("firefighting is assigned separately"),
                };
                let mut candidates: Vec<_> = sites.iter().copied().collect();
                candidates.sort_by(|(a, _), (b, _)| {
                    a.distance_squared(start)
                        .total_cmp(&b.distance_squared(start))
                });
                let offset = resident.trips as usize % 3;
                let first = candidates.len().min(offset);
                for (location, focus) in candidates[first..]
                    .iter()
                    .chain(&candidates[..first])
                    .copied()
                    .take(6)
                {
                    if resident.head_to(nav, start, location, Destination::Job(job, focus)) {
                        *slot += 1;
                        return;
                    }
                }
            }
        }
    }
    let angle = (resident.trips as f32 * 2.39996) % TAU;
    let radius = 8.0 + (resident.trips % 7) as f32 * 2.2;
    let stroll = resident.origin.home + Vec2::new(angle.cos(), angle.sin()) * radius;
    if !resident.head_to(nav, start, stroll, Destination::Stroll) {
        resident.activity = Activity::Rest(2.5);
    }
}

fn approach(start: Vec2, target: Vec2, distance: f32) -> Vec2 {
    target + (start - target).normalize_or_zero() * distance
}

fn follow_path(
    nav: &Navigation,
    path: &mut VecDeque<Vec2>,
    transform: &mut Transform,
    mut step: f32,
    delta: f32,
) {
    let start = transform.translation.xz();
    let mut position = start;
    while let Some(&next) = path.front() {
        let offset = next - position;
        let distance = offset.length();
        if distance > step {
            position += offset * (step / distance);
            break;
        }
        position = next;
        step -= distance;
        path.pop_front();
    }
    if let Some(height) = nav.height(position) {
        transform.translation = Vec3::new(position.x, height, position.y);
        face(transform, position - start, delta);
    }
}

fn face(transform: &mut Transform, direction: Vec2, delta: f32) {
    if direction.length_squared() > 0.001 {
        let yaw = (-direction.x).atan2(-direction.y);
        transform.rotation = transform
            .rotation
            .slerp(Quat::from_rotation_y(yaw), (8.0 * delta).min(1.0));
    }
}

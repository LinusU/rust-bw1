use std::{collections::VecDeque, f32::consts::TAU};

use avian3d::prelude::{Position, RigidBody};
use bevy::prelude::*;

use crate::{
    land_physics::{DeadTree, KnockableTree},
    land_villages::Navigation,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnimalKind {
    Sheep,
    Wolf,
    Bird,
}

#[derive(Component)]
pub(crate) struct Animal {
    pub(crate) kind: AnimalKind,
    pub(crate) town: Option<usize>,
    pub(crate) moving: bool,
    home: Vec3,
    seed: u32,
    routine: Routine,
}

enum Routine {
    Ground(GroundRoutine),
    Flight(FlightRoutine),
}

struct GroundRoutine {
    path: VecDeque<Vec2>,
    rest: f32,
    phase: f32,
}

struct FlightRoutine {
    center: Vec3,
    phase: f32,
    seconds: f32,
}

impl Animal {
    pub(crate) fn new(kind: AnimalKind, town: Option<usize>, home: Vec3, seed: u32) -> Self {
        let mut seed = seed;
        let phase = sample(&mut seed);
        let routine = match kind {
            AnimalKind::Bird => Routine::Flight(FlightRoutine {
                center: home,
                phase: phase * TAU,
                seconds: 0.0,
            }),
            AnimalKind::Sheep | AnimalKind::Wolf => Routine::Ground(GroundRoutine {
                path: VecDeque::new(),
                rest: 0.6 + phase * 3.2,
                phase: phase * TAU,
            }),
        };
        Self {
            kind,
            town,
            moving: false,
            home,
            seed,
            routine,
        }
    }
}

pub(crate) struct LandAnimalsPlugin;

impl Plugin for LandAnimalsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (form_flocks, move_animals).chain());
    }
}

struct Flock {
    center: Vec3,
    birds: Vec<Entity>,
}

fn form_flocks(mut animals: Query<(Entity, &mut Animal), Added<Animal>>) {
    let mut flocks: Vec<Flock> = Vec::new();
    for (entity, animal) in &animals {
        if animal.kind != AnimalKind::Bird {
            continue;
        }
        let home = animal.home;
        if let Some(flock) = flocks.iter_mut().find(|flock| {
            flock.birds.len() < 12 && flock.center.xz().distance_squared(home.xz()) < 28.0 * 28.0
        }) {
            flock.birds.push(entity);
            flock.center += (home - flock.center) / flock.birds.len() as f32;
        } else {
            flocks.push(Flock {
                center: home,
                birds: vec![entity],
            });
        }
    }
    for flock in flocks {
        let mut seed = flock.center.x.to_bits() ^ flock.center.z.to_bits().rotate_left(17);
        let phase = sample(&mut seed) * TAU;
        for entity in flock.birds {
            if let Ok((_, mut animal)) = animals.get_mut(entity)
                && let Routine::Flight(flight) = &mut animal.routine
            {
                flight.center = flock.center;
                flight.phase = phase;
            }
        }
    }
}

type Woods<'w, 's> = Query<
    'w,
    's,
    (&'static Position, &'static RigidBody),
    (With<KnockableTree>, Without<DeadTree>),
>;

fn move_animals(
    mut animals: Query<(&mut Animal, &mut Transform)>,
    trees: Woods,
    nav: Option<Res<Navigation>>,
    time: Res<Time>,
) {
    let dt = time.delta_secs().min(0.15);
    let mut route_budget = 12;
    for (mut animal, mut transform) in &mut animals {
        let Animal {
            kind,
            home,
            seed,
            routine,
            moving,
            ..
        } = &mut *animal;
        match routine {
            Routine::Ground(ground) => {
                *moving = false;
                if let Some(nav) = &nav {
                    ground.phase += dt;
                    if ground.path.is_empty() {
                        ground.rest = (ground.rest - dt).max(0.0);
                        if ground.rest == 0.0 && route_budget > 0 {
                            route_budget -= 1;
                            let angle = sample(seed) * TAU;
                            let direction = Vec2::new(angle.cos(), angle.sin());
                            let radius = if *kind == AnimalKind::Sheep {
                                5.0 + sample(seed) * 13.0
                            } else {
                                18.0 + sample(seed) * 54.0
                            };
                            let aim = home.xz() + direction * radius;
                            let goal = if *kind == AnimalKind::Wolf {
                                woodland_goal(&trees, home.xz(), aim).unwrap_or(aim)
                            } else {
                                aim
                            };
                            if let Some(route) = nav.path(transform.translation.xz(), goal) {
                                ground.path = route.into();
                            }
                            ground.rest = if *kind == AnimalKind::Sheep {
                                2.4 + sample(seed) * 5.8
                            } else {
                                1.0 + sample(seed) * 2.6
                            };
                        }
                    }
                    *moving = walk(*kind, ground, &mut transform, nav, dt);
                }
            }
            Routine::Flight(flight) => {
                fly(*home, *seed, flight, &mut transform, nav.as_deref(), dt);
                *moving = true;
            }
        }
    }
}

fn woodland_goal(trees: &Woods, home: Vec2, aim: Vec2) -> Option<Vec2> {
    let tree = trees
        .iter()
        .filter_map(|(position, body)| (*body == RigidBody::Static).then_some(position.0.xz()))
        .filter(|tree| tree.distance_squared(home) < 105.0 * 105.0)
        .min_by(|a, b| a.distance_squared(aim).total_cmp(&b.distance_squared(aim)))?;
    Some(tree + (aim - tree).try_normalize().unwrap_or(Vec2::X) * 4.5)
}

fn walk(
    kind: AnimalKind,
    ground: &mut GroundRoutine,
    pose: &mut Transform,
    nav: &Navigation,
    dt: f32,
) -> bool {
    let start = pose.translation.xz();
    let mut position = start;
    let speed = if kind == AnimalKind::Sheep { 1.85 } else { 4.6 };
    let mut step = speed * dt;
    while let Some(&next) = ground.path.front() {
        let offset = next - position;
        let distance = offset.length();
        if distance > step {
            position += offset * (step / distance);
            break;
        }
        position = next;
        step -= distance;
        ground.path.pop_front();
    }
    let Some(height) = nav.height(position) else {
        ground.path.clear();
        return false;
    };
    let direction = position - start;
    let moving = direction.length_squared() > 0.000001;
    let gait = (ground.phase
        * if kind == AnimalKind::Sheep {
            10.0
        } else {
            17.0
        })
    .sin();
    let bob = if moving { 0.08 * gait.abs() } else { 0.0 };
    pose.translation = Vec3::new(position.x, height + bob, position.y);
    let (yaw, pitch) = if moving {
        (heading(direction), 0.04 * gait)
    } else {
        let yaw = pose.rotation.to_euler(EulerRot::YXZ).0;
        let graze = if kind == AnimalKind::Sheep {
            0.07 * (0.5 + 0.5 * (ground.phase * 2.0).sin())
        } else {
            0.0
        };
        (yaw, graze)
    };
    let target = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
    pose.rotation = pose.rotation.slerp(target, (6.0 * dt).min(1.0));
    moving
}

fn fly(
    home: Vec3,
    seed: u32,
    flight: &mut FlightRoutine,
    pose: &mut Transform,
    nav: Option<&Navigation>,
    dt: f32,
) {
    flight.seconds += dt;
    let angle = flight.phase + 0.29 * flight.seconds;
    let orbit = |angle: f32| Vec2::new(42.0 * angle.cos(), 28.0 * angle.sin());
    let orbit_delta = orbit(angle) - orbit(flight.phase);
    let phase = (seed % 365) as f32 * 0.017_21;
    let lift = (flight.seconds / 3.6).clamp(0.0, 1.0);
    let ease = lift * lift * (3.0 - 2.0 * lift);
    let wingbeat = (flight.seconds * 10.0 + phase).sin();
    let lane = Vec2::new((angle + phase).sin(), (angle + phase).cos()) * (1.3 * ease);
    let position = home.xz() + orbit_delta * 0.6 + lane;
    let clearance = 24.0 + (seed % 7) as f32 * 1.25;
    let floor = nav.and_then(|nav| nav.height(position)).unwrap_or(home.y);
    let height =
        flight.center.y.max(floor) + clearance + (angle * 2.0).sin() * 2.5 + wingbeat * 0.65;
    let next = Vec3::new(
        position.x,
        home.y.lerp(height, ease).max(floor + 1.0),
        position.y,
    );
    let forward = next.xz() - pose.translation.xz();
    pose.translation = next;
    if forward.length_squared() > 0.0001 {
        let target = Quat::from_euler(
            EulerRot::YXZ,
            heading(forward),
            wingbeat * 0.055,
            0.14 + 0.08 * angle.sin(),
        );
        pose.rotation = pose.rotation.slerp(target, (4.5 * dt).min(1.0));
    }
}

fn heading(direction: Vec2) -> f32 {
    // The original animal meshes face local +Z after the coordinate reflection.
    direction.x.atan2(direction.y)
}

fn sample(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*seed >> 8) as f32 / (1 << 24) as f32
}

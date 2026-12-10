use bevy::{
    core_pipeline::tonemapping::Tonemapping,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll},
    prelude::*,
    window::PrimaryWindow,
};

use crate::terrain;

pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb(0.17, 0.32, 0.39)))
            .insert_resource(Settlement::default())
            .add_systems(Startup, setup)
            .add_systems(
                Update,
                (control_camera, command_companion, update_hud).chain(),
            )
            .add_systems(
                FixedUpdate,
                (move_companion, tick_settlement, update_crops).chain(),
            );
    }
}

const TARGET: u32 = 12;
const RAIN_COST: f32 = 24.0;
const HOME: Vec2 = Vec2::new(0.0, 3.0);
const GROVES: [Vec2; 3] = [
    Vec2::new(-8.0, -6.0),
    Vec2::new(10.0, -5.0),
    Vec2::new(-6.0, 12.0),
];

#[derive(Resource)]
struct Settlement {
    grain: u32,
    favor: f32,
    notice: &'static str,
}

impl Default for Settlement {
    fn default() -> Self {
        Self {
            grain: 0,
            favor: 48.0,
            notice: "Water a grove, then send your companion to harvest.",
        }
    }
}

#[derive(Component)]
struct Grove {
    moisture: f32,
    growth: f32,
}

#[derive(Component)]
struct Companion {
    destination: Vec2,
    cargo: bool,
}

#[derive(Component)]
struct Orbit {
    center: Vec2,
    yaw: f32,
    pitch: f32,
    distance: f32,
}

impl Orbit {
    fn transform(&self) -> Transform {
        let target = terrain::surface(self.center);
        let horizontal = self.distance * self.pitch.cos();
        let offset = Vec3::new(
            self.yaw.sin() * horizontal,
            self.distance * self.pitch.sin(),
            self.yaw.cos() * horizontal,
        );
        Transform::from_translation(target + offset).looking_at(target, Vec3::Y)
    }
}

#[derive(Component)]
struct Hud;

#[derive(Component)]
struct Marker;

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let orbit = Orbit {
        center: Vec2::new(0.0, 2.0),
        yaw: 0.36,
        pitch: 0.92,
        distance: 45.0,
    };
    commands.spawn((
        Camera3d::default(),
        Tonemapping::ReinhardLuminance,
        orbit.transform(),
        orbit,
    ));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.72, 0.84, 1.0),
        brightness: 350.0,
        ..default()
    });
    commands.spawn((
        DirectionalLight {
            illuminance: 13_500.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_rotation(Quat::from_euler(EulerRot::XYZ, -0.95, -0.68, 0.0)),
    ));
    commands.spawn((
        Mesh3d(meshes.add(terrain::mesh())),
        MeshMaterial3d(materials.add(StandardMaterial {
            perceptual_roughness: 0.95,
            ..default()
        })),
    ));
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(600.0, 600.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.035, 0.32, 0.41),
            perceptual_roughness: 0.30,
            ..default()
        })),
    ));

    let stone = materials.add(Color::srgb(0.82, 0.73, 0.56));
    let roof = materials.add(Color::srgb(0.66, 0.27, 0.16));
    let wood = materials.add(Color::srgb(0.28, 0.16, 0.08));
    let foliage = materials.add(Color::srgb(0.19, 0.49, 0.32));
    let grain = materials.add(Color::srgb(0.97, 0.70, 0.22));
    let amber = materials.add(Color::srgb(0.98, 0.57, 0.27));
    let ivory = materials.add(Color::srgb(0.96, 0.89, 0.73));
    let box_mesh = meshes.add(Cuboid::default());
    let sphere = meshes.add(Sphere::new(1.0));
    let cone = meshes.add(Cone::new(1.0, 1.0));
    let ring = meshes.add(Torus::new(0.83, 0.99));

    for offset in [
        Vec2::new(-2.9, 0.9),
        Vec2::new(2.8, 0.3),
        Vec2::new(1.9, 3.3),
    ] {
        let base = terrain::surface(HOME + offset);
        commands.spawn((
            Mesh3d(box_mesh.clone()),
            MeshMaterial3d(stone.clone()),
            Transform::from_translation(base + Vec3::Y * 0.8).with_scale(Vec3::new(1.9, 1.7, 1.7)),
        ));
        commands.spawn((
            Mesh3d(cone.clone()),
            MeshMaterial3d(roof.clone()),
            Transform::from_translation(base + Vec3::Y * 2.1).with_scale(Vec3::new(1.5, 1.1, 1.5)),
        ));
    }
    commands.spawn((
        Mesh3d(box_mesh.clone()),
        MeshMaterial3d(stone.clone()),
        Transform::from_translation(terrain::surface(HOME) + Vec3::Y * 0.20)
            .with_scale(Vec3::new(2.0, 0.44, 2.0)),
    ));

    for (index, point) in GROVES.into_iter().enumerate() {
        let root = terrain::surface(point);
        commands
            .spawn((
                Transform::from_translation(root),
                Visibility::default(),
                Grove {
                    growth: if index == 0 { 0.65 } else { 0.15 },
                    moisture: 0.0,
                },
            ))
            .with_children(|children| {
                for (x, z) in [(-0.88, 0.02), (0.32, -0.63), (0.64, 0.56)] {
                    let y = terrain::height(point + Vec2::new(x, z)) - root.y;
                    children.spawn((
                        Mesh3d(box_mesh.clone()),
                        MeshMaterial3d(wood.clone()),
                        Transform::from_xyz(x, y + 0.33, z).with_scale(Vec3::new(0.19, 0.72, 0.19)),
                    ));
                    children.spawn((
                        Mesh3d(sphere.clone()),
                        MeshMaterial3d(foliage.clone()),
                        Transform::from_xyz(x, y + 0.73, z).with_scale(Vec3::new(0.56, 0.47, 0.56)),
                    ));
                }
                children.spawn((
                    Mesh3d(sphere.clone()),
                    MeshMaterial3d(grain.clone()),
                    Transform::from_xyz(0.0, 1.25, 0.0).with_scale(Vec3::splat(0.35)),
                    Crop,
                ));
            });
    }

    for i in 0..50 {
        let angle = i as f32 * 2.399_963_1;
        let radius = 14.0 + ((i * 13) % 17) as f32;
        let base = terrain::surface(Vec2::from_angle(angle) * radius);
        if base.y > 1.0 {
            commands.spawn((
                Mesh3d(cone.clone()),
                MeshMaterial3d(foliage.clone()),
                Transform::from_translation(base + Vec3::Y * 0.77).with_scale(Vec3::new(
                    0.53,
                    1.7 + (i % 5) as f32 * 0.21,
                    0.53,
                )),
            ));
        }
    }

    let start = HOME + Vec2::new(-3.0, -3.0);
    commands
        .spawn((
            Transform::from_translation(terrain::surface(start)),
            Visibility::default(),
            Companion {
                destination: start,
                cargo: false,
            },
        ))
        .with_children(|children| {
            for (position, scale, material) in [
                (
                    Vec3::new(0.0, 0.72, 0.0),
                    Vec3::new(0.57, 0.63, 0.69),
                    amber.clone(),
                ),
                (
                    Vec3::new(0.0, 1.03, -0.53),
                    Vec3::splat(0.39),
                    ivory.clone(),
                ),
                (
                    Vec3::new(-0.24, 1.42, -0.50),
                    Vec3::new(0.12, 0.35, 0.12),
                    amber.clone(),
                ),
                (
                    Vec3::new(0.24, 1.42, -0.50),
                    Vec3::new(0.12, 0.35, 0.12),
                    amber.clone(),
                ),
                (
                    Vec3::new(0.0, 0.79, 0.63),
                    Vec3::new(0.25, 0.25, 0.43),
                    ivory.clone(),
                ),
            ] {
                children.spawn((
                    Mesh3d(sphere.clone()),
                    MeshMaterial3d(material),
                    Transform::from_translation(position).with_scale(scale),
                ));
            }
        });
    commands.spawn((
        Mesh3d(ring),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.97, 0.80, 0.43),
            unlit: true,
            ..default()
        })),
        Transform::default(),
        Visibility::Hidden,
        Marker,
    ));

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(20),
                left: px(20),
                padding: UiRect::axes(px(18), px(12)),
                flex_direction: FlexDirection::Column,
                row_gap: px(5),
                ..default()
            },
            BackgroundColor(Color::srgba(0.046, 0.095, 0.105, 0.94)),
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new("Black and White"),
                TextFont::from_font_size(27.0),
                TextColor(Color::srgb(1.0, 0.87, 0.66)),
            ));
            panel.spawn((Text::new(""), TextFont::from_font_size(17.0), Hud));
        });
    commands.spawn((
        Text::new("WASD  Pan     Middle drag  Orbit     Scroll  Zoom     Left click  Guide     Right click  Rain"),
        TextFont::from_font_size(15.0),
        Node {
            position_type: PositionType::Absolute,
            bottom: px(20),
            left: px(20),
            padding: UiRect::axes(px(14), px(9)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.046, 0.095, 0.105, 0.94)),
    ));
}

#[derive(Component)]
struct Crop;

fn control_camera(
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
    mut camera: Single<(&mut Orbit, &mut Transform)>,
) {
    let (orbit, transform) = &mut *camera;
    if buttons.pressed(MouseButton::Middle) {
        orbit.yaw -= motion.delta.x * 0.006;
        orbit.pitch = (orbit.pitch + motion.delta.y * 0.006).clamp(0.38, 1.45);
    }
    orbit.distance = (orbit.distance * (-scroll.delta.y * 0.12).exp()).clamp(11.0, 88.0);
    let forward = Vec2::new(-orbit.yaw.sin(), -orbit.yaw.cos());
    let right = Vec2::new(orbit.yaw.cos(), -orbit.yaw.sin());
    let axis = |positive, negative| {
        i8::from(keys.pressed(positive)) as f32 - i8::from(keys.pressed(negative)) as f32
    };
    let input =
        forward * axis(KeyCode::KeyW, KeyCode::KeyS) + right * axis(KeyCode::KeyD, KeyCode::KeyA);
    let speed = orbit.distance * 0.62;
    orbit.center = (orbit.center + input.normalize_or_zero() * speed * time.delta_secs())
        .clamp(Vec2::splat(-32.0), Vec2::splat(32.0));
    **transform = orbit.transform();
}

fn command_companion(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &Transform), (With<Orbit>, Without<Marker>)>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut settlement: ResMut<Settlement>,
    mut companion: Single<&mut Companion>,
    mut marker: Single<(&mut Transform, &mut Visibility), With<Marker>>,
    mut groves: Query<(&Transform, &mut Grove), Without<Marker>>,
) {
    let (camera, transform) = *camera;
    let hit = window
        .cursor_position()
        .and_then(|cursor| {
            camera
                .viewport_to_world(&GlobalTransform::from(*transform), cursor)
                .ok()
        })
        .and_then(terrain::pick);
    let (marker_transform, visibility) = &mut *marker;
    let Some(point) = hit else {
        **visibility = Visibility::Hidden;
        return;
    };
    marker_transform.translation = terrain::surface(point) + Vec3::Y * 0.16;
    **visibility = Visibility::Visible;

    if buttons.just_pressed(MouseButton::Left) {
        if companion.cargo {
            settlement.notice = "Your companion is delivering grain.";
        } else {
            companion.destination = point;
            settlement.notice = "Your companion is on the move.";
        }
    }
    if buttons.just_pressed(MouseButton::Right) {
        let grove = groves
            .iter_mut()
            .filter_map(|(transform, grove)| {
                let distance = transform.translation.xz().distance_squared(point);
                (distance < 3.5_f32.powi(2)).then_some((distance, grove))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        match grove {
            None => settlement.notice = "Aim rain at a grove.",
            Some(_) if settlement.favor < RAIN_COST => {
                settlement.notice = "Gathering favor. Try again shortly."
            }
            Some((_, mut grove)) => {
                settlement.favor -= RAIN_COST;
                grove.moisture = 10.0;
                settlement.notice = "Rain is helping the grove ripen.";
            }
        }
    }
}

fn move_companion(mut companion: Single<(&mut Transform, &Companion)>, time: Res<Time>) {
    let (transform, companion) = &mut *companion;
    let position = transform.translation.xz();
    let destination = if companion.cargo {
        HOME
    } else {
        companion.destination
    };
    let next = position.move_towards(destination, time.delta_secs() * 5.5);
    if next != position {
        let base = terrain::surface(next);
        transform.translation = base.with_y(base.y.max(terrain::SHORE));
        transform.look_to(
            Vec3::new(next.x - position.x, 0.0, next.y - position.y),
            Vec3::Y,
        );
    }
}

fn tick_settlement(
    time: Res<Time>,
    mut settlement: ResMut<Settlement>,
    mut companion_query: Single<(&Transform, &mut Companion)>,
    mut groves: Query<(&Transform, &mut Grove)>,
) {
    let delta = time.delta_secs();
    settlement.favor = (settlement.favor + delta * 4.0).min(100.0);
    let (transform, companion) = &mut *companion_query;
    let position = transform.translation.xz();
    let was_carrying = companion.cargo;
    if was_carrying && position.distance(HOME) < 0.4 {
        companion.cargo = false;
        companion.destination = HOME;
        settlement.grain += 3;
        settlement.notice = if settlement.grain >= TARGET {
            "The village has enough grain for the season."
        } else {
            "Grain delivered. Water another grove."
        };
    }

    for (transform, mut grove) in &mut groves {
        if grove.moisture > 0.0 {
            let wet_time = delta.min(grove.moisture);
            grove.growth = (grove.growth + wet_time * 0.32).min(1.0);
            grove.moisture -= wet_time;
        }
        if grove.growth >= 1.0
            && !was_carrying
            && !companion.cargo
            && companion.destination.distance(transform.translation.xz()) < 2.4
            && position.distance(transform.translation.xz()) < 2.4
        {
            grove.growth = 0.0;
            grove.moisture = 0.0;
            companion.cargo = true;
            settlement.notice = "Your companion is bringing the harvest home.";
        }
    }
}

fn update_crops(
    groves: Query<&Grove>,
    mut crops: Query<(&ChildOf, &mut Transform, &mut Visibility), With<Crop>>,
) {
    for (parent, mut transform, mut visibility) in &mut crops {
        let Ok(grove) = groves.get(parent.parent()) else {
            continue;
        };
        transform.scale = Vec3::splat(0.22 + 0.22 * grove.growth);
        *visibility = if grove.growth >= 1.0 {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
}

fn update_hud(settlement: Res<Settlement>, mut text: Single<&mut Text, With<Hud>>) {
    let value = format!(
        "Grain  {}/{TARGET}     Favor  {:.0}/100\n{}",
        settlement.grain, settlement.favor, settlement.notice
    );
    if text.0 != value {
        text.0 = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn watered_grove_yields_one_delivery() {
        let mut app = App::new();
        app.insert_resource(Time::<()>::default())
            .insert_resource(Settlement::default())
            .add_systems(FixedUpdate, (move_companion, tick_settlement).chain());
        let target = GROVES[0];
        let companion = app
            .world_mut()
            .spawn((
                Transform::from_translation(terrain::surface(HOME)),
                Companion {
                    destination: target,
                    cargo: false,
                },
            ))
            .id();
        let grove = app
            .world_mut()
            .spawn((
                Transform::from_translation(terrain::surface(target)),
                Grove {
                    growth: 0.0,
                    moisture: 10.0,
                },
            ))
            .id();

        for _ in 0..600 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(16));
            app.world_mut().run_schedule(FixedUpdate);
        }

        assert_eq!(app.world().resource::<Settlement>().grain, 3);
        assert!(app.world().get::<Grove>(grove).unwrap().growth < 0.01);
        let companion = app.world().entity(companion);
        assert!(!companion.get::<Companion>().unwrap().cargo);
        assert!(
            companion
                .get::<Transform>()
                .unwrap()
                .translation
                .xz()
                .distance(HOME)
                < 0.4
        );
    }
}

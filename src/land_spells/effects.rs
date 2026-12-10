use std::f32::consts::TAU;

use bevy::{
    asset::RenderAssetUsages,
    color::Alpha,
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

use super::{EffectKind, STARFALL_SPEED, SpellEffect};

pub(super) struct SpellEffectsPlugin;

impl Plugin for SpellEffectsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, prepare_meshes)
            .add_systems(Update, (show_spell_effects, animate_effects).chain());
    }
}

#[derive(Resource)]
struct EffectMeshes {
    orb: Handle<Mesh>,
    ring: Handle<Mesh>,
    arc: Handle<Mesh>,
}

fn prepare_meshes(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
    commands.insert_resource(EffectMeshes {
        orb: meshes.add(Sphere::new(1.0).mesh().uv(12, 8)),
        ring: meshes.add(Torus::new(0.92, 1.0)),
        arc: meshes.add(wind_arc()),
    });
}

#[derive(Clone, Copy)]
enum Shape {
    Orb,
    Ring,
    Arc,
}

#[derive(Component)]
struct Particle {
    shape: Shape,
    start: Transform,
    velocity: Vec3,
    end_scale: Vec3,
}

impl Particle {
    fn orb(position: Vec3, velocity: Vec3, scale: Vec3) -> Self {
        Self {
            shape: Shape::Orb,
            start: Transform::from_translation(position).with_scale(scale),
            velocity,
            end_scale: 0.3 * scale,
        }
    }

    fn ring(height: f32, from: f32, to: f32) -> Self {
        Self {
            shape: Shape::Ring,
            start: Transform::from_xyz(0.0, height, 0.0).with_scale(Vec3::splat(from)),
            velocity: Vec3::ZERO,
            end_scale: Vec3::new(to, 0.5 * from, to),
        }
    }
}

#[derive(Component)]
struct Burst {
    life: Timer,
    tint: Color,
    material: Handle<StandardMaterial>,
    acceleration: f32,
    rain_height: Option<f32>,
}

#[derive(Component)]
struct StarfallTrail;

struct Emitter<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    materials: &'a mut Assets<StandardMaterial>,
    meshes: &'a EffectMeshes,
    position: Vec3,
}

#[derive(Default)]
struct Motion {
    acceleration: f32,
    rain_height: Option<f32>,
    starfall: bool,
}

impl Emitter<'_, '_, '_> {
    fn burst(
        &mut self,
        tint: Color,
        seconds: f32,
        motion: Motion,
        particles: impl IntoIterator<Item = Particle>,
    ) {
        let material = self.materials.add(StandardMaterial {
            base_color: tint,
            unlit: true,
            alpha_mode: AlphaMode::Blend,
            cull_mode: None,
            ..default()
        });
        let mut burst = self.commands.spawn((
            Transform::from_translation(self.position),
            Visibility::Visible,
            Burst {
                life: Timer::from_seconds(seconds, TimerMode::Once),
                tint,
                material: material.clone(),
                acceleration: motion.acceleration,
                rain_height: motion.rain_height,
            },
        ));
        if motion.starfall {
            burst.insert(StarfallTrail);
        }
        burst.with_children(|children| {
            for particle in particles {
                let mesh = match particle.shape {
                    Shape::Orb => &self.meshes.orb,
                    Shape::Ring => &self.meshes.ring,
                    Shape::Arc => &self.meshes.arc,
                };
                children.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    NotShadowCaster,
                    particle.start,
                    particle,
                ));
            }
        });
    }
}

fn show_spell_effects(
    mut commands: Commands,
    mut materials: ResMut<Assets<StandardMaterial>>,
    meshes: Res<EffectMeshes>,
    mut effects: MessageReader<SpellEffect>,
    trails: Query<(Entity, &Transform), With<StarfallTrail>>,
) {
    for &effect in effects.read() {
        if matches!(effect.kind, EffectKind::Impact | EffectKind::ShellImpact) {
            for (id, trail) in &trails {
                if trail
                    .translation
                    .xz()
                    .distance_squared(effect.position.xz())
                    < 4.0
                {
                    commands.entity(id).try_despawn();
                }
            }
        }
        let mut emit = Emitter {
            commands: &mut commands,
            materials: &mut materials,
            meshes: &meshes,
            position: effect.position,
        };
        match effect.kind {
            EffectKind::Gale => gale(&mut emit, effect.direction),
            EffectKind::Starfall => starfall(&mut emit, effect.direction),
            EffectKind::Impact => {
                impact(&mut emit, Color::srgba(1.0, 0.72, 0.19, 0.83), 12.0);
            }
            EffectKind::Rain => rain(&mut emit),
            EffectKind::RestoredTree => sprout(&mut emit),
            EffectKind::FireballLaunch => fireball_launch(&mut emit, effect.direction),
            EffectKind::FireballImpact => {
                impact(&mut emit, Color::srgba(1.0, 0.23, 0.05, 0.88), 8.0);
            }
            EffectKind::ShellImpact => {
                ward_sparks(
                    &mut emit,
                    effect.direction,
                    Color::srgba(1.0, 0.78, 0.33, 0.88),
                );
            }
            EffectKind::SpellWardImpact => {
                ward_sparks(
                    &mut emit,
                    effect.direction,
                    Color::srgba(0.77, 0.53, 1.0, 0.92),
                );
            }
        }
    }
}

fn gale(emit: &mut Emitter, direction: Vec3) {
    let heading = Vec3::new(direction.x, 0.0, direction.z)
        .try_normalize()
        .unwrap_or(Vec3::NEG_Z);
    let rotation = Quat::from_rotation_arc(Vec3::NEG_Z, heading);
    let arcs = (0..3).map(|i| {
        let stagger = i as f32;
        let size = 2.4 + stagger * 1.35;
        Particle {
            shape: Shape::Arc,
            start: Transform::from_translation(
                heading * (2.5 * stagger) + Vec3::Y * (1.3 + stagger),
            )
            .with_rotation(rotation * Quat::from_rotation_x(0.20 + stagger * 0.15))
            .with_scale(Vec3::splat(size)),
            velocity: heading * (21.0 + stagger * 3.0) + Vec3::Y * 0.75,
            end_scale: Vec3::new(2.0 * size, 1.3 * size, 1.5 * size),
        }
    });
    emit.burst(
        Color::srgba(0.29, 0.94, 1.0, 0.68),
        0.85,
        Motion::default(),
        arcs,
    );

    let streaks = (0..15).map(|i| {
        let cross = Vec3::Y.cross(heading) * ((i % 5) as f32 - 2.0);
        let offset = cross * 1.4 + (1.4 + (i % 4) as f32 * 0.7) * Vec3::Y;
        let mut streak = Particle::orb(
            offset,
            heading * (17.0 + (i % 6) as f32 * 3.0),
            Vec3::new(0.10, 0.10, 0.75),
        );
        streak.start.rotation = rotation;
        streak
    });
    emit.burst(
        Color::srgba(0.76, 0.99, 1.0, 0.62),
        0.68,
        Motion::default(),
        streaks,
    );
}

fn starfall(emit: &mut Emitter, direction: Vec3) {
    let velocity = direction.try_normalize().unwrap_or(Vec3::NEG_Y) * STARFALL_SPEED;
    let motion = || Motion {
        acceleration: -9.81,
        starfall: true,
        ..default()
    };
    emit.burst(
        Color::srgba(1.0, 0.51, 0.05, 0.73),
        0.78,
        motion(),
        [Particle::orb(
            Vec3::Y * 4.5,
            velocity,
            Vec3::new(0.72, 6.0, 0.72),
        )],
    );
    emit.burst(
        Color::srgba(1.0, 0.92, 0.53, 0.97),
        0.78,
        motion(),
        [Particle::orb(Vec3::ZERO, velocity, Vec3::splat(1.25))],
    );
}

fn impact(emit: &mut Emitter, tint: Color, reach: f32) {
    emit.burst(
        tint,
        0.58,
        Motion::default(),
        [Particle::ring(0.75, 1.5, reach)],
    );
    let sparks = (0..18).map(|i| {
        let heading = radial(i);
        let speed = reach * (0.65 + (i % 6) as f32 * 0.19);
        let velocity = heading * speed + Vec3::Y * (3.4 + (i % 5) as f32 * 1.7);
        Particle::orb(
            Vec3::Y * 0.8,
            velocity,
            Vec3::splat(0.28 + (i % 3) as f32 * 0.12),
        )
    });
    emit.burst(
        tint,
        0.95,
        Motion {
            acceleration: -14.0,
            ..default()
        },
        sparks,
    );
    emit.burst(
        Color::srgba(1.0, 0.91, 0.68, 0.90),
        0.20,
        Motion::default(),
        [Particle::orb(Vec3::Y, Vec3::Y * 3.0, Vec3::splat(2.2))],
    );
}

fn fireball_launch(emit: &mut Emitter, direction: Vec3) {
    let flicker = (0..12).map(|i| {
        let spray = radial(i) * (1.0 + (i % 4) as f32 * 1.5);
        let velocity = direction * (8.0 + (i % 5) as f32 * 3.0) + spray + Vec3::Y * 2.0;
        Particle::orb(
            Vec3::ZERO,
            velocity,
            Vec3::splat(0.25 + 0.13 * (i % 3) as f32),
        )
    });
    emit.burst(
        Color::srgba(1.0, 0.28, 0.04, 0.85),
        0.44,
        Motion::default(),
        flicker,
    );
}

fn ward_sparks(emit: &mut Emitter, direction: Vec3, tint: Color) {
    let normal = direction.try_normalize().unwrap_or(Vec3::Y);
    let plane = Quat::from_rotation_arc(Vec3::Y, normal);
    let mut pulse = Particle::ring(0.0, 0.5, 5.3);
    pulse.start.rotation = plane;
    let flashes = (0..12).map(|i| {
        let direction = plane * radial(i);
        let velocity = direction * (5.0 + (i % 5) as f32 * 1.6) + normal * 2.2;
        Particle::orb(
            Vec3::ZERO,
            velocity,
            Vec3::splat(0.2 + (i % 3) as f32 * 0.11),
        )
    });
    emit.burst(
        tint,
        0.42,
        Motion::default(),
        std::iter::once(pulse).chain(flashes),
    );
}

fn rain(emit: &mut Emitter) {
    const DROP_HEIGHT: f32 = 24.0;
    const RADIUS: f32 = 28.0;
    const DROP_COUNT: u32 = 72;
    let drops = (0..DROP_COUNT).map(|i| {
        let radius = RADIUS * ((i + 1) as f32 / DROP_COUNT as f32).sqrt();
        let height = ((i * 13) % (DROP_COUNT + 1)) as f32 / (DROP_COUNT + 1) as f32 * DROP_HEIGHT;
        let mut drop = Particle::orb(
            radial(i) * radius + Vec3::Y * height,
            Vec3::NEG_Y * (16.0 + (i % 7) as f32 * 1.5),
            Vec3::new(0.14, 1.06, 0.14),
        );
        drop.end_scale = drop.start.scale;
        drop
    });
    emit.burst(
        Color::srgba(0.41, 0.87, 0.99, 0.74),
        1.8,
        Motion {
            rain_height: Some(DROP_HEIGHT),
            ..default()
        },
        drops,
    );
    emit.burst(
        Color::srgba(0.30, 1.0, 0.59, 0.71),
        1.35,
        Motion::default(),
        [
            Particle::ring(0.38, 1.4, RADIUS),
            Particle::ring(0.52, 0.5, RADIUS * 0.7),
        ],
    );
}

fn sprout(emit: &mut Emitter) {
    let pollen = (0..8).map(|i| {
        let radial = radial(i);
        let velocity =
            radial * (0.65 + (i % 3) as f32 * 0.4) + Vec3::Y * (2.5 + (i % 5) as f32 * 0.8);
        Particle::orb(
            radial * 0.7 + Vec3::Y,
            velocity,
            Vec3::new(0.22, 0.43, 0.22),
        )
    });
    emit.burst(
        Color::srgba(0.49, 1.0, 0.34, 0.86),
        0.96,
        Motion::default(),
        pollen,
    );
}

fn radial(index: u32) -> Vec3 {
    let (sin, cos) = (index as f32 * 2.399_963).sin_cos();
    Vec3::new(cos, 0.0, sin)
}

fn animate_effects(
    mut commands: Commands,
    time: Res<Time>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut bursts: Query<(Entity, &mut Burst, &Children)>,
    mut particles: Query<(&Particle, &mut Transform)>,
) {
    for (entity, mut burst, children) in &mut bursts {
        if burst.life.tick(time.delta()).is_finished() {
            commands.entity(entity).try_despawn();
            continue;
        }
        let elapsed = burst.life.elapsed_secs();
        let progress = burst.life.fraction();
        let fade = 1.0 - progress.powi(3);
        if let Some(mut material) = materials.get_mut(&burst.material) {
            material.base_color = burst.tint.with_alpha(burst.tint.alpha() * fade);
        }
        let gravity_offset = Vec3::Y * (0.5 * burst.acceleration * elapsed * elapsed);
        for &child in children {
            let Ok((particle, mut transform)) = particles.get_mut(child) else {
                continue;
            };
            let mut position =
                particle.start.translation + particle.velocity * elapsed + gravity_offset;
            if let Some(height) = burst.rain_height {
                position.y = 0.7 + position.y.rem_euclid(height);
            }
            transform.translation = position;
            transform.scale = particle.start.scale.lerp(particle.end_scale, progress);
        }
    }
}

fn wind_arc() -> Mesh {
    const LENGTH: u32 = 24;
    const WIDTH: u32 = 6;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=LENGTH {
        let angle = -1.26 + 2.52 * i as f32 / LENGTH as f32;
        let radial = Vec3::new(angle.sin(), 0.0, -angle.cos());
        for j in 0..WIDTH {
            let lip = TAU * j as f32 / WIDTH as f32;
            let normal = radial * lip.cos() + Vec3::Y * lip.sin();
            positions.push((radial + normal * 0.033).to_array());
            normals.push(normal.to_array());
            if i < LENGTH {
                let a = i * WIDTH + j;
                let b = i * WIDTH + (j + 1) % WIDTH;
                indices.extend([a, b, a + WIDTH, a + WIDTH, b, b + WIDTH]);
            }
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}

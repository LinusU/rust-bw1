use std::f32::consts::{PI, TAU};

use bevy::{light::NotShadowCaster, prelude::*};

use super::lightning::{FirePulse, LightningArc};

pub(super) struct LightningEffectsPlugin;

impl Plugin for LightningEffectsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, prepare_art)
            .add_systems(Update, (show_lightning, show_fires, animate).chain());
    }
}

#[derive(Resource)]
struct LightningArt {
    segment: Handle<Mesh>,
    orb: Handle<Mesh>,
    bolt: Handle<StandardMaterial>,
    glow: Handle<StandardMaterial>,
    flame: Handle<StandardMaterial>,
    ember: Handle<StandardMaterial>,
    smoke: Handle<StandardMaterial>,
}

fn prepare_art(
    mut commands: Commands,
    meshes: Option<ResMut<Assets<Mesh>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some((mut meshes, mut materials)) = meshes.zip(materials) else {
        return;
    };
    let mut unlit = |color| {
        materials.add(StandardMaterial {
            base_color: color,
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })
    };
    commands.insert_resource(LightningArt {
        segment: meshes.add(Cylinder::new(1.0, 1.0)),
        orb: meshes.add(Sphere::new(1.0).mesh().uv(10, 6)),
        bolt: unlit(Color::srgba(0.86, 0.97, 1.0, 0.99)),
        glow: unlit(Color::srgba(0.30, 0.57, 1.0, 0.36)),
        flame: unlit(Color::srgba(1.0, 0.28, 0.035, 0.74)),
        ember: unlit(Color::srgba(1.0, 0.75, 0.26, 0.88)),
        smoke: unlit(Color::srgba(0.21, 0.23, 0.25, 0.33)),
    });
}

#[derive(Clone, Copy)]
enum ShapeMotion {
    Bolt(f32),
    Flash,
    Flame(f32),
    Smoke,
    Ember,
}

#[derive(Component)]
struct Fleeting {
    timer: Timer,
    origin: Vec3,
    scale: Vec3,
    velocity: Vec3,
    shape: ShapeMotion,
}

fn particle(
    commands: &mut Commands,
    mesh: &Handle<Mesh>,
    material: &Handle<StandardMaterial>,
    pose: Transform,
    velocity: Vec3,
    seconds: f32,
    shape: ShapeMotion,
) {
    commands.spawn((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material.clone()),
        NotShadowCaster,
        pose,
        Fleeting {
            timer: Timer::from_seconds(seconds, TimerMode::Once),
            origin: pose.translation,
            scale: pose.scale,
            velocity,
            shape,
        },
    ));
}

fn show_lightning(
    mut commands: Commands,
    art: Option<Res<LightningArt>>,
    mut arcs: MessageReader<LightningArc>,
) {
    let Some(art) = art else { return };
    for arc in arcs.read() {
        let delta = arc.to - arc.from;
        let Some(aim) = delta.try_normalize() else {
            continue;
        };
        let length = delta.length();
        let width = (0.03 * length.sqrt()).clamp(0.075, 0.30);
        let count = ((length / 5.0).ceil() as usize).clamp(7, 28);
        let side = aim.any_orthonormal_vector();
        let up = aim.cross(side);
        let spread = (length * 0.035).clamp(0.4, 3.7);
        let mut previous = arc.from;
        for i in 1..=count {
            let t = i as f32 / count as f32;
            let offset =
                (side * variation(i, 1.0) + up * variation(i, 2.0)) * (spread * (PI * t).sin());
            let point = arc.from.lerp(arc.to, t) + offset;
            bolt_segment(&mut commands, &art, previous, point, width, i as f32);
            if i % 4 == 2 && i < count {
                let fork = (side * variation(i, 4.0) + up * variation(i, 5.0)) * spread * 1.8;
                let base = point + aim * (1.2 + spread) + fork * 0.45;
                let tip = base + aim * (1.1 + spread * 0.65) + fork * 0.78;
                bolt_segment(
                    &mut commands,
                    &art,
                    point,
                    base,
                    0.56 * width,
                    i as f32 + 0.4,
                );
                bolt_segment(&mut commands, &art, base, tip, 0.36 * width, i as f32 + 0.7);
            }
            previous = point;
        }
        for (material, size) in [(&art.bolt, 1.1), (&art.glow, 2.7)] {
            particle(
                &mut commands,
                &art.orb,
                material,
                Transform::from_translation(arc.to).with_scale(Vec3::splat(size)),
                Vec3::ZERO,
                0.20,
                ShapeMotion::Flash,
            );
        }
    }
}

fn bolt_segment(
    commands: &mut Commands,
    art: &LightningArt,
    a: Vec3,
    b: Vec3,
    width: f32,
    phase: f32,
) {
    let delta = b - a;
    let Some(axis) = delta.try_normalize() else {
        return;
    };
    let rotation = Quat::from_rotation_arc(Vec3::Y, axis);
    let length = delta.length() + width * 1.3;
    for (material, radius) in [(&art.bolt, width), (&art.glow, width * 2.8)] {
        let pose = Transform::from_translation((a + b) * 0.5)
            .with_rotation(rotation)
            .with_scale(Vec3::new(radius, length, radius));
        particle(
            commands,
            &art.segment,
            material,
            pose,
            Vec3::ZERO,
            0.31,
            ShapeMotion::Bolt(phase),
        );
    }
}

fn show_fires(
    mut commands: Commands,
    art: Option<Res<LightningArt>>,
    mut pulses: MessageReader<FirePulse>,
    time: Res<Time>,
) {
    let Some(art) = art else { return };
    let phase = time.elapsed_secs().rem_euclid(TAU);
    for (i, fire) in pulses.read().enumerate() {
        let size = fire.size.clamp(0.8, 5.0);
        let cyclone = phase + i as f32 * 0.77;
        for spark in 0..3 {
            let angle = cyclone * 9.0 + spark as f32 * 2.399_963;
            let drift = Vec3::new(angle.cos(), 0.0, angle.sin());
            let position = fire.at + drift * (size * (0.28 + 0.23 * spark as f32));
            let hot = spark == 0;
            particle(
                &mut commands,
                &art.orb,
                if hot { &art.ember } else { &art.flame },
                Transform::from_translation(position + Vec3::Y * (0.35 * size))
                    .with_scale(Vec3::new(0.34, 0.94, 0.34) * size),
                Vec3::Y * (1.7 * size) + drift * (0.6 * size),
                0.45 + spark as f32 * 0.06,
                ShapeMotion::Flame(angle),
            );
            particle(
                &mut commands,
                &art.orb,
                &art.ember,
                Transform::from_translation(position).with_scale(Vec3::splat(size * 0.11)),
                Vec3::Y * (4.0 + size) + drift * (1.8 * size),
                0.68 + spark as f32 * 0.11,
                ShapeMotion::Ember,
            );
        }
        particle(
            &mut commands,
            &art.orb,
            &art.smoke,
            Transform::from_translation(fire.at + Vec3::Y * size)
                .with_scale(Vec3::new(0.47, 0.52, 0.47) * size),
            Vec3::new(0.7, 2.0 + size, 1.1),
            1.45,
            ShapeMotion::Smoke,
        );
    }
}

fn animate(
    mut commands: Commands,
    time: Res<Time>,
    mut particles: Query<(Entity, &mut Fleeting, &mut Transform)>,
) {
    for (entity, mut fx, mut pose) in &mut particles {
        if fx.timer.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
            continue;
        }
        let t = fx.timer.fraction();
        let elapsed = fx.timer.elapsed_secs();
        pose.translation = fx.origin + fx.velocity * elapsed;
        pose.scale = match fx.shape {
            ShapeMotion::Bolt(phase) => {
                let step = (elapsed * 92.0 + phase).sin();
                let flicker = (1.0 - t) * (0.75 + 0.25 * step);
                fx.scale * Vec3::new(flicker, 1.0, flicker)
            }
            ShapeMotion::Flash => fx.scale * (1.0 - t).sqrt(),
            ShapeMotion::Flame(phase) => {
                let curl = (phase + elapsed * 16.0).sin();
                pose.translation.x += curl * t * 0.35;
                fx.scale * (1.0 - t) * (0.82 + curl * 0.18)
            }
            ShapeMotion::Smoke => {
                let puff = (0.72 + t * 2.0) * (1.0 - t.powi(5));
                fx.scale * puff
            }
            ShapeMotion::Ember => {
                pose.translation.y -= 2.0 * elapsed * elapsed;
                fx.scale * (1.0 - t)
            }
        };
    }
}

fn variation(index: usize, salt: f32) -> f32 {
    ((index as f32 * 2.787 + salt).sin() * 437.41).rem_euclid(1.0) * 2.0 - 1.0
}

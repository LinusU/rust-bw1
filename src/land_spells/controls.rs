use std::cell::LazyCell;

use avian3d::prelude::{SpatialQuery, SpatialQueryFilter};
use bevy::{prelude::*, transform::TransformSystems, window::PrimaryWindow};

use super::{SpellCast, SpellKind, lightning::LightningAim, wards::Ward};
use crate::land_physics::TerrainGround;

const AIM_RANGE: f32 = 2500.0;
const SPELLS: [SpellBinding; 7] = [
    SpellBinding {
        kind: SpellKind::Fireball,
        key: KeyCode::KeyF,
        label: "F",
        name: "Fireball",
        cooldown: 1.25,
        accent: Color::srgb(1.0, 0.59, 0.34),
    },
    SpellBinding {
        kind: SpellKind::Gale,
        key: KeyCode::KeyG,
        label: "G",
        name: "Gale",
        cooldown: 1.5,
        accent: Color::srgb(0.52, 0.81, 0.94),
    },
    SpellBinding {
        kind: SpellKind::Rain,
        key: KeyCode::KeyH,
        label: "H",
        name: "Rain",
        cooldown: 2.0,
        accent: Color::srgb(0.67, 0.87, 0.66),
    },
    SpellBinding {
        kind: SpellKind::Starfall,
        key: KeyCode::KeyJ,
        label: "J",
        name: "Starfall",
        cooldown: 2.5,
        accent: Color::srgb(0.94, 0.75, 1.0),
    },
    SpellBinding {
        kind: SpellKind::ProtectiveShell,
        key: KeyCode::KeyK,
        label: "K",
        name: "Protective Shell",
        cooldown: 5.0,
        accent: Color::srgb(0.99, 0.81, 0.43),
    },
    SpellBinding {
        kind: SpellKind::SpellWard,
        key: KeyCode::KeyL,
        label: "L",
        name: "Spell Ward",
        cooldown: 5.0,
        accent: Color::srgb(0.76, 0.67, 1.0),
    },
    SpellBinding {
        kind: SpellKind::Lightning,
        key: KeyCode::KeyT,
        label: "T",
        name: "Lightning",
        cooldown: 1.9,
        accent: Color::srgb(0.77, 0.89, 1.0),
    },
];

struct SpellBinding {
    kind: SpellKind,
    key: KeyCode,
    label: &'static str,
    name: &'static str,
    cooldown: f32,
    accent: Color,
}

pub(super) struct SpellControlsPlugin;

impl Plugin for SpellControlsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SpellControls>()
            .add_systems(Startup, spawn_spell_hud)
            .add_systems(
                PostUpdate,
                (aim_and_cast, update_spell_hud)
                    .chain()
                    .after(TransformSystems::Propagate),
            );
    }
}

#[derive(Default, Resource)]
struct SpellControls {
    remaining: [f32; SPELLS.len()],
    aim: AimTarget,
}

#[derive(Default)]
enum AimTarget {
    #[default]
    None,
    Ground,
    Lightning,
}

#[derive(Component)]
struct AimStatus;

#[derive(Component)]
struct SpellReticle;

#[derive(Component)]
struct CooldownLabel {
    index: usize,
    tenths: u32,
}

#[derive(Component)]
struct CooldownFill(usize);

fn spawn_spell_hud(mut commands: Commands) {
    let accent = Color::srgb(0.70, 0.88, 0.77);
    commands
        .spawn((
            SpellReticle,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|overlay| {
            overlay
                .spawn(Node {
                    width: px(29),
                    height: px(29),
                    ..default()
                })
                .with_children(|reticle| {
                    for (left, top) in [(0, 0), (23, 0), (0, 23), (23, 23)] {
                        reticle.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: px(left),
                                top: px(top),
                                width: px(6),
                                height: px(6),
                                border: UiRect {
                                    left: px(if left == 0 { 1 } else { 0 }),
                                    right: px(if left == 0 { 0 } else { 1 }),
                                    top: px(if top == 0 { 1 } else { 0 }),
                                    bottom: px(if top == 0 { 0 } else { 1 }),
                                },
                                ..default()
                            },
                            BorderColor::all(accent),
                        ));
                    }
                });
        });

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: px(18),
                right: px(18),
                width: px(232),
                padding: UiRect::axes(px(12), px(10)),
                flex_direction: FlexDirection::Column,
                row_gap: px(8),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(Color::srgba(0.62, 0.74, 0.68, 0.35)),
            BackgroundColor(Color::srgba(0.05, 0.08, 0.08, 0.90)),
        ))
        .with_children(|panel| {
            panel.spawn((
                AimStatus,
                Text::new("Aim at land"),
                TextFont::from_font_size(13.0),
                TextColor(Color::srgb(0.76, 0.79, 0.75)),
            ));

            for (index, spell) in SPELLS.iter().enumerate() {
                panel
                    .spawn(Node {
                        column_gap: px(8),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|row| {
                        row.spawn((
                            Text::new(spell.label),
                            TextFont::from_font_size(15.0),
                            TextColor(spell.accent),
                            Node {
                                min_width: px(24),
                                padding: UiRect::axes(px(7), px(4)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.49, 0.59, 0.57, 0.21)),
                        ));
                        row.spawn(Node {
                            flex_grow: 1.0,
                            flex_direction: FlexDirection::Column,
                            row_gap: px(3),
                            ..default()
                        })
                        .with_children(|details| {
                            details
                                .spawn(Node {
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|labels| {
                                    labels.spawn((
                                        Text::new(spell.name),
                                        TextFont::from_font_size(15.0),
                                        TextColor(Color::srgb(0.96, 0.96, 0.91)),
                                    ));
                                    labels.spawn((
                                        CooldownLabel { index, tenths: 0 },
                                        Text::new("Ready"),
                                        TextFont::from_font_size(12.0),
                                        TextColor(spell.accent),
                                    ));
                                });
                            details
                                .spawn((
                                    Node {
                                        width: percent(100),
                                        height: px(2),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgba(0.68, 0.75, 0.70, 0.26)),
                                ))
                                .with_children(|bar| {
                                    bar.spawn((
                                        CooldownFill(index),
                                        Node {
                                            width: percent(100),
                                            height: percent(100),
                                            ..default()
                                        },
                                        BackgroundColor(spell.accent),
                                    ));
                                });
                        });
                    });
            }
        });
}

fn aim_and_cast(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<&GlobalTransform, With<Camera3d>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
    terrain: Query<(), With<TerrainGround>>,
    lightning: Query<(), With<LightningAim>>,
    wards: Query<&Ward>,
    spatial: SpatialQuery,
    mut state: ResMut<SpellControls>,
    mut casts: MessageWriter<SpellCast>,
) {
    for remaining in &mut state.remaining {
        *remaining = (*remaining - time.delta_secs()).max(0.0);
    }
    state.aim = AimTarget::None;
    if !window.focused {
        return;
    }
    let origin = camera.translation();
    let Ok(direction) = Dir3::new(camera.rotation() * Vec3::NEG_Z) else {
        return;
    };
    let cast_ray = |predicate: &dyn Fn(Entity) -> bool| {
        spatial.cast_ray_predicate(
            origin,
            direction,
            AIM_RANGE,
            false,
            &SpatialQueryFilter::default(),
            predicate,
        )
    };
    let Some(hit) = cast_ray(&|entity| {
        terrain.contains(entity)
            || lightning.contains(entity)
            || matches!(wards.get(entity), Ok(Ward::Magical))
    }) else {
        return;
    };
    let hit_ground = terrain.contains(hit.entity);
    state.aim = if hit_ground {
        AimTarget::Ground
    } else {
        AimTarget::Lightning
    };
    let ground_distance = LazyCell::new(|| {
        if hit_ground {
            Some(hit.distance)
        } else {
            cast_ray(&|entity| terrain.contains(entity)).map(|ground| ground.distance)
        }
    });
    for (binding, remaining) in SPELLS.iter().zip(&mut state.remaining) {
        if *remaining > 0.0 || !keys.just_pressed(binding.key) {
            continue;
        }
        let distance = match binding.kind {
            SpellKind::Lightning => Some(hit.distance),
            _ => *ground_distance,
        };
        let Some(distance) = distance else { continue };
        casts.write(SpellCast {
            kind: binding.kind,
            origin,
            target: origin + direction * distance,
            direction: *direction,
        });
        *remaining = binding.cooldown;
    }
}

fn update_spell_hud(
    state: Res<SpellControls>,
    aim: Single<(&mut Text, &mut TextColor), With<AimStatus>>,
    mut reticle: Single<&mut Visibility, With<SpellReticle>>,
    mut labels: Query<(&mut Text, &mut CooldownLabel), Without<AimStatus>>,
    mut bars: Query<(&mut Node, &CooldownFill)>,
) {
    let (message, color, visibility) = match state.aim {
        AimTarget::Ground => (
            "Ground targeted",
            Color::srgb(0.70, 0.88, 0.77),
            Visibility::Inherited,
        ),
        AimTarget::Lightning => (
            "Lightning target",
            Color::srgb(0.77, 0.89, 1.0),
            Visibility::Inherited,
        ),
        AimTarget::None => (
            "Aim at land",
            Color::srgb(0.76, 0.79, 0.75),
            Visibility::Hidden,
        ),
    };
    let (mut text, mut text_color) = aim.into_inner();
    if text.0 != message {
        text.0 = message.to_owned();
        text_color.0 = color;
    }
    reticle.set_if_neq(visibility);

    for (mut text, mut label) in &mut labels {
        let tenths = (state.remaining[label.index] * 10.0).ceil() as u32;
        if label.tenths != tenths {
            label.tenths = tenths;
            text.0 = if tenths == 0 {
                "Ready".to_owned()
            } else {
                format!("{}.{} s", tenths / 10, tenths % 10)
            };
        }
    }
    for (mut node, fill) in &mut bars {
        let progress = 1.0 - state.remaining[fill.0] / SPELLS[fill.0].cooldown;
        let width = percent(progress * 100.0);
        if node.width != width {
            node.width = width;
        }
    }
}

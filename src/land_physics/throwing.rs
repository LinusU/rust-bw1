use bevy::{prelude::*, transform::TransformSystems, window::PrimaryWindow};

use super::ThrowRock;

const CHARGE_SECONDS: f32 = 1.2;

pub(crate) struct ThrowControlsPlugin;

impl Plugin for ThrowControlsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ThrowCharge>()
            .add_systems(Startup, spawn_throw_ui)
            .add_systems(PostUpdate, aim_and_throw.after(TransformSystems::Propagate));
    }
}

#[derive(Resource, Default)]
struct ThrowCharge(Option<f32>);

#[derive(Component)]
struct ChargeFill;

fn spawn_throw_ui(mut commands: Commands) {
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|overlay| {
            overlay
                .spawn(Node {
                    width: px(17),
                    height: px(17),
                    ..default()
                })
                .with_children(|reticle| {
                    for (left, top, width, height) in [(0, 7, 17, 3), (7, 0, 3, 17)] {
                        reticle.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: px(left),
                                top: px(top),
                                width: px(width),
                                height: px(height),
                                border: UiRect::all(px(1)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(1.0, 0.97, 0.88, 0.95)),
                            BorderColor::all(Color::srgba(0.10, 0.12, 0.12, 0.7)),
                        ));
                    }
                });
        });

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: px(18),
                left: px(18),
                right: px(18),
                max_width: px(510),
                padding: UiRect::axes(px(12), px(9)),
                flex_direction: FlexDirection::Column,
                row_gap: px(7),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.08, 0.08, 0.87)),
        ))
        .with_children(|panel| {
            panel.spawn((
                Text::new("Q Descend  ·  Right drag Aim  ·  Hold and release left click to throw"),
                TextFont::from_font_size(15.0),
                TextColor(Color::srgb(0.96, 0.96, 0.91)),
            ));
            panel
                .spawn((
                    Node {
                        width: percent(100),
                        height: px(3),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.68, 0.75, 0.70, 0.30)),
                ))
                .with_children(|meter| {
                    meter.spawn((
                        ChargeFill,
                        Node {
                            width: px(0),
                            height: percent(100),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.98, 0.73, 0.34)),
                    ));
                });
        });
}

fn aim_and_throw(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<&GlobalTransform, With<Camera3d>>,
    mouse: Res<ButtonInput<MouseButton>>,
    time: Res<Time<Real>>,
    mut charge: ResMut<ThrowCharge>,
    mut fill: Single<&mut Node, With<ChargeFill>>,
    mut throws: MessageWriter<ThrowRock>,
) {
    if !window.focused {
        charge.0 = None;
        fill.width = px(0);
        return;
    }

    if mouse.just_pressed(MouseButton::Left) {
        charge.0 = Some(0.0);
    }
    if mouse.pressed(MouseButton::Left)
        && let Some(seconds) = &mut charge.0
    {
        *seconds = (*seconds + time.delta_secs()).min(CHARGE_SECONDS);
    }
    if mouse.just_released(MouseButton::Left)
        && let Some(seconds) = charge.0.take()
    {
        let rotation = camera.rotation();
        let forward = rotation * Vec3::NEG_Z;
        let right = rotation * Vec3::X;
        let up = rotation * Vec3::Y;
        let strength = (seconds / CHARGE_SECONDS).powf(1.35);
        throws.write(ThrowRock {
            position: camera.translation() + forward * 3.2 + right * 0.45 - up * 0.55,
            velocity: forward * (22.0 + strength * 48.0),
            angular_velocity: -right * (3.0 + strength * 7.0) + up * 1.5,
        });
    }
    fill.width = percent(charge.0.unwrap_or_default() / CHARGE_SECONDS * 100.0);
}
